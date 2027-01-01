//! PQ/BT.2020 PNG → display-bound SDR sRGB, not HDR scan-out.
//! Matches the accepted C# Direct2D graph stages; all COM stays on one lazy MTA.
//! https://learn.microsoft.com/windows/win32/direct2d/hdr-tone-map-effect
use image::{DynamicImage, GenericImageView, ImageDecoder, metadata::Orientation};
use std::{
    io::Read,
    path::Path,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc::{self, RecvTimeoutError, SyncSender, TrySendError},
    },
    thread::JoinHandle,
    time::Duration,
};
use windows::{
    Win32::{
        Foundation::HMODULE,
        Graphics::{
            Direct2D::{Common::*, *},
            Direct3D::D3D_DRIVER_TYPE_WARP,
            Direct3D11::*,
            Dxgi::{Common::*, IDXGIDevice},
        },
        System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize},
    },
    core::Interface,
};

const MAX_PIXELS: u64 = 4_000_000;
const MAX_ENCODED: u64 = 64 * 1024 * 1024;
const SDR_REFERENCE_NITS: f32 = 80.0;
static WORKER: Mutex<Option<Arc<Worker>>> = Mutex::new(None);
static SHUTTING_DOWN: AtomicBool = AtomicBool::new(false);
static THREADS: AtomicUsize = AtomicUsize::new(0);
static ACTIVE_DRAWS: AtomicUsize = AtomicUsize::new(0);
static ADMITTED: AtomicUsize = AtomicUsize::new(0);
#[cfg(test)]
static OBSERVED_OUTPUT_NITS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
struct Admission;
impl Drop for Admission {
    fn drop(&mut self) {
        ADMITTED.fetch_sub(1, Ordering::AcqRel);
    }
}
fn admit(cancel: &mut impl FnMut() -> bool) -> Option<Admission> {
    loop {
        if cancel() {
            return None;
        }
        let count = ADMITTED.load(Ordering::Acquire);
        if count < 2
            && ADMITTED
                .compare_exchange(count, count + 1, Ordering::AcqRel, Ordering::Acquire)
                .is_ok()
        {
            return Some(Admission);
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}
struct Job {
    samples: Vec<u16>,
    width: u32,
    height: u32,
    peak: f32,
    output_peak: f32,
    cancel: Arc<AtomicBool>,
    result: SyncSender<Result<Vec<f32>, String>>,
}
struct Worker {
    send: Mutex<Option<SyncSender<Job>>>,
    join: Mutex<Option<JoinHandle<()>>>,
}
impl Worker {
    fn try_join_finished(&self) {
        let mut guard = self.join.lock().unwrap_or_else(|e| e.into_inner());
        if guard.as_ref().is_some_and(JoinHandle::is_finished)
            && let Some(handle) = guard.take()
        {
            let _ = handle.join();
        }
    }
}
pub fn begin_shutdown() {
    SHUTTING_DOWN.store(true, Ordering::Release);
    let worker = WORKER.lock().unwrap_or_else(|e| e.into_inner()).clone();
    if let Some(worker) = worker {
        worker.send.lock().unwrap_or_else(|e| e.into_inner()).take();
        worker.try_join_finished();
    }
}
pub fn active_threads() -> usize {
    let count = THREADS.load(Ordering::Acquire);
    if count == 0 {
        let mut guard = WORKER.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(worker) = guard.as_ref() {
            worker.try_join_finished();
            if worker
                .send
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .is_none()
            {
                *guard = None;
            }
        }
    }
    count
}
#[cfg(test)]
pub(crate) fn active_draws() -> usize {
    ACTIVE_DRAWS.load(Ordering::Acquire)
}
#[cfg(test)]
pub(crate) fn observed_output_nits() -> f32 {
    f32::from_bits(OBSERVED_OUTPUT_NITS.load(Ordering::Acquire))
}
struct ThreadSlot;
impl Drop for ThreadSlot {
    fn drop(&mut self) {
        THREADS.fetch_sub(1, Ordering::AcqRel);
    }
}
impl Worker {
    fn new() -> Result<Arc<Self>, String> {
        let (send, receive) = mpsc::sync_channel::<Job>(1);
        THREADS.fetch_add(1, Ordering::AcqRel);
        let slot = ThreadSlot;
        let join = std::thread::Builder::new()
            .name("focusview-hdr-color".into())
            .spawn(move || {
                let _slot = slot;
                // The reusable device and apartment are constructed and destroyed
                // here. Transient initialization or device-loss errors do not
                // permanently disable future retries.
                let mut renderer: Option<Renderer> = None;
                while let Ok(job) = receive.recv() {
                    if job.cancel.load(Ordering::Acquire) {
                        let _ = job.result.send(Err("HDR cancelled".into()));
                        continue;
                    }
                    if renderer.is_none() {
                        match Renderer::new() {
                            Ok(r) => renderer = Some(r),
                            Err(e) => {
                                let _ = job.result.send(Err(e.to_string()));
                                continue;
                            }
                        }
                    }
                    let output = {
                        struct DrawSlot;
                        impl Drop for DrawSlot {
                            fn drop(&mut self) {
                                ACTIVE_DRAWS.fetch_sub(1, Ordering::AcqRel);
                            }
                        }
                        ACTIVE_DRAWS.fetch_add(1, Ordering::AcqRel);
                        let _draw = DrawSlot;
                        let native = renderer.as_mut().expect("initialized HDR renderer");
                        match native.render(&job) {
                            Ok(pixels) => Ok(pixels),
                            Err(err) => {
                                // Drop cached renderer on transient device/target failure so the next job retries cleanly.
                                renderer = None;
                                Err(format!("Direct2D HDR tone map failed: {err}"))
                            }
                        }
                    };
                    let _ = job.result.send(output);
                }
            })
            .map_err(|e| e.to_string())?;
        Ok(Arc::new(Self {
            send: Mutex::new(Some(send)),
            join: Mutex::new(Some(join)),
        }))
    }
}

fn acquire_worker() -> Result<Arc<Worker>, String> {
    if SHUTTING_DOWN.load(Ordering::Acquire) {
        #[cfg(test)]
        {
            // Allow sequential tests in the same test binary to restart the worker after a prior test's shutdown.
            if THREADS.load(Ordering::Acquire) == 0 {
                SHUTTING_DOWN.store(false, Ordering::Release);
            }
        }
        if SHUTTING_DOWN.load(Ordering::Acquire) {
            return Err("HDR color worker is shutting down".into());
        }
    }
    let mut guard = WORKER.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(existing) = guard.as_ref()
        && existing
            .send
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .is_some()
    {
        return Ok(existing.clone());
    }
    let created = Worker::new()?;
    *guard = Some(created.clone());
    Ok(created)
}
struct Apartment(std::marker::PhantomData<*mut ()>);
impl Apartment {
    fn enter() -> windows::core::Result<Self> {
        unsafe {
            RoInitialize(RO_INIT_MULTITHREADED)?;
        }
        Ok(Self(std::marker::PhantomData))
    }
}
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe {
            RoUninitialize();
        }
    }
}
struct Renderer {
    context: ID2D1DeviceContext,
    _device: ID2D1Device,
    _immediate: ID3D11DeviceContext,
    _d3d: ID3D11Device,
    _apartment: Apartment,
}
impl Renderer {
    fn new() -> windows::core::Result<Self> {
        let apartment = Apartment::enter()?;
        let (mut d3d, mut immediate) = (None, None);
        // SAFETY: owned SDK output storage; WARP is local and requires no
        // display-mode changes, third-party DLL or hardware-specific driver.
        unsafe {
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_WARP,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut d3d),
                None,
                Some(&mut immediate),
            )?;
            let d3d = d3d.ok_or_else(windows::core::Error::from_thread)?;
            let dxgi: IDXGIDevice = d3d.cast()?;
            let device = D2D1CreateDevice(&dxgi, None)?;
            let context = device.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?;
            if !context
                .IsBufferPrecisionSupported(D2D1_BUFFER_PRECISION_32BPC_FLOAT)
                .as_bool()
            {
                return Err(windows::core::Error::from_hresult(windows::core::HRESULT(
                    0x80004001u32 as i32,
                )));
            }
            context.SetRenderingControls(&D2D1_RENDERING_CONTROLS {
                bufferPrecision: D2D1_BUFFER_PRECISION_32BPC_FLOAT,
                tileSize: D2D_SIZE_U {
                    width: 256,
                    height: 256,
                },
            });
            Ok(Self {
                context,
                _device: device,
                _immediate: immediate.ok_or_else(windows::core::Error::from_thread)?,
                _d3d: d3d,
                _apartment: apartment,
            })
        }
    }
    fn render(&mut self, job: &Job) -> windows::core::Result<Vec<f32>> {
        // SAFETY: geometry/sample lengths are admitted before submission.
        // All native resources and buffers stay on this MTA through readback;
        // effect graphs are per-job and target bindings always get detached.
        let mut stage = "source bitmap upload";
        let rendered = (|| unsafe {
            let context = &self.context;
            let size = D2D_SIZE_U {
                width: job.width,
                height: job.height,
            };
            let properties = |format, options| D2D1_BITMAP_PROPERTIES1 {
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                dpiX: 96.0,
                dpiY: 96.0,
                bitmapOptions: options,
                ..Default::default()
            };
            // Direct2D bitmap upload uses the accepted C# nominal premultiplied
            // bitmap flag, while the first color effect explicitly interprets
            // the untouched encoded PQ samples as STRAIGHT alpha.
            let source = context.CreateBitmap(
                size,
                Some(job.samples.as_ptr().cast()),
                job.width * 8,
                &properties(DXGI_FORMAT_R16G16B16A16_UNORM, D2D1_BITMAP_OPTIONS_NONE),
            )?;
            stage = "PQ/scRGB/sRGB color contexts";
            let context5: ID2D1DeviceContext5 = context.cast()?;
            let pq = context5
                .CreateColorContextFromDxgiColorSpace(DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020)?;
            let linear = context.CreateColorContext(D2D1_COLOR_SPACE_SCRGB, None)?;
            let srgb = context.CreateColorContext(D2D1_COLOR_SPACE_SRGB, None)?;
            stage = "source color-management effect";
            let color = context.CreateEffect(&CLSID_D2D1ColorManagement)?;
            color_context(&color, 0, &pq)?;
            color_context(&color, 2, &linear)?;
            property_enum(&color, 4, D2D1_COLORMANAGEMENT_ALPHA_MODE_STRAIGHT.0)?;
            property_enum(&color, 5, D2D1_COLORMANAGEMENT_QUALITY_BEST.0)?;
            color.SetInput(0, &source, true);
            stage = "HDR tone-map effect";
            let tone = context.CreateEffect(&CLSID_D2D1HdrToneMap)?;
            tone.SetValue(0, D2D1_PROPERTY_TYPE_FLOAT, &job.peak.to_ne_bytes())?;
            tone.SetValue(1, D2D1_PROPERTY_TYPE_FLOAT, &job.output_peak.to_ne_bytes())?;
            property_enum(&tone, 2, D2D1_HDRTONEMAP_DISPLAY_MODE_SDR.0)?;
            tone.SetInput(0, &color.GetOutput()?, true);
            stage = "white-level effect";
            let white = context.CreateEffect(&CLSID_D2D1WhiteLevelAdjustment)?;
            white.SetValue(
                0,
                D2D1_PROPERTY_TYPE_FLOAT,
                &SDR_REFERENCE_NITS.to_ne_bytes(),
            )?;
            white.SetValue(1, D2D1_PROPERTY_TYPE_FLOAT, &job.output_peak.to_ne_bytes())?;
            white.SetInput(0, &tone.GetOutput()?, true);
            #[cfg(test)]
            {
                // Actual SDK state distinguishes targets even when SDR white
                // adjustment legitimately produces identical final pixels.
                let mut tone_peak = [0; 4];
                let mut white_peak = [0; 4];
                tone.GetValue(1, D2D1_PROPERTY_TYPE_FLOAT, &mut tone_peak)?;
                white.GetValue(1, D2D1_PROPERTY_TYPE_FLOAT, &mut white_peak)?;
                assert_eq!(f32::from_ne_bytes(tone_peak), job.output_peak);
                assert_eq!(f32::from_ne_bytes(white_peak), job.output_peak);
                OBSERVED_OUTPUT_NITS
                    .store(f32::from_ne_bytes(tone_peak).to_bits(), Ordering::Release);
            }
            stage = "premultiply and destination color-management effects";
            let premultiply = context.CreateEffect(&CLSID_D2D1Premultiply)?;
            premultiply.SetInput(0, &white.GetOutput()?, true);
            let output = context.CreateEffect(&CLSID_D2D1ColorManagement)?;
            color_context(&output, 0, &linear)?;
            color_context(&output, 2, &srgb)?;
            property_enum(&output, 4, D2D1_COLORMANAGEMENT_ALPHA_MODE_PREMULTIPLIED.0)?;
            property_enum(&output, 5, D2D1_COLORMANAGEMENT_QUALITY_BEST.0)?;
            output.SetInput(0, &premultiply.GetOutput()?, true);
            stage = "float target bitmap";
            let target = context.CreateBitmap(
                size,
                None,
                0,
                &properties(DXGI_FORMAT_R32G32B32A32_FLOAT, D2D1_BITMAP_OPTIONS_TARGET),
            )?;
            stage = "float staging bitmap";
            let staging = context.CreateBitmap(
                size,
                None,
                0,
                &properties(
                    DXGI_FORMAT_R32G32B32A32_FLOAT,
                    D2D1_BITMAP_OPTIONS_CPU_READ | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
                ),
            )?;
            stage = "draw HDR graph";
            let output_image = output.GetOutput()?;
            context.SetTarget(&target);
            context.BeginDraw();
            context.DrawImage(
                &output_image,
                None,
                None,
                D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR,
                D2D1_COMPOSITE_MODE_SOURCE_COPY,
            );
            let rendered = context.EndDraw(None, None);
            context.SetTarget(None::<&ID2D1Image>);
            rendered?;
            stage = "read back float pixels";
            staging.CopyFromBitmap(None, &target, None)?;
            let mapped = staging.Map(D2D1_MAP_OPTIONS_READ)?;
            struct Mapping<'a>(&'a ID2D1Bitmap1);
            impl Drop for Mapping<'_> {
                fn drop(&mut self) {
                    unsafe {
                        let _ = self.0.Unmap();
                    }
                }
            }
            let _mapping = Mapping(&staging);
            let row_bytes = (job.width as usize).saturating_mul(16);
            if mapped.bits.is_null() || (mapped.pitch as usize) < row_bytes {
                return Err(windows::core::Error::from_hresult(windows::core::HRESULT(
                    0x80004005u32 as i32,
                )));
            }
            let mut pixels = Vec::with_capacity(job.width as usize * job.height as usize * 4);
            for row in 0..job.height as usize {
                let bytes = std::slice::from_raw_parts(
                    mapped.bits.add(row * mapped.pitch as usize),
                    row_bytes,
                );
                pixels.extend(
                    bytes
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .map(|s| f32::from_ne_bytes(*s)),
                );
            }
            Ok(pixels)
        })();
        rendered.map_err(|e: windows::core::Error| {
            windows::core::Error::new(e.code(), format!("{stage}: {e}"))
        })
    }
}
unsafe fn color_context<T: Interface>(
    effect: &ID2D1Effect,
    index: u32,
    value: &T,
) -> windows::core::Result<()> {
    let context: ID2D1ColorContext = value.cast()?;
    // SetValue(COLOR_CONTEXT) copies/AddRefs the typed interface from this pointer-sized
    // representation, not the pointed-to COM object or a moved wrapper.
    unsafe {
        effect.SetValue(
            index,
            D2D1_PROPERTY_TYPE_COLOR_CONTEXT,
            &(context.as_raw() as usize).to_ne_bytes(),
        )
    }
}
unsafe fn property_enum(effect: &ID2D1Effect, index: u32, value: i32) -> windows::core::Result<()> {
    unsafe { effect.SetValue(index, D2D1_PROPERTY_TYPE_ENUM, &value.to_ne_bytes()) }
}

fn pq_nits(code: u16) -> f64 {
    let p = (f64::from(code) / 65535.0).powf(32.0 / 2523.0);
    10000.0
        * ((p - 3424.0 / 4096.0).max(0.0) / (2413.0 / 128.0 - 2392.0 / 128.0 * p))
            .powf(16384.0 / 2610.0)
}

fn resize_surface(
    pixels: image::ImageBuffer<image::Rgba<f32>, Vec<f32>>,
    edge: u32,
) -> image::ImageBuffer<image::Rgba<f32>, Vec<f32>> {
    let scale = f64::from(edge) / f64::from(pixels.width().max(pixels.height()));
    let width = (f64::from(pixels.width()) * scale).round().max(1.0) as u32;
    let height = (f64::from(pixels.height()) * scale).round().max(1.0) as u32;
    // image::thumbnail's integer rounding offset biases float pixels by 0.5.
    // Resize the still-premultiplied float color/alpha before quantization.
    image::imageops::resize(
        &pixels,
        width,
        height,
        image::imageops::FilterType::Triangle,
    )
}
fn peak(
    samples: &[u16],
    width: u32,
    height: u32,
    cancel: &mut impl FnMut() -> bool,
) -> Option<f32> {
    let step = ((f64::from(width) * f64::from(height) / 262144.0)
        .sqrt()
        .ceil() as usize)
        .max(1);
    let mut luminances = Vec::new();
    for y in (0..height as usize).step_by(step) {
        if cancel() {
            return None;
        }
        for x in (0..width as usize).step_by(step) {
            let p = &samples[(y * width as usize + x) * 4..];
            // Exclude entirely invisible hidden RGB from an absent-metadata
            // estimate; keep straight light for every visible alpha value.
            if p[3] != 0 {
                luminances
                    .push(0.2627 * pq_nits(p[0]) + 0.6780 * pq_nits(p[1]) + 0.0593 * pq_nits(p[2]));
            }
        }
    }
    luminances.sort_unstable_by(f64::total_cmp);
    Some(if luminances.is_empty() {
        80.0
    } else {
        luminances
            [((luminances.len() as f64 * 0.999).ceil() as usize - 1).min(luminances.len() - 1)]
        .clamp(1.0, 10000.0) as f32
    })
}
pub fn decode_png(
    path: &Path,
    edge: u32,
    full: bool,
    metadata: crate::m5_png::ColorHeader,
    mut cancel: impl FnMut() -> bool,
) -> Result<Option<crate::windows_imaging::NativeFrame>, String> {
    if cancel() {
        return Ok(None);
    }
    if metadata.cicp.is_some_and(|c| c[1] == 18) {
        return Err("HLG HDR PNG is not supported by this PQ tone mapper".into());
    }
    if metadata.cicp != Some([9, 16, 0, 1]) {
        return Err("HDR PNG color signal is unsupported (PQ/BT.2020 RGB/full required)".into());
    }
    if metadata.animated {
        return Err("Animated HDR PNG is not supported".into());
    }
    if metadata.depth != 16 {
        return Err("PQ HDR PNG needs 16-bit source samples".into());
    }
    if ![2, 6].contains(&metadata.color_type) {
        return Err("PQ HDR PNG needs RGB/RGBA source samples".into());
    }
    let Some(target) = crate::m5_display::target(&mut cancel)? else {
        return Ok(None);
    };
    let mut source_cancel = cancel;
    let mut cancel = || source_cancel() || crate::m5_display::generation() != target.generation;
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(64 * 1024 * 1024);
    let Some(_admission) = admit(&mut cancel) else {
        return Ok(None);
    };
    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    if file.metadata().map_err(|e| e.to_string())?.len() > MAX_ENCODED {
        return Err("HDR PNG exceeds 64 MiB encoded input".into());
    }
    let mut bytes = Vec::new();
    file.take(MAX_ENCODED + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() as u64 > MAX_ENCODED {
        return Err("HDR PNG grew beyond encoded input limit".into());
    }
    if cancel() {
        return Ok(None);
    }
    let mut decoder =
        image::codecs::png::PngDecoder::with_limits(std::io::Cursor::new(bytes), limits)
            .map_err(|e| e.to_string())?;
    let (width, height) = decoder.dimensions();
    if width == 0
        || height == 0
        || u64::from(width) * u64::from(height) > MAX_PIXELS
        || width.max(height) > 8192
    {
        return Err("HDR PNG exceeds 4 MP / 8192-edge tone-map admission".into());
    }
    let orientation = decoder
        .exif_metadata()
        .map_err(|e| e.to_string())?
        .as_deref()
        .and_then(Orientation::from_exif_chunk)
        .unwrap_or(Orientation::NoTransforms);
    let mut decoded = DynamicImage::from_decoder(decoder).map_err(|e| e.to_string())?;
    decoded.apply_orientation(orientation);
    let (width, height) = decoded.dimensions();
    if full {
        crate::windows_imaging::full_pixel_bytes(width, height, edge)?;
    }
    let samples = decoded.into_rgba16().into_raw();
    let (input_peak, peak_kind) = if let Some(value) = metadata.max_cll {
        if !(1.0..=10000.0).contains(&value) {
            return Err("PQ PNG MaxCLL must be between 1 and 10000 nits".into());
        }
        (value, "cLLI")
    } else {
        let Some(value) = peak(&samples, width, height, &mut cancel) else {
            return Ok(None);
        };
        (value, "sampled P99.9")
    };
    let worker = acquire_worker()?;
    let flag = Arc::new(AtomicBool::new(false));
    let (send, received) = mpsc::sync_channel(1);
    let mut job = Job {
        samples,
        width,
        height,
        peak: input_peak,
        output_peak: target.nits,
        cancel: Arc::clone(&flag),
        result: send,
    };
    loop {
        if cancel() {
            return Ok(None);
        }
        let submitted = worker
            .send
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .ok_or("HDR color worker is shutting down")?
            .try_send(job);
        match submitted {
            Ok(()) => break,
            Err(TrySendError::Full(next)) => {
                job = next;
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(e) => return Err(e.to_string()),
        }
    }
    let result = loop {
        if cancel() {
            flag.store(true, Ordering::Release);
        }
        match received.recv_timeout(Duration::from_millis(10)) {
            Ok(result) => break result,
            Err(RecvTimeoutError::Timeout) => continue,
            Err(e) => return Err(e.to_string()),
        }
    };
    // A cancelled caller waits for native acknowledgement; no orphaned pixel
    // buffers or unbounded queue of abandoned native jobs.
    if flag.load(Ordering::Acquire) || cancel() {
        return Ok(None);
    }
    let pixels = image::ImageBuffer::<image::Rgba<f32>, _>::from_raw(width, height, result?)
        .ok_or("HDR raster length mismatch")?;
    let pixels = if !full && width.max(height) > edge {
        resize_surface(pixels, edge)
    } else {
        pixels
    };
    let mut rgba = Vec::with_capacity(pixels.as_raw().len());
    for row in pixels.rows() {
        if cancel() {
            return Ok(None);
        }
        for p in row {
            if !p.0.iter().all(|v| v.is_finite()) {
                return Err("HDR tone map returned non-finite samples".into());
            }
            let alpha = p[3].clamp(0.0, 1.0);
            let a = (alpha * 255.0).round() as u8;
            if a == 0 {
                rgba.extend([0; 4]);
            } else {
                rgba.extend(
                    p.0[..3]
                        .iter()
                        .map(|v| ((v / alpha).clamp(0.0, 1.0) * 255.0).round() as u8),
                );
                rgba.push(a);
            }
        }
    }
    Ok(Some(crate::windows_imaging::NativeFrame {
        width: pixels.width(),
        height: pixels.height(),
        oriented_width: width,
        oriented_height: height,
        rgba,
        editor_safe: false,
        backend: crate::decoder::DecodeBackend::ToneMappedHdr,
        description: format!(
            "PNG source: 16-bit PQ/BT.2020 → Direct2D tone-mapped sRGB SDR8 / {} / generation {}; input peak {input_peak:.2} nits ({peak_kind}); white adjustment 80→{:.4} nits. EXIF/straight alpha retained. SDR output, not HDR scan-out or monitor calibration.",
            target.description, target.generation, target.nits
        ),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pq_absolute_light_and_invisible_peak_are_independent() {
        // Fixed codes from the independent Python inverse-EOTF fixture.
        for (code, nits, tolerance) in [
            (0, 0.0, 1e-6),
            (33297, 100.0, 0.02),
            (38055, 203.0, 0.1),
            (49271, 1000.0, 0.2),
            (65535, 10000.0, 0.01),
        ] {
            assert!(
                (pq_nits(code) - nits).abs() < tolerance,
                "{code}: {}",
                pq_nits(code)
            );
        }
        let samples = [65535, 65535, 65535, 0, 33297, 33297, 33297, 32768];
        assert!((peak(&samples, 2, 1, &mut || false).unwrap() - 100.0).abs() < 0.1);
        assert!(peak(&samples, 2, 1, &mut || true).is_none());
    }

    #[test]
    fn float_preview_preserves_constant_light_alpha_and_aspect() {
        let original =
            image::ImageBuffer::from_pixel(7, 3, image::Rgba([0.23f32, 0.11, 0.05, 0.5]));
        let preview = resize_surface(original, 4);
        assert_eq!(preview.dimensions(), (4, 2));
        for pixel in preview.pixels() {
            for (actual, expected) in pixel.0.iter().zip([0.23, 0.11, 0.05, 0.5]) {
                assert!((actual - expected).abs() < 1e-6);
            }
        }
    }

    #[test]
    #[ignore = "manual Direct2D HDR fixture, resource and shutdown acceptance; run alone"]
    fn native_pq_hdr_color_alpha_cancellation_resources_and_shutdown() {
        use sha2::{Digest, Sha256};
        use std::time::Instant;
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("artifacts/m5-hdr-20261023");
        let decode = |name: &str, edge: u32, full: bool| {
            let path = root.join(name);
            let before = Sha256::digest(std::fs::read(&path).unwrap());
            let frame = if full {
                crate::windows_imaging::decode_full(&path, edge, 100_000_000, || false)
            } else {
                crate::windows_imaging::decode_preview(&path, edge, 100_000_000, || false)
            }
            .unwrap()
            .unwrap();
            assert_eq!(before, Sha256::digest(std::fs::read(path).unwrap()));
            frame
        };
        let ramp = decode("01-pq-ramp.png", 8192, true);
        assert!(!ramp.editor_safe);
        assert_eq!((ramp.width, ramp.height), (640, 180));
        let centers: Vec<_> = (0..10)
            .map(|n| ramp.rgba[(90 * 640 + n * 64 + 32) * 4..][..4].to_vec())
            .collect();
        println!("HDR_RAMP={centers:?}; {}", ramp.description);
        // The independent C# Direct2D graph returns [3,3,3,255] for
        // nominal PQ zero on this Windows build. Retain that native near-black
        // behavior, and check the full reference bytes below.
        assert!(centers[0][..3].iter().all(|v| *v <= 4));
        assert_eq!(centers[0][3], 255);
        for pair in centers.windows(2) {
            assert!(
                pair[1][0] > pair[0][0],
                "highlight/detail must survive: {centers:?}"
            );
        }
        for p in &centers {
            assert!((i16::from(p[0]) - i16::from(p[1])).abs() <= 1);
            assert!((i16::from(p[0]) - i16::from(p[2])).abs() <= 1);
        }
        std::fs::write(root.join("rust-ramp.rgba"), &ramp.rgba).unwrap();
        image::save_buffer(
            root.join("rust-ramp.png"),
            &ramp.rgba,
            ramp.width,
            ramp.height,
            image::ColorType::Rgba8,
        )
        .unwrap();
        let computed = decode("02-pq-no-clli.png", 8192, true);
        assert!(computed.description.contains("sampled P99.9"));
        for (a, b) in ramp.rgba.iter().zip(&computed.rgba) {
            assert!((i16::from(*a) - i16::from(*b)).abs() <= 1);
        }
        let alpha = decode("03-pq-alpha.png", 8192, true);
        for (n, a) in [255, 128, 64, 0, 0].into_iter().enumerate() {
            let p = &alpha.rgba[(80 * 400 + n * 80 + 40) * 4..][..4];
            assert_eq!(p[3], a);
            if a > 0 {
                for i in 0..3 {
                    assert!(
                        (i16::from(p[i]) - i16::from(alpha.rgba[(80 * 400 + 40) * 4 + i])).abs()
                            <= 1,
                        "straight alpha RGB changed: {p:?}"
                    );
                }
            } else {
                assert_eq!(p, [0; 4]);
            }
        }
        std::fs::write(root.join("rust-alpha.rgba"), &alpha.rgba).unwrap();
        image::save_buffer(
            root.join("rust-alpha.png"),
            &alpha.rgba,
            400,
            160,
            image::ColorType::Rgba8,
        )
        .unwrap();
        let oriented = decode("04-pq-exif6.png", 8192, true);
        assert_eq!((oriented.width, oriented.height), (160, 400));
        let expected = image::RgbaImage::from_raw(400, 160, alpha.rgba.clone()).unwrap();
        assert_eq!(
            oriented.rgba,
            image::imageops::rotate90(&expected).into_raw()
        );
        let preview = decode("12-pq-full-refinement.png", 4096, false);
        let full = decode("12-pq-full-refinement.png", 8192, true);
        assert_eq!(preview.oriented_width, 5000);
        assert_eq!(full.width, 5000);
        assert_eq!(full.rgba[..4], preview.rgba[..4]);
        for name in [
            "07-hlg-refused.png",
            "08-bad-cicp-crc.png",
            "09-unknown-cicp.png",
            "10-pq-8bit-refused.png",
            "11-invalid-light.png",
            "14-pq-apng-refused.png",
        ] {
            assert!(
                crate::windows_imaging::decode_preview(&root.join(name), 4096, 100_000_000, || {
                    false
                })
                .is_err(),
                "must refuse {name}"
            );
        }
        let mut active_cancel = false;
        let cancelled = crate::windows_imaging::decode_preview(
            &root.join("13-pq-cancel.png"),
            4096,
            100_000_000,
            || {
                active_cancel |= ACTIVE_DRAWS.load(Ordering::Acquire) > 0;
                active_cancel
            },
        )
        .unwrap();
        assert!(active_cancel && cancelled.is_none());
        assert_eq!(ACTIVE_DRAWS.load(Ordering::Acquire), 0);
        for _ in 0..8 {
            drop(decode("01-pq-ramp.png", 8192, true));
        }
        let baseline = crate::m5_acceptance::resources();
        for _ in 0..64 {
            drop(decode("01-pq-ramp.png", 8192, true));
        }
        let final_resources = crate::m5_acceptance::resources();
        assert!(
            final_resources.1 <= baseline.1 + 16,
            "HDR handles grew {baseline:?} → {final_resources:?}"
        );
        assert!(
            final_resources.0 <= baseline.0 + 64 * 1024 * 1024,
            "HDR private bytes grew {baseline:?} → {final_resources:?}"
        );
        println!(
            "HDR_RESOURCE_ACCEPTED={baseline:?} → {final_resources:?}; 64 replacements, same worker/device"
        );
        for name in ["ramp", "alpha"] {
            let reference = root.join(format!("csharp-{name}.rgba"));
            if reference.exists() {
                let reference = std::fs::read(reference).unwrap();
                let actual = std::fs::read(root.join(format!("rust-{name}.rgba"))).unwrap();
                assert_eq!(actual.len(), reference.len());
                let error = actual
                    .iter()
                    .zip(&reference)
                    .map(|(a, b)| (i16::from(*a) - i16::from(*b)).abs())
                    .max()
                    .unwrap();
                assert!(error <= 2, "C# Direct2D reference max error {error}");
                println!("HDR_CSHARP_REFERENCE={name}: max byte error {error}");
            } else {
                println!("HDR_CSHARP_REFERENCE={name}: absent; comparison remains unverified");
            }
        }
        begin_shutdown();
        let deadline = Instant::now() + Duration::from_secs(10);
        while active_threads() != 0 {
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(10));
        }
        println!(
            "HDR_NATIVE_ACCEPTED=PQ ramp, alpha, EXIF, full refinement, explicit refusals, active cancellation, resource reuse, worker shutdown; SDR 80-nit reference only"
        );
    }
}

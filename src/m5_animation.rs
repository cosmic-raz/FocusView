//! Bounded, read-only GIF / animated WebP playback.
//! Decoding is off the egui thread and starts lazily when an animated candidate
//! reaches the foreground viewer. The image crate composites GIF disposal
//! into owned full-canvas RGBA8 frames. m5_webp owns WebP disposal,
//! container ICC normalization and EXIF. m5_gif shares ICC-normalized canvases
//! across still/thumbnail/animation routes.
use image::{ImageDecoder, metadata::LoopCount};
use std::fs::File;
use std::io::BufReader;
use std::path::Path;
use std::time::{Duration, Instant};

pub const MAX_FRAMES: usize = 500;
pub const MAX_DECODED_BYTES: u64 = 512 * 1024 * 1024;
pub const MAX_FILE_BYTES: u64 = 256 * 1024 * 1024;
pub const MAX_CANVAS_PIXELS: u64 = 16_000_000;
pub const RATES: &[f32] = &[0.25, 0.5, 1.0, 2.0, 4.0];

#[derive(Debug)]
pub struct FramePixels {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    pub delay: Duration,
}
#[derive(Debug)]
pub struct Sequence {
    pub description: String,
    pub frames: Vec<FramePixels>,
    pub width: u32,
    pub height: u32,
    /// None means loop indefinitely. Some(n) means n total plays.
    pub plays: Option<u32>,
}
impl Sequence {
    fn validate(width: u32, height: u32) -> Result<u64, String> {
        let count = u64::from(width)
            .checked_mul(u64::from(height))
            .ok_or("Animation canvas dimensions overflow")?;
        if count == 0 || count > MAX_CANVAS_PIXELS {
            return Err("Animation canvas exceeds the 16 MP portable limit".into());
        }
        count
            .checked_mul(4)
            .ok_or_else(|| "Animation frame size overflow".into())
    }
}

pub(crate) fn count_plays(count: LoopCount) -> Option<u32> {
    match count {
        LoopCount::Infinite => None,
        LoopCount::Finite(n) => Some(n.get()),
    }
}
pub(crate) fn frame_delay(delay: image::Delay) -> Duration {
    let (num, den) = delay.numer_denom_ms();
    let millis = if den == 0 {
        20.0
    } else {
        f64::from(num) / f64::from(den)
    };
    Duration::from_secs_f64((millis.clamp(20.0, 10_000.0)) / 1_000.0)
}

pub fn decode(
    path: &Path,
    mut cancelled: impl FnMut() -> bool,
) -> Result<Option<Sequence>, String> {
    if cancelled() {
        return Ok(None);
    }
    let meta = std::fs::metadata(path).map_err(|e| e.to_string())?;
    if !meta.is_file() || meta.len() > MAX_FILE_BYTES {
        return Err("Animation input exceeds the 256 MiB encoded-file limit".into());
    }
    let file = File::open(path).map_err(|e| e.to_string())?;
    let reader = BufReader::new(file);
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default();
    if ext.eq_ignore_ascii_case("gif") {
        crate::m5_gif::decode(path, &mut cancelled)
    } else if ext.eq_ignore_ascii_case("webp") {
        let d = image::codecs::webp::WebPDecoder::new(reader).map_err(|e| e.to_string())?;
        let (width, height) = d.dimensions();
        Sequence::validate(width, height)?;
        if !d.has_animation() {
            return Ok(None);
        }
        crate::m5_webp::decode(path, &mut cancelled)
    } else {
        Err("Animated playback is limited to GIF and WebP".into())
    }
}

#[path = "m5_animation_runtime.rs"]
mod runtime;
pub use runtime::Worker;

#[derive(Debug)]
pub struct Playback {
    pub sequence: Sequence,
    pub frame: usize,
    pub playing: bool,
    pub rate: f32,
    pub finished_plays: u32,
    pub next_at: Instant,
}
impl Playback {
    pub fn new(sequence: Sequence, now: Instant) -> Self {
        let delay = sequence.frames[0].delay;
        Self {
            sequence,
            frame: 0,
            playing: true,
            rate: 1.0,
            finished_plays: 0,
            next_at: now + delay,
        }
    }
    fn frame_wait(&self) -> Duration {
        self.sequence.frames[self.frame]
            .delay
            .div_f64(f64::from(self.rate))
            .max(Duration::from_millis(20))
    }
    pub fn toggle(&mut self, now: Instant) {
        self.playing = !self.playing;
        if self.playing {
            if self.frame + 1 == self.sequence.frames.len() {
                self.finished_plays = 0;
            }
            self.next_at = now + self.frame_wait();
        }
    }
    pub fn set_rate(&mut self, rate: f32, now: Instant) {
        if RATES.contains(&rate) {
            self.rate = rate;
            self.next_at = now + self.frame_wait();
        }
    }
    pub fn step(&mut self, delta: isize, now: Instant) {
        self.playing = false;
        self.frame =
            (self.frame as isize + delta).rem_euclid(self.sequence.frames.len() as isize) as usize;
        self.next_at = now + self.frame_wait();
    }
    /// Advance at most one frame per UI update; never accumulate catch-up bursts.
    pub fn tick(&mut self, now: Instant) -> bool {
        if !self.playing || now < self.next_at {
            return false;
        }
        if self.frame + 1 < self.sequence.frames.len() {
            self.frame += 1;
        } else {
            self.finished_plays = self.finished_plays.saturating_add(1);
            if self
                .sequence
                .plays
                .is_some_and(|n| self.finished_plays >= n)
            {
                self.playing = false;
                return false;
            }
            self.frame = 0;
        }
        self.next_at = now + self.frame_wait();
        true
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use image::{
        Delay, Frame, Rgba, RgbaImage,
        codecs::gif::{GifEncoder, Repeat},
    };
    fn sequence(plays: Option<u32>) -> Sequence {
        Sequence {
            description: "test animation".into(),
            width: 1,
            height: 1,
            plays,
            frames: vec![
                FramePixels {
                    width: 1,
                    height: 1,
                    rgba: vec![0, 0, 0, 255],
                    delay: Duration::from_millis(50),
                },
                FramePixels {
                    width: 1,
                    height: 1,
                    rgba: vec![255, 0, 0, 255],
                    delay: Duration::from_millis(80),
                },
            ],
        }
    }
    #[test]
    fn loop_termination_and_step() {
        let t = Instant::now();
        let mut p = Playback::new(sequence(Some(2)), t);
        assert!(!p.tick(t));
        assert!(p.tick(t + Duration::from_millis(50)));
        assert_eq!(p.frame, 1);
        assert!(p.tick(t + Duration::from_millis(130)));
        assert_eq!(p.frame, 0);
        assert!(p.tick(t + Duration::from_millis(181)));
        assert!(!p.tick(t + Duration::from_millis(262)));
        assert!(!p.playing);
        p.step(-1, t);
        assert_eq!(p.frame, 0);
        p.step(1, t);
        assert_eq!(p.frame, 1);
        p.set_rate(2.0, t);
        assert_eq!(p.frame_wait(), Duration::from_millis(40));
    }
    #[test]
    fn pause_resume_rate_step_wrap_and_ui_stalls_match_motion_policy() {
        let t = Instant::now();
        let mut p = Playback::new(sequence(None), t);
        p.toggle(t + Duration::from_millis(10));
        assert!(!p.tick(t + Duration::from_secs(30)));
        p.toggle(t + Duration::from_secs(30));
        assert!(!p.tick(t + Duration::from_secs(30)));
        assert!(p.tick(t + Duration::from_secs(31))); // one frame after a UI stall
        assert_eq!(p.frame, 1);
        assert!(!p.tick(t + Duration::from_secs(31))); // no catch-up burst
        p.step(1, t);
        assert_eq!(p.frame, 0);
        p.step(-1, t);
        assert_eq!(p.frame, 1);
        p.set_rate(4.0, t);
        assert_eq!(p.frame_wait(), Duration::from_millis(20));
        p.step(1, t);
        assert_eq!(p.frame_wait(), Duration::from_millis(20));
    }
    #[test]
    fn clamps_source_delays_and_canvas_bounds() {
        assert_eq!(
            frame_delay(Delay::from_numer_denom_ms(0, 1)),
            Duration::from_millis(20)
        );
        assert_eq!(
            frame_delay(Delay::from_numer_denom_ms(60_000, 1)),
            Duration::from_secs(10)
        );
        assert!(Sequence::validate(0, 10).is_err());
        assert!(Sequence::validate(16_000_001, 1).is_err());
    }
    #[test]
    fn real_gif_decodes_composited_frames_and_loops() {
        let root =
            std::env::temp_dir().join(format!("focusview-m5-anim-{}.gif", std::process::id()));
        {
            let file = File::create(&root).unwrap();
            let mut writer = GifEncoder::new(file);
            writer.set_repeat(Repeat::Finite(2)).unwrap();
            let red = RgbaImage::from_pixel(4, 3, Rgba([255, 0, 0, 255]));
            let blue = RgbaImage::from_pixel(4, 3, Rgba([0, 0, 255, 255]));
            writer
                .encode_frame(Frame::from_parts(
                    red,
                    0,
                    0,
                    Delay::from_numer_denom_ms(40, 1),
                ))
                .unwrap();
            writer
                .encode_frame(Frame::from_parts(
                    blue,
                    0,
                    0,
                    Delay::from_numer_denom_ms(80, 1),
                ))
                .unwrap();
        }
        let result = decode(&root, || false);
        std::fs::remove_file(&root).unwrap();
        let seq = result.unwrap().unwrap();
        assert_eq!((seq.width, seq.height), (4, 3));
        assert_eq!(seq.plays, Some(2));
        assert_eq!(seq.frames.len(), 2);
        assert_eq!(&seq.frames[0].rgba[..4], &[255, 0, 0, 255]);
        assert_eq!(&seq.frames[1].rgba[..4], &[0, 0, 255, 255]);
        assert_eq!(seq.frames[0].delay, Duration::from_millis(40));
    }

    /// Build a disposable animated WebP RIFF fixture without external codecs.
    /// Each ANMF nests a standards-compliant lossless VP8L chunk produced by
    /// the project's already-licensed image encoder. No test fixture download.
    fn webp_animated_fixture(width: u32, height: u32) -> Vec<u8> {
        use image::ImageEncoder;
        fn chunk(dst: &mut Vec<u8>, name: &[u8; 4], data: &[u8]) {
            dst.extend_from_slice(name);
            dst.extend_from_slice(&(data.len() as u32).to_le_bytes());
            dst.extend_from_slice(data);
            if !data.len().is_multiple_of(2) {
                dst.push(0);
            }
        }
        fn u24(dst: &mut Vec<u8>, n: u32) {
            assert!(n <= 0xFF_FFFF);
            dst.extend_from_slice(&n.to_le_bytes()[..3]);
        }
        let mut data = Vec::new();
        let mut extended = vec![0x02, 0, 0, 0]; // VP8X animation feature
        u24(&mut extended, width - 1);
        u24(&mut extended, height - 1);
        chunk(&mut data, b"VP8X", &extended);
        let mut anim = vec![0, 0, 0, 0]; // Transparent background RGBA
        anim.extend_from_slice(&2u16.to_le_bytes()); // Repeat two full plays
        chunk(&mut data, b"ANIM", &anim);
        for (color, millis) in [([245, 85, 26, 255], 60u32), ([30, 150, 245, 255], 100u32)] {
            let pixels = RgbaImage::from_pixel(width, height, Rgba(color));
            let mut still = Vec::new();
            image::codecs::webp::WebPEncoder::new_lossless(&mut still)
                .write_image(
                    pixels.as_raw(),
                    width,
                    height,
                    image::ExtendedColorType::Rgba8,
                )
                .unwrap();
            assert!(still.starts_with(b"RIFF") && &still[8..12] == b"WEBP");
            let mut frame = Vec::new();
            u24(&mut frame, 0); // x / 2
            u24(&mut frame, 0); // y / 2
            u24(&mut frame, width - 1);
            u24(&mut frame, height - 1);
            u24(&mut frame, millis);
            frame.push(0x02); // no alpha blending: replace full frame
            frame.extend_from_slice(&still[12..]); // Embedded VP8L chunk
            chunk(&mut data, b"ANMF", &frame);
        }
        let mut riff = Vec::from(&b"RIFF"[..]);
        riff.extend_from_slice(&((data.len() + 4) as u32).to_le_bytes());
        riff.extend_from_slice(b"WEBP");
        riff.extend_from_slice(&data);
        riff
    }

    #[test]
    fn animated_webp_decodes_real_color_frames_and_finite_loops() {
        let root = std::env::temp_dir().join(format!(
            "focusview-m5-anim-webp-{}.webp",
            std::process::id()
        ));
        std::fs::write(&root, webp_animated_fixture(8, 6)).unwrap();
        let actual = decode(&root, || false);
        std::fs::remove_file(&root).unwrap();
        let seq = actual.unwrap().expect("animated WebP sequence");
        assert_eq!((seq.width, seq.height), (8, 6));
        assert_eq!(seq.frames.len(), 2);
        assert_eq!(seq.plays, Some(2));
        assert_eq!(seq.frames[0].delay, Duration::from_millis(60));
        assert_eq!(seq.frames[1].delay, Duration::from_millis(100));
        assert_eq!(&seq.frames[0].rgba[..4], &[245, 85, 26, 255]);
        assert_eq!(&seq.frames[1].rgba[..4], &[30, 150, 245, 255]);
    }

    #[test]
    #[cfg(windows)]
    fn webp_container_icc_and_exif_are_applied_to_every_frame() {
        let mut profile = moxcms::ColorProfile::new_srgb();
        let linear = moxcms::ToneReprCurve::Parametric(vec![1.0]);
        profile.red_trc = Some(linear.clone());
        profile.green_trc = Some(linear.clone());
        profile.blue_trc = Some(linear);
        profile.cicp = None;
        let icc = profile.encode().unwrap();
        let mut bytes = webp_animated_fixture(8, 6);
        bytes[20] |= 0x20 | 0x08; // container ICC + EXIF feature flags
        let mut chunk = Vec::from(&b"ICCP"[..]);
        chunk.extend_from_slice(&(icc.len() as u32).to_le_bytes());
        chunk.extend_from_slice(&icc);
        if !icc.len().is_multiple_of(2) {
            chunk.push(0);
        }
        bytes.splice(30..30, chunk);
        let exif = [
            b'I', b'I', 42, 0, 8, 0, 0, 0, 1, 0, 0x12, 0x01, 3, 0, 1, 0, 0, 0, 6, 0, 0, 0, 0, 0, 0,
            0,
        ];
        bytes.extend_from_slice(b"EXIF");
        bytes.extend_from_slice(&(exif.len() as u32).to_le_bytes());
        bytes.extend_from_slice(&exif);
        let len = (bytes.len() - 8) as u32;
        bytes[4..8].copy_from_slice(&len.to_le_bytes());
        let path = std::env::temp_dir().join(format!(
            "focusview-webp-icc-exif-{}.webp",
            std::process::id()
        ));
        std::fs::write(&path, bytes).unwrap();
        let seq = decode(&path, || false).unwrap().unwrap();
        assert_eq!((seq.width, seq.height), (6, 8));
        let preview = crate::m5_webp::preview(&path, 4096, || false)
            .unwrap()
            .unwrap();
        assert_eq!(preview.source_size, [6, 8]);
        assert_eq!(preview.pixels.as_raw(), &seq.frames[0].rgba);
        assert!(
            crate::m5_webp::preview(&path, 256, || true)
                .unwrap()
                .is_none()
        );
        for (frame, source) in seq.frames.iter().zip([[245u8, 85, 26], [30u8, 150, 245]]) {
            for (i, v) in source.iter().enumerate() {
                let linear = f64::from(*v) / 255.0;
                let expected = (255.0 * (1.055 * linear.powf(1.0 / 2.4) - 0.055)).round() as i32;
                assert!((i32::from(frame.rgba[i]) - expected).abs() <= 2);
            }
        }
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn gif_partial_frames_restore_previous_and_clear_background() {
        let path =
            std::env::temp_dir().join(format!("focusview-disposal-{}.gif", std::process::id()));
        {
            let file = File::create(&path).unwrap();
            let mut encoder = gif::Encoder::new(file, 4, 3, &[]).unwrap();
            for (width, height, left, top, color, dispose) in [
                (4, 3, 0, 0, [255, 0, 0, 255], gif::DisposalMethod::Keep),
                (2, 1, 0, 0, [0, 0, 255, 255], gif::DisposalMethod::Previous),
                (
                    2,
                    1,
                    2,
                    2,
                    [0, 255, 0, 255],
                    gif::DisposalMethod::Background,
                ),
                (1, 1, 0, 0, [255, 255, 0, 255], gif::DisposalMethod::Keep),
            ] {
                let mut pixels = color.repeat(width as usize * height as usize);
                let mut frame = gif::Frame::from_rgba_speed(width, height, &mut pixels, 10);
                frame.left = left;
                frame.top = top;
                frame.dispose = dispose;
                frame.delay = 5;
                encoder.write_frame(&frame).unwrap();
            }
        }
        let seq = decode(&path, || false).unwrap().unwrap();
        let at = |frame: usize, x: usize, y: usize| {
            &seq.frames[frame].rgba[(y * 4 + x) * 4..(y * 4 + x + 1) * 4]
        };
        assert_eq!(at(1, 0, 0), [0, 0, 255, 255]);
        assert_eq!(at(2, 0, 0), [255, 0, 0, 255]);
        assert_eq!(at(2, 3, 2), [0, 255, 0, 255]);
        assert_eq!(at(3, 3, 2), [0, 0, 0, 0]);
        assert_eq!(at(3, 0, 0), [255, 255, 0, 255]);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn webp_partial_blend_and_background_disposal_are_composited() {
        use image::ImageEncoder;
        fn chunk(dst: &mut Vec<u8>, name: &[u8; 4], data: &[u8]) {
            dst.extend_from_slice(name);
            dst.extend_from_slice(&(data.len() as u32).to_le_bytes());
            dst.extend_from_slice(data);
            if !data.len().is_multiple_of(2) {
                dst.push(0);
            }
        }
        fn u24(dst: &mut Vec<u8>, n: u32) {
            dst.extend_from_slice(&n.to_le_bytes()[..3]);
        }
        let mut data = Vec::new();
        let mut extended = vec![0x12, 0, 0, 0];
        u24(&mut extended, 7);
        u24(&mut extended, 5);
        chunk(&mut data, b"VP8X", &extended);
        chunk(&mut data, b"ANIM", &[0, 0, 0, 0, 0, 0]);
        for (width, height, x, y, color, flags) in [
            (8, 6, 0, 0, [255, 0, 0, 255], 2),
            (2, 2, 2, 2, [0, 0, 255, 128], 0),
            (2, 2, 4, 2, [0, 255, 0, 255], 3),
            (2, 2, 0, 0, [255, 255, 0, 255], 2),
        ] {
            let pixels = RgbaImage::from_pixel(width, height, Rgba(color));
            let mut still = Vec::new();
            image::codecs::webp::WebPEncoder::new_lossless(&mut still)
                .write_image(
                    pixels.as_raw(),
                    width,
                    height,
                    image::ExtendedColorType::Rgba8,
                )
                .unwrap();
            let mut frame = Vec::new();
            u24(&mut frame, x / 2);
            u24(&mut frame, y / 2);
            u24(&mut frame, width - 1);
            u24(&mut frame, height - 1);
            u24(&mut frame, 50);
            frame.push(flags);
            frame.extend_from_slice(&still[12..]);
            chunk(&mut data, b"ANMF", &frame);
        }
        let mut bytes = Vec::from(&b"RIFF"[..]);
        bytes.extend_from_slice(&((data.len() + 4) as u32).to_le_bytes());
        bytes.extend_from_slice(b"WEBP");
        bytes.extend_from_slice(&data);
        let path = std::env::temp_dir().join(format!(
            "focusview-webp-partial-{}.webp",
            std::process::id()
        ));
        std::fs::write(&path, bytes).unwrap();
        let seq = decode(&path, || false).unwrap().unwrap();
        let at = |f: usize, x: usize, y: usize| {
            &seq.frames[f].rgba[(y * 8 + x) * 4..(y * 8 + x + 1) * 4]
        };
        let purple = at(1, 2, 2);
        assert!((i32::from(purple[0]) - 127).abs() <= 1);
        assert!((i32::from(purple[2]) - 128).abs() <= 1);
        assert_eq!(purple[3], 255);
        assert_eq!(at(1, 0, 0), [255, 0, 0, 255]);
        assert_eq!(at(2, 4, 2), [0, 255, 0, 255]);
        assert_eq!(at(3, 4, 2), [0, 0, 0, 0]);
        assert_eq!(at(3, 2, 2), purple);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn cancellation_prevents_animation_commit_and_corrupt_file_fails() {
        let root =
            std::env::temp_dir().join(format!("focusview-m5-corrupt-{}.gif", std::process::id()));
        std::fs::write(&root, b"GIF89a broken file").unwrap();
        assert!(decode(&root, || true).unwrap().is_none());
        assert!(decode(&root, || false).is_err());
        std::fs::remove_file(&root).unwrap();
    }

    #[test]
    #[ignore = "manual Windows native animation UI fixture"]
    fn emit_native_m5_animation_fixtures() {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis();
        let folder = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("artifacts")
            .join(format!("m5-motion-native-{nonce}"));
        std::fs::create_dir_all(&folder).unwrap();
        let width = 240;
        let height = 150;
        let gifpath = folder.join("animation-2-loop.gif");
        {
            let file = File::create(&gifpath).unwrap();
            let mut writer = GifEncoder::new(file);
            writer.set_repeat(Repeat::Finite(2)).unwrap();
            for (fg, delay) in [
                ([245, 85, 26, 255], Delay::from_numer_denom_ms(200, 1)),
                ([30, 150, 245, 255], Delay::from_numer_denom_ms(500, 1)),
            ] {
                let pixels = RgbaImage::from_fn(width, height, |x, y| {
                    let marked = x > 25 && x < 215 && y > 20 && y < 130;
                    if marked {
                        Rgba(fg)
                    } else {
                        Rgba([5, 5, 5, 255])
                    }
                });
                writer
                    .encode_frame(Frame::from_parts(pixels, 0, 0, delay))
                    .unwrap();
            }
        }
        let webppath = folder.join("animation-2-loop.webp");
        std::fs::write(&webppath, webp_animated_fixture(width, height)).unwrap();
        for p in [&gifpath, &webppath] {
            let anim = decode(p, || false).unwrap().unwrap();
            assert_eq!(anim.frames.len(), 2);
        }
        println!("M5_NATIVE_ANIMATION_FOLDER={}", folder.display());
        println!("M5_NATIVE_GIF={}", gifpath.display());
        println!("M5_NATIVE_WEBP={}", webppath.display());
    }
}

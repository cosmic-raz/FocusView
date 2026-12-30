//! Read-only codec policy: first stored frame, EXIF orientation and Q8 samples.
use crate::{Result, check};
use focusview_analysis::Identity;
use image::{DynamicImage, ImageDecoder, ImageFormat, RgbaImage};
use std::{
    fs::File,
    io::{self, BufReader, Read, Seek, SeekFrom},
    sync::atomic::{AtomicBool, Ordering},
};
pub struct Raster {
    pub pixels: RgbaImage,
    pub alpha: bool,
    pub palette: bool,
    pub cmyk: bool,
    pub background: [u8; 4],
}

/// A cancellable, bounded source window. ICO PNGs are decoded through the first
/// directory entry; DIB icons retain the ICO decoder with a one-entry view.
struct Input<'a> {
    file: File,
    cancel: &'a AtomicBool,
    start: u64,
    length: u64,
    position: u64,
    first_icon: bool,
}
impl Read for Input<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        if self.cancel.load(Ordering::Acquire) {
            return Err(io::Error::other("Raster cancelled"));
        }
        let limit = buffer.len().min((self.length - self.position) as usize);
        let count = self.file.read(&mut buffer[..limit])?;
        if self.first_icon {
            for (index, byte) in buffer[..count].iter_mut().enumerate() {
                match self.position + index as u64 {
                    4 => *byte = 1,
                    5 => *byte = 0,
                    _ => {}
                }
            }
        }
        self.position += count as u64;
        Ok(count)
    }
}
impl Seek for Input<'_> {
    fn seek(&mut self, request: SeekFrom) -> io::Result<u64> {
        if self.cancel.load(Ordering::Acquire) {
            return Err(io::Error::other("Raster cancelled"));
        }
        let position = match request {
            SeekFrom::Start(n) => i128::from(n),
            SeekFrom::End(n) => i128::from(self.length) + i128::from(n),
            SeekFrom::Current(n) => i128::from(self.position) + i128::from(n),
        };
        if position < 0 || position > i128::from(self.length) {
            return Err(io::Error::other("Raster seek outside encoded source"));
        }
        self.file
            .seek(SeekFrom::Start(self.start + position as u64))?;
        self.position = position as u64;
        Ok(self.position)
    }
}
pub(super) fn dimensions(width: u32, height: u32) -> Result<()> {
    if width == 0 || height == 0 || u64::from(width) * u64::from(height) > 100_000_000 {
        return Err("Raster image exceeds the 100 megapixel budget.".into());
    }
    Ok(())
}
fn first_gif(input: Input<'_>, cancel: &AtomicBool) -> Result<Raster> {
    let mut options = gif::DecodeOptions::new();
    options.set_color_output(gif::ColorOutput::Indexed);
    options.set_memory_limit(gif::MemoryLimit::Bytes(100_000_000.try_into().unwrap()));
    let mut decoder = options
        .read_info(BufReader::new(input))
        .map_err(|e| e.to_string())?;
    let frame = decoder
        .next_frame_info()
        .map_err(|e| e.to_string())?
        .ok_or("GIF has no first frame")?
        .clone();
    dimensions(u32::from(frame.width), u32::from(frame.height))?;
    let palette = frame
        .palette
        .as_deref()
        .or_else(|| decoder.global_palette())
        .ok_or("GIF has no palette")?
        .to_vec();
    let mut indices = vec![0; usize::from(frame.width) * usize::from(frame.height)];
    decoder
        .read_into_buffer(&mut indices)
        .map_err(|e| e.to_string())?;
    check(cancel)?;
    let mut pixels = Vec::with_capacity(indices.len() * 4);
    for (position, index) in indices.into_iter().enumerate() {
        if position % 4096 == 0 {
            check(cancel)?;
        }
        let offset = usize::from(index) * 3;
        let color = palette
            .get(offset..offset + 3)
            .ok_or("GIF pixel exceeds palette")?;
        pixels.extend_from_slice(color);
        pixels.push(if Some(index) == frame.transparent {
            0
        } else {
            255
        });
    }
    let rgba = RgbaImage::from_raw(u32::from(frame.width), u32::from(frame.height), pixels)
        .ok_or("Invalid first GIF frame")?;
    Ok(Raster {
        pixels: rgba,
        alpha: frame.transparent.is_some(),
        palette: true,
        cmyk: false,
        background: frame
            .transparent
            .and_then(|index| palette.get(usize::from(index) * 3..usize::from(index) * 3 + 3))
            .map_or([255; 4], |p| [p[0], p[1], p[2], 0]),
    })
}
fn jpeg(mut input: Input<'_>, source: &Identity, cancel: &AtomicBool) -> Result<Raster> {
    use turbojpeg::{Colorspace, PixelFormat};
    use zune_core::{bytestream::ZCursor, options::DecoderOptions};
    let mut encoded = Vec::new();
    input.read_to_end(&mut encoded).map_err(|e| e.to_string())?;
    check(cancel)?;
    if input.start != 0 || input.length != source.bytes {
        return Err("JPEG requires a complete admitted source window".into());
    }
    let icc = crate::jpeg_icc::extract(&encoded, cancel)?;
    let mut metadata = zune_jpeg::JpegDecoder::new_with_options(
        ZCursor::new(encoded.as_slice()),
        DecoderOptions::default()
            .set_strict_mode(false)
            .set_max_width(65535)
            .set_max_height(65535),
    );
    metadata.decode_headers().map_err(|e| e.to_string())?;
    let orientation = metadata
        .exif()
        .and_then(|bytes| image::metadata::Orientation::from_exif_chunk(bytes))
        .unwrap_or(image::metadata::Orientation::NoTransforms);
    let mut decoder = turbojpeg::Decompressor::new().map_err(|e| e.to_string())?;
    decoder.set_scan_limit(500).map_err(|e| e.to_string())?;
    let header = decoder.read_header(&encoded).map_err(|e| e.to_string())?;
    dimensions(header.width as u32, header.height as u32)?;
    let cmyk = matches!(header.colorspace, Colorspace::CMYK | Colorspace::YCCK);
    let gray = header.colorspace == Colorspace::Gray;
    if let Some(icc) = &icc {
        crate::profile::check_icc_space(
            icc,
            if cmyk {
                moxcms::DataColorSpace::Cmyk
            } else if gray {
                moxcms::DataColorSpace::Gray
            } else {
                moxcms::DataColorSpace::Rgb
            },
        )?;
        #[cfg(windows)]
        {
            drop(metadata);
            drop(encoded);
            drop(input);
            let mut raster = crate::windows_codec::decode(
                std::path::Path::new(&source.path),
                cancel,
                "profiled JPEG",
            )?;
            raster.palette = gray;
            return Ok(raster);
        }
        #[cfg(not(windows))]
        return Err("Profiled JPEG requires the accepted Windows working-SDR decoder".into());
    }
    let format = if cmyk {
        PixelFormat::CMYK
    } else {
        PixelFormat::RGB
    };
    let channels = if cmyk { 4 } else { 3 };
    let mut pixels = vec![0; header.width * header.height * channels];
    decoder
        .decompress(
            &encoded,
            turbojpeg::Image {
                pixels: pixels.as_mut_slice(),
                width: header.width,
                pitch: header.width * channels,
                height: header.height,
                format,
            },
        )
        .map_err(|e| e.to_string())?;
    check(cancel)?;
    let mut image = if cmyk {
        for (i, pixel) in pixels.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            if i % 4096 == 0 {
                check(cancel)?;
            }
            for channel in pixel {
                *channel = 255 - *channel;
            }
        }
        DynamicImage::ImageRgba8(
            RgbaImage::from_raw(header.width as u32, header.height as u32, pixels)
                .ok_or("Invalid CMYK JPEG raster")?,
        )
    } else {
        DynamicImage::ImageRgb8(
            image::RgbImage::from_raw(header.width as u32, header.height as u32, pixels)
                .ok_or("Invalid RGB JPEG raster")?,
        )
    };
    image.apply_orientation(orientation);
    check(cancel)?;
    Ok(Raster {
        pixels: image.into_rgba8(),
        alpha: false,
        palette: gray,
        cmyk,
        background: [255; 4],
    })
}

fn tiff_cmyk(source: &Identity, cancel: &AtomicBool) -> Result<Raster> {
    use tiff::{
        decoder::{Decoder, DecodingResult},
        tags::Tag,
    };
    let file = File::open(&source.path).map_err(|e| e.to_string())?;
    let input = Input {
        file,
        cancel,
        start: 0,
        length: source.bytes,
        position: 0,
        first_icon: false,
    };
    let mut limits = tiff::decoder::Limits::default();
    limits.decoding_buffer_size = 512 * 1024 * 1024;
    let mut decoder = Decoder::new(BufReader::new(input))
        .map_err(|e| e.to_string())?
        .with_limits(limits);
    let (width, height) = decoder.dimensions().map_err(|e| e.to_string())?;
    dimensions(width, height)?;
    let orientation = decoder
        .get_tag_u32(Tag::Orientation)
        .ok()
        .and_then(|n| u8::try_from(n).ok())
        .and_then(image::metadata::Orientation::from_exif)
        .unwrap_or(image::metadata::Orientation::NoTransforms);
    let decoded = decoder.read_image().map_err(|e| e.to_string())?;
    let pixels = match decoded {
        DecodingResult::U8(pixels) => pixels,
        DecodingResult::U16(pixels) => {
            let mut q = Vec::with_capacity(pixels.len());
            for (index, value) in pixels.into_iter().enumerate() {
                if index % 4096 == 0 {
                    check(cancel)?;
                }
                q.push(((u32::from(value) + 128) / 257) as u8);
            }
            q
        }
        _ => return Err("Unsupported CMYK TIFF sample depth".into()),
    };
    check(cancel)?;
    let mut image = DynamicImage::ImageRgba8(
        RgbaImage::from_raw(width, height, pixels).ok_or("Invalid CMYK TIFF raster")?,
    );
    image.apply_orientation(orientation);
    Ok(Raster {
        pixels: image.into_rgba8(),
        alpha: false,
        palette: false,
        cmyk: true,
        background: [255; 4],
    })
}
pub(super) fn file(source: &Identity, cancel: &AtomicBool) -> Result<Raster> {
    let file = File::open(&source.path).map_err(|e| e.to_string())?;
    let mut input = Input {
        file,
        cancel,
        start: 0,
        length: source.bytes,
        position: 0,
        first_icon: false,
    };
    let mut header = [0u8; 32];
    let mut n = input.read(&mut header).map_err(|e| e.to_string())?;
    #[cfg(windows)]
    if header.get(4..8) == Some(b"ftyp")
        && header.get(8..12).is_some_and(|brand| {
            [b"heic", b"heix", b"hevc", b"hevx", b"mif1", b"msf1"]
                .contains(&brand.try_into().unwrap())
        })
        && !header[..n]
            .windows(4)
            .any(|brand| brand == b"avif" || brand == b"avis")
    {
        drop(input);
        return crate::heic::decode(std::path::Path::new(&source.path), cancel);
    }
    if header[..n].starts_with(b"\xff\x0a") || header[..n].starts_with(b"\0\0\0\x0cJXL \r\n\x87\n")
    {
        drop(input);
        let decoded = crate::jxl::decode(
            std::path::Path::new(&source.path),
            || cancel.load(Ordering::Acquire),
            dimensions,
        )?
        .ok_or("JPEG XL cancelled; result discarded")?;
        return Ok(Raster {
            alpha: decoded.pixels.pixels().any(|p| p.0[3] != 255),
            pixels: decoded.pixels,
            palette: false,
            cmyk: false,
            background: [255; 4],
        });
    }
    let guessed = image::guess_format(&header[..n]);
    let admission = crate::raw::route(
        &mut input,
        &header[..n],
        source.bytes,
        std::path::Path::new(&source.path),
        guessed.as_ref().ok().copied(),
        cancel,
    )?;
    if admission.raw {
        drop(input);
        #[cfg(windows)]
        return crate::windows_codec::decode(std::path::Path::new(&source.path), cancel, "RAW");
        #[cfg(not(windows))]
        return Err("RAW requires the installed Windows working-SDR decoder".into());
    }
    if let Some(icc) = admission.icc {
        input.seek(SeekFrom::Start(0)).map_err(|e| e.to_string())?;
        return crate::tiff_sdr::decode(BufReader::new(input), &icc, cancel);
    }
    let mut format = guessed.map_err(|e| e.to_string())?;
    if format == ImageFormat::Png {
        let path = std::path::Path::new(&source.path);
        let header = crate::png_header::inspect(path)?;
        if header.icc || header.cicp.is_some() {
            drop(input);
            let normalized = crate::png_sdr::decode(path, &header, &mut dimensions, &mut || {
                cancel.load(Ordering::Acquire)
            })?
            .ok_or("PNG normalization cancelled; result discarded")?;
            let pixels = crate::reduction::thumbnail16(normalized.pixels, u32::MAX, || {
                cancel.load(Ordering::Acquire)
            })?
            .ok_or("PNG conversion cancelled; result discarded")?;
            return Ok(Raster {
                pixels,
                alpha: normalized.alpha,
                palette: false,
                cmyk: false,
                background: [255; 4],
            });
        }
    }
    #[cfg(windows)]
    if format == ImageFormat::Avif {
        drop(input);
        let frame = crate::avif::decode(std::path::Path::new(&source.path), 8192, true, || {
            cancel.load(Ordering::Acquire)
        })?
        .ok_or("AVIF cancelled; result discarded")?;
        let pixels = RgbaImage::from_raw(frame.width, frame.height, frame.rgba)
            .ok_or("Invalid normalized AVIF canvas")?;
        return Ok(Raster {
            alpha: pixels.pixels().any(|p| p.0[3] != 255),
            pixels,
            palette: false,
            cmyk: false,
            background: [255; 4],
        });
    }
    input.seek(SeekFrom::Start(0)).map_err(|e| e.to_string())?;
    if format == ImageFormat::Gif {
        return first_gif(input, cancel);
    }
    if format == ImageFormat::Jpeg {
        return jpeg(input, source, cancel);
    }
    if format == ImageFormat::Ico {
        if n < 22 {
            return Err("Truncated ICO directory".into());
        }
        let count = u16::from_le_bytes([header[4], header[5]]);
        let length = u64::from(u32::from_le_bytes(header[14..18].try_into().unwrap()));
        let offset = u64::from(u32::from_le_bytes(header[18..22].try_into().unwrap()));
        if count == 0
            || length == 0
            || offset < 6 + u64::from(count) * 16
            || offset + length > source.bytes
        {
            return Err("Invalid first ICO entry bounds".into());
        }
        input
            .seek(SeekFrom::Start(offset))
            .map_err(|e| e.to_string())?;
        n = input
            .read(&mut header[..length.min(32) as usize])
            .map_err(|e| e.to_string())?;
        if n >= 8 && header[..8] == *b"\x89PNG\r\n\x1a\n" {
            input.start = offset;
            input.length = length;
            input.position = 0;
            format = ImageFormat::Png;
        } else {
            input.first_icon = true;
        }
        input.seek(SeekFrom::Start(0)).map_err(|e| e.to_string())?;
    }
    let palette = (format == ImageFormat::Png
        && n >= 26
        && (header[25] == 3 || (header[25] == 0 && header[24] <= 8)))
        || (format == ImageFormat::Bmp && n >= 30 && {
            let size = u32::from_le_bytes(header[14..18].try_into().unwrap());
            let at = if size == 12 { 24 } else { 28 };
            u16::from_le_bytes([header[at], header[at + 1]]) <= 8
        });
    let mut reader = image::ImageReader::with_format(BufReader::new(input), format);
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(512 * 1024 * 1024);
    reader.limits(limits);
    let mut decoder = reader.into_decoder().map_err(|e| e.to_string())?;
    let (width, height) = decoder.dimensions();
    dimensions(width, height)?;
    if matches!(
        decoder.original_color_type(),
        image::ExtendedColorType::Cmyk8 | image::ExtendedColorType::Cmyk16
    ) {
        drop(decoder);
        return tiff_cmyk(source, cancel);
    }
    let alpha = decoder.color_type().has_alpha();
    let orientation = decoder.orientation().map_err(|e| e.to_string())?;
    let mut decoded = DynamicImage::from_decoder(decoder).map_err(|e| e.to_string())?;
    check(cancel)?;
    decoded.apply_orientation(orientation);
    Ok(Raster {
        pixels: decoded.into_rgba8(),
        alpha,
        palette,
        cmyk: false,
        background: [255; 4],
    })
}

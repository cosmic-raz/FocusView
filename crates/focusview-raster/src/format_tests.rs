use super::*;
use std::{fs, path::PathBuf};
// Authored 4x2 opaque asymmetric pixels, losslessly encoded with Magick.NET
// 14.16.0 / libjxl. This is fixture data, not a copied third-party image.
const JXL: &[u8] = &[
    0xff, 0x0a, 0x08, 0x70, 0xb0, 0x12, 0x08, 0x00, 0x10, 0x00, 0xc0, 0x00, 0x4b, 0x18, 0x8b, 0x15,
    0xc2, 0x11, 0x4c, 0xb9, 0x2e, 0xd8, 0x5c, 0x40, 0x10, 0x00, 0x96, 0xa9, 0x7f, 0x33, 0xcf, 0xd6,
    0x5f, 0x90, 0xac, 0x13, 0x0b, 0x32, 0xde, 0x01, 0xad, 0x7f, 0xeb, 0x22, 0xf8, 0x07, 0xea, 0x47,
    0xf9, 0xb9, 0xa4, 0x30, 0xc1, 0x3f, 0x0a, 0x54, 0x6c, 0x73, 0x47, 0x1d,
];
struct Fixture(PathBuf);
impl Fixture {
    fn new(name: &str, bytes: &[u8]) -> Self {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "focusview-codec-{}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        let path = root.join(name);
        fs::write(&path, bytes).unwrap();
        Self(path)
    }
    fn identity(&self) -> focusview_analysis::Identity {
        focusview_analysis::Identity::capture(&self.0).unwrap()
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        fs::remove_file(&self.0).unwrap();
        fs::remove_dir(self.0.parent().unwrap()).unwrap();
    }
}
#[test]
fn jxl_signature_reads_exact_authored_pixels_despite_wrong_suffix_and_cancellation() {
    let f = Fixture::new("actually-jxl.png", JXL);
    let identity = f.identity();
    let raster = decode_file(&identity, &AtomicBool::new(false)).unwrap();
    assert_eq!(raster.pixels.dimensions(), (4, 2));
    assert_eq!(
        raster.pixels.as_raw(),
        &[
            255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 255, 255, 0, 0, 0, 255, 50,
            100, 150, 255, 1, 2, 3, 255, 253, 254, 255, 255,
        ]
    );
    assert!(!raster.alpha && !raster.cmyk && !raster.palette);
    assert!(decode_file(&identity, &AtomicBool::new(true)).is_err());
    assert_eq!(fs::read(&f.0).unwrap(), JXL);
}
#[test]
fn jxl_caller_admission_and_cancel_prevent_result_publication() {
    let f = Fixture::new("admission.jxl", JXL);
    let mut observed = None;
    let error = jxl::decode(
        &f.0,
        || false,
        |w, h| {
            observed = Some((w, h));
            Err("Caller capacity refusal".into())
        },
    )
    .err()
    .unwrap();
    assert_eq!(observed, Some((4, 2)));
    assert_eq!(error, "Caller capacity refusal");
    let stopped = AtomicBool::new(false);
    assert!(
        jxl::decode(
            &f.0,
            || stopped.load(Ordering::Acquire),
            |_, _| {
                stopped.store(true, Ordering::Release);
                Ok(())
            }
        )
        .unwrap()
        .is_none()
    );
    assert_eq!(fs::read(&f.0).unwrap(), JXL);
}
#[cfg(windows)]
#[test]
fn heif_content_cannot_bypass_color_refusal_with_an_unrelated_suffix() {
    fn atom(kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
        [
            ((data.len() + 8) as u32).to_be_bytes().as_slice(),
            kind,
            data,
        ]
        .concat()
    }
    for (transfer, matrix, expected) in [(13, 6, "matrix 6"), (16, 1, "HDR"), (18, 1, "HDR")] {
        let mut bytes = atom(b"ftyp", b"heic\0\0\0\0heic");
        bytes.extend(atom(
            b"colr",
            &[b'n', b'c', b'l', b'x', 0, 1, 0, transfer, 0, matrix, 0x80],
        ));
        let f = Fixture::new("not-a-heif.png", &bytes);
        let error = decode_file(&f.identity(), &AtomicBool::new(false))
            .err()
            .unwrap();
        assert!(error.contains(expected), "{error}");
        assert_eq!(fs::read(&f.0).unwrap(), bytes);
    }
}

fn linear_profile() -> Vec<u8> {
    let mut profile = moxcms::ColorProfile::new_srgb();
    let linear = moxcms::ToneReprCurve::Parametric(vec![1.]);
    profile.red_trc = Some(linear.clone());
    profile.green_trc = Some(linear.clone());
    profile.blue_trc = Some(linear);
    profile.cicp = None;
    profile.encode().unwrap()
}
fn profiled_png(
    width: u32,
    height: u32,
    pixels: &[u8],
    depth: image::ExtendedColorType,
    icc: Vec<u8>,
    orientation: Option<u16>,
) -> Vec<u8> {
    use image::ImageEncoder;
    let mut bytes = Vec::new();
    let mut encoder = image::codecs::png::PngEncoder::new(&mut bytes);
    encoder.set_icc_profile(icc).unwrap();
    if let Some(n) = orientation {
        let exif = [
            b"II".as_slice(),
            &42u16.to_le_bytes(),
            &8u32.to_le_bytes(),
            &1u16.to_le_bytes(),
            &274u16.to_le_bytes(),
            &3u16.to_le_bytes(),
            &1u32.to_le_bytes(),
            &n.to_le_bytes(),
            &[0; 6],
        ]
        .concat();
        encoder.set_exif_metadata(exif).unwrap();
    }
    encoder.write_image(pixels, width, height, depth).unwrap();
    bytes
}
fn srgb(linear: f64) -> u8 {
    (255.
        * if linear <= 0.0031308 {
            12.92 * linear
        } else {
            1.055 * linear.powf(1. / 2.4) - 0.055
        })
    .round() as u8
}
#[test]
fn profiled_png_model_pixels_use_the_viewer_sdr_transfer_even_with_a_wrong_suffix() {
    let bytes = profiled_png(
        1,
        1,
        &[128, 64, 32, 255],
        image::ExtendedColorType::Rgba8,
        linear_profile(),
        None,
    );
    let f = Fixture::new("linear-actually-png.jpg", &bytes);
    let raster = decode_file(&f.identity(), &AtomicBool::new(false)).unwrap();
    let pixel = raster.pixels.get_pixel(0, 0).0;
    for (actual, input) in pixel[..3].iter().zip([128., 64., 32.]) {
        assert!(actual.abs_diff(srgb(input / 255.)) <= 1);
    }
    assert_eq!(pixel[3], 255);
    assert!(raster.alpha && !raster.palette && !raster.cmyk);
    assert_eq!(fs::read(&f.0).unwrap(), bytes);
}
#[test]
fn profiled_srgb_png_keeps_dark_colors_and_alpha() {
    use moxcms::Xyzd;

    // Colorants from the Little CMS sRGB fixture that exposed the export delta.
    let mut profile = moxcms::ColorProfile::new_srgb();
    profile.red_colorant = Xyzd {
        x: 0.43603515625,
        y: 0.2224884033203125,
        z: 0.013916015625,
    };
    profile.green_colorant = Xyzd {
        x: 0.3851165771484375,
        y: 0.7169036865234375,
        z: 0.0970611572265625,
    };
    profile.blue_colorant = Xyzd {
        x: 0.1430511474609375,
        y: 0.06060791015625,
        z: 0.7139129638671875,
    };
    profile.cicp = None;
    let pixels = [
        2, 252, 255, 255, 2, 232, 0, 127, 21, 18, 199, 17, 0, 0, 0, 0,
    ];
    let bytes = profiled_png(
        4,
        1,
        &pixels,
        image::ExtendedColorType::Rgba8,
        profile.encode().unwrap(),
        None,
    );
    let fixture = Fixture::new("profiled-srgb.png", &bytes);
    let raster = decode_file(&fixture.identity(), &AtomicBool::new(false)).unwrap();
    assert_eq!(raster.pixels.as_raw(), &pixels);
    assert_eq!(fs::read(&fixture.0).unwrap(), bytes);
}

#[test]
fn profiled_png_model_pixels_keep_u16_until_color_conversion_and_apply_orientation_once() {
    let values = [32768u16, 16384, 8192, 65535, 8192, 16384, 32768, 32768];
    let data: Vec<_> = values.iter().flat_map(|n| n.to_ne_bytes()).collect();
    let bytes = profiled_png(
        2,
        1,
        &data,
        image::ExtendedColorType::Rgba16,
        linear_profile(),
        Some(6),
    );
    let f = Fixture::new("linear16.png", &bytes);
    let raster = decode_file(&f.identity(), &AtomicBool::new(false)).unwrap();
    assert_eq!(raster.pixels.dimensions(), (1, 2));
    for (pixel, source) in raster.pixels.pixels().zip(values.as_chunks::<4>().0) {
        for (actual, input) in pixel.0[..3].iter().zip(&source[..3]) {
            assert!(actual.abs_diff(srgb(f64::from(*input) / 65535.)) <= 1);
        }
        assert_eq!(pixel.0[3], ((u32::from(source[3]) + 128) / 257) as u8);
    }
    assert_eq!(fs::read(&f.0).unwrap(), bytes);
}
#[test]
fn profiled_png_rejects_bad_profiles_and_cancellation_discards_partial_rows() {
    let bytes = profiled_png(
        1,
        1,
        &[128, 64, 32, 255],
        image::ExtendedColorType::Rgba8,
        vec![0; 256],
        None,
    );
    let bad = Fixture::new("bad-icc.png", &bytes);
    assert!(decode_file(&bad.identity(), &AtomicBool::new(false)).is_err());
    let bytes = profiled_png(
        2,
        3,
        &[128, 64, 32, 255].repeat(6),
        image::ExtendedColorType::Rgba8,
        linear_profile(),
        None,
    );
    let f = Fixture::new("cancel.png", &bytes);
    let header = png_header::inspect(&f.0).unwrap();
    let mut calls = 0;
    let result = png_sdr::decode(&f.0, &header, &mut |_, _| Ok(()), &mut || {
        calls += 1;
        calls > 5
    })
    .unwrap();
    assert!(result.is_none() && calls > 5);
    let result = png_sdr::decode(
        &f.0,
        &header,
        &mut |_, _| Err("Caller capacity refusal".into()),
        &mut || false,
    )
    .err()
    .unwrap();
    assert_eq!(result, "Caller capacity refusal");
    assert_eq!(fs::read(&f.0).unwrap(), bytes);
}
#[test]
fn profiled_rgb8_png_above_16mp_keeps_color_and_source_dimensions() {
    let bytes = profiled_png(
        4096,
        4096,
        &[128, 64, 32, 255].repeat(4096 * 4096),
        image::ExtendedColorType::Rgba8,
        linear_profile(),
        None,
    );
    let f = Fixture::new("profile-capacity.png", &bytes);
    let decoded = decode_file(&f.identity(), &AtomicBool::new(false)).unwrap();
    assert_eq!(decoded.pixels.dimensions(), (4096, 4096));
    for position in [(0, 0), (4095, 4095)] {
        let pixel = decoded.pixels.get_pixel(position.0, position.1).0;
        // Reference linear-sRGB inputs 128/255, 64/255 and 32/255.
        for (actual, expected) in pixel.into_iter().zip([188u8, 137, 99, 255]) {
            assert!(actual.abs_diff(expected) <= 1, "{pixel:?}");
        }
    }
    assert_eq!(fs::read(&f.0).unwrap(), bytes);
}

#[cfg(windows)]
fn profiled_jpeg(icc: &[u8], count: u8) -> Vec<u8> {
    let mut jpeg = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 100)
        .encode(
            &[128, 64, 32].repeat(4),
            2,
            2,
            image::ExtendedColorType::Rgb8,
        )
        .unwrap();
    let payload = [b"ICC_PROFILE\0".as_slice(), &[1, count], icc].concat();
    [
        &jpeg[..2],
        b"\xff\xe2",
        &((payload.len() + 2) as u16).to_be_bytes(),
        &payload,
        &jpeg[2..],
    ]
    .concat()
}
#[cfg(windows)]
#[test]
fn profiled_jpeg_uses_native_working_sdr_and_never_ignores_broken_declarations() {
    let bytes = profiled_jpeg(&linear_profile(), 1);
    let f = Fixture::new("linear-jpeg.DNG", &bytes);
    let raster = decode_file(&f.identity(), &AtomicBool::new(false)).unwrap();
    assert_eq!(raster.pixels.dimensions(), (2, 2));
    assert!(!raster.alpha && !raster.cmyk && !raster.palette);
    for p in raster.pixels.pixels() {
        assert!(p.0[0] > 175 && p.0[1] > 120 && p.0[2] > 80);
        assert_eq!(p.0[3], 255);
    }
    for bytes in [
        profiled_jpeg(&linear_profile(), 2),
        profiled_jpeg(&vec![0; 256], 1),
        profiled_jpeg(
            &moxcms::ColorProfile::new_gray_with_gamma(2.2)
                .encode()
                .unwrap(),
            1,
        ),
    ] {
        let invalid = Fixture::new("invalid-profile.jpg", &bytes);
        assert!(decode_file(&invalid.identity(), &AtomicBool::new(false)).is_err());
        assert_eq!(fs::read(&invalid.0).unwrap(), bytes);
    }
    assert_eq!(fs::read(&f.0).unwrap(), bytes);
}
fn profiled_tiff(icc: &[u8]) -> Vec<u8> {
    let mut cursor = std::io::Cursor::new(Vec::new());
    {
        let mut encoder = tiff::encoder::TiffEncoder::new(&mut cursor).unwrap();
        let mut image = encoder
            .new_image::<tiff::encoder::colortype::RGB8>(2, 2)
            .unwrap();
        image
            .encoder()
            .write_tag(tiff::tags::Tag::Unknown(34675), icc)
            .unwrap();
        image.write_data(&[128, 64, 32].repeat(4)).unwrap();
    }
    cursor.into_inner()
}
#[test]
fn profiled_tiff_normalizes_working_sdr_and_refuses_mismatched_or_invalid_profiles() {
    let bytes = profiled_tiff(&linear_profile());
    let f = Fixture::new("linear-actually-tiff.png", &bytes);
    let raster = decode_file(&f.identity(), &AtomicBool::new(false)).unwrap();
    assert_eq!(raster.pixels.dimensions(), (2, 2));
    assert!(!raster.alpha && !raster.cmyk && !raster.palette);
    for p in raster.pixels.pixels() {
        assert!(p.0[0] > 175 && p.0[1] > 120 && p.0[2] > 80);
        assert_eq!(p.0[3], 255);
    }
    for bytes in [
        profiled_tiff(&vec![0; 256]),
        profiled_tiff(
            &moxcms::ColorProfile::new_gray_with_gamma(2.2)
                .encode()
                .unwrap(),
        ),
    ] {
        let invalid = Fixture::new("invalid-profile.tif", &bytes);
        assert!(decode_file(&invalid.identity(), &AtomicBool::new(false)).is_err());
        assert_eq!(fs::read(&invalid.0).unwrap(), bytes);
    }
    assert_eq!(fs::read(&f.0).unwrap(), bytes);
    let ambiguous = Fixture::new("actually-profiled-tiff.DNG", &bytes);
    let error = decode_file(&ambiguous.identity(), &AtomicBool::new(false))
        .err()
        .unwrap();
    assert!(error.contains("RAW-named TIFF ICC"), "{error}");
    assert_eq!(fs::read(&ambiguous.0).unwrap(), bytes);
}

#[test]
fn profiled_gray_alpha_tiff_matches_original_precision_png_and_orients_once() {
    use tiff::{
        encoder::colortype::Gray16,
        tags::{ExtraSamples, Tag},
    };
    let profile = moxcms::ColorProfile::new_gray_with_gamma(2.2)
        .encode()
        .unwrap();
    let values = [
        0u16, 0, 16384, 32768, 32768, 65535, 7000, 65535, 50000, 32768, 65535, 0,
    ];
    let bytes: Vec<_> = values.into_iter().flat_map(u16::to_ne_bytes).collect();
    let png = profiled_png(
        3,
        2,
        &bytes,
        image::ExtendedColorType::La16,
        profile.clone(),
        Some(6),
    );
    let p = Fixture::new("gray-alpha.png", &png);
    let expected = decode_file(&p.identity(), &AtomicBool::new(false)).unwrap();
    let mut output = std::io::Cursor::new(Vec::new());
    {
        let mut encoder = tiff::encoder::TiffEncoder::new(&mut output).unwrap();
        let mut image = encoder.new_image::<Gray16>(3, 2).unwrap();
        image
            .extra_samples(&[ExtraSamples::UnassociatedAlpha])
            .unwrap();
        image
            .encoder()
            .write_tag(Tag::Unknown(34675), profile.as_slice())
            .unwrap();
        image.encoder().write_tag(Tag::Orientation, 6u16).unwrap();
        image.write_data(&values).unwrap();
    }
    let bytes = output.into_inner();
    let f = Fixture::new("gray-alpha.tiff", &bytes);
    let actual = decode_file(&f.identity(), &AtomicBool::new(false)).unwrap();
    assert_eq!(actual.pixels.dimensions(), (2, 3));
    assert_eq!(actual.pixels, expected.pixels);
    assert!(actual.alpha && !actual.cmyk && !actual.palette);
    assert_eq!(fs::read(&f.0).unwrap(), bytes);
}

#[test]
fn profiled_tiff_associated_alpha_is_expanded_before_nonlinear_conversion() {
    use tiff::{
        encoder::colortype::RGB16,
        tags::{ExtraSamples, Tag},
    };
    let profile = linear_profile();
    let straight = [32768u16, 16384, 8192, 32768, 0, 0, 0, 0];
    let bytes: Vec<_> = straight.into_iter().flat_map(u16::to_ne_bytes).collect();
    let png = profiled_png(
        2,
        1,
        &bytes,
        image::ExtendedColorType::Rgba16,
        profile.clone(),
        None,
    );
    let p = Fixture::new("straight.png", &png);
    let expected = decode_file(&p.identity(), &AtomicBool::new(false)).unwrap();
    let mut output = std::io::Cursor::new(Vec::new());
    {
        let mut encoder = tiff::encoder::TiffEncoder::new(&mut output).unwrap();
        let mut image = encoder.new_image::<RGB16>(2, 1).unwrap();
        image
            .extra_samples(&[ExtraSamples::AssociatedAlpha])
            .unwrap();
        image
            .encoder()
            .write_tag(Tag::Unknown(34675), profile.as_slice())
            .unwrap();
        image
            .write_data(&[16384, 8192, 4096, 32768, 0, 0, 0, 0])
            .unwrap();
    }
    let bytes = output.into_inner();
    let f = Fixture::new("associated.tiff", &bytes);
    let actual = decode_file(&f.identity(), &AtomicBool::new(false)).unwrap();
    assert_eq!(actual.pixels, expected.pixels);
    assert!(actual.alpha);
    assert_eq!(fs::read(&f.0).unwrap(), bytes);
}

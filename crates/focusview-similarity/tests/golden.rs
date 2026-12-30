//! Golden values from the compiled pinned C# service / Magick Q8 7.1.2-29.
//! Inputs are independently generated LCG pixels (seed 4821); no codec/model runtime.
use focusview_analysis::{Identity, average_hash};
use focusview_similarity::{hash_file, samples_file, samples_rgba};
use std::{
    fs,
    io::Cursor,
    path::PathBuf,
    sync::atomic::{AtomicBool, AtomicUsize, Ordering},
};
static NONCE: AtomicUsize = AtomicUsize::new(0);
struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        let p = std::env::temp_dir().join(format!(
            "focusview-similarity-test-{}-{}",
            std::process::id(),
            NONCE.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&p).unwrap();
        Self(p)
    }
    fn put(&self, name: &str, bytes: &[u8]) -> Identity {
        let p = self.0.join(name);
        fs::write(&p, bytes).unwrap();
        Identity::capture(&p).unwrap()
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        assert_eq!(self.0.parent(), Some(std::env::temp_dir().as_path()));
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn lcg(width: u32, height: u32, mode: &str) -> Vec<u8> {
    let mut state = 4821u32;
    let mut pixels = Vec::new();
    for _ in 0..width * height {
        let mut pixel = [0, 0, 0, 255];
        for value in pixel.iter_mut().take(mode.len()) {
            state = state.wrapping_mul(1664525).wrapping_add(1013904223);
            *value = (state >> 24) as u8;
        }
        if mode == "L" {
            pixel[1] = pixel[0];
            pixel[2] = pixel[0];
        }
        pixels.extend_from_slice(&pixel);
    }
    pixels
}
fn png(width: u32, height: u32, pixels: &[u8], alpha: bool) -> Vec<u8> {
    let image = image::RgbaImage::from_raw(width, height, pixels.to_vec()).unwrap();
    let image = if alpha {
        image::DynamicImage::ImageRgba8(image)
    } else {
        image::DynamicImage::ImageRgb8(image::DynamicImage::ImageRgba8(image).into_rgb8())
    };
    let mut stream = Cursor::new(Vec::new());
    image
        .write_to(&mut stream, image::ImageFormat::Png)
        .unwrap();
    stream.into_inner()
}
#[test]
fn reference_golden_samples_cover_gray_rgb_alpha_and_both_pass_orders() {
    let cases: &[(u32, u32, &str, u64, [u8; 64])] = &[
        (
            13,
            17,
            "L",
            0xCE77318606331B6B,
            [
                129, 144, 82, 155, 124, 130, 133, 84, 157, 179, 80, 157, 197, 116, 86, 87, 133,
                160, 106, 105, 151, 126, 68, 107, 120, 160, 160, 102, 117, 112, 84, 123, 105, 137,
                130, 116, 124, 97, 92, 127, 138, 92, 96, 122, 142, 160, 122, 108, 143, 162, 138,
                117, 130, 130, 150, 91, 120, 136, 161, 125, 95, 101, 142, 166,
            ],
        ),
        (
            257,
            193,
            "RGB",
            0xE369D1B367E4CEE5,
            [
                127, 126, 128, 126, 125, 129, 128, 127, 126, 128, 129, 129, 124, 126, 127, 128,
                123, 126, 129, 126, 125, 127, 128, 128, 128, 129, 128, 125, 126, 131, 127, 126,
                132, 128, 124, 124, 128, 128, 126, 128, 128, 125, 123, 124, 129, 126, 128, 129,
                128, 126, 126, 128, 126, 127, 130, 126, 129, 128, 125, 125, 126, 128, 127, 128,
            ],
        ),
        (
            4,
            4,
            "RGB",
            0xCCCCFCFCF0F10000,
            [
                124, 115, 98, 90, 92, 87, 74, 67, 126, 113, 89, 88, 110, 116, 103, 95, 129, 109,
                73, 86, 146, 171, 158, 149, 124, 111, 89, 110, 171, 197, 186, 179, 110, 118, 138,
                158, 178, 186, 182, 180, 79, 106, 157, 174, 151, 154, 181, 196, 36, 76, 149, 156,
                95, 105, 183, 225, 14, 60, 143, 145, 66, 80, 185, 237,
            ],
        ),
        (
            61,
            47,
            "RGBA",
            0x48C807BD90C7E5E1,
            [
                138, 126, 117, 124, 128, 136, 129, 133, 129, 122, 129, 117, 125, 130, 133, 138,
                141, 130, 134, 122, 127, 124, 136, 138, 128, 125, 121, 122, 140, 124, 128, 140,
                134, 124, 135, 133, 133, 131, 121, 134, 129, 131, 137, 125, 125, 118, 120, 126,
                116, 113, 124, 133, 126, 120, 133, 133, 120, 112, 127, 139, 127, 121, 139, 127,
            ],
        ),
    ];
    for (width, height, mode, bits, expected) in cases {
        let samples = samples_rgba(
            *width,
            *height,
            &lcg(*width, *height, mode),
            *mode == "RGBA",
            *mode == "L",
            &AtomicBool::new(false),
        )
        .unwrap();
        assert_eq!(&samples, expected, "{width}x{height} {mode}");
        assert_eq!(average_hash(&samples).unwrap(), *bits);
    }
}
#[test]
fn first_icon_entry_uses_embedded_rgb_png_instead_of_largest_frame() {
    let f = Fixture::new();
    let first = png(4, 4, &lcg(4, 4, "RGB"), false);
    let second = png(16, 16, &lcg(16, 16, "RGB"), false);
    let mut ico = vec![0, 0, 1, 0, 2, 0];
    let mut offset = 38u32;
    for (size, data) in [(4u8, &first), (16, &second)] {
        ico.extend_from_slice(&[size, size, 0, 0, 1, 0, 24, 0]);
        ico.extend_from_slice(&(data.len() as u32).to_le_bytes());
        ico.extend_from_slice(&offset.to_le_bytes());
        offset += data.len() as u32;
    }
    ico.extend_from_slice(&first);
    ico.extend_from_slice(&second);
    let expected = samples_rgba(
        4,
        4,
        &lcg(4, 4, "RGB"),
        false,
        false,
        &AtomicBool::new(false),
    )
    .unwrap();
    assert_eq!(
        samples_file(&f.put("first.ico", &ico), &AtomicBool::new(false)).unwrap(),
        expected
    );
    ico[18..22].copy_from_slice(&u32::MAX.to_le_bytes());
    assert!(hash_file(&f.put("bad-bounds.ico", &ico), &AtomicBool::new(false)).is_err());
}
#[test]
fn palette_bmp_and_offset_gif_keep_reference_class_and_hidden_rgb() {
    let f = Fixture::new();
    let pixels = lcg(13, 17, "L");
    let mut bmp = vec![0u8; 1078 + 16 * 17];
    bmp[..2].copy_from_slice(b"BM");
    let length = bmp.len() as u32;
    bmp[2..6].copy_from_slice(&length.to_le_bytes());
    bmp[10..14].copy_from_slice(&1078u32.to_le_bytes());
    bmp[14..18].copy_from_slice(&40u32.to_le_bytes());
    bmp[18..22].copy_from_slice(&13u32.to_le_bytes());
    bmp[22..26].copy_from_slice(&17u32.to_le_bytes());
    bmp[26] = 1;
    bmp[28] = 8;
    bmp[46..50].copy_from_slice(&256u32.to_le_bytes());
    for i in 0..256 {
        bmp[54 + i * 4..57 + i * 4].fill(i as u8);
    }
    for y in 0..17 {
        for x in 0..13 {
            bmp[1078 + (16 - y) * 16 + x] = pixels[(y * 13 + x) * 4];
        }
    }
    let expected = samples_rgba(13, 17, &pixels, false, true, &AtomicBool::new(false)).unwrap();
    assert_eq!(
        samples_file(&f.put("gray.bmp", &bmp), &AtomicBool::new(false)).unwrap(),
        expected
    );
    let palette = [
        255, 0, 0, 0, 255, 0, 0, 0, 255, 255, 255, 255, 0, 0, 0, 128, 128, 128, 255, 255, 0, 0,
        255, 255,
    ];
    let mut bytes = Vec::new();
    {
        let mut encoder = gif::Encoder::new(&mut bytes, 32, 32, &palette).unwrap();
        let frame = gif::Frame {
            left: 7,
            top: 5,
            width: 8,
            height: 8,
            transparent: Some(0),
            buffer: (0..64).map(|i| (i / 8) as u8).collect::<Vec<_>>().into(),
            ..Default::default()
        };
        encoder.write_frame(&frame).unwrap();
    }
    let expected = [54, 182, 18, 255, 0, 128, 237, 201]
        .into_iter()
        .flat_map(|v| [v; 8])
        .collect::<Vec<_>>();
    assert_eq!(
        samples_file(&f.put("offset.gif", &bytes), &AtomicBool::new(false))
            .unwrap()
            .as_slice(),
        expected
    );
}
#[test]
fn invalid_cancelled_and_changed_sources_are_rejected_without_source_writes() {
    let f = Fixture::new();
    let bytes = png(4, 4, &lcg(4, 4, "RGB"), false);
    let source = f.put("valid.png", &bytes);
    assert!(hash_file(&source, &AtomicBool::new(true)).is_err());
    assert_eq!(fs::read(&source.path).unwrap(), bytes);
    fs::write(&source.path, b"changed").unwrap();
    assert!(hash_file(&source, &AtomicBool::new(false)).is_err());
    assert!(
        hash_file(
            &f.put("malformed.png", b"not an image"),
            &AtomicBool::new(false)
        )
        .is_err()
    );
    assert!(samples_rgba(u32::MAX, 1, &[], false, false, &AtomicBool::new(false)).is_err());
    assert!(samples_rgba(1, 1, &[0; 3], true, false, &AtomicBool::new(false)).is_err());
}

#[test]
fn cmyk_resizes_ink_channels_before_conversion_and_file_decode_preserves_them() {
    let raw = (0..47)
        .flat_map(|y| {
            (0..61).flat_map(move |x| {
                [
                    (x * 4) as u8,
                    (y * 5) as u8,
                    (x * y) as u8,
                    (x + y * 3) as u8,
                ]
            })
        })
        .collect::<Vec<_>>();
    let expected: [u8; 64] = [
        233, 219, 204, 191, 177, 165, 154, 143, 197, 181, 164, 154, 144, 134, 124, 114, 163, 144,
        135, 127, 116, 107, 98, 89, 132, 118, 110, 100, 92, 84, 76, 68, 103, 93, 84, 77, 70, 63,
        56, 49, 81, 72, 64, 57, 50, 46, 39, 34, 60, 52, 46, 40, 35, 30, 25, 21, 42, 35, 30, 26, 22,
        18, 14, 11,
    ];
    assert_eq!(
        focusview_similarity::samples_cmyk(61, 47, &raw, &AtomicBool::new(false)).unwrap(),
        expected
    );
    let mut stream = Cursor::new(Vec::new());
    tiff::encoder::TiffEncoder::new(&mut stream)
        .unwrap()
        .write_image::<tiff::encoder::colortype::CMYK8>(61, 47, &raw)
        .unwrap();
    let f = Fixture::new();
    assert_eq!(
        samples_file(
            &f.put("ink.tiff", &stream.into_inner()),
            &AtomicBool::new(false)
        )
        .unwrap(),
        expected
    );
}

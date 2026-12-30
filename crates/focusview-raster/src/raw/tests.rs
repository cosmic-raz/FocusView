use super::*;
use std::io::Cursor;

fn tiff(little: bool, tags: &[(u16, u16, u32, [u8; 4])]) -> Vec<u8> {
    let u16b = |n: u16| {
        if little {
            n.to_le_bytes()
        } else {
            n.to_be_bytes()
        }
    };
    let u32b = |n: u32| {
        if little {
            n.to_le_bytes()
        } else {
            n.to_be_bytes()
        }
    };
    let mut b = if little {
        b"II".to_vec()
    } else {
        b"MM".to_vec()
    };
    b.extend(u16b(42));
    b.extend(u32b(8));
    b.extend(u16b(tags.len() as u16));
    for (tag, kind, count, value) in tags {
        b.extend(u16b(*tag));
        b.extend(u16b(*kind));
        b.extend(u32b(*count));
        b.extend(value);
    }
    b.extend([0; 4]);
    b
}
fn route_bytes(bytes: &[u8], name: &str, format: Option<ImageFormat>) -> Result<bool> {
    route(
        &mut Cursor::new(bytes),
        &bytes[..bytes.len().min(32)],
        bytes.len() as u64,
        Path::new(name),
        format,
        &AtomicBool::new(false),
    )
    .map(|m| m.raw)
}
#[test]
fn dng_content_and_cfa_never_admit_the_rgb_thumbnail_as_the_photo() {
    for le in [true, false] {
        let dng = tiff(
            le,
            &[
                (256, 4, 1, [160, 0, 0, 0]),
                (257, 4, 1, [120, 0, 0, 0]),
                (50706, 1, 4, [1, 4, 0, 0]),
            ],
        );
        assert!(route_bytes(&dng, "camera.png", Some(ImageFormat::Tiff)).unwrap());
        let value = if le {
            [0x23, 0x80, 0, 0]
        } else {
            [0x80, 0x23, 0, 0]
        };
        let cfa = tiff(le, &[(262, 3, 1, value)]);
        assert!(route_bytes(&cfa, "camera.tiff", Some(ImageFormat::Tiff)).unwrap());
        let arw = tiff(le, &[(330, 4, 1, [0; 4]), (50740, 1, 4, [0; 4])]);
        assert!(route_bytes(&arw, "camera.png", Some(ImageFormat::Tiff)).unwrap());
    }
}
#[test]
fn raw_names_do_not_override_regular_codec_admission() {
    for format in [
        ImageFormat::Png,
        ImageFormat::Jpeg,
        ImageFormat::Avif,
        ImageFormat::WebP,
    ] {
        assert!(!route_bytes(b"unrelated", "wrong.DNG", Some(format)).unwrap());
    }
    assert!(route_bytes(b"malformed owned RAW", "camera.CR3", None).unwrap());
    assert!(!route_bytes(b"malformed owned RAW", "camera.bin", None).unwrap());
    let regular = tiff(
        true,
        &[
            (256, 4, 1, [16, 0, 0, 0]),
            (257, 4, 1, [16, 0, 0, 0]),
            (50740, 1, 4, [0; 4]),
        ],
    );
    assert!(!route_bytes(&regular, "photo.tiff", Some(ImageFormat::Tiff)).unwrap());
}
#[test]
fn raw_marker_inspection_rejects_truncation_invalid_version_and_unbounded_tables() {
    let b = tiff(true, &[(50706, 1, 4, [1, 4, 0, 0])]);
    for end in 4..b.len() {
        assert!(route_bytes(&b[..end], "camera.tiff", Some(ImageFormat::Tiff)).is_err());
    }
    for tags in [
        vec![(50706, 3, 4, [1, 4, 0, 0])],
        vec![(50706, 1, 4, [2, 0, 0, 0])],
        vec![(50706, 1, 4, [1, 4, 0, 0]); 2],
    ] {
        assert!(route_bytes(&tiff(true, &tags), "camera.png", Some(ImageFormat::Tiff)).is_err());
    }
    let mut many = tiff(true, &[]);
    many[8..10].copy_from_slice(&4097u16.to_le_bytes());
    assert!(route_bytes(&many, "camera.tif", Some(ImageFormat::Tiff)).is_err());
    assert!(
        route(
            &mut Cursor::new(&b),
            &b[..8],
            b.len() as u64,
            Path::new("x.tif"),
            Some(ImageFormat::Tiff),
            &AtomicBool::new(true)
        )
        .is_err()
    );
}

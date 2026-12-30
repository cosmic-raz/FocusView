use super::*;
use focusview_matte::{Mode, Point, Stroke};
use sha2::{Digest, Sha256};
use std::{
    fs,
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};
static NEXT_FIXTURE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
pub(crate) struct Fixture {
    pub root: PathBuf,
    pub subject: Subject,
}
impl Fixture {
    pub fn new() -> Self {
        let root = std::env::temp_dir().join(format!(
            "focusview-subject-test-{}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            NEXT_FIXTURE.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        let path = root.join("source.png");
        let file = fs::File::create(&path).unwrap();
        let mut encoder = png::Encoder::new(file, 17, 11);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let pixels: Vec<_> = (0..187)
            .flat_map(|i| {
                [
                    (i * 7 % 256) as u8,
                    (i * 13 % 256) as u8,
                    (i * 23 % 256) as u8,
                    (i * 17 % 256) as u8,
                ]
            })
            .collect();
        let mut writer = encoder.write_header().unwrap();
        writer.write_image_data(&pixels).unwrap();
        writer.finish().unwrap();
        let subject = Subject::from_mask(
            Identity::capture(&path).unwrap(),
            17,
            11,
            (0..187).map(|i| (i * 17 % 101) as f32 / 100.).collect(),
            &AtomicBool::new(false),
        )
        .unwrap();
        Self { root, subject }
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        assert!(
            self.root.is_absolute()
                && self.root.parent() == Some(std::env::temp_dir().as_path())
                && self
                    .root
                    .file_name()
                    .unwrap()
                    .to_string_lossy()
                    .starts_with("focusview-subject-test-")
        );
        let _ = fs::remove_dir_all(&self.root);
    }
}
fn strokes() -> [Stroke; 2] {
    [
        Stroke {
            mode: Mode::Protect,
            radius: 0.06,
            points: vec![Point { x: 0.2, y: 0.5 }, Point { x: 0.8, y: 0.5 }],
        },
        Stroke {
            mode: Mode::Remove,
            radius: 0.05,
            points: vec![Point { x: 0.5, y: 0.5 }],
        },
    ]
}
#[test]
fn exact_original_csharp_rgba_corrections_blur_composite_and_lanczos_preview() {
    let fixture = Fixture::new();
    let cancel = AtomicBool::new(false);
    let strokes = strokes();
    let hashes = [
        "a2bf4c3e42f62ea4e44541c83b752d23aff1613fab73b29942e99831fc9c46ab",
        "95e56091c9ed8b4e57eaf6b04f800f6fbfffb4a4b1c6e21d0fbbee48d8f9735d",
        "1b46297ef9434118b85c792bb2e548c385997df3b5c393d36d91f836d1794aa1",
        "72538e6326a314a1b180e46eb5be7597c80a07553079b36a6129bff8438f62cf",
        "94f09dee2601440b320df33e67bb4f9c703a8f39c9ab5caf17fbe8889a05101c",
        "f3b1a988204343476f3e15ba32c8d1a7b4dfbb053fa5c7509863fdfcdabf2223",
        "f09b85b2ab7b5c5544c37f97f16c2a22750cdb7d4a0b408016c607682a100500",
        "fefaaec0e058ca464fa1210fdefa7a883f29f07d38e7417781a2414d583f12a7",
        "1b9aaf4392667489d29eaaa18a6acedb5552b9a620b9260146f65d5e206ba032",
        "f54b502226fd6fcf67a7aa4015e55e61492b15b8e1793e6a684cd7f0e93b2f55",
        "7d5e0e1f4958ceaf74e746d219ae3e76a83d3e987f5ac2ede8cd9ffeb86fe0e3",
        "9f6ee498745fb867046994ec123049bb46acabea7eb06c5b684f6fd85f3641a6",
    ];
    let before = fixture.subject.values.clone();
    let mut index = 0;
    for cap in [None, Some(8)] {
        for corrected in [false, true] {
            for effect in [
                Effect::Remove,
                Effect::Blur { sigma: 6. },
                Effect::Replace([0x22, 0x44, 0x66, 255]),
            ] {
                let image = render(
                    &fixture.subject,
                    effect,
                    if corrected { &strokes } else { &[] },
                    cap,
                    &cancel,
                )
                .unwrap();
                assert_eq!(
                    [image.width, image.height],
                    if cap.is_some() { [8, 5] } else { [17, 11] }
                );
                assert_eq!(
                    format!("{:x}", Sha256::digest(&image.rgba)),
                    hashes[index],
                    "case {index}"
                );
                index += 1;
            }
        }
    }
    assert_eq!(fixture.subject.values, before);
}
#[test]
fn changed_bytes_with_restored_size_and_timestamp_are_refused_before_decode() {
    let fixture = Fixture::new();
    let source = PathBuf::from(&fixture.subject.source.path);
    let time = fs::metadata(&source).unwrap().modified().unwrap();
    let mut bytes = fs::read(&source).unwrap();
    bytes[20] ^= 1;
    fs::write(&source, &bytes).unwrap();
    fs::File::options()
        .write(true)
        .open(&source)
        .unwrap()
        .set_times(fs::FileTimes::new().set_modified(time))
        .unwrap();
    assert!(fixture.subject.source.current());
    let error = render(
        &fixture.subject,
        Effect::Remove,
        &[],
        None,
        &AtomicBool::new(false),
    )
    .err()
    .unwrap();
    assert!(error.contains("bytes changed"));
}
#[test]
fn png_copy_reopens_exactly_collision_and_source_refusals_preserve_bytes() {
    let fixture = Fixture::new();
    let cancel = AtomicBool::new(false);
    let source = fs::read(&fixture.subject.source.path).unwrap();
    let target = fixture.root.join("copy-山.png");
    let expected = render(&fixture.subject, Effect::Remove, &[], None, &cancel).unwrap();
    assert_eq!(
        export(&fixture.subject, Effect::Remove, &[], &target, &cancel).unwrap(),
        [17, 11]
    );
    let mut reader = png::Decoder::new(std::io::BufReader::new(fs::File::open(&target).unwrap()))
        .read_info()
        .unwrap();
    let mut bytes = vec![0; reader.output_buffer_size().unwrap()];
    let info = reader.next_frame(&mut bytes).unwrap();
    assert_eq!(&bytes[..info.buffer_size()], expected.rgba);
    let saved = fs::read(&target).unwrap();
    assert!(
        export(
            &fixture.subject,
            Effect::Replace([255; 4]),
            &[],
            &target,
            &cancel
        )
        .is_err()
    );
    assert_eq!(fs::read(&target).unwrap(), saved);
    assert!(
        export(
            &fixture.subject,
            Effect::Remove,
            &[],
            PathBuf::from(&fixture.subject.source.path).as_path(),
            &cancel
        )
        .is_err()
    );
    assert_eq!(fs::read(&fixture.subject.source.path).unwrap(), source);
    assert_eq!(fs::read_dir(&fixture.root).unwrap().count(), 2);
}
#[test]
fn cancelled_invalid_and_nan_requests_create_no_output() {
    let fixture = Fixture::new();
    let target = fixture.root.join("cancelled.png");
    let cancel = AtomicBool::new(true);
    assert!(export(&fixture.subject, Effect::Remove, &[], &target, &cancel).is_err());
    assert!(!target.exists());
    let active = AtomicBool::new(false);
    assert!(
        render(
            &fixture.subject,
            Effect::Blur { sigma: f64::NAN },
            &[],
            None,
            &active
        )
        .is_err()
    );
    assert!(render(&fixture.subject, Effect::Remove, &[], Some(1601), &active).is_err());
    assert!(
        export(
            &fixture.subject,
            Effect::Remove,
            &[],
            &fixture.root.join("bad.jpg"),
            &active
        )
        .is_err()
    );
    assert_eq!(fs::read_dir(&fixture.root).unwrap().count(), 1);
}

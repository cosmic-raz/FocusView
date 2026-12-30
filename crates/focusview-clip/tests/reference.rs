//! Independent C# PrepareImage / EncodeImageAsync fixtures, never owner media.
use focusview_analysis::Identity;
use focusview_clip::{Encoder, prepare_file};
use sha2::{Digest, Sha256};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, AtomicUsize, Ordering},
};
#[derive(serde::Deserialize)]
struct Case {
    name: String,
    encoded_hex: String,
    source_sha256: String,
    tensor_sha256: String,
    embedding_sha256: String,
    quantized: Vec<i8>,
}
#[derive(serde::Deserialize)]
struct Oracle {
    cases: Vec<Case>,
}
fn cases() -> Vec<Case> {
    serde_json::from_str::<Oracle>(include_str!("data/csharp-images.json"))
        .unwrap()
        .cases
}
fn sha(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
static NONCE: AtomicUsize = AtomicUsize::new(0);
struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!(
            "focusview-clip-test-{}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            NONCE.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        Self(root)
    }
    fn put(&self, case: &Case) -> Identity {
        assert_eq!(
            Path::new(&case.name).file_name().unwrap(),
            case.name.as_str()
        );
        let bytes: Vec<u8> = case
            .encoded_hex
            .as_bytes()
            .as_chunks::<2>()
            .0
            .iter()
            .map(|b| u8::from_str_radix(std::str::from_utf8(b).unwrap(), 16).unwrap())
            .collect();
        assert_eq!(sha(&bytes), case.source_sha256);
        self.bytes(&case.name, &bytes)
    }
    fn bytes(&self, name: &str, bytes: &[u8]) -> Identity {
        let path = self.0.join(name);
        fs::write(&path, bytes).unwrap();
        Identity::capture(&path).unwrap()
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        assert_eq!(self.0.parent(), Some(std::env::temp_dir().as_path()));
        assert!(
            self.0
                .file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("focusview-clip-test-")
        );
        let _ = fs::remove_dir_all(&self.0);
    }
}
#[test]
fn original_csharp_27_image_tensors_are_bit_identical_and_sources_preserved() {
    let fixture = Fixture::new();
    let cancel = AtomicBool::new(false);
    let cases = cases();
    assert_eq!(cases.len(), 27);
    for case in cases {
        let id = fixture.put(&case);
        let values = prepare_file(&id, &cancel).unwrap();
        assert_eq!(values.len(), 3 * 224 * 224);
        assert!(values.iter().all(|v| v.is_finite()));
        let bytes: Vec<_> = values.into_iter().flat_map(f32::to_le_bytes).collect();
        assert_eq!(sha(&bytes), case.tensor_sha256, "{}", case.name);
        assert_eq!(sha(&fs::read(id.path).unwrap()), case.source_sha256);
    }
}
#[test]
fn invalid_cancelled_and_oversized_inputs_fail_without_model_activation() {
    let fixture = Fixture::new();
    let models = fixture.0.join("absent-models");
    let runtime = fixture.0.join("absent-runtime");
    let mut encoder = Encoder::new(models.clone(), runtime.clone());
    let cancel = AtomicBool::new(true);
    let cases = cases();
    let id = fixture.put(&cases[0]);
    assert!(encoder.encode_image(&id, &cancel).is_err());
    assert!(encoder.encode_text("cancelled", &cancel).is_err());
    encoder.unload();
    assert!(!models.exists() && !runtime.exists());
    let cancel = AtomicBool::new(false);
    assert!(encoder.encode_text(&"x".repeat(4097), &cancel).is_err());
    assert!(!models.exists() && !runtime.exists());
    let bad = fixture.bytes("broken.jpg", b"\xff\xd8\xff\xdb\x00\x01");
    assert!(prepare_file(&bad, &cancel).is_err());
    assert_eq!(fs::read(bad.path).unwrap(), b"\xff\xd8\xff\xdb\x00\x01");
    let gray = cases.iter().find(|c| c.name == "gray.jpg").unwrap();
    let good = fixture.put(gray);
    let mut bytes = fs::read(good.path).unwrap();
    let at = bytes.windows(2).position(|b| b == [0xff, 0xc0]).unwrap();
    bytes[at + 5..at + 9].copy_from_slice(&[0x75, 0x30, 0x75, 0x30]);
    let bomb = fixture.bytes("oversized.jpg", &bytes);
    let error = prepare_file(&bomb, &cancel).unwrap_err();
    assert!(error.contains("megapixel budget"), "{error}");
    assert_eq!(fs::read(bomb.path).unwrap(), bytes);
    let gone = fixture.put(&cases[0]);
    fs::remove_file(&gone.path).unwrap();
    assert!(prepare_file(&gone, &cancel).is_err());
}
#[test]
#[ignore = "Requires explicit private FOCUSVIEW_CLIP_MODEL_DIR and FOCUSVIEW_ONNX_RUNTIME_DIR; real CPU inference"]
fn original_csharp_image_and_text_vectors_match_and_unload_releases_files() {
    let models = PathBuf::from(
        std::env::var_os("FOCUSVIEW_CLIP_MODEL_DIR").expect("Explicit private CLIP directory"),
    );
    let runtime = PathBuf::from(
        std::env::var_os("FOCUSVIEW_ONNX_RUNTIME_DIR").expect("Explicit private runtime directory"),
    );
    let fixture = Fixture::new();
    let mut encoder = Encoder::new(models.clone(), runtime.clone());
    let cancel = AtomicBool::new(false);
    let cases = cases();
    for case in &cases {
        let id = fixture.put(case);
        let embedding = encoder.encode_image(&id, &cancel).unwrap();
        let bytes: Vec<_> = embedding.into_iter().flat_map(f32::to_le_bytes).collect();
        assert_eq!(sha(&bytes), case.embedding_sha256, "{}", case.name);
        assert_eq!(
            focusview_semantic::quantize(&embedding).unwrap().as_slice(),
            case.quantized,
            "{}",
            case.name
        );
        assert_eq!(sha(&fs::read(id.path).unwrap()), case.source_sha256);
    }
    let text: serde_json::Value =
        serde_json::from_str(include_str!("data/csharp-text.json")).unwrap();
    assert_eq!(text["results"].as_array().unwrap().len(), 20);
    for case in text["results"].as_array().unwrap() {
        let actual = encoder
            .encode_text(case["query"].as_str().unwrap(), &cancel)
            .unwrap();
        let raw: Vec<_> = actual.into_iter().flat_map(f32::to_le_bytes).collect();
        assert_eq!(sha(&raw), case["embedding_sha256"].as_str().unwrap());
        let quantized: Vec<i8> = serde_json::from_value(case["quantized"].clone()).unwrap();
        assert_eq!(
            focusview_semantic::quantize(&actual).unwrap().as_slice(),
            quantized
        );
    }
    assert!(focusview_models::Writer::open(models.clone()).is_err());
    assert!(focusview_models::Writer::open(runtime.clone()).is_err());
    encoder.unload();
    assert!(focusview_models::Writer::open(models.clone()).is_ok());
    assert!(focusview_models::Writer::open(runtime.clone()).is_ok());
    let id = fixture.put(&cases[0]);
    let again = encoder.encode_image(&id, &cancel).unwrap();
    assert_eq!(
        sha(&again
            .into_iter()
            .flat_map(f32::to_le_bytes)
            .collect::<Vec<_>>()),
        cases[0].embedding_sha256
    );
    encoder.unload();
    assert!(focusview_models::Writer::open(models).is_ok());
    assert!(focusview_models::Writer::open(runtime).is_ok());
}

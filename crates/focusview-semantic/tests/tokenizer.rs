use std::{path::PathBuf, sync::atomic::AtomicBool};
#[test]
#[ignore = "Requires an explicit private FOCUSVIEW_CLIP_MODEL_DIR containing the SHA256-pinned tokenizer assets"]
fn original_csharp_all_77_token_ids_match() {
    #[derive(serde::Deserialize)]
    struct Case {
        query: String,
        tokens: Vec<i64>,
    }
    #[derive(serde::Deserialize)]
    struct Oracle {
        results: Vec<Case>,
    }
    let root = PathBuf::from(
        std::env::var_os("FOCUSVIEW_CLIP_MODEL_DIR")
            .expect("Set an explicit private model directory"),
    );
    let reader = focusview_models::Reader::open(root).unwrap();
    let cancel = AtomicBool::new(false);
    let vocabulary = reader
        .verified_path(&focusview_models::CLIP[3].pin().unwrap(), &cancel)
        .unwrap();
    let merges = reader
        .verified_path(&focusview_models::CLIP[2].pin().unwrap(), &cancel)
        .unwrap();
    let mut tokenizer = focusview_semantic::Tokenizer::from_bytes(
        &std::fs::read(vocabulary).unwrap(),
        &std::fs::read(merges).unwrap(),
    )
    .unwrap();
    let oracle: Oracle = serde_json::from_str(include_str!("data/csharp-tokenizer.json")).unwrap();
    for (index, case) in oracle.results.iter().enumerate() {
        assert_eq!(
            tokenizer.tokenize(&case.query, &cancel).unwrap().as_slice(),
            case.tokens,
            "case {index}"
        );
    }
}

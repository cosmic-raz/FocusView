use focusview_cloud::{
    chat::{ImagePayload, ToolCall},
    images, matrix, models, *,
};
use serde_json::{Value, json};
#[test]
fn image_request_matrix_has_real_private_protocols_and_rejects_unsupported_editing() {
    for provider in PROVIDERS {
        let mut request = images::Request {
            provider,
            model: provider
                .profile()
                .image_model
                .unwrap_or("unsupported")
                .into(),
            prompt: "Original synthetic scene".into(),
            source: None,
        };
        if !provider.profile().generation {
            assert_eq!(images::build(&request).err(), Some(Error::Unsupported));
            continue;
        }
        let wire = images::build(&request).unwrap();
        assert_eq!(wire.attachment_bytes(), 0);
        assert_eq!(wire.operation(), Operation::Images);
        let body: Value = serde_json::from_slice(wire.body()).unwrap();
        assert_eq!(body["model"], request.model);
        if provider == Provider::MiniMax {
            assert_eq!(body["response_format"], "base64");
            assert!(body.get("input_references").is_none());
        }
        request.source = Some(ImagePayload::new("image/jpeg", b"synthetic-encoded-input").unwrap());
        if provider == Provider::MiniMax {
            assert_eq!(images::build(&request).err(), Some(Error::Unsupported));
            continue;
        }
        let one = images::build(&request).unwrap();
        let two = images::build(&request).unwrap();
        assert_eq!(one.body(), two.body());
        assert!(one.attachment_bytes() > 0);
        assert!(Review::new(&one).approve(false).is_err());
        if provider == Provider::OpenAI {
            assert!(one.url().ends_with("/images/edits"));
            assert!(
                one.content_type()
                    .starts_with("multipart/form-data; boundary=")
            );
            let body = String::from_utf8_lossy(one.body());
            assert!(body.contains("name=\"image[]\""));
            assert!(body.contains("synthetic-encoded-input"));
        }
    }
}
#[test]
fn image_response_variants_are_bounded_and_never_fetch_remote_urls() {
    let cases = [
        (
            Provider::OpenAI,
            json!({"data":[{"b64_json":"AQID","media_type":"image/png"}]}),
        ),
        (Provider::OpenRouter, json!({"data":[{"b64_json":"AQID"}]})),
        (
            Provider::Gemini,
            json!({"output_image":{"data":"AQID","mime_type":"image/png"}}),
        ),
        (
            Provider::Gemini,
            json!({"steps":[{"type":"model_output","output":{"nested":[{"type":"image","data":"AQID","mime_type":"image/png"}]}}]}),
        ),
        (
            Provider::MiniMax,
            json!({"data":{"image_base64":["AQID"]},"base_resp":{"status_code":0}}),
        ),
    ];
    for (provider, value) in cases {
        let output = images::parse(provider, &value.to_string().into_bytes()).unwrap();
        assert_eq!(output.mime, "image/png");
        assert_eq!(output.bytes(), [1, 2, 3]);
    }
    for value in [
        json!({"data":[{"url":"https://example.invalid/no-fetch"}]}),
        json!({"data":[{"b64_json":"invalid!"}]}),
        json!({"data":[{"b64_json":"AQID","media_type":"text/html"}]}),
    ] {
        assert!(images::parse(Provider::OpenAI, &value.to_string().into_bytes()).is_err());
    }
    assert!(
        images::parse(
            Provider::MiniMax,
            br#"{"base_resp":{"status_code":1001},"data":{"image_base64":"AQID"}}"#
        )
        .is_err()
    );
}
#[test]
fn model_catalog_filters_families_modalities_and_case_duplicates() {
    let cases = [
        (
            Provider::OpenAI,
            json!({"data":[{"id":"gpt-5"},{"id":"GPT-5"},{"id":"gpt-image-2"},{"id":"gpt-audio"},{"id":"o3"},{"id":"embedding"}]}),
            vec!["gpt-5", "o3"],
        ),
        (
            Provider::Gemini,
            json!({"models":[{"name":"models/gemini-test","supportedGenerationMethods":["generateContent"]},{"name":"models/embed","supportedGenerationMethods":["embedContent"]}]}),
            vec!["gemini-test"],
        ),
        (
            Provider::Claude,
            json!({"data":[{"id":"claude-test"},{"id":"other"}]}),
            vec!["claude-test"],
        ),
        (
            Provider::OpenRouter,
            json!({"data":[{"id":"text-model","architecture":{"output_modalities":["text"]}},{"id":"image-model","architecture":{"output_modalities":["image"]}},{"id":"legacy"}]}),
            vec!["legacy", "text-model"],
        ),
        (
            Provider::MiniMax,
            json!({"data":[{"id":"MiniMax-M2.5"},{"id":"M2-test"},{"id":"legacy-text"},{"id":"image-01"}]}),
            vec!["legacy-text", "M2-test", "MiniMax-M2.5"],
        ),
    ];
    for (provider, value, expected) in cases {
        assert_eq!(
            models::parse(provider, &value.to_string().into_bytes()).unwrap(),
            expected
        );
        let wire = models::build(provider);
        assert_eq!(wire.method(), "GET");
        assert!(wire.body().is_empty());
        assert_eq!(wire.operation(), Operation::Models);
    }
}
#[test]
fn matrix_is_exactly_one_4k_generation_with_no_local_reference_or_auth_discovery() {
    for aspect in matrix::ASPECTS {
        let request = matrix::Request {
            prompt: "Synthetic scene".into(),
            aspect: aspect.into(),
            id: [0xab; 16],
        };
        let wire = matrix::build(&request).unwrap();
        assert_eq!(wire.operation(), Operation::MatrixGenerate);
        assert_eq!(wire.attachment_bytes(), 0);
        let body: Value = serde_json::from_slice(wire.body()).unwrap();
        assert_eq!(body["requests"].as_array().unwrap().len(), 1);
        assert_eq!(body["requests"][0]["resolution"], "4K");
        assert_eq!(body["requests"][0]["aspect_ratio"], aspect);
        assert_eq!(
            body["requests"][0]["output_file"],
            "focusview-matrix-abababababababababababababababab.png"
        );
        assert!(body["requests"][0].get("reference_image").is_none());
    }
    let good = ToolCall {
        id: "call1".into(),
        name: matrix::TOOL_NAME.into(),
        arguments: json!({"prompt":"Synthetic scene","aspect_ratio":"1:1"}),
    };
    assert!(matrix::Request::from_tool(&good, [0; 16]).is_ok());
    let mut bad = good.clone();
    bad.arguments["extra"] = json!(true);
    assert!(matrix::Request::from_tool(&bad, [0; 16]).is_err());
    bad = good.clone();
    bad.name = "unknown_tool".into();
    assert!(matrix::Request::from_tool(&bad, [0; 16]).is_err());
    bad = good;
    bad.arguments["aspect_ratio"] = json!("100:1");
    assert!(matrix::Request::from_tool(&bad, [0; 16]).is_err());
}
#[test]
fn matrix_download_is_a_separate_approved_get_without_upload_or_redirect_url_tricks() {
    let download=matrix::parse(br#"{"data":{"success_items":[{"output_url":"http://insecure.invalid/a.png"},{"output_url":"https://cdn.example.invalid/image.png?signature=test"}]}}"#).unwrap();
    assert!(download.url().starts_with("https://cdn.example.invalid/"));
    let wire = download.wire();
    assert_eq!(wire.operation(), Operation::GeneratedDownload);
    assert_eq!(wire.method(), "GET");
    assert!(wire.body().is_empty());
    for value in [
        "http://example.invalid/a.png",
        "https://user:pass@example.invalid/a.png",
        "file:///C:/owner.png",
        "https://example.invalid/a.png#fragment",
    ] {
        assert!(matrix::safe_download(value).is_err());
    }
    assert!(matrix::parse(br#"{"success_items":[]}"#).is_err());
}

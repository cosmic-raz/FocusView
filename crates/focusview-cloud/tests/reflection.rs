use base64::{Engine, engine::general_purpose::STANDARD};
use focusview_cloud::{chat, images, matrix, models, *};
use serde_json::{Value, json};

struct Reply(Vec<u8>);
impl Transport for Reply {
    fn send(
        &mut self,
        _: &WireRequest,
        _: &Secret,
        cancel: &Cancellation,
        receive: &mut dyn FnMut(&[u8]) -> Result<()>,
    ) -> Result<u16> {
        for chunk in self.0.chunks(7) {
            check(cancel)?;
            receive(chunk)?;
        }
        Ok(200)
    }
}
fn transport(value: Value) -> Reply {
    Reply(serde_json::to_vec(&value).unwrap())
}
#[test]
fn literal_search_handles_overlapping_and_utf8_patterns() {
    for key in ["ababaca", "aaaaab", "key-秘密", "x"] {
        let secret = Secret::new(key).unwrap();
        for prefix in ["", "ababababab", "aaaaaaa", "秘密"] {
            let bytes = format!("{prefix}{key}suffix");
            assert!(secret.appears_in(bytes.as_bytes()));
        }
        assert!(!secret.appears_in(b"nothing matches here"));
    }
}
#[test]
fn reflected_credentials_cannot_enter_tool_arguments_ids_or_signed_continuations() {
    let secret = Secret::new("private-reflection-key").unwrap();
    let request = chat::Request::text(Provider::OpenAI, "gpt-5".into(), "Hello".into());
    let cases = [
        json!({"id":secret.expose(),"output_text":"Safe text"}),
        json!({"id":"r1","output":[{"type":"function_call","call_id":"call1","name":"viewer_fit","arguments":json!({"nested":[{"value":secret.expose()}]}).to_string()}]}),
        json!({"id":"r1","output":[{"type":"function_call","call_id":secret.expose(),"name":"viewer_fit","arguments":"{}"}]}),
    ];
    for value in cases {
        let grant = Review::new(&chat::build(&request, false).unwrap())
            .approve(false)
            .unwrap();
        assert_eq!(
            chat::send(
                &request,
                false,
                grant,
                &secret,
                &mut transport(value),
                &Cancellation::default(),
                &mut |_| {}
            )
            .unwrap_err(),
            Error::InvalidResponse
        );
    }
    let request = chat::Request::text(Provider::Claude, "claude-test".into(), "Hello".into());
    let value = json!({"id":"r1","content":[{"type":"thinking","signature":secret.expose()},{"type":"tool_use","id":"c1","name":"viewer_fit","input":{}}]});
    let grant = Review::new(&chat::build(&request, false).unwrap())
        .approve(false)
        .unwrap();
    assert_eq!(
        chat::send(
            &request,
            false,
            grant,
            &secret,
            &mut transport(value),
            &Cancellation::default(),
            &mut |_| {}
        )
        .unwrap_err(),
        Error::InvalidResponse
    );
}
#[test]
fn model_and_decoded_image_results_cannot_persist_reflected_credentials() {
    let secret = Secret::new("private-reflection-key").unwrap();
    let provider = Provider::OpenAI;
    let grant = Review::new(&models::build(provider))
        .approve(false)
        .unwrap();
    let value = json!({"data":[{"id":format!("gpt-{}",secret.expose())}]});
    assert_eq!(
        models::send(
            provider,
            grant,
            &secret,
            &mut transport(value),
            &Cancellation::default()
        )
        .unwrap_err(),
        Error::InvalidResponse
    );
    let request = images::Request {
        provider,
        model: "gpt-image-2".into(),
        prompt: "Synthetic scene".into(),
        source: None,
    };
    let grant = Review::new(&images::build(&request).unwrap())
        .approve(false)
        .unwrap();
    let value =
        json!({"data":[{"b64_json":STANDARD.encode(format!("image{}trailer",secret.expose()))}]});
    assert_eq!(
        images::send(
            &request,
            grant,
            &secret,
            &mut transport(value),
            &Cancellation::default()
        )
        .err(),
        Some(Error::InvalidResponse)
    );
}
#[test]
fn matrix_url_cannot_forward_literal_or_nested_percent_encoded_credentials() {
    let secret = Secret::new("private-reflection-key").unwrap();
    let request = matrix::Request {
        prompt: "Synthetic scene".into(),
        aspect: "1:1".into(),
        id: [0; 16],
    };
    let mut encoded = secret.expose().to_owned();
    for depth in 0..20 {
        let grant = Review::new(&matrix::build(&request).unwrap())
            .approve(false)
            .unwrap();
        let value = json!({"success_items":[{"output_url":format!("https://cdn.example.invalid/a.png?token={encoded}")}]});
        assert_eq!(
            matrix::send(
                &request,
                grant,
                &secret,
                &mut transport(value),
                &Cancellation::default()
            )
            .err(),
            Some(Error::InvalidResponse),
            "depth {depth}"
        );
        encoded = encoded.bytes().map(|b| format!("%{b:02X}")).collect();
        if encoded.len() > 12000 {
            break;
        }
    }
    let grant = Review::new(&matrix::build(&request).unwrap())
        .approve(false)
        .unwrap();
    let value = json!({"success_items":[{"output_url":"https://cdn.example.invalid/a.png?signature=safe%2520value"}]});
    assert!(
        matrix::send(
            &request,
            grant,
            &secret,
            &mut transport(value),
            &Cancellation::default()
        )
        .is_ok()
    );
}

use focusview_cloud::{chat::*, *};
use serde_json::{Value, json};

fn request(provider: Provider) -> Request {
    Request::text(provider, provider.profile().model.into(), "Hello".into())
}
fn tool() -> Tool {
    Tool {
        name: "viewer_fit".into(),
        description: "Fit current image".into(),
        parameters: json!({"type":"object","properties":{},"required":[],"additionalProperties":false}),
    }
}
fn response(provider: Provider) -> Value {
    match provider {
        Provider::OpenAI => {
            json!({"id":"r1","output_text":"Hello","output":[{"type":"message","content":[{"type":"output_text","text":"Hello"}]}]})
        }
        Provider::Gemini => {
            json!({"responseId":"r1","candidates":[{"content":{"role":"model","parts":[{"thought":true,"text":"private reasoning"},{"text":"Hello"}]}}]})
        }
        Provider::Claude => {
            json!({"id":"r1","content":[{"type":"thinking","thinking":"private reasoning"},{"type":"text","text":"Hello"}]})
        }
        _ => json!({"id":"r1","choices":[{"message":{"role":"assistant","content":"Hello"}}]}),
    }
}
#[test]
fn five_provider_requests_and_replies_match_their_protocol_families() {
    for provider in PROVIDERS {
        let r = request(provider);
        let wire = build(&r, false).unwrap();
        assert_eq!(wire.provider(), provider);
        if provider.is_cli() {
            assert!(wire.url().starts_with("local-cli://"));
        } else if provider.is_local_http() {
            assert!(wire.url().starts_with("http://127.0.0.1:"));
        } else {
            assert!(wire.url().starts_with("https://"));
        }
        assert_eq!(wire.attachment_bytes(), 0);
        assert!(!wire.streaming());
        let body: Value = serde_json::from_slice(wire.body()).unwrap();
        match provider {
            Provider::OpenAI => {
                assert_eq!(body["input"][0]["content"], "Hello");
                assert_eq!(body["max_output_tokens"], 1800);
            }
            Provider::Gemini => {
                assert_eq!(body["contents"][0]["parts"][0]["text"], "Hello");
                assert_eq!(body["generationConfig"]["maxOutputTokens"], 1800);
            }
            Provider::Claude => assert_eq!(body["messages"][0]["content"][0]["text"], "Hello"),
            Provider::OpenRouter | Provider::MiniMax | Provider::Ollama => {
                assert_eq!(body["messages"][1]["content"], "Hello");
                assert_eq!(body["stream"], false);
            }
            Provider::CodexCli | Provider::AntigravityCli => {
                assert_eq!(body["messages"][0]["content"], "Hello");
                continue;
            }
        }
        let reply = parse(&r, &serde_json::to_vec(&response(provider)).unwrap()).unwrap();
        assert_eq!(reply.text, "Hello");
        assert_eq!(reply.response_id.as_deref(), Some("r1"));
        assert!(reply.calls.is_empty());
    }
}
#[test]
fn model_path_is_escaped_and_keys_never_appear_in_protocol_payload() {
    let mut r = request(Provider::Gemini);
    r.model = "model/name?query#fragment".into();
    let wire = build(&r, true).unwrap();
    assert!(
        wire.url()
            .contains("model%2Fname%3Fquery%23fragment:streamGenerateContent?alt=sse")
    );
    let secret = Secret::new("synthetic-test-key").unwrap();
    assert!(!String::from_utf8_lossy(wire.body()).contains(secret.expose()));
    assert!(!format!("{secret:?}").contains(secret.expose()));
    for invalid in ["", "  ", "key\r\nAuthorization: second"] {
        assert!(Secret::new(invalid).is_err());
    }
}
#[test]
fn image_attachments_require_exact_request_approval_and_supported_provider() {
    for provider in PROVIDERS {
        if provider.is_cli() {
            continue;
        }
        let mut r = request(provider);
        r.messages.insert(
            0,
            Message {
                role: Role::User,
                content: "Earlier".into(),
            },
        );
        r.image = Some(ImagePayload::new("image/png", b"synthetic-not-a-photo").unwrap());
        if provider == Provider::MiniMax {
            assert_eq!(build(&r, false).err(), Some(Error::Unsupported));
            continue;
        }
        let wire = build(&r, false).unwrap();
        assert_eq!(wire.attachment_bytes(), 21);
        let body = String::from_utf8_lossy(wire.body());
        if !provider.is_cli() {
            assert_eq!(body.matches("c3ludGhldGljLW5vdC1hLXBob3Rv").count(), 1);
        }
        assert_eq!(
            Review::new(&wire).approve(false).err().map(|_| ()),
            Some(())
        );
        assert!(Review::new(&wire).approve(true).is_ok());
        r.messages.push(Message {
            role: Role::Assistant,
            content: "Reply".into(),
        });
        assert_eq!(build(&r, false).err(), Some(Error::Unsupported));
    }
}
#[test]
fn tools_preserve_exact_provider_continuation_and_signed_blocks() {
    for provider in PROVIDERS {
        if provider.is_cli() {
            continue;
        }
        let mut r = request(provider);
        r.tools.push(tool());
        assert!(build(&r, false).is_ok());
        assert_eq!(build(&r, true).err(), Some(Error::Unsupported));
        let root = match provider {
            Provider::OpenAI => {
                json!({"id":"r1","output":[{"type":"function_call","call_id":"call1","name":"viewer_fit","arguments":"{}"}]})
            }
            Provider::Gemini => {
                json!({"candidates":[{"content":{"role":"model","parts":[{"thoughtSignature":"signed-opaque","functionCall":{"id":"call1","name":"viewer_fit","args":{}}}]}}]})
            }
            Provider::Claude => {
                json!({"id":"r1","content":[{"type":"thinking","thinking":"opaque","signature":"signed-opaque"},{"type":"tool_use","id":"call1","name":"viewer_fit","input":{}}]})
            }
            _ => {
                json!({"id":"r1","choices":[{"message":{"role":"assistant","content":null,"reasoning_details":[{"signature":"signed-opaque"}],"tool_calls":[{"id":"call1","type":"function","function":{"name":"viewer_fit","arguments":"{}"}}]}}]})
            }
        };
        let reply = parse(&r, &serde_json::to_vec(&root).unwrap()).unwrap();
        assert_eq!(
            reply.calls,
            vec![ToolCall {
                id: "call1".into(),
                name: "viewer_fit".into(),
                arguments: json!({})
            }]
        );
        r.previous_response = reply.response_id;
        r.continuation = reply.continuation;
        r.outputs = vec![ToolOutput {
            id: "call1".into(),
            name: "viewer_fit".into(),
            output: json!({"ok":true}),
        }];
        let wire = build(&r, false).unwrap();
        let body = String::from_utf8_lossy(wire.body());
        if provider == Provider::Claude {
            let parsed_body: Value = serde_json::from_slice(wire.body()).unwrap();
            assert!(
                parsed_body["tools"][0].get("strict").is_none(),
                "Anthropic 2023-06-01 tool schema must not include strict:true"
            );
        }
        assert!(body.contains("call1"));
        assert!(body.contains("ok"));
        if provider != Provider::OpenAI {
            assert!(body.contains("signed-opaque"));
        }
    }
}
struct Fake {
    calls: usize,
    status: u16,
    bytes: Vec<u8>,
    chunk: usize,
}
impl Transport for Fake {
    fn send(
        &mut self,
        _: &WireRequest,
        _: &Secret,
        cancel: &Cancellation,
        receive: &mut dyn FnMut(&[u8]) -> Result<()>,
    ) -> Result<u16> {
        self.calls += 1;
        if (200..300).contains(&self.status) {
            for chunk in self.bytes.chunks(self.chunk) {
                check(cancel)?;
                receive(chunk)?;
            }
        }
        Ok(self.status)
    }
}
#[test]
fn changed_request_or_cancelled_intent_never_reaches_transport() {
    for provider in PROVIDERS {
        if provider.is_cli() {
            continue;
        }
        let mut r = request(provider);
        let wire = build(&r, false).unwrap();
        let grant = Review::new(&wire).approve(false).unwrap();
        r.messages[0].content = "Changed after review".into();
        let mut fake = Fake {
            calls: 0,
            status: 200,
            bytes: vec![],
            chunk: 1,
        };
        assert_eq!(
            send(
                &r,
                false,
                grant,
                &Secret::new("test-key").unwrap(),
                &mut fake,
                &Cancellation::default(),
                &mut |_| {}
            )
            .unwrap_err(),
            Error::ConsentMismatch
        );
        assert_eq!(fake.calls, 0);
        let grant = Review::new(&build(&r, false).unwrap())
            .approve(false)
            .unwrap();
        let cancel = Cancellation::default();
        cancel.cancel();
        assert_eq!(
            send(
                &r,
                false,
                grant,
                &Secret::new("test-key").unwrap(),
                &mut fake,
                &cancel,
                &mut |_| {}
            )
            .unwrap_err(),
            Error::Cancelled
        );
        assert_eq!(fake.calls, 0);
    }
}
#[test]
fn bounded_complete_response_and_provider_errors_contain_no_raw_body() {
    let r = request(Provider::OpenAI);
    let secret = Secret::new("test-key-sensitive").unwrap();
    let mut fake = Fake {
        calls: 0,
        status: 401,
        bytes: b"test-key-sensitive".to_vec(),
        chunk: 1,
    };
    let grant = Review::new(&build(&r, false).unwrap())
        .approve(false)
        .unwrap();
    let error = send(
        &r,
        false,
        grant,
        &secret,
        &mut fake,
        &Cancellation::default(),
        &mut |_| {},
    )
    .unwrap_err();
    assert_eq!(error, Error::Provider(401));
    assert!(!error.to_string().contains(secret.expose()));
    fake.status = 200;
    fake.bytes = vec![b' '; RESPONSE_LIMIT + 1];
    fake.chunk = 65536;
    let grant = Review::new(&build(&r, false).unwrap())
        .approve(false)
        .unwrap();
    assert_eq!(
        send(
            &r,
            false,
            grant,
            &secret,
            &mut fake,
            &Cancellation::default(),
            &mut |_| {}
        )
        .unwrap_err(),
        Error::Limit
    );
    assert!(
        parse(
            &r,
            br#"{"output":[{"type":"function_call","name":"viewer_fit","arguments":"not-json"}]}"#
        )
        .is_err()
    );
}
#[test]
fn malformed_or_excessive_inputs_fail_before_preparation() {
    let mut r = request(Provider::OpenAI);
    r.max_tokens = 4097;
    assert!(build(&r, false).is_err());
    r.max_tokens = 1800;
    r.messages[0].content = "x".repeat(32001);
    assert!(build(&r, false).is_err());
    r.messages[0].content = "Hello".into();
    r.tools = vec![tool(); 9];
    assert!(build(&r, false).is_err());
    assert!(ImagePayload::new("text/plain", b"test").is_err());
    assert!(ImagePayload::new("image/png", &[]).is_err());
    r.tools = vec![];
    r.outputs = vec![ToolOutput {
        id: "call1".into(),
        name: "viewer_fit".into(),
        output: json!({}),
    }];
    assert!(build(&r, false).is_err());
}
pub fn stream_fixture(provider: Provider, text: &str) -> String {
    match provider {
        Provider::OpenAI => format!(
            "data: {}\n\ndata: {}\n\n",
            json!({"type":"response.output_text.delta","delta":text}),
            json!({"type":"response.completed","response":{"id":"r1","output_text":text}})
        ),
        Provider::Gemini => format!(
            "data: {}\n\n",
            json!({"responseId":"r1","candidates":[{"content":{"parts":[{"thought":true,"text":"hidden"},{"text":text}]},"finishReason":"STOP"}]})
        ),
        Provider::Claude => format!(
            "data: {}\n\ndata: {}\n\ndata: {}\n\n",
            json!({"type":"message_start","message":{"id":"r1"}}),
            json!({"type":"content_block_delta","delta":{"type":"text_delta","text":text}}),
            json!({"type":"message_stop"})
        ),
        _ => format!(
            "data: {}\n\ndata: [DONE]\n\n",
            json!({"id":"r1","choices":[{"delta":{"content":text},"finish_reason":"stop"}]})
        ),
    }
}
#[test]
fn five_streams_accept_every_byte_boundary_and_preserve_unicode() {
    for provider in PROVIDERS {
        if provider.is_cli() {
            continue;
        }
        let fixture = format!(
            "\u{feff}: keepalive\r\n{}",
            stream_fixture(provider, "Hello বাংলা 🦀")
        );
        for size in [1, 2, 3, 7, 17, 65536] {
            let mut decoder = focusview_cloud::stream::Stream::new(provider);
            for chunk in fixture.as_bytes().chunks(size) {
                decoder.feed(chunk).unwrap();
            }
            let reply = decoder.finish().unwrap();
            assert_eq!(reply.text, "Hello বাংলা 🦀");
            assert!(!reply.text.contains("hidden"));
        }
    }
}
#[test]
fn streaming_redacts_credentials_split_across_provider_events() {
    let provider = Provider::OpenRouter;
    let r = request(provider);
    let key = "private-test-token";
    let mut bytes = String::new();
    for c in format!("Result: {key} done").chars() {
        bytes.push_str(&format!(
            "data: {}\n\n",
            json!({"choices":[{"delta":{"content":c.to_string()}}]})
        ));
    }
    bytes.push_str("data: [DONE]\n\n");
    let mut fake = Fake {
        calls: 0,
        status: 200,
        bytes: bytes.into_bytes(),
        chunk: 1,
    };
    let mut progress = String::new();
    let grant = Review::new(&build(&r, true).unwrap())
        .approve(false)
        .unwrap();
    let reply = send(
        &r,
        true,
        grant,
        &Secret::new(key).unwrap(),
        &mut fake,
        &Cancellation::default(),
        &mut |delta| progress.push_str(delta),
    )
    .unwrap();
    assert_eq!(progress, "Result: [REDACTED] done");
    assert_eq!(reply.text, progress);
}
#[test]
fn truncated_stream_errors_and_unexpected_tool_streams_are_refused() {
    for provider in PROVIDERS {
        if provider.is_cli() {
            continue;
        }
        let mut decoder = focusview_cloud::stream::Stream::new(provider);
        assert!(
            decoder
                .feed(b"event: error\ndata: {\"error\":\"synthetic secret\"}\n\n")
                .is_err()
        );
    }
    let mut decoder = focusview_cloud::stream::Stream::new(Provider::OpenRouter);
    decoder
        .feed(b"data: {\"choices\":[{\"delta\":{\"content\":\"partial\"}}]}\n\n")
        .unwrap();
    assert_eq!(decoder.finish().unwrap_err(), Error::InvalidResponse);
    let mut decoder = focusview_cloud::stream::Stream::new(Provider::Claude);
    assert_eq!(decoder.feed(b"data: {\"type\":\"content_block_start\",\"content_block\":{\"type\":\"tool_use\"}}\n\n").unwrap_err(),Error::Unsupported);
}
#[test]
fn access_mode_and_image_intent_do_not_grant_network_permission() {
    assert_eq!(AccessMode::parse(" FULLACCESS "), AccessMode::FullAccess);
    assert!(!AccessMode::FullAccess.requires_image_approval());
    assert_eq!(AccessMode::parse("invalid"), AccessMode::AskForApproval);
    assert!(AccessMode::AskForApproval.requires_image_approval());
    for prompt in [
        "Describe this image",
        "CURRENT PHOTO details",
        "the picture in the viewport",
        "image on screen",
    ] {
        assert!(requests_current_image(prompt));
    }
    for prompt in ["", "Hello", "draw an image", "explain photography"] {
        assert!(!requests_current_image(prompt));
    }
}

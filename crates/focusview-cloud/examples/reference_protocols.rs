//! Emits built request semantics for the unchanged C# reference-source oracle.
use focusview_cloud::{chat::*, images, *};
use serde_json::{Value, json};
fn main() {
    let mut rows = vec![];
    let mut image_rows = vec![];
    for provider in PROVIDERS {
        for mode in ["plain", "stream", "image", "tools", "continuation"] {
            if mode == "image" && provider == Provider::MiniMax {
                continue;
            }
            let mut request = Request::text(provider, "fixture-model".into(), "Hello".into());
            request.instructions = "System text".into();
            if mode == "image" {
                request.image = Some(ImagePayload::new("image/jpeg", &[1, 2, 3]).unwrap());
            }
            if matches!(mode, "tools" | "continuation") {
                request.tools = vec![Tool {
                    name: "viewer_fit".into(),
                    description: "Fit current image".into(),
                    parameters: json!({"type":"object","properties":{},"required":[],"additionalProperties":false}),
                }];
            }
            if mode == "continuation" {
                request.previous_response = Some("r1".into());
                request.outputs = vec![ToolOutput {
                    id: "call1".into(),
                    name: "viewer_fit".into(),
                    output: json!({"ok":true}),
                }];
                if provider != Provider::OpenAI {
                    request.continuation =
                        vec![json!({"role":"assistant","opaque_signature":"signed-test"})];
                }
            }
            let wire = build(&request, mode == "stream").unwrap();
            let body: Value = serde_json::from_slice(wire.body()).unwrap();
            rows.push(json!({"provider":provider.profile().name,"mode":mode,"url":wire.url(),"body":body}));
        }
        if provider == Provider::Claude {
            continue;
        }
        for edit in [false, true] {
            if edit && provider == Provider::MiniMax {
                continue;
            }
            let source = if edit {
                Some(ImagePayload::new("image/jpeg", &[1, 2, 3]).unwrap())
            } else {
                None
            };
            let wire = images::build(&images::Request {
                provider,
                model: "fixture-image-model".into(),
                prompt: "Original synthetic scene".into(),
                source,
            })
            .unwrap();
            let body = if wire.content_type().starts_with("multipart/") {
                let boundary = wire.content_type().split("boundary=").nth(1).unwrap();
                let bytes = String::from_utf8(wire.body().to_vec()).unwrap();
                let mut parts = serde_json::Map::new();
                for part in bytes
                    .split(&format!("--{boundary}"))
                    .filter(|s| s.contains("Content-Disposition:"))
                {
                    let (headers, data) = part
                        .trim_start_matches("\r\n")
                        .split_once("\r\n\r\n")
                        .unwrap();
                    let name = headers
                        .split("name=\"")
                        .nth(1)
                        .unwrap()
                        .split('"')
                        .next()
                        .unwrap();
                    parts.insert(
                        name.into(),
                        if headers.contains("filename=") {
                            {
                                let mime = headers
                                    .lines()
                                    .find_map(|line| line.strip_prefix("Content-Type: "))
                                    .unwrap();
                                let encoded = base64::Engine::encode(
                                    &base64::engine::general_purpose::STANDARD,
                                    data.strip_suffix("\r\n").unwrap().as_bytes(),
                                );
                                json!({"mime":mime,"data":encoded})
                            }
                        } else {
                            json!(data.trim_end_matches("\r\n"))
                        },
                    );
                }
                Value::Object(parts)
            } else {
                serde_json::from_slice(wire.body()).unwrap()
            };
            image_rows.push(json!({"provider":provider.profile().name,"edit":edit,"url":wire.url(),"body":body}));
        }
    }
    println!("{}", json!({"chat":rows,"images":image_rows}));
}

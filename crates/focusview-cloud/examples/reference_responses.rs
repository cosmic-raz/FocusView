//! Offline parser oracle. Input is an explicitly supplied synthetic fixture file;
//! no credential store, provider connection, or generated-image write is used.
use base64::{Engine, engine::general_purpose::STANDARD};
use focusview_cloud::{Provider, chat, images, models};
use serde_json::{Value, json};
fn main() {
    let path = std::env::args_os()
        .nth(1)
        .expect("synthetic fixture JSON path");
    let input: Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    let mut rows = Vec::new();
    for item in input.as_array().unwrap() {
        let provider: Provider = serde_json::from_value(item["provider"].clone()).unwrap();
        let bytes = serde_json::to_vec(&item["body"]).unwrap();
        let output = match item["kind"].as_str().unwrap() {
            "chat" => {
                let request = chat::Request::text(provider, "fixture-model".into(), "Hello".into());
                let reply = chat::parse(&request, &bytes).unwrap();
                json!({"text":reply.text,"id":reply.response_id,"calls":reply.calls,"continuation":reply.continuation})
            }
            "models" => json!(models::parse(provider, &bytes).unwrap()),
            "image" => {
                let output = images::parse(provider, &bytes).unwrap();
                json!({"mime":output.mime,"data":STANDARD.encode(output.bytes())})
            }
            _ => panic!("unknown synthetic fixture kind"),
        };
        rows.push(json!({"name":item["name"],"output":output}));
    }
    println!("{}", serde_json::to_string(&rows).unwrap());
}

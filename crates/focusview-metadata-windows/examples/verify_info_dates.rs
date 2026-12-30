//! Explicit local date-label oracle readback; no media, UI or OS setting writes.
#[cfg(windows)]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    use std::io::Read;
    let path = std::env::args_os()
        .nth(1)
        .ok_or("Expected the captured original date JSON")?;
    let mut bytes = Vec::new();
    std::fs::File::open(path)?
        .take(1024 * 1024 + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() > 1024 * 1024 {
        return Err("Date oracle exceeds the input limit".into());
    }
    let expected: serde_json::Value = serde_json::from_slice(&bytes)?;
    let cases = expected["cases"].as_array().ok_or("Missing date cases")?;
    if cases.len() != 15 {
        return Err("Expected fifteen captured original cases".into());
    }
    for case in cases {
        let ticks = case["ticks"]
            .as_str()
            .ok_or("Missing exact tick string")?
            .parse::<i64>()?;
        let label = focusview_metadata_windows::locale::date_label(ticks);
        if Some(label.as_str()) != case["label"].as_str() {
            return Err(format!(
                "Local date mismatch at {ticks}: {label:?} vs {:?}",
                case["label"]
            )
            .into());
        }
    }
    println!(
        "Matched {} original local date labels; captured zone={}",
        cases.len(),
        expected["timezone"]
    );
    Ok(())
}

#[cfg(not(windows))]
fn main() {
    eprintln!("Native date qualification requires Windows");
    std::process::exit(2);
}

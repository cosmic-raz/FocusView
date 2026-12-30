use std::{path::PathBuf, sync::atomic::AtomicBool};
fn main() -> Result<(), String> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if args.len() != 2 {
        return Err("Expected verified vendor-native-directory private-runtime-directory".into());
    }
    let source = PathBuf::from(&args[0]);
    let mut writer = focusview_models::Writer::open(PathBuf::from(&args[1]))?;
    let cancel = AtomicBool::new(false);
    for pin in focusview_onnx::runtime_pins()? {
        writer.import(&pin, &source.join(pin.name()), &cancel, |_, _| {})?;
        println!("VERIFIED {} {}", pin.name(), pin.bytes());
    }
    Ok(())
}

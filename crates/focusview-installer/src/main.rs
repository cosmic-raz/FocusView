use focusview_installer::{Bundle, Installation, Result};
use std::path::PathBuf;
fn run() -> Result<()> {
    let mut args = std::env::args_os().skip(1);
    let command=args.next().and_then(|s|s.into_string().ok()).ok_or("Usage: focusview-setup <install|update|rollback|uninstall|verify|recover> [--root PATH] [--package PATH]")?;
    let mut root = None;
    let mut payload = None;
    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("--root") => {
                if root.is_some() {
                    return Err("Duplicate --root".into());
                }
                root = Some(PathBuf::from(args.next().ok_or("Missing --root path")?));
            }
            Some("--package") => {
                if payload.is_some() {
                    return Err("Duplicate --package".into());
                }
                payload = Some(PathBuf::from(args.next().ok_or("Missing --package path")?));
            }
            _ => return Err("Unknown installer argument".into()),
        }
    }
    if command == "verify"
        && let Some(path) = &payload
    {
        let bundle = Bundle::open(path)?;
        println!(
            "Verified {} {}",
            bundle.manifest.version, bundle.fingerprint
        );
        return Ok(());
    }
    if ![
        "install",
        "update",
        "rollback",
        "uninstall",
        "verify",
        "recover",
    ]
    .contains(&command.as_str())
    {
        return Err("Unknown installer command".into());
    }
    let root = root
        .or_else(|| {
            std::env::var_os("LOCALAPPDATA")
                .map(|p| PathBuf::from(p).join("Programs").join("FocusView Rust"))
        })
        .ok_or("LOCALAPPDATA unavailable; supply an absolute --root")?;
    let root: PathBuf = root.components().collect();
    if command == "verify" {
        println!(
            "{}",
            serde_json::to_string_pretty(&Installation::verify_existing(&root)?)
                .map_err(|e| e.to_string())?
        );
        return Ok(());
    }
    if payload.is_some() && !["install", "update"].contains(&command.as_str()) {
        return Err("--package applies only to install, update or package verification.".into());
    }
    if ["install", "update"].contains(&command.as_str()) {
        if payload.is_none() {
            payload = Some(
                std::env::current_exe()
                    .map_err(|e| e.to_string())?
                    .parent()
                    .ok_or("Installer has no parent")?
                    .join("payload"),
            );
        }
        let source = payload.as_ref().unwrap();
        // Reject overlap before first-install directory/marker creation.
        focusview_installer::validate_separate(source, &root)?;
        Bundle::open(source)?;
    }
    let mut installation = if command == "install" {
        Installation::open(root)?
    } else {
        Installation::open_existing(root)?
    };
    match command.as_str() {
        "install" | "update" => {
            let payload = payload.unwrap();
            println!(
                "{:?}: {}",
                installation.install(&payload)?,
                installation.root().display()
            );
        }
        "rollback" => println!("{:?}", installation.rollback()?),
        "uninstall" => println!("{:?}", installation.uninstall()?),
        "recover" => println!("{:?}", installation.recover()?),
        _ => unreachable!(),
    }
    Ok(())
}
fn main() {
    if let Err(error) = run() {
        eprintln!("FocusView setup: {error}");
        std::process::exit(1);
    }
}

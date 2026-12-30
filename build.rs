use std::{
    env, fs,
    path::{Path, PathBuf},
    process::Command,
};

fn build_identity(manifest_dir: &Path, version: &str) -> String {
    if let Ok(explicit) = env::var("FOCUSVIEW_BUILD_IDENTITY") {
        let trimmed = explicit.trim();
        if !trimmed.is_empty() {
            return trimmed.to_owned();
        }
    }
    if let Ok(output) = Command::new("git")
        .args(["rev-parse", "--short=7", "HEAD"])
        .current_dir(manifest_dir)
        .output()
        && output.status.success()
    {
        let sha = String::from_utf8_lossy(&output.stdout).trim().to_owned();
        if !sha.is_empty() && sha.bytes().all(|b| b.is_ascii_hexdigit()) {
            return format!("{version}-{sha}");
        }
    }
    version.to_owned()
}

fn find_rc_exe() -> Option<PathBuf> {
    if let Some(rc) = env::var_os("RC") {
        let path = PathBuf::from(rc);
        if path.is_file() {
            return Some(path);
        }
    }
    if let Ok(output) = Command::new("where.exe").arg("rc.exe").output()
        && output.status.success()
        && let Some(first) = String::from_utf8_lossy(&output.stdout).lines().next()
    {
        let path = PathBuf::from(first.trim());
        if path.is_file() {
            return Some(path);
        }
    }
    let arch_dir = match env::var("CARGO_CFG_TARGET_ARCH").as_deref() {
        Ok("aarch64") => "arm64",
        Ok("x86") => "x86",
        _ => "x64",
    };
    if let Some(ver_bin) = env::var_os("WindowsSdkVerBinPath") {
        let candidate = PathBuf::from(ver_bin).join(arch_dir).join("rc.exe");
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    let mut roots = Vec::new();
    if let Some(sdk_dir) = env::var_os("WindowsSdkDir") {
        roots.push(PathBuf::from(sdk_dir).join("bin"));
    }
    if let Some(pf86) = env::var_os("ProgramFiles(x86)") {
        roots.push(
            PathBuf::from(pf86)
                .join("Windows Kits")
                .join("10")
                .join("bin"),
        );
    }
    roots.push(PathBuf::from(r"C:\Program Files (x86)\Windows Kits\10\bin"));

    for bin_root in roots {
        let Ok(entries) = fs::read_dir(&bin_root) else {
            continue;
        };
        let mut versions: Vec<PathBuf> = entries
            .filter_map(Result::ok)
            .map(|e| e.path())
            .filter(|p| p.is_dir())
            .collect();
        versions.sort();
        versions.reverse();
        for ver in versions {
            let candidate = ver.join(arch_dir).join("rc.exe");
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

fn resolve_git_dir(manifest_dir: &Path) -> Option<PathBuf> {
    let dot_git = manifest_dir.join(".git");
    if dot_git.is_dir() {
        return Some(dot_git);
    }
    if dot_git.is_file()
        && let Ok(text) = fs::read_to_string(&dot_git)
        && let Some(raw) = text.trim().strip_prefix("gitdir:")
    {
        let raw_path = PathBuf::from(raw.trim());
        let resolved = if raw_path.is_absolute() {
            raw_path
        } else {
            manifest_dir.join(raw_path)
        };
        if resolved.is_dir() {
            return Some(resolved);
        }
    }
    None
}

fn main() {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let version = env!("CARGO_PKG_VERSION");
    println!("cargo:rerun-if-env-changed=FOCUSVIEW_BUILD_IDENTITY");
    println!("cargo:rerun-if-changed=assets/focusview.rc");
    println!("cargo:rerun-if-changed=assets/focusview.manifest");
    println!("cargo:rerun-if-changed=assets/focusview.ico");
    println!("cargo:rerun-if-changed=assets/focusview-icon.png");
    if let Some(git_dir) = resolve_git_dir(&manifest_dir) {
        let head = git_dir.join("HEAD");
        if head.is_file() {
            println!("cargo:rerun-if-changed={}", head.display());
            if let Ok(head_text) = fs::read_to_string(&head)
                && let Some(rel_ref) = head_text.trim().strip_prefix("ref:")
            {
                let rel_ref = rel_ref.trim();
                let direct_ref = git_dir.join(rel_ref);
                if direct_ref.is_file() {
                    println!("cargo:rerun-if-changed={}", direct_ref.display());
                } else if let Ok(common_rel) = fs::read_to_string(git_dir.join("commondir")) {
                    let common_dir = git_dir.join(common_rel.trim());
                    let common_ref = common_dir.join(rel_ref);
                    if common_ref.is_file() {
                        println!("cargo:rerun-if-changed={}", common_ref.display());
                    }
                    let packed = common_dir.join("packed-refs");
                    if packed.is_file() {
                        println!("cargo:rerun-if-changed={}", packed.display());
                    }
                }
            }
            let head_log = git_dir.join("logs").join("HEAD");
            if head_log.is_file() {
                println!("cargo:rerun-if-changed={}", head_log.display());
            }
        }
    }

    let identity = build_identity(&manifest_dir, version);
    println!("cargo:rustc-env=FOCUSVIEW_BUILD_IDENTITY={identity}");

    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows")
        && env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc")
    {
        println!("cargo:rustc-link-arg=/PDBALTPATH:%_PDB%");
        let rc =
            find_rc_exe().expect("Windows SDK rc.exe is required to compile FocusView resources");
        let out_dir = PathBuf::from(env::var_os("OUT_DIR").expect("OUT_DIR"));
        let res_path = out_dir.join("focusview.res");
        let rc_path = manifest_dir.join("assets").join("focusview.rc");
        let status = Command::new(&rc)
            .arg("/nologo")
            .arg("/fo")
            .arg(&res_path)
            .arg(&rc_path)
            .current_dir(manifest_dir.join("assets"))
            .status()
            .expect("Failed to invoke Windows SDK rc.exe");
        assert!(
            status.success(),
            "rc.exe failed compiling assets/focusview.rc"
        );
        println!("cargo:rustc-link-arg-bin=FocusView=/MANIFEST:NO");
        println!(
            "cargo:rustc-link-arg-bin=FocusView={}",
            res_path.display()
        );
    }
}

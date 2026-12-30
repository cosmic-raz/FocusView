use std::{env, fs, path::PathBuf, process::Command};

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

fn main() {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    println!("cargo:rerun-if-changed=focusview-setup.rc");
    println!("cargo:rerun-if-changed=focusview-setup.manifest");
    println!("cargo:rerun-if-changed=../../assets/focusview.ico");

    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows")
        && env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc")
    {
        println!("cargo:rustc-link-arg=/PDBALTPATH:%_PDB%");
        let rc =
            find_rc_exe().expect("Windows SDK rc.exe is required to compile installer resources");
        let out_dir = PathBuf::from(env::var_os("OUT_DIR").expect("OUT_DIR"));
        let res_path = out_dir.join("focusview-setup.res");
        let rc_path = manifest_dir.join("focusview-setup.rc");
        let status = Command::new(&rc)
            .arg("/nologo")
            .arg("/fo")
            .arg(&res_path)
            .arg(&rc_path)
            .current_dir(&manifest_dir)
            .status()
            .expect("Failed to invoke Windows SDK rc.exe");
        assert!(
            status.success(),
            "rc.exe failed compiling focusview-setup.rc"
        );
        println!("cargo:rustc-link-arg-bin=focusview-setup=/MANIFEST:NO");
        println!(
            "cargo:rustc-link-arg-bin=focusview-setup={}",
            res_path.display()
        );
    }
}

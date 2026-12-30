// Copyright 2026 FocusView contributors. MIT license (see LICENSE).
// Local build adapter: upstream bindings are unchanged; native sources are 3.2.1.
use sha2::{Digest, Sha256};
use std::{env, fs, path::PathBuf, process::Command};
fn main() {
    let root = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").unwrap());
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let archive = root.join("libjpeg-turbo-3.2.1.tar.gz");
    println!("cargo:rerun-if-changed={}", archive.display());
    println!("cargo:rerun-if-changed=bindings.rs");
    let digest = format!(
        "{:x}",
        Sha256::digest(fs::read(&archive).expect("Read vendored official JPEG source archive"))
    );
    assert_eq!(
        digest, "c27ad72a68da151177929aa969ae773a2da5ac2af9ce946079314fdac8cece7f",
        "JPEG source archive checksum"
    );
    let source = out.join("libjpeg-turbo-3.2.1");
    if !source.exists() {
        let status = Command::new("tar")
            .args(["-xzf"])
            .arg(&archive)
            .arg("-C")
            .arg(&out)
            .status()
            .expect("tar is required to unpack pinned JPEG sources");
        assert!(status.success(), "Extract pinned JPEG sources");
    }
    // Optional checkout-local tool cache; no download or persistent environment edit.
    // This build script is single-threaded and sets CMAKE before creating subprocesses.
    let cached_cmake = root.join("../../artifacts/build-tools/python/cmake/data/bin/cmake.exe");
    if env::var_os("CMAKE").is_none() && cached_cmake.is_file() {
        env::set_var("CMAKE", fs::canonicalize(cached_cmake).unwrap());
    }
    let mut build = cmake::Config::new(source);
    build.profile("Release").define("WITH_CRT_DLL", "ON");
    build
        .define("ENABLE_SHARED", "OFF")
        .define("ENABLE_STATIC", "ON")
        .define("ENABLE_PROGRAMS", "OFF")
        .define("ENABLE_TESTING", "OFF")
        .define("WITH_JAVA", "OFF")
        .define("CMAKE_INSTALL_DEFAULT_LIBDIR", "lib");
    if cfg!(feature = "require-simd") {
        build.define("REQUIRE_SIMD", "ON");
    }
    let dest = build.build();
    println!(
        "cargo:rustc-link-search=native={}",
        dest.join("lib").display()
    );
    println!(
        "cargo:rustc-link-lib=static=turbojpeg{}",
        if env::var("CARGO_CFG_TARGET_ENV").unwrap() == "msvc" {
            "-static"
        } else {
            ""
        }
    );
    fs::copy(root.join("bindings.rs"), out.join("bindings.rs")).unwrap();
}

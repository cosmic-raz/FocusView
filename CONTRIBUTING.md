# Contributing to FocusView

FocusView is a native Windows image, video, and audio viewer written in Rust
(eframe/egui + WGPU).

## Requirements

- Windows 10 or 11, x64
- Rust stable with the `x86_64-pc-windows-msvc` target (`rust-version` in
  `Cargo.toml` is the minimum; the project is developed on a current stable)
- Visual Studio Build Tools with the C++ toolset, plus the Windows SDK
- CMake and `tar` — required to build the vendored libjpeg-turbo sources in
  `third_party/turbojpeg-sys` (the build verifies the archive hash and
  downloads nothing)
- NASM — optional; CMake selects SIMD paths in libjpeg-turbo when it is present

## Build and verify

```powershell
cargo build --release --locked
cargo fmt --all --check
cargo test --workspace --locked --all-targets
cargo clippy --workspace --locked --all-targets -- -D warnings
```

All four checks must pass before a change is considered ready. There is no
hosted CI: verification runs on a Windows machine through a Git pre-push hook.
The one-time setup for a fresh clone is:

```powershell
powershell.exe -NoProfile -ExecutionPolicy Bypass -File .\tools\ci\Install-LocalVerification.ps1
```

That sets `core.hooksPath` for this repository only. `docs/LOCAL-CI.md`
describes the gate and the verified-push wrapper.

## Repository layout

- `src/` — the viewer application
- `crates/` — the workspace packages (library, metadata, codecs, models,
  inference, output, components and their Windows adapters)
- `third_party/` — vendored sources and retained licence texts; see
  `THIRD-PARTY-NOTICES.md`
- `tools/ci/` — the local verification gate
- `tools/reference/` — optional .NET oracles that link an unchanged class from
  a separate reference checkout. They need a .NET 8 SDK **and** that checkout,
  so they will not build in a bare clone. They are developer tools, not part of
  the build.
- `docs/` — the acceptance record; start with `docs/README.md`

## Rules for changes

1. **Do not modify the user's photos.** Acceptance and tests use disposable
   synthetic fixtures. Never destructively mutate an original image.
2. **No uploads, no billable calls.** Tests and acceptance must not upload
   photos or call paid provider endpoints. Live provider traffic is opt-in and
   separately approved.
3. **Third-party code requires a licence review before import.** Read the full
   upstream terms, retain the licence text in `third_party/`, add an entry to
   `THIRD-PARTY-NOTICES.md` and the root `NOTICE`, and record the review in the
   current `docs/THIRD-PARTY-*.md`.
4. **Keep derived-file headers.** Files adapted from upstream projects carry
   attribution headers. Do not remove or obscure them.
5. **Claim only what was verified.** State the exact test counts and the exact
   binary a result belongs to. Do not describe a bounded check as a general
   guarantee.
6. **Nothing generated goes into Git.** No build output, logs, caches,
   credentials, model weights or personal photos.

## Model weights

No model weights are committed. The pinned CLIP, IS-Net, Real-ESRGAN and LaMa
artifacts are acquired explicitly by the application at the user's request.
Do not add weights to the repository.

# Agent and contributor guidance

FocusView is a native Windows image, video, and audio viewer written in Rust
(eframe/egui + WGPU). See `README.md` for the current state and `docs/README.md`
for architecture and licence documentation.

## Working rules

1. **Truthful changes.** Implement a behaviour together with a test and,
   where the claim concerns the running application, native Windows verification.
2. **Verify before committing.** All four must pass:
   `cargo fmt --all --check`,
   `cargo test --workspace --locked --all-targets`,
   `cargo clippy --workspace --locked --all-targets -- -D warnings`,
   `cargo build --release --locked`. See `docs/LOCAL-CI.md`.
3. **Never destructively mutate the user's photos.** Acceptance and tests use
   disposable synthetic fixtures.
4. **No photo uploads and no billable API calls** without explicit approval.
   Development and acceptance use local synthetic fixtures only.
5. **Third-party code and assets require a licence review before import.**
   Retain the full licence text in `third_party/` and update the root `NOTICE`
   and `THIRD-PARTY-NOTICES.md`.
6. **Keep attribution headers** on files adapted from upstream projects.
7. **Nothing generated goes into Git**: no logs, binaries, caches,
   credentials, model weights or personal photos.
8. **Preserve modularity.** Keep catalog, watching, metadata, OCR, models,
   inference and protected output outside the viewer coordinator. See
   `docs/MODULARITY.md`.
9. **State limits honestly.** Record what was not verified alongside what was.

## Environment

- Windows x64 with the MSVC toolchain.
- Do not place Cargo target or cache directories on a volume reached through a
  directory junction; build on the physical volume.
- Verification runs locally on Windows. There is no hosted CI, and a green
  local gate establishes source-level format, test, lint and build checks only
  — not image fidelity, full native UI acceptance or release packaging.

## Optional reference oracles

`tools/reference/` contains .NET programs that link an unchanged class from a
separate checkout of the reference application and emit golden data for Rust
tests. They require a .NET 8 SDK and that checkout, so they do not build in a
bare clone. They are developer tools and are not part of the application
build.

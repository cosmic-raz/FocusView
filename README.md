# FocusView

**A fast, native Windows image, video, and audio viewer, non-destructive photo editor, local media library, and AI creative workspace — built in Rust.**

> **The image is the interface.** Instant cold photo startup, zero background telemetry, obsidian industrial chrome, and heavy features loaded strictly on demand.

---

## Highlights

- **Instant Native Image Viewer**
  - Hardware-accelerated rendering (`eframe/egui` + `wgpu` on Vulkan/DX12) with Power Saver (integrated GPU, lets laptop dGPUs sleep at 0 W) and High Performance GPU modes.
  - Wide format support: JPEG (`libjpeg-turbo`), PNG, WebP, GIF/APNG, AVIF (`rav1d`), JPEG XL (`jxl-oxide`), TIFF, BMP, ICO, SVG, HEIF/HEIC, and Windows WIC camera RAW.
  - Side-by-side & wipe **Compare** mode with linked pan/zoom, **Loupe magnifier**, color sampler, smooth or instant zoom, **Filmstrip**, and full **Explorer** sidebar with folder tree, favorites, and instant search.
  - Full **Image Info** inspector (EXIF/XMP/IPTC/ICC profile) plus safe non-destructive metadata editing.

- **QuickView (Spacebar Preview for Windows File Explorer)**
  - Press `Space` on any selected image, video, or audio file in Windows 10/11 File Explorer (including multi-tab Win11 Explorer) for an instant floating preview — tap `Space` or `Esc` to dismiss, or switch to **Hold Space** mode in Settings.
  - Optional system tray mode and opt-in **Start FocusView with Windows** (`HKCU\...\Run`).

- **On-Demand Video & Audio Playback (VLC-Grade Parity)**
  - Optional **Media Playback** component powered by dynamically loaded `libmpv-2.dll` (loaded strictly when playing media so still-image startup stays instant).
  - Native D3D11 hardware-accelerated playback, Picture-in-Picture, A–B loop, variable playback speed (presets, slider, or direct typed value), audio/subtitle track switching, chapter/playlist queue, and custom obsidian transport controls.

- **Non-Destructive Photo Editor**
  - VSCO-inspired darkroom adjustments (exposure, contrast, highlights, shadows, warmth, tint, clarity, fade, grain, sharpness, vignette, film presets), crop/straighten, rotate/flip, and safe export to a new copy (never silently overwriting originals).
  - Optional local ONNX AI tools downloaded only on explicit user request: Background Removal (IS-Net), Upscaling (Real-ESRGAN), Object Erase (LaMa), and Semantic Library Search (CLIP).

- **FocusView AI Workspace**
  - Built-in right-hand AI sidepanel with **File** and **Folder** contact-sheet views, multi-image drag-to-chat (up to 10 images with visual thumbnails), and automatic folder/viewport awareness.
  - **Visual Image Annotations:** Draw vermilion freehand marks, boxes, or arrows directly on the photo (composited onto the temporary AI preview only — original files are never touched).
  - **Inline Generated Image Previews:** View AI-generated images directly in chat with 1-click **Open in Viewer**, **Save to folder** (collision-safe copy), and **Compare**.
  - **Built-in & Custom Skills:** Includes 5 photography skills (*General*, *Stock & Commercial QC*, *Photo Critique*, *Color Grading*, *Prompt Engineer*), `/` slash commands, and drop-in `.md` custom skills.
  - **Safe Batch Rename:** 1-click previewed, atomic two-phase folder renaming with 1-click **Undo**.
  - **Bring Your Own Subscription or Key:** Supports local subscription CLIs (Codex / Antigravity), OpenRouter PKCE sign-in, local Ollama / LM Studio servers, and BYOK API keys stored safely in Windows Credential Manager.

---

## Installation (Windows 10/11 x64)

Download the latest release from **[GitHub Releases](https://github.com/cosmic-raz/FocusView/releases/latest)**:

- **Windows Installer (`FocusView-1.0.3-Setup.exe`) — *Recommended***
  - Installs cleanly for your user account (no administrator prompt required), bundles `libmpv-2.dll`, `focusview_filmstrip_component.dll`, and the MSVC C++ runtime DLLs so all image, video, and audio formats work out of the box, adds Start Menu & optional Desktop shortcuts, appears in **Windows Settings → Apps → Installed apps** with 1-click uninstall, and registers FocusView in **Windows Default Apps** & **Open with**.
- **Portable Archive (`FocusView-1.0.3-win64-portable.zip`)**
  - Extract anywhere and run `FocusView.exe` directly with zero installation (includes all runtime and media DLLs out of the box).

---

## Privacy & Updates

- **Zero telemetry and zero background network calls.**
- Your photos are never uploaded automatically; AI requests respect explicit approval settings and strip metadata from preview derivatives.
- **Manual Update Check:** Click **Settings → About → Check for updates** whenever you want to check [GitHub Releases](https://github.com/cosmic-raz/FocusView/releases) for a newer version.

---

## Building from Source (Windows x64)

### Prerequisites
- Windows 10 or 11 (x64)
- Rust stable (`x86_64-pc-windows-msvc`, Rust 1.95+)
- Visual Studio Build Tools (C++ workload + Windows SDK)
- `cmake` and `tar` (for compiling the vendored `libjpeg-turbo` source archive)
- Optional: `nasm` (enables SIMD assembly paths in `libjpeg-turbo`)

### Build & Run
```powershell
$env:CARGO_INCREMENTAL = "0"
cargo build --release --locked
.\target\release\FocusView.exe
```

### Verification Gate
```powershell
cargo fmt --all --check
cargo test --workspace --locked --all-targets
cargo clippy --workspace --locked --all-targets -- -D warnings
cargo build --release --locked
```

---

## Media Playback (`libmpv-2.dll`)

Official Windows release installers (`FocusView-1.0.3-Setup.exe`) and portable archives (`FocusView-1.0.3-win64-portable.zip`) bundle `libmpv-2.dll` (`mpv` C client ABI v2) alongside `FocusView.exe` so hardware-accelerated video and audio playback works right out of the box (loaded dynamically on demand so still-image startup stays instant).

When building from source without a bundled DLL:
1. Open **Settings → Components → Media Playback → Locate DLL…** in FocusView, or
2. Place an official Windows x64 `libmpv-2.dll` (API v2) either next to `FocusView.exe` or at `%LOCALAPPDATA%\FocusViewRust\components\media\libmpv-2.dll`.

---

## License

FocusView is free software licensed under the **GNU General Public License v3.0 only (`GPL-3.0-only`)**. See [LICENSE](LICENSE), [NOTICE](NOTICE), and [THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md) for complete licensing and attribution details.

# Slint renderer/UI evaluation, not production code

Separate native Windows proof of concept for industrial FocusView shell styling. Does not yet present photo pixels or support navigation.

```powershell
cd experiments/slint-poc
cargo run --release
```

Compare startup and idle memory with the eframe shell on identical Windows machine and monitor. Evaluate font/shaping/edge quality, window resize, keyboard focus, accessibility, high DPI, and amount of custom plumbing for photo presentation. No performance result is valid until both POCs are built and exercised.

Uses Slint 1.17.0 Winit + WGPU/FemtoVG route. See its royalty-free attribution or other license obligations before redistribution.

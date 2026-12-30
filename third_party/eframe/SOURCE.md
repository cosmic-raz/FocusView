# eframe 0.36.2

Source from the locked crates.io archive at upstream egui revision
`49682f8baa058bf49e011035cfbd6e825f88a5ef`. Archive SHA-256
`55ad41fac6e3149abb4866e93df37dbd33baa95db525c3368c944584e95a5dc2`.

The Windows wgpu backend initializes the existing AccessKit adapter for
new secondary viewports and holds their visibility until a real render
pass has been submitted for presentation. A no-op render callback marks
that pass without drawing or reading back pixels. It routes viewport
events through the existing window-ID map and event loop proxy. The
vendored source retains the upstream MIT and Apache 2.0 licenses.

The wgpu backend also applies texture deltas produced by root logic-only
updates, without painting the hidden viewport. This lets the slideshow
advance and release old images while the window is minimized.

The native WGPU integration accepts an optional startup backend preference and retries the configured backend set if surface or device creation fails.

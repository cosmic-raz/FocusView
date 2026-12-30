//! Keep Windows WGPU secondary viewports hidden until their first render pass.
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use egui::epaint::{ClippedPrimitive, PaintCallbackInfo, Primitive};
use egui::{Context, Pos2, Rect, ViewportCommand, ViewportId, vec2};
use egui_wgpu::{Callback, CallbackResources, CallbackTrait, wgpu};
use winit::window::Window;

pub(super) struct Pending {
    visible: bool,
    focus: bool,
    retries: u8,
}

impl Pending {
    pub(super) fn new(visible: bool) -> Self {
        Self {
            visible,
            focus: false,
            retries: 0,
        }
    }

    pub(super) fn wants_show(&self) -> bool {
        self.visible
    }

    pub(super) fn defer_visibility(&mut self, commands: &mut Vec<ViewportCommand>) {
        commands.retain(|command| match *command {
            ViewportCommand::Visible(visible) => {
                if visible && !self.visible {
                    self.retries = 0;
                }
                self.visible = visible;
                false
            }
            ViewportCommand::Focus => {
                self.focus = true;
                false
            }
            _ => true,
        });
    }
}

#[derive(Clone, Default)]
pub(super) struct Marker(Arc<AtomicBool>);

impl CallbackTrait for Marker {
    fn paint(
        &self,
        _info: PaintCallbackInfo,
        _pass: &mut wgpu::RenderPass<'static>,
        _resources: &CallbackResources,
    ) {
        self.0.store(true, Ordering::Relaxed);
    }
}

pub(super) fn mark(
    pending: &Option<Pending>,
    primitives: &mut Vec<ClippedPrimitive>,
) -> Option<Marker> {
    pending.as_ref()?;
    let marker = Marker::default();
    // The painter returns timing even when it skips a frame. This no-op
    // callback runs only after it acquires a surface texture. It adds no draw
    // commands and is removed from the render path once the window is shown.
    let rect = Rect::from_min_size(Pos2::ZERO, vec2(1.0, 1.0));
    primitives.push(ClippedPrimitive {
        clip_rect: rect,
        primitive: Primitive::Callback(Callback::new_paint_callback(rect, marker.clone())),
    });
    Some(marker)
}

pub(super) fn reveal(
    pending: &mut Option<Pending>,
    marker: Option<Marker>,
    window: &Window,
    ctx: &Context,
    id: ViewportId,
) {
    let Some(waiting) = pending.as_mut().filter(|waiting| waiting.visible) else {
        return;
    };
    if marker.is_some_and(|marker| marker.0.load(Ordering::Relaxed)) {
        // We are back from paint_and_update_textures, which submitted and
        // presented the frame after the marker was reached.
        let focus = waiting.focus;
        *pending = None;
        log::debug!(
            "Showing {:?} after its first presented frame",
            window.title()
        );
        window.set_visible(true);
        if focus {
            window.focus_window();
        }
    } else if waiting.retries < 4 {
        waiting.retries += 1;
        ctx.request_repaint_after_for(Duration::from_millis(16), id);
    }
}

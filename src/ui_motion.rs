//! Read-only system motion preference and GUI styles. No OS settings are written.
use eframe::egui;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

pub struct Motion {
    enabled: Arc<AtomicBool>,
    applied: Option<bool>,
    #[cfg(windows)]
    _subscription: Option<native::Subscription>,
}
impl Motion {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        // Headless render tests supply their own preference. An unavailable
        // platform API conservatively chooses instant presentation.
        let mut motion = Self::instant();
        #[cfg(windows)]
        if cc.winit_window().is_some() {
            motion._subscription = native::subscribe(&cc.egui_ctx, Arc::clone(&motion.enabled));
        }
        motion.apply(&cc.egui_ctx);
        motion
    }
    fn instant() -> Self {
        Self {
            enabled: Arc::new(AtomicBool::new(false)),
            applied: None,
            #[cfg(windows)]
            _subscription: None,
        }
    }
    pub fn enabled(&self) -> bool {
        self.enabled.load(Ordering::Acquire)
    }
    pub fn apply(&mut self, ctx: &egui::Context) {
        let enabled = self.enabled();
        if self.applied == Some(enabled) {
            return;
        }
        self.applied = Some(enabled);
        for theme in [egui::Theme::Dark, egui::Theme::Light] {
            let mut style = (*ctx.style_of(theme)).clone();
            style.animation_time = if enabled { 0.14 } else { 0. };
            style.scroll_animation = if enabled {
                egui::style::ScrollAnimation::duration(0.14)
            } else {
                egui::style::ScrollAnimation::none()
            };
            ctx.set_style_of(theme, style);
        }
    }
}

#[cfg(windows)]
mod native {
    use super::*;
    use windows::{
        Foundation::TypedEventHandler,
        UI::ViewManagement::{UISettings, UISettingsAnimationsEnabledChangedEventArgs},
    };
    pub(super) struct Subscription {
        settings: UISettings,
        token: Option<i64>,
    }
    impl Drop for Subscription {
        fn drop(&mut self) {
            if let Some(token) = self.token.take() {
                let _ = self.settings.RemoveAnimationsEnabledChanged(token);
            }
        }
    }
    pub(super) fn subscribe(ctx: &egui::Context, enabled: Arc<AtomicBool>) -> Option<Subscription> {
        let settings = match UISettings::new() {
            Ok(settings) => settings,
            Err(error) => {
                tracing::warn!(%error, "System motion preference unavailable; using instant presentation");
                return None;
            }
        };
        enabled.store(
            settings.AnimationsEnabled().unwrap_or(false),
            Ordering::Release,
        );
        let context = ctx.clone();
        let handler =
            TypedEventHandler::<UISettings, UISettingsAnimationsEnabledChangedEventArgs>::new(
                move |sender, _| {
                    let value = sender
                        .as_ref()
                        .and_then(|s| s.AnimationsEnabled().ok())
                        .unwrap_or(false);
                    enabled.store(value, Ordering::Release);
                    context.request_repaint();
                    Ok(())
                },
            );
        // IUISettings5 is absent on older Windows. Keep the initial preference
        // without assuming that the newer event interface exists.
        let token = settings.AnimationsEnabledChanged(&handler).ok();
        Some(Subscription { settings, token })
    }
    #[test]
    fn actual_windows_motion_preference_can_be_read_and_subscription_released() {
        let ctx = egui::Context::default();
        let value = Arc::new(AtomicBool::new(false));
        let subscription =
            subscribe(&ctx, Arc::clone(&value)).expect("Windows UISettings activation");
        assert_eq!(
            value.load(Ordering::Acquire),
            subscription.settings.AnimationsEnabled().unwrap()
        );
        println!(
            "Read-only Windows motion preference: enabled={}, change event={}",
            value.load(Ordering::Acquire),
            subscription.token.is_some()
        );
        drop(subscription);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reduced_motion_commits_a_scroll_target_without_interpolated_frames() {
        fn scroll(enabled: bool) -> f32 {
            let ctx = egui::Context::default();
            let mut motion = Motion::instant();
            motion.enabled.store(enabled, Ordering::Release);
            motion.apply(&ctx);
            let mut offset = 0.;
            for step in 0..4 {
                let mut out = ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(300., 200.),
                        )),
                        time: Some(10. + f64::from(step) * 0.001),
                        ..Default::default()
                    },
                    |ui| {
                        let scroll = egui::ScrollArea::vertical()
                            .id_salt("motion-scroll-test")
                            .max_height(100.)
                            .show(ui, |ui| {
                                for row in 0..50 {
                                    let response = ui.label(format!("Item {row}"));
                                    if row == 49 && step == 2 {
                                        response.scroll_to_me(Some(egui::Align::BOTTOM));
                                    }
                                }
                            });
                        offset = scroll.state.offset.y;
                    },
                );
                out.textures_delta.clear();
            }
            offset
        }
        let instant = scroll(false);
        let animated = scroll(true);
        assert!(
            instant > 500.,
            "instant scroll target not reached: {instant}"
        );
        assert!(
            animated < instant / 2.,
            "animated control must still be interpolating after 1 ms: {animated}/{instant}"
        );
    }
    #[test]
    fn preference_updates_both_themes_without_losing_focus_or_viewer_state() {
        let ctx = egui::Context::default();
        let id = egui::Id::new("motion-retained-focus");
        ctx.memory_mut(|m| m.request_focus(id));
        let mut motion = Motion::instant();
        for enabled in [true, false, true, false] {
            motion.enabled.store(enabled, Ordering::Release);
            motion.apply(&ctx);
            for theme in [egui::Theme::Dark, egui::Theme::Light] {
                let style = ctx.style_of(theme);
                assert_eq!(style.animation_time > 0., enabled);
                assert_eq!(style.scroll_animation.duration.max > 0., enabled);
                assert!(style.animation_time <= 0.18);
            }
            assert!(ctx.memory(|m| m.has_focus(id)));
        }
    }
}

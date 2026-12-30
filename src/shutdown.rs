//! Combine optional-service/media readiness before issuing the final close command.
use eframe::egui::{Context, ViewportCommand};
use std::time::{Duration, Instant};

pub const SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(5);

/// Native close requests cannot initiate teardown while the editor owns the
/// unsaved-change decision. Only an accepted Quit event crosses that barrier.
#[derive(Default)]
pub struct CloseIntent {
    requested: bool,
    started_at: Option<Instant>,
}
impl CloseIntent {
    pub fn requested(&self) -> bool {
        self.requested
    }
    pub fn update(
        &mut self,
        native_request: bool,
        editor_present: bool,
        editor_quit: bool,
    ) -> bool {
        let accepted = editor_quit || (native_request && !editor_present);
        if accepted && !self.requested {
            self.requested = true;
            self.started_at = Some(Instant::now());
        }
        self.requested
    }
    pub fn timed_out(&self, limit: Duration) -> bool {
        self.requested
            && self
                .started_at
                .is_some_and(|started| started.elapsed() >= limit)
    }
}
fn action(readiness: &[Option<bool>], file_busy: bool, timed_out: bool) -> Option<ViewportCommand> {
    if !readiness.iter().any(Option::is_some) {
        return None;
    }
    if timed_out {
        return Some(ViewportCommand::Close);
    }
    Some(if file_busy || readiness.contains(&Some(false)) {
        ViewportCommand::CancelClose
    } else {
        ViewportCommand::Close
    })
}
pub fn finish_close<const N: usize>(
    ctx: &Context,
    readiness: [Option<bool>; N],
    file_busy: bool,
    timed_out: bool,
) {
    if let Some(command) = action(&readiness, file_busy, timed_out) {
        ctx.send_viewport_cmd(command);
        ctx.request_repaint_after(Duration::from_millis(40));
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cancelled_editor_close_never_starts_teardown_or_reissues_close() {
        let mut intent = CloseIntent::default();
        assert!(!intent.update(true, true, false));
        // Waiting in the dialog, choosing Keep Editing, then continuing frames.
        for _ in 0..20 {
            assert!(!intent.update(false, true, false));
        }
        assert!(!intent.update(true, true, false));
        assert!(intent.update(false, true, true));
        assert!(intent.update(false, false, false));
        assert!(matches!(
            action(&[Some(false), Some(true)], false, false),
            Some(ViewportCommand::CancelClose)
        ));
        assert!(matches!(
            action(&[Some(true), Some(true)], false, false),
            Some(ViewportCommand::Close)
        ));
    }
    #[test]
    fn viewer_close_without_editor_remains_pending_until_workers_finish_or_timeout() {
        let mut intent = CloseIntent::default();
        assert!(intent.update(true, false, false));
        assert!(!intent.timed_out(SHUTDOWN_TIMEOUT));
        assert!(intent.timed_out(Duration::ZERO));
        assert!(matches!(
            action(&[Some(false), Some(true)], true, true),
            Some(ViewportCommand::Close)
        ));
    }
    #[test]
    fn one_finished_owner_cannot_override_another_owners_close_barrier() {
        for pending in 0..4 {
            let mut owners = [Some(true); 4];
            owners[pending] = Some(false);
            assert!(matches!(
                action(&owners, false, false),
                Some(ViewportCommand::CancelClose)
            ));
        }
        assert!(action(&[None, None, None], false, false).is_none());
        assert!(matches!(
            action(&[Some(true), Some(false), Some(true)], false, false),
            Some(ViewportCommand::CancelClose)
        ));
        assert!(matches!(
            action(&[Some(false), Some(true), None], false, false),
            Some(ViewportCommand::CancelClose)
        ));
        assert!(matches!(
            action(&[Some(true), Some(true), None], true, false),
            Some(ViewportCommand::CancelClose)
        ));
        assert!(matches!(
            action(&[Some(true), Some(true), Some(true)], false, false),
            Some(ViewportCommand::Close)
        ));
    }
}

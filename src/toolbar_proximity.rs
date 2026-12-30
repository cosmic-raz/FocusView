//! Legacy toolbar visibility timing, independent of rendering and input delivery.

pub const LEAVE_GRACE_SECONDS: f64 = 0.160;
const REVEAL_SECONDS: f64 = 0.120;
const HIDE_SECONDS: f64 = 0.140;

#[derive(Clone, Copy)]
pub struct Appearance {
    pub opacity: f32,
    pub interactive: bool,
    pub repaint_in: Option<f64>,
}

#[derive(Clone, Default)]
pub struct State {
    visible: bool,
    hide_at: Option<f64>,
    transition: Option<Transition>,
}

#[derive(Clone, Copy)]
struct Transition {
    start: f64,
    duration: f64,
    from: f32,
}

impl Transition {
    fn progress(self, now: f64) -> f32 {
        ((now - self.start) / self.duration).clamp(0., 1.) as f32
    }

    fn opacity(self, now: f64, visible: bool) -> f32 {
        let t = self.progress(now);
        if visible {
            1. - (1. - self.from) * (1. - t).powi(3)
        } else {
            self.from * (1. - t.powi(3))
        }
    }
}

impl State {
    pub fn update(&mut self, now: f64, locked: bool, animations: bool) -> Appearance {
        let mut next = self.visible;
        if locked {
            next = true;
            self.hide_at = None;
        } else if self.visible {
            let grace = if animations { LEAVE_GRACE_SECONDS } else { 0. };
            let deadline = *self.hide_at.get_or_insert(now + grace);
            if !animations || now >= deadline {
                next = false;
                self.hide_at = None;
            }
        }

        if !animations {
            self.transition = None;
        } else if self.visible != next {
            self.transition = Some(Transition {
                start: now,
                duration: if next { REVEAL_SECONDS } else { HIDE_SECONDS },
                from: self.opacity(now),
            });
        }
        self.visible = next;
        if self
            .transition
            .is_some_and(|transition| transition.progress(now) >= 1.)
        {
            self.transition = None;
        }
        Appearance {
            opacity: self.opacity(now),
            interactive: self.visible,
            repaint_in: if self.transition.is_some() {
                Some(0.)
            } else {
                self.hide_at.map(|deadline| (deadline - now).max(0.))
            },
        }
    }

    fn opacity(&self, now: f64) -> f32 {
        self.transition
            .map_or(if self.visible { 1. } else { 0. }, |transition| {
                transition.opacity(now, self.visible)
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toolbar_starts_hidden_honors_grace_reentry_and_keyboard_or_flyout_locks() {
        let mut state = State::default();
        assert!(!state.update(0., false, true).interactive);
        assert!(state.update(1., true, true).interactive);
        assert!(state.update(2., false, true).interactive);
        assert!(state.update(2.15, false, true).interactive);
        assert!(state.update(2.16, true, true).interactive);
        assert!(state.update(3., false, true).interactive);
        assert!(!state.update(3.17, false, true).interactive);
        assert!(state.update(4., true, false).interactive);
        assert!(!state.update(4., false, false).interactive);
    }

    #[test]
    fn cubic_reveal_and_hide_keep_hit_testing_at_the_legacy_transition_boundary() {
        let mut state = State::default();
        let start = state.update(1., true, true);
        assert!(start.interactive && start.opacity == 0.);
        assert!((state.update(1.06, true, true).opacity - 0.875).abs() < f32::EPSILON);
        assert_eq!(state.update(1.13, true, true).opacity, 1.);
        assert_eq!(state.update(2., false, true).repaint_in, Some(2.16 - 2.));
        let hide = state.update(2.16, false, true);
        assert!(!hide.interactive && hide.opacity == 1.);
        assert!((state.update(2.23, false, true).opacity - 0.875).abs() < f32::EPSILON);
        let resumed = state.update(2.23, true, true);
        assert!(resumed.interactive && (resumed.opacity - 0.875).abs() < f32::EPSILON);
        assert_eq!(state.update(2.24, false, false).opacity, 0.);
    }
}

//! Deterministic held-arrow navigation cadence independent of OS auto-repeat.
//! Mirrors the accepted C# viewer policy: step immediately, wait 220 ms,
//! then wait for each raster and step no more often than once per 55 ms.
use std::time::{Duration, Instant};

pub const INITIAL_DELAY: Duration = Duration::from_millis(220);
pub const REPEAT_INTERVAL: Duration = Duration::from_millis(55);

#[derive(Debug, Clone, Copy)]
struct HeldArrow {
    direction: isize,
    next_at: Instant,
}

#[derive(Default, Debug)]
pub struct HeldNavigation {
    held: Option<HeldArrow>,
}

impl HeldNavigation {
    pub fn reset(&mut self) {
        self.held = None;
    }

    /// Return at most one immediate or repeated navigation step.
    pub fn advance(
        &mut self,
        desired: Option<isize>,
        now: Instant,
        raster_ready: bool,
    ) -> Option<isize> {
        let direction = match desired {
            Some(-1) => -1,
            Some(1) => 1,
            _ => {
                self.reset();
                return None;
            }
        };

        match self.held {
            Some(ref mut held) if held.direction == direction => {
                if !raster_ready || now < held.next_at {
                    return None;
                }
                // Dropped frames may not trigger a burst of queued navigation;
                // a held key can only advance once per rendered UI frame.
                held.next_at = now + REPEAT_INTERVAL;
                Some(direction)
            }
            _ => {
                self.held = Some(HeldArrow {
                    direction,
                    next_at: now + INITIAL_DELAY,
                });
                Some(direction)
            }
        }
    }

    pub fn active(&self) -> bool {
        self.held.is_some()
    }

    pub fn next_repaint_delay(&self, now: Instant, raster_ready: bool) -> Option<Duration> {
        self.held
            .as_ref()
            .filter(|held| raster_ready || now < held.next_at)
            .map(|held| held.next_at.saturating_duration_since(now))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_navigation_is_immediate_then_repeats_at_expected_cadence() {
        let now = Instant::now();
        let mut held = HeldNavigation::default();
        assert_eq!(held.advance(Some(1), now, false), Some(1));
        assert_eq!(
            held.advance(Some(1), now + Duration::from_millis(150), true),
            None
        );
        assert_eq!(
            held.advance(Some(1), now + Duration::from_millis(219), true),
            None
        );
        assert_eq!(
            held.advance(Some(1), now + Duration::from_millis(220), true),
            Some(1)
        );
        assert_eq!(
            held.advance(Some(1), now + Duration::from_millis(274), true),
            None
        );
        assert_eq!(
            held.advance(Some(1), now + Duration::from_millis(275), true),
            Some(1)
        );
    }

    #[test]
    fn release_or_change_of_direction_resets_delay() {
        let now = Instant::now();
        let mut held = HeldNavigation::default();
        assert_eq!(held.advance(Some(1), now, false), Some(1));
        assert_eq!(
            held.advance(None, now + Duration::from_millis(30), false),
            None
        );
        assert_eq!(
            held.advance(Some(1), now + Duration::from_millis(31), false),
            Some(1)
        );
        assert_eq!(
            held.advance(Some(-1), now + Duration::from_millis(100), false),
            Some(-1)
        );
        assert_eq!(
            held.advance(Some(-1), now + Duration::from_millis(110), true),
            None
        );
    }

    #[test]
    fn prolonged_stall_never_causes_burst_or_backlog() {
        let now = Instant::now();
        let mut held = HeldNavigation::default();
        assert_eq!(held.advance(Some(1), now, false), Some(1));
        let after_stall = now + Duration::from_secs(3);
        assert_eq!(held.advance(Some(1), after_stall, false), None);
        assert_eq!(held.next_repaint_delay(after_stall, false), None);
        assert_eq!(held.advance(Some(1), after_stall, true), Some(1));
        assert_eq!(held.advance(Some(1), after_stall, true), None);
        assert_eq!(
            held.advance(Some(1), after_stall + Duration::from_millis(55), true),
            Some(1)
        );
        assert!(held.next_repaint_delay(after_stall, true).is_some());
    }

    #[test]
    fn invalid_directions_do_not_advance() {
        let mut held = HeldNavigation::default();
        let now = Instant::now();
        assert_eq!(held.advance(Some(0), now, true), None);
        assert_eq!(held.advance(Some(10), now, true), None);
        assert_eq!(held.next_repaint_delay(now, true), None);
    }
}

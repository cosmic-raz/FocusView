//! Pure bounded original foreground-reclaim timing. The host focuses only its own window.
use std::time::{Duration, Instant};
const DELAYS: [u64; 5] = [120, 220, 320, 420, 520];
#[derive(Default)]
pub struct Reclaim {
    due: Option<Instant>,
    step: usize,
}
impl Reclaim {
    pub fn start(&mut self, now: Instant, switch_to_external: bool) {
        self.step = 0;
        self.due = (!switch_to_external).then(|| now + Duration::from_millis(DELAYS[0]));
    }
    pub fn cancel(&mut self) {
        self.due = None;
    }
    pub fn due(&self) -> Option<Instant> {
        self.due
    }
    pub fn poll(&mut self, now: Instant, switch_to_external: bool, closing: bool) -> bool {
        if switch_to_external || closing {
            self.cancel();
            return false;
        }
        let Some(due) = self.due else {
            return false;
        };
        if now < due {
            return false;
        }
        self.step += 1;
        self.due = DELAYS
            .get(self.step)
            .map(|delay| now + Duration::from_millis(*delay));
        true
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn original_five_delays_are_cumulative_and_stop_after_the_bounded_window() {
        let begin = Instant::now();
        let mut reclaim = Reclaim::default();
        reclaim.start(begin, false);
        let mut elapsed = 0;
        for delay in DELAYS {
            elapsed += delay;
            let due = begin + Duration::from_millis(elapsed);
            assert_eq!(reclaim.due(), Some(due));
            assert!(!reclaim.poll(due - Duration::from_millis(1), false, false));
            assert!(reclaim.poll(due, false, false));
        }
        assert_eq!(elapsed, 1600);
        assert!(reclaim.due().is_none());
        assert!(!reclaim.poll(begin + Duration::from_secs(60), false, false));
    }
    #[test]
    fn changed_preference_shutdown_and_new_launch_replace_prior_focus_intent() {
        let begin = Instant::now();
        let mut reclaim = Reclaim::default();
        reclaim.start(begin, true);
        assert!(reclaim.due().is_none());
        reclaim.start(begin, false);
        assert!(!reclaim.poll(begin + Duration::from_secs(1), true, false));
        assert!(reclaim.due().is_none());
        reclaim.start(begin, false);
        assert!(!reclaim.poll(begin + Duration::from_secs(1), false, true));
        assert!(reclaim.due().is_none());
        reclaim.start(begin, false);
        assert!(reclaim.poll(begin + Duration::from_millis(120), false, false));
        let next = begin + Duration::from_millis(200);
        reclaim.start(next, false);
        assert_eq!(reclaim.due(), Some(next + Duration::from_millis(120)));
        reclaim.cancel();
        assert!(reclaim.due().is_none());
    }
}

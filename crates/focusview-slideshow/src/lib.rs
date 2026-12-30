//! Slideshow policy only. The host owns images, ordering, requests and rendering.
use std::time::{Duration, Instant};
mod playlist;
pub use playlist::{MAX_ITEMS, Playlist, path_key, same_path};

pub const INTERVALS: [u64; 4] = [2, 3, 5, 10];
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Direction {
    #[default]
    Forward,
    Backward,
}
#[derive(Debug)]
pub struct Slideshow {
    active: bool,
    paused: bool,
    direction: Direction,
    looping: bool,
    seconds: u64,
    next: Option<Instant>,
}
impl Default for Slideshow {
    fn default() -> Self {
        Self {
            active: false,
            paused: false,
            direction: Direction::Forward,
            looping: true,
            seconds: 3,
            next: None,
        }
    }
}
impl Slideshow {
    pub fn active(&self) -> bool {
        self.active
    }
    pub fn paused(&self) -> bool {
        self.paused
    }
    pub fn direction(&self) -> Direction {
        self.direction
    }
    pub fn looping(&self) -> bool {
        self.looping
    }
    pub fn seconds(&self) -> u64 {
        self.seconds
    }
    pub fn start(&mut self, now: Instant, count: usize, compare: bool) -> Result<(), &'static str> {
        if count < 2 {
            return Err("A slideshow needs at least two images.");
        }
        if compare {
            return Err("Exit compare mode before starting a slideshow.");
        }
        self.active = true;
        self.paused = false;
        self.next = Some(now + Duration::from_secs(self.seconds));
        Ok(())
    }
    pub fn stop(&mut self) {
        self.active = false;
        self.paused = false;
        self.next = None;
    }
    pub fn pause_or_resume(&mut self, now: Instant) {
        if !self.active {
            return;
        }
        self.paused = !self.paused;
        self.next = (!self.paused).then(|| now + Duration::from_secs(self.seconds));
    }
    pub fn reverse(&mut self) {
        self.direction = match self.direction {
            Direction::Forward => Direction::Backward,
            Direction::Backward => Direction::Forward,
        };
    }
    pub fn set_looping(&mut self, value: bool) {
        self.looping = value;
    }
    pub fn set_seconds(&mut self, seconds: u64, now: Instant) -> Result<(), &'static str> {
        if !INTERVALS.contains(&seconds) {
            return Err("Choose a slideshow interval of 2, 3, 5 or 10 seconds.");
        }
        self.seconds = seconds;
        if self.active && !self.paused {
            self.next = Some(now + Duration::from_secs(seconds));
        }
        Ok(())
    }
    /// Manual previous/next works while paused and does not move the timer.
    /// Reaching an unlooped boundary or losing the current item ends the session.
    pub fn step(
        &mut self,
        current: Option<usize>,
        count: usize,
        direction: Direction,
    ) -> Option<usize> {
        if !self.active {
            return None;
        }
        let Some(index) = current.filter(|&i| count >= 2 && i < count) else {
            self.stop();
            return None;
        };
        let next = match direction {
            Direction::Forward if index + 1 < count => Some(index + 1),
            Direction::Backward if index > 0 => Some(index - 1),
            Direction::Forward if self.looping => Some(0),
            Direction::Backward if self.looping => Some(count - 1),
            _ => None,
        };
        if next.is_none() {
            self.stop();
        }
        next
    }
    /// Missed ticks are discarded. Busy work never queues a catch-up burst or
    /// supersedes an unfinished navigation; the next interval starts at this tick.
    pub fn poll(
        &mut self,
        now: Instant,
        current: Option<usize>,
        count: usize,
        busy: bool,
    ) -> Option<usize> {
        if !self.active {
            return None;
        }
        if count < 2 {
            self.stop();
            return None;
        }
        if self.paused || self.next.is_none_or(|next| now < next) {
            return None;
        }
        self.next = Some(now + Duration::from_secs(self.seconds));
        if busy {
            return None;
        }
        self.step(current, count, self.direction)
    }
    pub fn repaint_after(&self, now: Instant) -> Option<Duration> {
        self.next.map(|next| next.saturating_duration_since(now))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn defaults_and_start_guards_match_reference() {
        let now = Instant::now();
        let mut state = Slideshow::default();
        assert!(!state.active());
        assert_eq!(state.seconds(), 3);
        assert!(state.looping());
        assert!(state.start(now, 1, false).is_err());
        assert!(state.start(now, 2, true).is_err());
        assert!(!state.active());
        assert_eq!(state.repaint_after(now), None);
        state.start(now, 2, false).unwrap();
        assert_eq!(
            state.poll(now + Duration::from_millis(2999), Some(0), 2, false),
            None
        );
        assert_eq!(
            state.poll(now + Duration::from_secs(3), Some(0), 2, false),
            Some(1)
        );
    }
    #[test]
    fn reverse_loop_endpoints_and_loss_of_items() {
        let now = Instant::now();
        let mut state = Slideshow::default();
        state.start(now, 3, false).unwrap();
        assert_eq!(state.step(Some(2), 3, Direction::Forward), Some(0));
        state.reverse();
        assert_eq!(state.direction(), Direction::Backward);
        assert_eq!(state.step(Some(0), 3, state.direction()), Some(2));
        state.set_looping(false);
        assert_eq!(state.step(Some(0), 3, state.direction()), None);
        assert!(!state.active());
        state.start(now, 3, false).unwrap();
        assert_eq!(state.poll(now, Some(0), 1, false), None);
        assert!(!state.active());
        state.start(now, 3, false).unwrap();
        assert_eq!(state.step(None, 3, Direction::Forward), None);
        assert!(!state.active());
        assert_eq!(state.direction(), Direction::Backward);
        assert!(!state.looping());
    }
    #[test]
    fn paused_manual_step_and_resume_have_no_elapsed_backlog() {
        let now = Instant::now();
        let mut state = Slideshow::default();
        state.start(now, 3, false).unwrap();
        state.pause_or_resume(now + Duration::from_secs(1));
        assert!(state.paused());
        assert_eq!(state.repaint_after(now), None);
        assert_eq!(
            state.poll(now + Duration::from_secs(100), Some(0), 3, false),
            None
        );
        assert_eq!(state.step(Some(0), 3, Direction::Forward), Some(1));
        assert!(state.paused());
        state.pause_or_resume(now + Duration::from_secs(100));
        assert_eq!(
            state.poll(now + Duration::from_secs(102), Some(1), 3, false),
            None
        );
        assert_eq!(
            state.poll(now + Duration::from_secs(103), Some(1), 3, false),
            Some(2)
        );
    }
    #[test]
    fn delayed_frames_and_busy_navigation_drop_ticks() {
        let now = Instant::now();
        let mut state = Slideshow::default();
        state.start(now, 4, false).unwrap();
        assert_eq!(
            state.poll(now + Duration::from_secs(30), Some(0), 4, true),
            None
        );
        assert_eq!(
            state.poll(now + Duration::from_secs(31), Some(0), 4, false),
            None
        );
        assert_eq!(
            state.poll(now + Duration::from_secs(33), Some(0), 4, false),
            Some(1)
        );
        assert_eq!(
            state.poll(now + Duration::from_secs(33), Some(1), 4, false),
            None
        );
        assert_eq!(
            state.repaint_after(now + Duration::from_secs(34)),
            Some(Duration::from_secs(2))
        );
    }
    #[test]
    fn interval_changes_and_stop_remove_scheduled_work() {
        let now = Instant::now();
        let mut state = Slideshow::default();
        state.start(now, 2, false).unwrap();
        assert!(state.set_seconds(0, now).is_err());
        assert_eq!(state.seconds(), 3);
        state.set_seconds(10, now).unwrap();
        assert_eq!(state.repaint_after(now), Some(Duration::from_secs(10)));
        state.pause_or_resume(now);
        state.set_seconds(2, now).unwrap();
        assert_eq!(state.repaint_after(now), None);
        state.pause_or_resume(now);
        assert_eq!(state.repaint_after(now), Some(Duration::from_secs(2)));
        state.stop();
        assert_eq!(state.repaint_after(now), None);
        assert_eq!(
            state.poll(now + Duration::from_secs(50), Some(0), 2, false),
            None
        );
        state.start(now, 2, false).unwrap();
        assert_eq!(state.seconds(), 2);
    }
}

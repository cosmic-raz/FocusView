//! Fixed latest-value slots for read-only workers. Sending never waits for a
//! consumer; closing wakes blocked readers and releases queued values.
use std::sync::{Arc, Condvar, Mutex, mpsc};
#[cfg(test)]
use std::time::{Duration, Instant};

struct State<T, const N: usize> {
    values: [Option<T>; N],
    closed: bool,
}
struct Shared<T, const N: usize> {
    state: Mutex<State<T, N>>,
    wake: Condvar,
}
pub struct Slots<T, const N: usize>(Arc<Shared<T, N>>);
impl<T, const N: usize> Clone for Slots<T, N> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}
impl<T, const N: usize> Default for Slots<T, N> {
    fn default() -> Self {
        assert!(N > 0);
        Self(Arc::new(Shared {
            state: Mutex::new(State {
                values: std::array::from_fn(|_| None),
                closed: false,
            }),
            wake: Condvar::new(),
        }))
    }
}
impl<T, const N: usize> Slots<T, N> {
    pub fn send(&self, slot: usize, value: T) -> Result<(), mpsc::SendError<T>> {
        let mut state = self.0.state.lock().unwrap_or_else(|p| p.into_inner());
        if state.closed {
            return Err(mpsc::SendError(value));
        }
        let old = state.values[slot].replace(value);
        drop(state);
        drop(old);
        self.0.wake.notify_one();
        Ok(())
    }
    pub fn wait_batch(&self) -> Option<[Option<T>; N]> {
        let mut state = self.0.state.lock().unwrap_or_else(|p| p.into_inner());
        while !state.closed && state.values.iter().all(Option::is_none) {
            state = self.0.wake.wait(state).unwrap_or_else(|p| p.into_inner());
        }
        if state.closed {
            return None;
        }
        Some(std::array::from_fn(|i| state.values[i].take()))
    }
    pub fn try_recv(&self) -> Result<T, mpsc::TryRecvError> {
        let mut state = self.0.state.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(value) = state.values.iter_mut().find_map(Option::take) {
            Ok(value)
        } else if state.closed {
            Err(mpsc::TryRecvError::Disconnected)
        } else {
            Err(mpsc::TryRecvError::Empty)
        }
    }
    #[cfg(test)]
    pub fn recv_timeout(&self, timeout: Duration) -> Result<T, mpsc::RecvTimeoutError> {
        let started = Instant::now();
        let mut state = self.0.state.lock().unwrap_or_else(|p| p.into_inner());
        loop {
            if let Some(value) = state.values.iter_mut().find_map(Option::take) {
                return Ok(value);
            }
            if state.closed {
                return Err(mpsc::RecvTimeoutError::Disconnected);
            }
            let remaining = timeout.saturating_sub(started.elapsed());
            if remaining.is_zero() {
                return Err(mpsc::RecvTimeoutError::Timeout);
            }
            let (next, _) = self
                .0
                .wake
                .wait_timeout(state, remaining)
                .unwrap_or_else(|p| p.into_inner());
            state = next;
        }
    }
    pub fn close(&self) {
        let mut state = self.0.state.lock().unwrap_or_else(|p| p.into_inner());
        state.closed = true;
        let values: [Option<T>; N] = std::array::from_fn(|i| state.values[i].take());
        drop(state);
        drop(values);
        self.0.wake.notify_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Weak, mpsc};
    #[test]
    fn stalled_consumer_retains_only_the_latest_value_for_each_pane() {
        let slots = Slots::<Arc<usize>, 2>::default();
        let old = Arc::new(0);
        let weak = Arc::downgrade(&old);
        slots.send(0, old).unwrap();
        for i in 1..10_000 {
            slots.send(i % 2, Arc::new(i)).unwrap();
        }
        assert!(Weak::upgrade(&weak).is_none());
        let batch = slots.wait_batch().unwrap();
        assert_eq!(**batch[0].as_ref().unwrap(), 9_998);
        assert_eq!(**batch[1].as_ref().unwrap(), 9_999);
        assert_eq!(slots.try_recv(), Err(mpsc::TryRecvError::Empty));
    }
    #[test]
    fn closing_full_slots_releases_values_and_refuses_late_producers() {
        let slots = Slots::<Arc<usize>, 1>::default();
        let value = Arc::new(7);
        let weak = Arc::downgrade(&value);
        slots.send(0, value).unwrap();
        slots.close();
        assert!(weak.upgrade().is_none());
        assert!(slots.send(0, Arc::new(8)).is_err());
        assert_eq!(slots.try_recv(), Err(mpsc::TryRecvError::Disconnected));
        assert!(slots.wait_batch().is_none());
    }
    #[test]
    fn close_wakes_a_waiting_worker_without_another_job() {
        let slots = Slots::<usize, 1>::default();
        let worker = slots.clone();
        let (entered, observed) = mpsc::channel();
        let join = std::thread::spawn(move || {
            entered.send(()).unwrap();
            worker.wait_batch()
        });
        observed.recv_timeout(Duration::from_secs(4)).unwrap();
        slots.close();
        assert!(join.join().unwrap().is_none());
    }
}

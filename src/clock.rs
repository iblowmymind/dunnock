//! Host time that follows the machine.
//!
//! The emulated machine keeps emulated time, which stops when it is paused
//! and runs fast when it is not throttled.  Its host-side helpers (the
//! local network servers on their threads, a printer deciding that a job
//! has ended) wait in host time.  A [`RunClock`] is host time that passes
//! only while the machine comes by, so a pause does not time a connection
//! out or cut a print job in two.

use std::sync::Mutex;
use std::time::{Duration, Instant};

pub struct RunClock(Mutex<(Instant, Duration)>);

impl Default for RunClock {
    fn default() -> RunClock {
        RunClock(Mutex::new((Instant::now(), Duration::ZERO)))
    }
}

impl RunClock {
    /// The longest one visit from the machine counts for: a pause shows as
    /// a gap between visits.
    pub const MAX_STEP: Duration = Duration::from_millis(100);

    /// The machine came by (it polled the device, or sent to it).
    pub fn tick(&self) {
        let (last, time) = &mut *self.0.lock().unwrap();
        let now = Instant::now();
        *time += now.duration_since(*last).min(Self::MAX_STEP);
        *last = now;
    }

    /// The time passed over all visits.
    pub fn now(&self) -> Duration {
        self.0.lock().unwrap().1
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_gap_between_visits_counts_as_one_step() {
        let clock = RunClock::default();
        clock.tick();
        let before = clock.now();
        std::thread::sleep(Duration::from_millis(250));
        assert_eq!(clock.now(), before, "no time passes between visits");
        clock.tick();
        assert_eq!(clock.now() - before, RunClock::MAX_STEP);
    }
}

//! Keeping a machine to its speed limit.

use crate::config::SpeedLimit;
use std::time::{Duration, Instant};

/// The most emulated time run at once: input and the display wait no
/// longer than this for the machine.
const SLICE: Duration = Duration::from_millis(2);
/// The machine sleeps until this much host time is due.
const TICK: Duration = Duration::from_millis(1);
/// The most host time made up for after the host has stalled.
const CATCH_UP: Duration = Duration::from_millis(100);

/// What the runner does next.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Turn {
    /// The machine is ahead: sleep this long.
    Wait(Duration),
    /// Run this much emulated time.
    Run(Duration),
}

/// The turn at `now` under `limit`. `paid` is the host time the machine has
/// run up to; what does not fit in one slice stays owing for the next turn.
pub(super) fn turn(limit: SpeedLimit, paid: &mut Instant, now: Instant) -> Turn {
    let Some(factor) = limit.factor() else { return Turn::Run(SLICE) };
    let due = now.duration_since(*paid).min(CATCH_UP);
    if due < TICK {
        return Turn::Wait(TICK - due);
    }
    let emulated = due.mul_f64(factor).min(SLICE);
    *paid = now - due.saturating_sub(emulated.div_f64(factor));
    Turn::Run(emulated)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The emulated time run in one second of host time under `limit`, on
    /// a host that emulates in no time.
    fn ran_in_a_second(limit: SpeedLimit) -> f64 {
        let start = Instant::now();
        let (mut paid, mut now, mut ran) = (start, start, Duration::ZERO);
        while now < start + Duration::from_secs(1) {
            match turn(limit, &mut paid, now) {
                Turn::Wait(wait) => now += wait,
                Turn::Run(emulated) => ran += emulated,
            }
        }
        ran.as_secs_f64()
    }

    #[test]
    fn a_machine_runs_at_the_percentage_it_is_limited_to() {
        for percent in [25, 50, 100, 137, 200, 1000] {
            let ran = ran_in_a_second(SpeedLimit::Percent(percent));
            let wanted = f64::from(percent) / 100.0;
            assert!((ran / wanted - 1.0).abs() < 0.01, "{percent}%: {ran} s");
        }
    }

    #[test]
    fn without_a_limit_the_machine_never_waits() {
        let now = Instant::now();
        assert_eq!(turn(SpeedLimit::Unlimited, &mut now.clone(), now), Turn::Run(SLICE));
    }

    #[test]
    fn a_stalled_host_makes_up_a_tenth_of_a_second_at_most() {
        let start = Instant::now();
        let (mut paid, now) = (start, start + Duration::from_secs(5));
        let mut ran = Duration::ZERO;
        while let Turn::Run(emulated) = turn(SpeedLimit::Percent(50), &mut paid, now) {
            ran += emulated;
        }
        assert!(ran <= CATCH_UP / 2 && ran >= CATCH_UP / 2 - TICK, "{ran:?}");
    }
}

//! Settings ▸ General ▸ Speed limit: a slider from 25% to no limit,
//! settling on the usual speeds, with the value typed beside it.

use crate::config::SpeedLimit;
use crate::frontend::slider::{self, Notch};
use eframe::egui;

const MIN: f32 = SpeedLimit::MIN_PERCENT as f32;
const MAX: f32 = SpeedLimit::MAX_PERCENT as f32;
/// Where 300% sits along the slider: up to it the slider is a log scale
/// (each doubling as wide), past it a steeper one.
const KNEE: f32 = 0.75;
const KNEE_PERCENT: f32 = 300.;
/// Where `SpeedLimit::MAX_PERCENT` is: a little short of the right end,
/// which is no limit.
const TOP: f32 = 0.97;

fn position(limit: SpeedLimit) -> f32 {
    match limit {
        SpeedLimit::Unlimited => 1.,
        SpeedLimit::Percent(p) if p as f32 <= KNEE_PERCENT => KNEE * (p as f32 / MIN).ln() / (KNEE_PERCENT / MIN).ln(),
        SpeedLimit::Percent(p) => KNEE + (TOP - KNEE) * (p as f32 / KNEE_PERCENT).ln() / (MAX / KNEE_PERCENT).ln(),
    }
}

/// The limit at `position`: whole percents up to 300%, tens past it.
fn limit_at(position: f32) -> SpeedLimit {
    if position >= 1. {
        return SpeedLimit::Unlimited;
    }
    let percent = if position <= KNEE {
        (MIN * (KNEE_PERCENT / MIN).powf(position / KNEE)).round()
    } else {
        let along = ((position - KNEE) / (TOP - KNEE)).min(1.);
        (KNEE_PERCENT * (MAX / KNEE_PERCENT).powf(along) / 10.).round() * 10.
    };
    SpeedLimit::Percent(percent.clamp(MIN, MAX) as u32)
}

pub(super) fn speed_limit(ui: &mut egui::Ui, limit: &mut SpeedLimit) {
    let marked = [25, 50, 100, 200, 300].map(SpeedLimit::Percent).into_iter().chain([SpeedLimit::Unlimited]);
    let notches: Vec<_> = marked.map(|limit| Notch { at: position(limit), label: Some(limit.label()) }).collect();
    let mut at = position(*limit);
    if slider::notched(ui, &mut at, &notches).changed() {
        *limit = limit_at(at);
    }
    if let Some(typed) = slider::value_field(ui, "speed-limit", limit.label(), SpeedLimit::parse) {
        *limit = typed;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_speed_limit_slider_runs_from_a_quarter_to_no_limit() {
        assert_eq!(limit_at(0.), SpeedLimit::Percent(25));
        assert_eq!(limit_at(1.), SpeedLimit::Unlimited);
        assert_eq!(position(SpeedLimit::Unlimited), 1.);
        for percent in [25, 50, 100, 137, 200, 300, 500, 1000] {
            let limit = SpeedLimit::Percent(percent);
            assert_eq!(limit_at(position(limit)), limit, "{percent}%");
            assert!(position(limit) < 1.);
        }
        // Each doubling up to 300% is as wide, and wider than past it.
        let width = |a, b| position(SpeedLimit::Percent(b)) - position(SpeedLimit::Percent(a));
        assert!((width(25, 50) - width(100, 200)).abs() < 1e-5);
        assert!(width(300, 600) < width(100, 200));
    }
}

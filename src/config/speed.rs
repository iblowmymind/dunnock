//! How fast a machine may run.

/// How fast the window runs a machine (Settings > General > Speed limit):
/// a share of the real machine's speed, or as fast as the host allows.
/// Files hold it as text: "150%", or "unlimited".
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpeedLimit {
    /// This many percent of the real machine's speed (`MIN_PERCENT` to
    /// `MAX_PERCENT`).
    Percent(u32),
    /// As fast as the host allows.
    Unlimited,
}

impl SpeedLimit {
    /// The real machine's speed.
    pub const REAL: Self = Self::Percent(100);
    /// The least and the most a limit can be.
    pub const MIN_PERCENT: u32 = 25;
    pub const MAX_PERCENT: u32 = 1000;

    pub fn label(self) -> String {
        match self {
            Self::Percent(percent) => format!("{percent}%"),
            Self::Unlimited => "Unlimited".into(),
        }
    }

    /// A limit as typed: "150", "150%", "unlimited"; None if it is not one.
    /// A percentage out of range is brought into it.
    pub fn parse(text: &str) -> Option<Self> {
        let text = text.trim();
        if text.eq_ignore_ascii_case("unlimited") {
            return Some(Self::Unlimited);
        }
        let percent: f64 = text.trim_end_matches('%').trim_end().parse().ok()?;
        let (min, max) = (f64::from(Self::MIN_PERCENT), f64::from(Self::MAX_PERCENT));
        percent.is_finite().then(|| Self::Percent(percent.round().clamp(min, max) as u32))
    }

    /// The machine's rate as a multiple of the real one's; None when there
    /// is no limit.
    pub fn factor(self) -> Option<f64> {
        match self {
            Self::Percent(percent) => Some(f64::from(percent) / 100.0),
            Self::Unlimited => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_limit_reads_back_as_shown_and_stays_in_range() {
        for limit in [SpeedLimit::Percent(25), SpeedLimit::REAL, SpeedLimit::Percent(1000), SpeedLimit::Unlimited] {
            assert_eq!(SpeedLimit::parse(&limit.label()), Some(limit));
        }
        assert_eq!(SpeedLimit::parse(" 150 % "), Some(SpeedLimit::Percent(150)));
        assert_eq!(SpeedLimit::parse("0"), Some(SpeedLimit::Percent(25)));
        assert_eq!(SpeedLimit::parse("99999"), Some(SpeedLimit::Percent(1000)));
        for bad in ["", "%", "fast", "nan", "inf"] {
            assert_eq!(SpeedLimit::parse(bad), None, "{bad}");
        }
    }
}

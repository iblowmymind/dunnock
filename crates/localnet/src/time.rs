//! Calendar time on the host: dates and times without a time zone, the
//! host's offset from UTC, and signed calendar offsets that move a clock.
//! Shared by the servers' time service and the emulator's configuration.

/// A signed calendar offset: years and months move the date by calendar
/// (a day past the month's end becomes its last day), the rest by time.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ClockOffset {
    pub years: i64,
    pub months: i64,
    pub days: i64,
    pub hours: i64,
    pub minutes: i64,
    pub seconds: i64,
}

impl ClockOffset {
    /// 28 years back: the same weekdays and leap years, before 2000 (what
    /// Darkstar calls Y2K compensation).
    pub const Y2K: ClockOffset = ClockOffset { years: -28, months: 0, days: 0, hours: 0, minutes: 0, seconds: 0 };

    pub fn is_zero(&self) -> bool {
        *self == ClockOffset::default()
    }

    pub fn apply(&self, unix: i64) -> i64 {
        let d = DateTime::from_unix(unix);
        let m = d.year as i64 * 12 + d.month as i64 - 1 + self.years * 12 + self.months;
        let (year, month) = (m.div_euclid(12).clamp(1, 9999) as i32, m.rem_euclid(12) as u32 + 1);
        let day = d.day.min(DateTime::days_in_month(year, month));
        let moved = DateTime { year, month, day, ..d }.unix_seconds();
        moved + self.days * 86_400 + self.hours * 3600 + self.minutes * 60 + self.seconds
    }

    /// "-28y", "+1d -3h", "2mo"...: signed numbers with units y, mo, d, h, m, s.
    pub fn parse(s: &str) -> Option<ClockOffset> {
        let mut o = ClockOffset::default();
        let t: String = s.chars().filter(|c| !c.is_whitespace()).collect();
        let b = t.as_bytes();
        let mut i = 0;
        if b.is_empty() {
            return None;
        }
        while i < b.len() {
            let start = i;
            if b[i] == b'+' || b[i] == b'-' {
                i += 1;
            }
            while i < b.len() && b[i].is_ascii_digit() {
                i += 1;
            }
            let n: i64 = t[start..i].parse().ok()?;
            let u = i;
            while i < b.len() && b[i].is_ascii_alphabetic() {
                i += 1;
            }
            match &t[u..i] {
                "y" => o.years += n,
                "mo" => o.months += n,
                "d" => o.days += n,
                "h" => o.hours += n,
                "m" => o.minutes += n,
                "s" => o.seconds += n,
                _ => return None,
            }
        }
        Some(o)
    }
}

impl std::fmt::Display for ClockOffset {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        if self.is_zero() {
            return write!(f, "0s");
        }
        let mut first = true;
        for (n, u) in [(self.years, "y"), (self.months, "mo"), (self.days, "d"), (self.hours, "h"), (self.minutes, "m"), (self.seconds, "s")] {
            if n != 0 {
                if !first {
                    write!(f, " ")?;
                }
                write!(f, "{n:+}{u}")?;
                first = false;
            }
        }
        Ok(())
    }
}

/// The host's offset from UTC in seconds (0 where it cannot be found).
pub fn host_utc_offset() -> i64 {
    #[cfg(unix)]
    {
        #[repr(C)]
        struct Tm {
            sec: i32,
            min: i32,
            hour: i32,
            mday: i32,
            mon: i32,
            year: i32,
            wday: i32,
            yday: i32,
            isdst: i32,
            gmtoff: std::os::raw::c_long,
            zone: *const std::os::raw::c_char,
        }
        extern "C" {
            fn time(t: *mut i64) -> i64;
            fn localtime_r(t: *const i64, out: *mut Tm) -> *mut Tm;
        }
        // SAFETY: localtime_r fills the caller's struct and keeps no reference.
        unsafe {
            let now = time(std::ptr::null_mut());
            let mut tm: Tm = std::mem::zeroed();
            if !localtime_r(&now, &mut tm).is_null() {
                return tm.gmtoff as i64;
            }
        }
    }
    0
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct DateTime {
    pub year: i32,
    pub month: u32,
    pub day: u32,
    pub hour: u32,
    pub minute: u32,
    pub second: u32,
}

impl DateTime {
    pub const fn new(year: i32, month: u32, day: u32, hour: u32, minute: u32, second: u32) -> Self {
        DateTime { year, month, day, hour, minute, second }
    }

    /// Days since 1970-01-01 of a civil date (proleptic Gregorian).
    fn days_from_civil(y: i32, m: u32, d: u32) -> i64 {
        let y = if m <= 2 { y - 1 } else { y } as i64;
        let era = if y >= 0 { y } else { y - 399 } / 400;
        let yoe = y - era * 400;
        let m = m as i64;
        let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d as i64 - 1;
        let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
        era * 146_097 + doe - 719_468
    }

    fn civil_from_days(z: i64) -> (i32, u32, u32) {
        let z = z + 719_468;
        let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
        let doe = z - era * 146_097;
        let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
        let y = yoe + era * 400;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
        let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
        ((if m <= 2 { y + 1 } else { y }) as i32, m, d)
    }

    pub fn unix_seconds(&self) -> i64 {
        Self::days_from_civil(self.year, self.month, self.day) * 86_400
            + (self.hour * 3600 + self.minute * 60 + self.second) as i64
    }

    pub fn from_unix(s: i64) -> DateTime {
        let (year, month, day) = Self::civil_from_days(s.div_euclid(86_400));
        let r = s.rem_euclid(86_400) as u32;
        DateTime { year, month, day, hour: r / 3600, minute: r / 60 % 60, second: r % 60 }
    }

    /// The host's local time.
    pub fn now() -> DateTime {
        use std::time::{SystemTime, UNIX_EPOCH};
        let s = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
        Self::from_unix(s as i64 + host_utc_offset())
    }

    pub fn valid(&self) -> bool {
        (1901..=2036).contains(&self.year)
            && (1..=12).contains(&self.month)
            && self.day >= 1
            && self.day <= Self::days_in_month(self.year, self.month)
            && self.hour < 24
            && self.minute < 60
            && self.second < 60
    }

    pub fn days_in_month(y: i32, m: u32) -> u32 {
        match m {
            2 if (y % 4 == 0 && y % 100 != 0) || y % 400 == 0 => 29,
            2 => 28,
            4 | 6 | 9 | 11 => 30,
            _ => 31,
        }
    }

    /// Parse `YYYY-MM-DD`, `YYYY-MM-DD HH:MM[:SS]` (or with a `T`).
    pub fn parse(s: &str) -> Option<DateTime> {
        let s = s.trim();
        let (date, time) = match s.split_once([' ', 'T']) {
            Some((d, t)) => (d, Some(t.trim())),
            None => (s, None),
        };
        let mut d = date.split('-');
        let year = d.next()?.parse().ok()?;
        let month = d.next()?.parse().ok()?;
        let day = d.next()?.parse().ok()?;
        let (mut hour, mut minute, mut second) = (0, 0, 0);
        if let Some(t) = time {
            let mut p = t.split(':');
            hour = p.next()?.parse().ok()?;
            minute = p.next()?.parse().ok()?;
            second = p.next().map(|v| v.parse().ok()).unwrap_or(Some(0))?;
        }
        let dt = DateTime { year, month, day, hour, minute, second };
        dt.valid().then_some(dt)
    }

    pub fn date_string(&self) -> String {
        format!("{:04}-{:02}-{:02}", self.year, self.month, self.day)
    }
}

impl std::fmt::Display for DateTime {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "{:04}-{:02}-{:02} {:02}:{:02}:{:02}", self.year, self.month, self.day, self.hour, self.minute, self.second)
    }
}

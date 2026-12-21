//! The calendar a rule may read: `context.weekday`, `context.hour` and
//! `context.minute`, the time `now` shows in the tenant's time zone.
//!
//! The runtime works them out, with the time zone database, so a rule
//! compares small numbers and never does calendar arithmetic: rules, proofs
//! and SQL read them alike, and a change to daylight saving time needs no
//! rule to know of it.

use serde::{Deserialize, Serialize};

/// A part of the calendar a rule reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Part {
    /// 1 (Monday) to 7 (Sunday).
    Weekday,
    /// 0 to 23.
    Hour,
    /// 0 to 59.
    Minute,
}

impl Part {
    pub const ALL: [Part; 3] = [Part::Weekday, Part::Hour, Part::Minute];

    /// Its name in rules, `context.<name>`.
    pub fn name(self) -> &'static str {
        match self {
            Part::Weekday => "weekday",
            Part::Hour => "hour",
            Part::Minute => "minute",
        }
    }

    pub fn named(name: &str) -> Option<Part> {
        Part::ALL.into_iter().find(|p| p.name() == name)
    }

    /// The values it takes, inclusive.
    pub fn range(self) -> (i64, i64) {
        match self {
            Part::Weekday => (1, 7),
            Part::Hour => (0, 23),
            Part::Minute => (0, 59),
        }
    }

    /// Its parameter in generated SQL, `:clock_<name>`.
    pub fn param(self) -> String {
        format!("clock_{}", self.name())
    }

    pub fn of_param(name: &str) -> Option<Part> {
        name.strip_prefix("clock_").and_then(Part::named)
    }
}

/// The calendar at one moment, in one time zone.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Clock {
    pub weekday: i64,
    pub hour: i64,
    pub minute: i64,
}

impl Clock {
    /// `now` (Unix seconds) in `time_zone`, an IANA name such as
    /// `Europe/Belgrade`; UTC without one, or with a name the time zone
    /// database does not know.
    pub fn at(now: i64, time_zone: Option<&str>) -> Clock {
        let tz = time_zone
            .and_then(|z| jiff::tz::TimeZone::get(z).ok())
            .unwrap_or(jiff::tz::TimeZone::UTC);
        let t = jiff::Timestamp::from_second(now)
            .unwrap_or(jiff::Timestamp::UNIX_EPOCH)
            .to_zoned_datetime(tz);
        Clock {
            weekday: i64::from(jiff::civil::Weekday::Monday.until(t.weekday())) + 1,
            hour: i64::from(t.hour()),
            minute: i64::from(t.minute()),
        }
    }

    /// Its SQL parameters, by name (`clock_hour`), as generated SQL names
    /// them.
    pub fn params(&self) -> [(String, i64); 3] {
        Part::ALL.map(|p| (p.param(), self.get(p)))
    }

    pub fn get(&self, part: Part) -> i64 {
        match part {
            Part::Weekday => self.weekday,
            Part::Hour => self.hour,
            Part::Minute => self.minute,
        }
    }
}

impl Default for Clock {
    /// The Unix epoch, in UTC.
    fn default() -> Clock {
        Clock::at(0, None)
    }
}

/// Whether the time zone database knows `name`.
pub fn known(name: &str) -> bool {
    jiff::tz::TimeZone::get(name).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_clock_reads_the_time_zone_and_its_daylight_saving() {
        // 2026-07-06 07:30 UTC, a Monday.
        let summer = 1_783_323_000;
        assert_eq!(
            Clock::at(summer, None),
            Clock {
                weekday: 1,
                hour: 7,
                minute: 30
            }
        );
        let local = Clock::at(summer, Some("Europe/Belgrade"));
        assert_eq!((local.weekday, local.hour), (1, 9));
        // In winter the same zone is an hour from UTC.
        let winter = summer - 180 * 86_400;
        assert_eq!(Clock::at(winter, Some("Europe/Belgrade")).hour, 8);
        // A day earlier across the date line.
        assert_eq!(Clock::at(summer, Some("Pacific/Honolulu")).weekday, 7);
        assert_eq!(
            Clock::at(summer, Some("Nowhere/Else")),
            Clock::at(summer, None)
        );
        assert!(known("America/New_York") && !known("Nowhere/Else"));
    }
}

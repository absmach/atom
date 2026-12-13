use crate::error::AppError;
use chrono::{DateTime, NaiveTime, TimeZone, Utc};
use chrono_tz::Tz;

pub(super) fn parse(
    zone: &str,
    daily_at: Option<&str>,
) -> Result<(Tz, Option<NaiveTime>), AppError> {
    let zone = zone
        .parse()
        .map_err(|_| AppError::bad_request("invalid timezone"))?;
    let time = daily_at
        .map(|text| {
            let bytes = text.as_bytes();
            if bytes.len() != 5
                || bytes[2] != b':'
                || !bytes[..2].iter().chain(&bytes[3..]).all(u8::is_ascii_digit)
            {
                return Err(AppError::bad_request("daily_at must be HH:MM"));
            }
            NaiveTime::parse_from_str(text, "%H:%M")
                .map_err(|_| AppError::bad_request("daily_at must be HH:MM"))
        })
        .transpose()?;
    Ok((zone, time))
}

pub(super) fn next_due(zone: Tz, time: NaiveTime, after: i64) -> Result<i64, AppError> {
    let mut local_date = timestamp(after)?.with_timezone(&zone).date_naive();
    loop {
        // In a fall-back fold the earliest instance is the only occurrence.
        // Gaps (including a skipped civil day) have no instance to run.
        if let Some(candidate) = zone
            .from_local_datetime(&local_date.and_time(time))
            .earliest()
        {
            if candidate.timestamp() > after {
                return Ok(candidate.timestamp());
            }
        }
        local_date = local_date.succ_opt().ok_or_else(invalid_timestamp)?;
    }
}

pub(super) fn occurrence(zone: Tz, due_at: i64) -> Result<String, AppError> {
    Ok(timestamp(due_at)?
        .with_timezone(&zone)
        .date_naive()
        .to_string())
}

fn timestamp(seconds: i64) -> Result<DateTime<Utc>, AppError> {
    DateTime::from_timestamp(seconds, 0).ok_or_else(invalid_timestamp)
}

fn invalid_timestamp() -> AppError {
    AppError::bad_request("invalid schedule timestamp")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn utc(value: &str) -> i64 {
        DateTime::parse_from_rfc3339(value).unwrap().timestamp()
    }

    #[test]
    fn daily_schedule_skips_spring_gap_and_picks_first_fall_fold() {
        let (zone, time) = parse("America/New_York", Some("02:30")).unwrap();
        assert_eq!(
            next_due(zone, time.unwrap(), utc("2026-03-08T00:00:00Z")).unwrap(),
            utc("2026-03-09T06:30:00Z"),
        );
        let (_, time) = parse("America/New_York", Some("01:30")).unwrap();
        let time = time.unwrap();
        let first = next_due(zone, time, utc("2026-11-01T00:00:00Z")).unwrap();
        assert_eq!(first, utc("2026-11-01T05:30:00Z"));
        assert_eq!(occurrence(zone, first).unwrap(), "2026-11-01");
        assert_eq!(
            next_due(zone, time, first).unwrap(),
            utc("2026-11-02T06:30:00Z")
        );
    }

    #[test]
    fn next_due_after_restart_coalesces_missed_days() {
        let (zone, time) = parse("Asia/Kolkata", Some("09:00")).unwrap();
        let after = utc("2026-12-13T08:00:00Z");
        assert_eq!(
            next_due(zone, time.unwrap(), after).unwrap(),
            utc("2026-12-14T03:30:00Z")
        );
        assert!(parse("invalid", None).is_err());
        assert!(parse("UTC", Some("9:00")).is_err());
        assert!(parse("UTC", Some("24:00")).is_err());
    }
}

//! Shared time formatting and local-day arithmetic (English only).

use chrono::{DateTime, Duration, NaiveDate, TimeZone};

use crate::model::Instant;
use crate::settings::TimeFormat;

/// Clock time as the menu shows it: "14:05" or "2:05 PM".
pub fn clock<Tz: TimeZone>(t: Instant, tz: &Tz, format: TimeFormat) -> String
where
    Tz::Offset: std::fmt::Display,
{
    let local: DateTime<Tz> = t.with_timezone(tz);
    match format {
        TimeFormat::Military => local.format("%H:%M").to_string(),
        TimeFormat::AmPm => local.format("%-I:%M %p").to_string(),
    }
}

/// `DateComponentsFormatter` (.abbreviated, units day/hour/minute) between two
/// instants: "5m", "1h 5m", "2d 3h". Seconds are truncated toward zero and
/// zero-valued units are dropped; a negative span gets a leading "-" ("-1h 1m").
pub fn duration_abbrev(from: Instant, to: Instant) -> String {
    let mins_total = (to - from).num_minutes();
    let magnitude = mins_total.abs();
    let (days, hours, mins) = (magnitude / (24 * 60), (magnitude / 60) % 24, magnitude % 60);
    let parts: Vec<String> = [(days, "d"), (hours, "h"), (mins, "m")]
        .iter()
        .filter(|(n, _)| *n > 0)
        .map(|(n, unit)| format!("{n}{unit}"))
        .collect();
    match (parts.is_empty(), mins_total < 0) {
        (true, _) => "0m".to_string(),
        (false, true) => format!("-{}", parts.join(" ")),
        (false, false) => parts.join(" "),
    }
}

/// Local midnight of `date`. If midnight does not exist (a DST gap) the first
/// valid local time after it is used, like `Calendar.startOfDay`.
fn local_midnight<Tz: TimeZone>(date: NaiveDate, tz: &Tz) -> Instant {
    let midnight = date.and_hms_opt(0, 0, 0).expect("midnight is valid");
    (0..=3)
        .find_map(|hours| tz.from_local_datetime(&(midnight + Duration::hours(hours))).earliest())
        .expect("a DST gap is shorter than three hours")
        .to_utc()
}

/// Midnight starting the local day that contains `t`.
pub fn start_of_day<Tz: TimeZone>(t: Instant, tz: &Tz) -> Instant {
    start_of_day_after(t, 0, tz)
}

/// Midnight starting the local day `days` calendar days after the one
/// containing `t` (a calendar step, so a DST day is 23 or 25 hours long).
pub fn start_of_day_after<Tz: TimeZone>(t: Instant, days: i64, tz: &Tz) -> Instant {
    let date = t.with_timezone(tz).date_naive() + Duration::days(days);
    local_midnight(date, tz)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::at;
    use chrono::FixedOffset;

    #[test]
    fn duration_abbrev_matches_date_components_formatter() {
        // Ground truth printed by DateComponentsFormatter(.abbreviated, minute/hour/day).
        let cases: [(i64, &str); 17] = [
            (0, "0m"),
            (30, "0m"),
            (59, "0m"),
            (60, "1m"),
            (119, "1m"),
            (3599, "59m"),
            (3600, "1h"),
            (3660, "1h 1m"),
            (7199, "1h 59m"),
            (86399, "23h 59m"),
            (86400, "1d"),
            (90000, "1d 1h"),
            (90060, "1d 1h 1m"),
            (266520, "3d 2h 2m"),
            (-30, "0m"),
            (-90, "-1m"),
            (-3660, "-1h 1m"),
        ];
        for (secs, expected) in cases {
            assert_eq!(duration_abbrev(at(0), at(secs)), expected, "{secs}s");
        }
        assert_eq!(duration_abbrev(at(0), at(-86400)), "-1d");
    }

    #[test]
    fn clock_formats() {
        let tz = FixedOffset::east_opt(3600).unwrap();
        let t = at(0); // 2026-05-09 06:13:20 UTC
        assert_eq!(clock(t, &tz, TimeFormat::Military), "07:13");
        assert_eq!(clock(t, &tz, TimeFormat::AmPm), "7:13 AM");
        assert_eq!(clock(at(8 * 3600), &tz, TimeFormat::AmPm), "3:13 PM");
    }
}

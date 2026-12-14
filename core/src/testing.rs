//! Test fixtures shared by the policy modules.

use chrono::{DateTime, FixedOffset, LocalResult, NaiveDate, NaiveDateTime, TimeZone, Utc};

use crate::model::{Calendar, Event, EventStatus, Instant, Rgb};
use crate::settings::Settings;

/// The Swift tests' reference instant: `Date(timeIntervalSinceReferenceDate: 800_000_000)`.
pub const NOW_UNIX: i64 = 800_000_000 + 978_307_200;

pub fn now() -> Instant {
    at(0)
}

/// `now` plus `secs` seconds.
pub fn at(secs: i64) -> Instant {
    DateTime::from_timestamp(NOW_UNIX + secs, 0).unwrap()
}

pub fn utc() -> Utc {
    Utc
}

/// A confirmed timed event with a meeting-less, attendee-less skeleton.
pub fn event(id: &str, start: Instant, end: Instant) -> Event {
    Event {
        id: id.to_string(),
        last_modified: None,
        calendar: Calendar { id: "cal".into(), title: "Work".into(), source: "Google".into(), email: None, color: Rgb::default() },
        title: id.to_string(),
        status: EventStatus::Confirmed,
        participation: Default::default(),
        meeting_link: None,
        alternate_links: Vec::new(),
        organizer: None,
        url: None,
        conference_url: None,
        calendar_open_url: None,
        notes: None,
        location: None,
        start,
        end,
        is_all_day: false,
        recurrent: false,
        attendees: Vec::new(),
    }
}

/// An event starting `starts_in` seconds from [`now`] and lasting `duration` seconds.
pub fn event_in(id: &str, starts_in: i64, duration: i64) -> Event {
    event(id, at(starts_in), at(starts_in + duration))
}

pub fn with_link(mut event: Event) -> Event {
    event.meeting_link = Some(crate::links::MeetingLink {
        service: None,
        url: "https://meet.example.com/abc".parse().unwrap(),
    });
    event
}

pub fn settings_with_calendar() -> Settings {
    let mut settings = Settings::default();
    settings.selected_calendar_ids.insert(settings.provider, vec!["cal".into()]);
    settings
}

/// Europe/Kyiv in 2026: UTC+2, UTC+3 from 2026-03-29T01:00Z to 2026-10-25T01:00Z.
#[derive(Debug, Clone, Copy)]
pub struct Kyiv2026;

#[derive(Debug, Clone, Copy)]
pub struct KyivOffset(FixedOffset);

impl chrono::Offset for KyivOffset {
    fn fix(&self) -> FixedOffset {
        self.0
    }
}

impl std::fmt::Display for KyivOffset {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}

impl Kyiv2026 {
    fn offset_at_utc(utc: NaiveDateTime) -> KyivOffset {
        let from = NaiveDate::from_ymd_opt(2026, 3, 29).unwrap().and_hms_opt(1, 0, 0).unwrap();
        let to = NaiveDate::from_ymd_opt(2026, 10, 25).unwrap().and_hms_opt(1, 0, 0).unwrap();
        let hours = if (from..to).contains(&utc) { 3 } else { 2 };
        KyivOffset(FixedOffset::east_opt(hours * 3600).unwrap())
    }
}

impl TimeZone for Kyiv2026 {
    type Offset = KyivOffset;

    fn from_offset(_: &KyivOffset) -> Self {
        Kyiv2026
    }

    fn offset_from_local_date(&self, local: &NaiveDate) -> LocalResult<KyivOffset> {
        self.offset_from_local_datetime(&local.and_hms_opt(12, 0, 0).unwrap())
    }

    fn offset_from_local_datetime(&self, local: &NaiveDateTime) -> LocalResult<KyivOffset> {
        let mut valid: Vec<KyivOffset> = [2, 3]
            .into_iter()
            .map(|h| KyivOffset(FixedOffset::east_opt(h * 3600).unwrap()))
            .filter(|o| Self::offset_at_utc(*local - chrono::Duration::seconds(o.0.local_minus_utc().into())).0 == o.0)
            .collect();
        match valid.len() {
            0 => LocalResult::None,
            1 => LocalResult::Single(valid.remove(0)),
            _ => LocalResult::Ambiguous(valid[1], valid[0]),
        }
    }

    fn offset_from_utc_date(&self, utc: &NaiveDate) -> KyivOffset {
        Self::offset_at_utc(utc.and_hms_opt(12, 0, 0).unwrap())
    }

    fn offset_from_utc_datetime(&self, utc: &NaiveDateTime) -> KyivOffset {
        Self::offset_at_utc(*utc)
    }
}

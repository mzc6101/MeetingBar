//! Provider-neutral calendar data (port of `MBEvent.swift` / `MBCalendar.swift`).

use chrono::{DateTime, Local, TimeZone, Timelike, Utc};
use serde::{Deserialize, Serialize};

use crate::links::{self, LinkSources, MeetingLink};

pub type Instant = DateTime<Utc>;

/// An sRGB colour, used for calendar colour dots.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub struct Rgb(pub u8, pub u8, pub u8);

impl Rgb {
    /// Parses `#RRGGBB` / `RRGGBB`; falls back to grey like `hexStringToUIColor`.
    pub fn from_hex(hex: &str) -> Rgb {
        let h = hex.trim().trim_start_matches('#');
        if h.len() != 6 {
            return Rgb(128, 128, 128);
        }
        match u32::from_str_radix(h, 16) {
            Ok(v) => Rgb((v >> 16) as u8, (v >> 8) as u8, v as u8),
            Err(_) => Rgb(128, 128, 128),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Calendar {
    pub id: String,
    pub title: String,
    /// Account / source name ("Google", the EventKit source title, …).
    pub source: String,
    pub email: Option<String>,
    pub color: Rgb,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum EventStatus {
    #[default]
    None,
    Confirmed,
    Tentative,
    Canceled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum AttendeeStatus {
    #[default]
    Unknown,
    Pending,
    Accepted,
    Declined,
    Tentative,
    Delegated,
    Completed,
    InProcess,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Attendee {
    /// Display name; falls back to the email, then "Anonymous attendee".
    pub name: String,
    pub email: Option<String>,
    pub status: AttendeeStatus,
    pub optional: bool,
    pub is_current_user: bool,
}

impl Attendee {
    pub fn new(
        email: Option<String>,
        name: Option<String>,
        status: AttendeeStatus,
        optional: bool,
        is_current_user: bool,
    ) -> Self {
        let name = name
            .filter(|n| !n.is_empty())
            .or_else(|| email.clone())
            .unwrap_or_else(|| "Anonymous attendee".to_string());
        Attendee { name, email, status, optional, is_current_user }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Organizer {
    pub name: String,
    pub email: Option<String>,
}

impl Organizer {
    pub fn new(email: Option<String>, name: Option<String>) -> Self {
        let name = name
            .filter(|n| !n.is_empty())
            .or_else(|| email.clone())
            .unwrap_or_else(|| "Anonymous attendee".to_string());
        Organizer { name, email }
    }
}

/// Raw event fields as a provider reports them, before link detection.
#[derive(Debug, Clone, Default)]
pub struct RawEvent {
    pub id: String,
    pub last_modified: Option<Instant>,
    pub title: Option<String>,
    pub status: EventStatus,
    pub notes: Option<String>,
    pub location: Option<String>,
    /// EventKit's user URL field (Google has none).
    pub url: Option<String>,
    /// Structured conference URL (Google `conferenceData` video entry point).
    pub conference_url: Option<String>,
    /// Web link that opens the event in its calendar (Google `htmlLink`).
    pub calendar_open_url: Option<String>,
    pub organizer: Option<Organizer>,
    pub attendees: Vec<Attendee>,
    pub start: Option<Instant>,
    pub end: Option<Instant>,
    pub is_all_day: bool,
    pub recurrent: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Event {
    pub id: String,
    pub last_modified: Option<Instant>,
    pub calendar: Calendar,
    /// Never empty in practice: missing titles become "No title".
    pub title: String,
    pub status: EventStatus,
    /// The current user's own response, `Unknown` when not an attendee.
    pub participation: AttendeeStatus,
    /// Best-ranked meeting link, if any.
    pub meeting_link: Option<MeetingLink>,
    /// Other detected meeting links, best first ("Join with other link").
    pub alternate_links: Vec<MeetingLink>,
    pub organizer: Option<Organizer>,
    pub url: Option<String>,
    pub conference_url: Option<String>,
    pub calendar_open_url: Option<String>,
    pub notes: Option<String>,
    pub location: Option<String>,
    pub start: Instant,
    pub end: Instant,
    pub is_all_day: bool,
    pub recurrent: bool,
    pub attendees: Vec<Attendee>,
}

impl Event {
    /// Builds an event and runs meeting-link detection, like `MBEvent.init`.
    /// `tz` decides whether a midnight-to-midnight event counts as all-day.
    pub fn new<Tz: TimeZone>(
        raw: RawEvent,
        start: Instant,
        end: Instant,
        calendar: Calendar,
        custom_regexes: &[String],
        tz: &Tz,
    ) -> Event {
        let mut is_all_day = raw.is_all_day;
        if !is_all_day && start != end {
            let is_midnight = |t: &Instant| {
                let l = t.with_timezone(tz);
                l.hour() == 0 && l.minute() == 0 && l.second() == 0
            };
            if is_midnight(&start) && is_midnight(&end) {
                is_all_day = true;
            }
        }

        let current_user = raw.attendees.iter().find(|a| a.is_current_user);
        let participation = current_user.map(|a| a.status).unwrap_or_default();
        let current_user_email = current_user.and_then(|a| a.email.clone());

        let mut candidates = links::detect_all(
            &LinkSources {
                conference_url: raw.conference_url.as_deref(),
                location: raw.location.as_deref(),
                event_url: raw.url.as_deref(),
                notes: raw.notes.as_deref(),
                calendar_email: calendar.email.as_deref(),
                current_user_email: current_user_email.as_deref(),
            },
            custom_regexes,
        )
        .into_iter();
        let meeting_link = candidates.next();
        let alternate_links = candidates.collect();

        Event {
            id: raw.id,
            last_modified: raw.last_modified,
            calendar,
            title: raw.title.filter(|t| !t.is_empty()).unwrap_or_else(|| "No title".into()),
            status: raw.status,
            participation,
            meeting_link,
            alternate_links,
            organizer: raw.organizer,
            url: raw.url,
            conference_url: raw.conference_url,
            calendar_open_url: raw.calendar_open_url,
            notes: raw.notes,
            location: raw.location,
            start,
            end,
            is_all_day,
            recurrent: raw.recurrent,
            attendees: raw.attendees,
        }
    }

    /// Same as [`Event::new`] using the machine's local time zone.
    pub fn new_local(raw: RawEvent, start: Instant, end: Instant, calendar: Calendar, custom_regexes: &[String]) -> Event {
        Event::new(raw, start, end, calendar, custom_regexes, &Local)
    }

    pub fn is_ongoing(&self, now: Instant) -> bool {
        self.start <= now && self.end > now
    }
}

/// Persisted marker for an event that was dismissed or already acted on
/// (`ProcessedEvent` in Swift). Re-arms when the event is modified.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ProcessedEvent {
    pub id: String,
    pub last_modified: Option<Instant>,
    pub event_end: Instant,
}

impl ProcessedEvent {
    pub fn of(event: &Event) -> Self {
        ProcessedEvent { id: event.id.clone(), last_modified: event.last_modified, event_end: event.end }
    }
}

/// Freshness / failure state of the active calendar provider (`ProviderHealth.swift`).
/// A failed refresh keeps the last good events and marks them stale; it is
/// never reported as an empty calendar.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ProviderHealth {
    pub last_successful_refresh: Option<Instant>,
    pub last_attempted_refresh: Option<Instant>,
    pub last_error: Option<String>,
    /// The last refresh failed; events shown are from an earlier success.
    pub is_stale: bool,
    /// Google sign-in was lost or revoked.
    pub auth_required: bool,
    /// macOS Calendar access is missing.
    pub calendar_permission_required: bool,
}

impl ProviderHealth {
    pub fn success(at: Instant) -> Self {
        ProviderHealth { last_successful_refresh: Some(at), last_attempted_refresh: Some(at), ..Default::default() }
    }

    pub fn failure(previous: &ProviderHealth, at: Instant, error: String, auth_required: bool, permission_required: bool) -> Self {
        ProviderHealth {
            last_successful_refresh: previous.last_successful_refresh,
            last_attempted_refresh: Some(at),
            last_error: Some(error),
            is_stale: true,
            auth_required,
            calendar_permission_required: permission_required,
        }
    }

    pub fn is_ok(&self) -> bool {
        !self.is_stale && !self.auth_required && !self.calendar_permission_required
    }
}

//! Google Calendar JSON -> `Event` (port of `GCParser`).

use chrono::{DateTime, NaiveDate, TimeZone, Utc};
use serde_json::Value;
use url::Url;

use crate::model::{Attendee, AttendeeStatus, Calendar, Event, EventStatus, Instant, Organizer, RawEvent};

/// Parses one event resource; malformed items (no id, bad or missing times) yield `None`.
/// All-day dates are local midnights in `tz`.
pub(super) fn event<Tz: TimeZone>(
    item: &Value,
    calendar: &Calendar,
    custom_regexes: &[String],
    tz: &Tz,
) -> Option<Event> {
    let id = item["id"].as_str()?;
    let ((start, end), is_all_day) = times(&item["start"], &item["end"], tz)?;

    let text = |key: &str| item[key].as_str().map(String::from);
    let raw = RawEvent {
        id: id.to_string(),
        last_modified: item["updated"].as_str().and_then(instant),
        title: text("summary"),
        status: match item["status"].as_str() {
            Some("confirmed") => EventStatus::Confirmed,
            Some("tentative") => EventStatus::Tentative,
            Some("cancelled") => EventStatus::Canceled,
            _ => EventStatus::None,
        },
        notes: text("description"),
        location: text("location"),
        // Google has no per-event user URL; the meeting URL comes from conferenceData.
        url: None,
        conference_url: conference_url(item),
        calendar_open_url: item["htmlLink"].as_str().filter(|u| Url::parse(u).is_ok()).map(String::from),
        organizer: item["organizer"].is_object().then(|| {
            // Google sends `displayName`; Swift read `name`, so accept both.
            let o = &item["organizer"];
            let name = o["displayName"].as_str().or_else(|| o["name"].as_str());
            Organizer::new(o["email"].as_str().map(String::from), name.map(String::from))
        }),
        attendees: item["attendees"].as_array().map(|a| a.iter().map(attendee).collect()).unwrap_or_default(),
        is_all_day,
        recurrent: !item["recurringEventId"].is_null(),
        ..RawEvent::default()
    };
    Some(Event::new(raw, start, end, calendar.clone(), custom_regexes, tz))
}

fn instant(rfc3339: &str) -> Option<Instant> {
    DateTime::parse_from_rfc3339(rfc3339).ok().map(|t| t.with_timezone(&Utc))
}

/// `(start, end)` and whether they are all-day dates. `dateTime` on both sides
/// wins; otherwise both `date` values must parse.
fn times<Tz: TimeZone>(start: &Value, end: &Value, tz: &Tz) -> Option<((Instant, Instant), bool)> {
    if let (Some(s), Some(e)) = (start["dateTime"].as_str(), end["dateTime"].as_str()) {
        return Some(((instant(s)?, instant(e)?), false));
    }
    let midnight = |v: &Value| {
        let date = NaiveDate::parse_from_str(v["date"].as_str()?, "%Y-%m-%d").ok()?;
        let local = tz.from_local_datetime(&date.and_hms_opt(0, 0, 0)?).earliest()?;
        Some(local.with_timezone(&Utc))
    };
    Some(((midnight(start)?, midnight(end)?), true))
}

/// The video entry point's `uri`, so the link detector ranks it above URLs pasted into notes.
fn conference_url(item: &Value) -> Option<String> {
    let entry_points = item["conferenceData"]["entryPoints"].as_array()?;
    let video = entry_points.iter().find(|e| e["entryPointType"] == "video")?;
    video["uri"].as_str().filter(|u| Url::parse(u).is_ok()).map(String::from)
}

fn attendee(json: &Value) -> Attendee {
    let status = match json["responseStatus"].as_str() {
        Some("accepted") => AttendeeStatus::Accepted,
        Some("declined") => AttendeeStatus::Declined,
        Some("tentative") => AttendeeStatus::Tentative,
        Some("needsAction") => AttendeeStatus::Pending,
        _ => AttendeeStatus::Unknown,
    };
    Attendee::new(
        json["email"].as_str().map(String::from),
        json["displayName"].as_str().map(String::from),
        status,
        json["optional"].as_bool().unwrap_or(false),
        json["self"].as_bool().unwrap_or(false),
    )
}

#[cfg(test)]
mod tests {
    use chrono::{FixedOffset, Timelike};
    use serde_json::json;

    use super::*;
    use crate::model::Rgb;

    fn calendar() -> Calendar {
        Calendar {
            id: "calendar-id".into(),
            title: "Calendar".into(),
            source: "user@example.com".into(),
            email: Some("user@example.com".into()),
            color: Rgb(0, 0, 0),
        }
    }

    fn parse(item: Value) -> Option<Event> {
        event(&item, &calendar(), &[], &Utc)
    }

    fn timed(extra: Value) -> Value {
        let mut item = json!({
            "id": "e",
            "start": { "dateTime": "2026-04-24T10:00:00Z" },
            "end": { "dateTime": "2026-04-24T10:30:00Z" },
        });
        item.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        item
    }

    #[test]
    fn timed_event_parses() {
        let e = parse(json!({
            "id": "event-1",
            "updated": "2026-04-24T09:00:00Z",
            "summary": "Standup",
            "status": "confirmed",
            "start": { "dateTime": "2026-04-24T10:00:00+02:00" },
            "end": { "dateTime": "2026-04-24T10:30:00+02:00" },
            "organizer": { "email": "organizer@example.com", "displayName": "Organizer" },
            "attendees": [{ "email": "user@example.com", "displayName": "User", "responseStatus": "accepted", "self": true }],
            "conferenceData": { "entryPoints": [
                { "entryPointType": "phone", "uri": "tel:+1555" },
                { "entryPointType": "video", "uri": "https://meet.google.com/abc-defg-hij" },
            ] },
        }))
        .unwrap();
        assert_eq!(e.id, "event-1");
        assert_eq!(e.title, "Standup");
        assert_eq!(e.status, EventStatus::Confirmed);
        assert_eq!(e.last_modified, instant("2026-04-24T09:00:00Z"));
        assert_eq!(e.start, instant("2026-04-24T08:00:00Z").unwrap());
        assert_eq!(e.end, instant("2026-04-24T08:30:00Z").unwrap());
        let organizer = e.organizer.unwrap();
        assert_eq!((organizer.email.as_deref(), organizer.name.as_str()), (Some("organizer@example.com"), "Organizer"));
        assert_eq!(e.attendees[0].status, AttendeeStatus::Accepted);
        assert!(e.attendees[0].is_current_user);
        assert_eq!(e.participation, AttendeeStatus::Accepted);
        assert_eq!(e.url, None);
        assert_eq!(e.conference_url.as_deref(), Some("https://meet.google.com/abc-defg-hij"));
        assert!(!e.is_all_day);
    }

    #[test]
    fn html_link_becomes_calendar_open_url() {
        let e = parse(timed(json!({ "htmlLink": "https://www.google.com/calendar/event?eid=abc123" }))).unwrap();
        assert_eq!(e.calendar_open_url.as_deref(), Some("https://www.google.com/calendar/event?eid=abc123"));
        assert_eq!(parse(timed(json!({}))).unwrap().calendar_open_url, None);
    }

    #[test]
    fn all_day_event_uses_local_midnights() {
        let tz = FixedOffset::east_opt(2 * 3600).unwrap();
        let item = json!({
            "id": "event-2", "summary": "OOO", "status": "tentative",
            "start": { "date": "2026-04-24" }, "end": { "date": "2026-04-25" },
        });
        let e = event(&item, &calendar(), &[], &tz).unwrap();
        assert_eq!(e.status, EventStatus::Tentative);
        assert!(e.is_all_day);
        assert_eq!(e.start, instant("2026-04-23T22:00:00Z").unwrap());
        assert_eq!(e.end.with_timezone(&tz).hour(), 0);
    }

    #[test]
    fn cancelled_recurring_event_maps_statuses() {
        let e = parse(timed(json!({
            "status": "cancelled",
            "recurringEventId": "series-1",
            "attendees": [
                { "email": "pending@example.com", "responseStatus": "needsAction", "optional": true },
                { "email": "tentative@example.com", "responseStatus": "tentative" },
                { "email": "declined@example.com", "responseStatus": "declined" },
                { "email": "unknown@example.com", "responseStatus": "unexpected" },
            ],
        })))
        .unwrap();
        assert_eq!(e.status, EventStatus::Canceled);
        assert!(e.recurrent);
        let statuses: Vec<_> = e.attendees.iter().map(|a| a.status).collect();
        assert_eq!(
            statuses,
            [AttendeeStatus::Pending, AttendeeStatus::Tentative, AttendeeStatus::Declined, AttendeeStatus::Unknown]
        );
        assert!(e.attendees[0].optional);
    }

    #[test]
    fn video_entry_point_without_a_usable_uri_has_no_conference_url() {
        let e = parse(timed(json!({ "conferenceData": { "entryPoints": [{ "entryPointType": "video" }] } }))).unwrap();
        assert_eq!(e.conference_url, None);
        let e = parse(timed(json!({ "conferenceData": { "entryPoints": [{ "entryPointType": "video", "uri": "not a url" }] } })));
        assert_eq!(e.unwrap().conference_url, None);
    }

    #[test]
    fn malformed_events_are_skipped() {
        let bad = [
            json!({ "summary": "Missing id" }),
            json!({ "id": "missing-dates" }),
            json!({ "id": "bad", "start": { "dateTime": "not-a-date" }, "end": { "dateTime": "2026-04-24T10:30:00Z" } }),
            json!({ "id": "bad", "start": { "date": "not-a-date" }, "end": { "date": "2026-04-25" } }),
            json!({ "id": "mixed", "start": { "dateTime": "2026-04-24T10:00:00Z" }, "end": { "date": "2026-04-25" } }),
            json!({ "id": 7, "start": { "date": "2026-04-24" }, "end": { "date": "2026-04-25" } }),
        ];
        for item in bad {
            assert!(parse(item.clone()).is_none(), "{item}");
        }
    }

    #[test]
    fn missing_summary_becomes_no_title() {
        assert_eq!(parse(timed(json!({}))).unwrap().title, "No title");
    }
}

//! The macOS Calendar provider (EventKit).

use std::cell::RefCell;

use block2::RcBlock;
use chrono::{DateTime, Local};
use objc2::rc::Retained;
use objc2::msg_send;
use objc2::runtime::Bool;
use objc2_app_kit::NSColorSpace;
use objc2_event_kit::{
    EKAuthorizationStatus, EKCalendar, EKEntityType, EKEvent, EKEventStatus, EKEventStore, EKParticipant,
    EKParticipantRole, EKParticipantStatus, EKParticipantType,
};
use objc2_foundation::{NSArray, NSDate, NSError, NSURL};

use meetingbar_core::model::{Attendee, AttendeeStatus, Calendar, Event, EventStatus, Instant, Organizer, RawEvent, Rgb};

use crate::app::{with_app, FetchError, Fetched};
use crate::util;

thread_local! {
    static STORE: RefCell<Option<Retained<EKEventStore>>> = const { RefCell::new(None) };
}

fn store() -> Retained<EKEventStore> {
    STORE.with(|s| s.borrow_mut().get_or_insert_with(|| unsafe { EKEventStore::new() }).clone())
}

fn access_error() -> Option<FetchError> {
    let status = unsafe { EKEventStore::authorizationStatusForEntityType(EKEntityType::Event) };
    let message = match status {
        EKAuthorizationStatus::FullAccess => return None,
        EKAuthorizationStatus::NotDetermined => "MeetingBar needs permission to read calendars",
        EKAuthorizationStatus::Denied => "Calendar access is denied. Enable MeetingBar in macOS Calendar privacy settings",
        EKAuthorizationStatus::WriteOnly => "MeetingBar needs full calendar access to read meetings",
        _ => "Calendar access is restricted by macOS",
    };
    Some(FetchError::PermissionRequired(message.into()))
}

/// Asks for full calendar access (or opens System Settings once denied),
/// then refreshes.
pub fn request_access() {
    let status = unsafe { EKEventStore::authorizationStatusForEntityType(EKEntityType::Event) };
    if status == EKAuthorizationStatus::Denied || status == EKAuthorizationStatus::WriteOnly {
        util::open_url("x-apple.systempreferences:com.apple.preference.security?Privacy_Calendars");
        return;
    }
    let handler = RcBlock::new(|_granted: Bool, _error: *mut NSError| {
        util::on_main(|| {
            // A fresh store sees the newly granted sources.
            STORE.with(|s| *s.borrow_mut() = None);
            with_app(|app| app.refresh());
        });
    });
    unsafe { store().requestFullAccessToEventsWithCompletion(&*handler as *const _ as *mut _) };
}

fn instant(date: &NSDate) -> Instant {
    DateTime::from_timestamp_millis((date.timeIntervalSince1970() * 1000.0) as i64).unwrap_or_default()
}

fn ns_date(t: Instant) -> Retained<NSDate> {
    NSDate::dateWithTimeIntervalSince1970(t.timestamp_millis() as f64 / 1000.0)
}

fn rgb(calendar: &EKCalendar) -> Rgb {
    let color = unsafe { calendar.color() };
    let Some(c) = color.colorUsingColorSpace(&NSColorSpace::sRGBColorSpace()) else { return Rgb(128, 128, 128) };
    let channel = |v: f64| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    Rgb(channel(c.redComponent()), channel(c.greenComponent()), channel(c.blueComponent()))
}

/// The Gmail account in a source's description (`"mailto:x@gmail.com"`).
fn gmail_account(description: &str) -> Option<String> {
    let start = description.find("\"mailto:")? + 8;
    let rest = &description[start..];
    let email = &rest[..rest.find('"')?];
    email.contains('@').then(|| email.to_string())
}

fn calendar(c: &EKCalendar) -> Calendar {
    let source = unsafe { c.source() };
    Calendar {
        id: unsafe { c.calendarIdentifier() }.to_string(),
        title: unsafe { c.title() }.to_string(),
        source: source.as_ref().map(|s| unsafe { s.title() }.to_string()).unwrap_or_default(),
        email: source.as_ref().and_then(|s| gmail_account(&format!("{s:?}"))),
        color: rgb(c),
    }
}

pub fn calendars() -> Result<Vec<Calendar>, FetchError> {
    if let Some(e) = access_error() {
        return Err(e);
    }
    Ok(unsafe { store().calendarsForEntityType(EKEntityType::Event) }.iter().map(|c| calendar(&c)).collect())
}

pub fn fetch(selected: &[String], from: Instant, to: Instant, regexes: &[String]) -> Result<Fetched, FetchError> {
    let calendars = calendars()?;
    let store = store();
    let chosen: Vec<Retained<EKCalendar>> = unsafe { store.calendarsForEntityType(EKEntityType::Event) }
        .iter()
        .filter(|c| selected.contains(&unsafe { c.calendarIdentifier() }.to_string()))
        .collect();
    if chosen.is_empty() {
        if !selected.is_empty() {
            return Err(FetchError::Transient("Previously selected macOS calendars are no longer available".into()));
        }
        return Ok(Fetched { calendars, events: Vec::new() });
    }
    let predicate = unsafe {
        store.predicateForEventsWithStartDate_endDate_calendars(
            &ns_date(from),
            &ns_date(to),
            Some(&NSArray::from_retained_slice(&chosen)),
        )
    };
    let events = unsafe { store.eventsMatchingPredicate(&predicate) }
        .iter()
        .filter_map(|e| {
            let cal_id = unsafe { e.calendar() }.map(|c| unsafe { c.calendarIdentifier() }.to_string())?;
            let cal = calendars.iter().find(|c| c.id == cal_id)?.clone();
            Some(event(&e, cal, regexes))
        })
        .collect();
    Ok(Fetched { calendars, events })
}

fn participant_status(status: EKParticipantStatus) -> AttendeeStatus {
    match status {
        EKParticipantStatus::Pending => AttendeeStatus::Pending,
        EKParticipantStatus::Accepted => AttendeeStatus::Accepted,
        EKParticipantStatus::Declined => AttendeeStatus::Declined,
        EKParticipantStatus::Tentative => AttendeeStatus::Tentative,
        EKParticipantStatus::Delegated => AttendeeStatus::Delegated,
        EKParticipantStatus::Completed => AttendeeStatus::Completed,
        EKParticipantStatus::InProcess => AttendeeStatus::InProcess,
        _ => AttendeeStatus::Unknown,
    }
}

/// A participant's address, `mailto:x@y` → `x@y`. The URL can be nil even
/// though the header says otherwise, so it is read as optional.
fn participant_email(p: &EKParticipant) -> Option<String> {
    let url: Option<Retained<NSURL>> = unsafe { msg_send![p, URL] };
    let s = url?.absoluteString()?.to_string();
    Some(s.strip_prefix("mailto:").unwrap_or(&s).to_string()).filter(|s| !s.is_empty())
}

fn event(e: &EKEvent, calendar: Calendar, regexes: &[String]) -> Event {
    unsafe {
        let start = instant(&e.startDate());
        let end = instant(&e.endDate());
        let item_id = e.calendarItemIdentifier().to_string();
        let attendees = e
            .attendees()
            .map(|list| {
                list.iter()
                    .filter(|p| p.participantType() == EKParticipantType::Person)
                    .map(|p| {
                        Attendee::new(
                            participant_email(&p),
                            p.name().map(|n| n.to_string()),
                            participant_status(p.participantStatus()),
                            p.participantRole() == EKParticipantRole::Optional,
                            p.isCurrentUser(),
                        )
                    })
                    .collect()
            })
            .unwrap_or_default();
        let raw = RawEvent {
            id: format!("{item_id}:{}", start.timestamp()),
            last_modified: e.lastModifiedDate().map(|d| instant(&d)),
            title: Some(e.title().to_string()),
            status: match e.status() {
                EKEventStatus::Confirmed => EventStatus::Confirmed,
                EKEventStatus::Tentative => EventStatus::Tentative,
                EKEventStatus::Canceled => EventStatus::Canceled,
                _ => EventStatus::None,
            },
            notes: e.notes().map(|n| n.to_string()),
            location: e.location().map(|n| n.to_string()),
            url: e.URL().and_then(|u| u.absoluteString()).map(|u| u.to_string()),
            conference_url: None,
            calendar_open_url: Some(format!("ical://ekevent/{item_id}")),
            organizer: e.organizer().map(|o| Organizer::new(participant_email(&o), o.name().map(|n| n.to_string()))),
            attendees,
            start: Some(start),
            end: Some(end),
            is_all_day: e.isAllDay(),
            recurrent: e.hasRecurrenceRules(),
        };
        Event::new(raw, start, end, calendar, regexes, &Local)
    }
}

//! The user's AppleScripts: the join-event script, and the event-start
//! script's `meetingStart` handler called with the event's details.

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{msg_send, AnyThread};
use objc2_foundation::{NSAppleEventDescriptor, NSAppleScript, NSDate, NSDictionary, NSString};

use meetingbar_core::model::Event;

use crate::util::ns;

/// `kASAppleScriptSuite`/`kASSubroutineEvent` ('ascr'/'psbr'), `keyASSubroutineName` ('snam'),
/// `keyDirectObject` ('----').
const fn code(c: &[u8; 4]) -> u32 {
    u32::from_be_bytes(*c)
}

fn compile(source: &str) -> Result<Retained<NSAppleScript>, String> {
    let script = NSAppleScript::initWithSource(NSAppleScript::alloc(), &ns(source)).ok_or("Invalid script")?;
    let mut error = None;
    if unsafe { script.compileAndReturnError(Some(&mut error)) } {
        Ok(script)
    } else {
        Err(describe(error))
    }
}

fn describe(error: Option<Retained<NSDictionary<NSString, AnyObject>>>) -> String {
    error
        .and_then(|e| e.objectForKey(&ns("NSAppleScriptErrorMessage")))
        .and_then(|m| m.downcast::<NSString>().ok())
        .map_or_else(|| "The script failed".into(), |m| m.to_string())
}

/// Runs a script's top level (the join-event script).
pub fn run(source: &str) -> Result<(), String> {
    let script = compile(source)?;
    let mut error: Option<Retained<NSDictionary<NSString, AnyObject>>> = None;
    let result: Option<Retained<NSAppleEventDescriptor>> = unsafe { msg_send![&*script, executeAndReturnError: Some(&mut error)] };
    result.map(|_| ()).ok_or_else(|| describe(error))
}

/// Calls `meetingStart(eventId, title, allday, startDate, endDate, eventLocation,
/// repeatingEvent, attendeeCount, meetingUrl, meetingService, meetingNotes,
/// calendarName, calendarSource, attendees)`.
pub fn run_event_start(source: &str, event: &Event) -> Result<(), String> {
    let script = compile(source)?;
    let s = |v: &str| NSAppleEventDescriptor::descriptorWithString(&ns(v));
    let b = |v: bool| NSAppleEventDescriptor::descriptorWithBoolean(v as u8);
    let date = |t: chrono::DateTime<chrono::Utc>| {
        NSAppleEventDescriptor::descriptorWithDate(&NSDate::dateWithTimeIntervalSince1970(t.timestamp() as f64))
    };
    let empty = |v: Option<&str>| v.filter(|v| !v.is_empty()).unwrap_or("EMPTY").to_string();
    let attendees = event
        .attendees
        .iter()
        .map(|a| format!("{} <{}>", a.name, a.email.as_deref().unwrap_or("unknown")))
        .collect::<Vec<_>>()
        .join(", ");
    let params = [
        s(&event.id),
        s(&event.title),
        b(event.is_all_day),
        date(event.start),
        date(event.end),
        s(&empty(event.location.as_deref())),
        b(event.recurrent),
        NSAppleEventDescriptor::descriptorWithInt32(event.attendees.len() as i32),
        s(&event.meeting_link.as_ref().map_or("EMPTY".into(), |l| l.url.to_string())),
        s(event.meeting_link.as_ref().and_then(|l| l.service).map_or("EMPTY", |s| s.name())),
        s(&empty(event.notes.as_deref())),
        s(&event.calendar.title),
        s(&event.calendar.source),
        s(&attendees),
    ];
    let list = NSAppleEventDescriptor::listDescriptor();
    for (i, p) in params.iter().enumerate() {
        list.insertDescriptor_atIndex(p, i as isize + 1);
    }
    let apple_event = NSAppleEventDescriptor::appleEventWithEventClass_eventID_targetDescriptor_returnID_transactionID(
        code(b"ascr"),
        code(b"psbr"),
        None,
        -1, // kAutoGenerateReturnID
        0,  // kAnyTransactionID
    );
    apple_event.setDescriptor_forKeyword(&s("meetingstart"), code(b"snam"));
    apple_event.setDescriptor_forKeyword(&list, code(b"----"));
    let mut error: Option<Retained<NSDictionary<NSString, AnyObject>>> = None;
    let result: Option<Retained<NSAppleEventDescriptor>> =
        unsafe { msg_send![&*script, executeAppleEvent: &*apple_event, error: Some(&mut error)] };
    result.map(|_| ()).ok_or_else(|| describe(error))
}

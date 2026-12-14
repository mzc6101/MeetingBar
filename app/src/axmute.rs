//! Reads the mute state of the app a call is in (FaceTime, WhatsApp, Zoom,
//! Slack…) from its window's mute control, through the Accessibility API.
//! Google Meet reports itself through the browser extension instead.
//!
//! Lightweight: a background thread that sleeps (parked) unless a call is
//! on, then re-reads one remembered control every [`INTERVAL`], searching
//! the window again (bounded) only when that control goes away. Every
//! request times out after half a second, so a hung app cannot stall it.

use std::ffi::c_void;
use std::sync::{Arc, Mutex};
use std::thread::Thread;
use std::time::{Duration, Instant};

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_foundation::{NSArray, NSDictionary, NSNumber, NSString};

use meetingbar_core::activity::mute_state;

use crate::util::on_main;

const INTERVAL: Duration = Duration::from_millis(1500);
/// How long to wait before searching again after 1, 2, 3+ searches that
/// found no mute control.
const SEARCH_BACKOFF: [Duration; 3] = [Duration::from_secs(6), Duration::from_secs(30), Duration::from_secs(60)];
/// How often to check for access granted mid-call.
const UNTRUSTED_RECHECK: Duration = Duration::from_secs(10);
const MAX_NODES: usize = 4000;
const MAX_DEPTH: usize = 40;

#[link(name = "ApplicationServices", kind = "framework")]
unsafe extern "C" {
    fn AXIsProcessTrusted() -> bool;
    fn AXIsProcessTrustedWithOptions(options: *const c_void) -> bool;
    fn AXUIElementCreateApplication(pid: i32) -> *const c_void;
    fn AXUIElementCopyAttributeValue(element: *const c_void, attribute: *const c_void, value: *mut *const c_void) -> i32;
    fn AXUIElementSetAttributeValue(element: *const c_void, attribute: *const c_void, value: *const c_void) -> i32;
    fn AXUIElementSetMessagingTimeout(element: *const c_void, seconds: f32) -> i32;
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFRetain(cf: *const c_void) -> *const c_void;
    fn CFRelease(cf: *const c_void);
}

/// Whether MeetingBar has Accessibility access.
pub fn trusted() -> bool {
    unsafe { AXIsProcessTrusted() }
}

/// Shows the system's "allow Accessibility" prompt (once per call).
pub fn request_access() {
    let key = NSString::from_str("AXTrustedCheckOptionPrompt");
    let yes = NSNumber::new_bool(true);
    let options = NSDictionary::from_slices(&[&*key], &[&*yes as &AnyObject]);
    unsafe { AXIsProcessTrustedWithOptions(Retained::as_ptr(&options).cast()) };
}

/// An `AXUIElementRef`, released on drop. Lives on the watch thread only.
struct Element(*const c_void);

impl Drop for Element {
    fn drop(&mut self) {
        unsafe { CFRelease(self.0) }
    }
}

impl Element {
    fn application(pid: i32) -> Option<Element> {
        let raw = unsafe { AXUIElementCreateApplication(pid) };
        if raw.is_null() {
            return None;
        }
        unsafe { AXUIElementSetMessagingTimeout(raw, 0.5) };
        Some(Element(raw))
    }

    /// `Err` when the element is gone or the app does not answer.
    fn attribute(&self, name: &str) -> Result<Option<Retained<AnyObject>>, i32> {
        const NO_VALUE: i32 = -25212;
        const UNSUPPORTED: i32 = -25205;
        let name = NSString::from_str(name);
        let mut value: *const c_void = std::ptr::null();
        let status = unsafe { AXUIElementCopyAttributeValue(self.0, Retained::as_ptr(&name).cast(), &mut value) };
        match status {
            0 => Ok(unsafe { Retained::from_raw(value as *mut AnyObject) }),
            NO_VALUE | UNSUPPORTED => Ok(None),
            error => Err(error),
        }
    }

    fn string(&self, name: &str) -> Option<String> {
        let value = self.attribute(name).ok()??;
        value.downcast::<NSString>().ok().map(|s| s.to_string())
    }

    fn number(&self, name: &str) -> Option<i64> {
        let value = self.attribute(name).ok()??;
        value.downcast::<NSNumber>().ok().map(|n| n.as_i64())
    }

    fn elements(&self, name: &str) -> Vec<Element> {
        let Ok(Some(value)) = self.attribute(name) else { return Vec::new() };
        let Ok(array) = value.downcast::<NSArray>() else { return Vec::new() };
        array.iter().map(|item| Element(unsafe { CFRetain(Retained::as_ptr(&item).cast()) })).collect()
    }

    /// Electron apps (Slack, Discord…) build their accessibility tree only
    /// when asked, and it costs them a little CPU while on; native apps
    /// refuse the setting. Returns whether the app took it.
    fn set_web_accessibility(&self, on: bool) -> bool {
        let name = NSString::from_str("AXManualAccessibility");
        let value = NSNumber::new_bool(on);
        unsafe { AXUIElementSetAttributeValue(self.0, Retained::as_ptr(&name).cast(), Retained::as_ptr(&value).cast()) == 0 }
    }

    /// The mute state this control shows, from its first telling label,
    /// and what it read ("AXButton 'Unmute'", for the log). `Err` when the
    /// control is gone.
    fn mute(&self) -> Result<Option<(bool, String)>, ()> {
        let role = self.attribute("AXRole").map_err(|_| ())?.and_then(|r| r.downcast::<NSString>().ok()).map(|r| r.to_string());
        let value = self.number("AXValue");
        Ok(["AXDescription", "AXTitle", "AXHelp"].iter().filter_map(|name| self.string(name)).find_map(|label| {
            let muted = mute_state(&label, value)?;
            let value = value.map(|v| format!(" value {v}")).unwrap_or_default();
            Some((muted, format!("{} '{label}'{value}", role.as_deref().unwrap_or("?"))))
        }))
    }
}

/// Finds the first control in the app's windows that tells the mute state.
fn find_mute_control(app: &Element) -> Option<(Element, (bool, String))> {
    let mut stack: Vec<(Element, usize)> = app.elements("AXWindows").into_iter().map(|w| (w, 0)).collect();
    let mut visited = 0;
    while let Some((element, depth)) = stack.pop() {
        visited += 1;
        if visited > MAX_NODES {
            break;
        }
        let role = element.string("AXRole").unwrap_or_default();
        if matches!(role.as_str(), "AXButton" | "AXCheckBox" | "AXSwitch" | "AXToggle" | "AXMenuButton" | "AXRadioButton") {
            if let Ok(Some(reading)) = element.mute() {
                return Some((element, reading));
            }
            continue;
        }
        if depth < MAX_DEPTH {
            stack.extend(element.elements("AXChildren").into_iter().map(|c| (c, depth + 1)));
        }
    }
    None
}

pub struct MuteWatch {
    target: Arc<Mutex<Option<i32>>>,
    thread: Thread,
}

impl MuteWatch {
    /// `changed` runs on the main thread with the new state (`None` when
    /// unknown or no call) and what was read, for the log.
    pub fn start(changed: fn(Option<bool>, String)) -> MuteWatch {
        let target: Arc<Mutex<Option<i32>>> = Arc::default();
        let shared = target.clone();
        let thread = std::thread::Builder::new()
            .name("mute-watch".into())
            .spawn(move || watch(&shared, changed))
            .map(|handle| handle.thread().clone())
            .unwrap_or_else(|_| std::thread::current());
        MuteWatch { target, thread }
    }

    /// The process of the app the call is in, or `None` when no call.
    pub fn set_target(&self, pid: Option<i32>) {
        let mut target = self.target.lock().unwrap_or_else(|e| e.into_inner());
        if *target != pid {
            *target = pid;
            self.thread.unpark();
        }
    }
}

/// The app being watched; turns its web accessibility back off when done.
struct Watched {
    pid: i32,
    app: Element,
    web_accessibility: bool,
}

impl Watched {
    fn new(pid: i32) -> Option<Watched> {
        let app = Element::application(pid)?;
        let web_accessibility = app.set_web_accessibility(true);
        Some(Watched { pid, app, web_accessibility })
    }
}

impl Drop for Watched {
    fn drop(&mut self) {
        if self.web_accessibility {
            self.app.set_web_accessibility(false);
        }
    }
}

fn watch(target: &Mutex<Option<i32>>, changed: fn(Option<bool>, String)) {
    let mut last: (Option<bool>, String) = (None, String::new());
    let mut app: Option<Watched> = None;
    let mut control: Option<Element> = None;
    // Searches in a row that found nothing, and when the last one ran.
    let mut failed_searches = 0;
    let mut last_search = Instant::now();
    let report = |reading: (Option<bool>, String), last: &mut (Option<bool>, String)| {
        if reading != *last {
            *last = reading.clone();
            on_main(move || changed(reading.0, reading.1));
        }
    };
    loop {
        let pid = *target.lock().unwrap_or_else(|e| e.into_inner());
        let Some(pid) = pid.filter(|_| trusted()) else {
            app = None;
            control = None;
            let why = if pid.is_some() { "no Accessibility access" } else { "" };
            report((None, why.into()), &mut last);
            match pid {
                // On a call without access yet: look again in a while.
                Some(_) => std::thread::park_timeout(UNTRUSTED_RECHECK),
                None => std::thread::park(),
            }
            continue;
        };
        if app.as_ref().is_none_or(|w| w.pid != pid) {
            control = None;
            failed_searches = 0;
            drop(app.take()); // restore the previous app first
            app = Watched::new(pid);
        }
        let mut reading = control.as_ref().and_then(|c| c.mute().ok()).flatten();
        if reading.is_none() {
            control = None;
            let backoff = SEARCH_BACKOFF[failed_searches.min(SEARCH_BACKOFF.len()).saturating_sub(1)];
            if failed_searches == 0 || last_search.elapsed() >= backoff {
                last_search = Instant::now();
                match app.as_ref().and_then(|w| find_mute_control(&w.app)) {
                    Some((found, read)) => {
                        control = Some(found);
                        reading = Some(read);
                        failed_searches = 0;
                    }
                    None => failed_searches += 1,
                }
            }
        }
        let reading = match reading {
            Some((muted, read)) => (Some(muted), read),
            None if app.is_none() => (None, "app not reachable".into()),
            None => (None, "no mute control found".into()),
        };
        report(reading, &mut last);
        std::thread::park_timeout(INTERVAL);
    }
}

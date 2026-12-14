//! What you are doing right now: on a call (audio or video, camera, mute,
//! whether it is the calendar event that is on), and whether Granola is
//! recording. Built from what the app observes — which apps hold the
//! microphone, whether a camera runs, and the Google Meet extension's
//! report — plus the event the status bar shows.

use chrono::Duration;
use serde::Deserialize;

use crate::model::{Event, Instant};

/// Raw signals, as the app observes them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Signals {
    /// Bundle ids of the processes capturing the microphone.
    pub mic_apps: Vec<String>,
    /// Of `mic_apps`, those also playing audio.
    pub two_way_apps: Vec<String>,
    /// Of `two_way_apps`, those that have been two-way for at least
    /// [`STEADY_TWO_WAY_SECS`] (the app keeps track): any such app counts as
    /// a call, so unknown call apps are caught without blips from dictation.
    pub steady_two_way_apps: Vec<String>,
    /// The call app's mute state, read from its window (Accessibility) by
    /// the app for [`call_app`]; `None` when unknown.
    pub app_muted: Option<bool>,
    /// Some camera is running.
    pub camera_on: bool,
    /// The Google Meet extension's report of a call in a browser tab.
    pub meet: Option<MeetCall>,
}

/// A Google Meet call, as the browser extension reports it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct MeetCall {
    /// The meeting code, `abc-defg-hij`.
    pub code: String,
    pub muted: bool,
    pub camera_on: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CallKind {
    Audio,
    Video { camera_on: bool },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Call {
    pub kind: CallKind,
    /// `None` when the call app does not report it (only Meet does).
    pub muted: Option<bool>,
    /// The call is the calendar event that is on now.
    pub scheduled: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Activity {
    pub call: Option<Call>,
    /// Granola is capturing audio, whoever started it.
    pub recording: bool,
}

/// Reads the Meet extension's message: `{"in_call": false}`, or a call
/// with its code and mute and camera state. `None` if malformed.
pub fn parse_meet_report(json: &str) -> Option<Option<MeetCall>> {
    #[derive(Deserialize)]
    struct Report {
        in_call: bool,
    }
    let report: Report = serde_json::from_str(json).ok()?;
    if !report.in_call {
        return Some(None);
    }
    let call: MeetCall = serde_json::from_str(json).ok()?;
    let valid = call.code.len() <= 32 && call.code.chars().all(|c| c.is_ascii_lowercase() || c == '-');
    valid.then_some(Some(call))
}

/// The distributed notification the Meet host posts, a report as `object`.
pub const MEET_NOTIFICATION: &str = "io.github.mzc6101.MeetingBar.meet";

/// How early joining an event still counts as being in it.
const EARLY_JOIN: Duration = Duration::minutes(5);

pub const GRANOLA_BUNDLE_ID: &str = "com.granola.app";

/// How long an app outside the known lists must both capture and play audio
/// before it counts as a call.
pub const STEADY_TWO_WAY_SECS: i64 = 3;

/// Apps that capture and play audio without being calls: recorders,
/// dictation, Siri, audio and screen-recording tools.
const NOT_CALLS: &[&str] = &[
    GRANOLA_BUNDLE_ID,
    "com.apple.CoreSpeech",
    "com.apple.SpeechRecognitionCore",
    "com.apple.assistantd",
    "com.apple.Siri",
    "com.apple.VoiceMemos",
    "com.apple.QuickTimePlayerX",
    "com.apple.garageband10",
    "com.apple.logic10",
    "com.apple.screencaptureui",
    "com.loom.desktop",
    "com.obsproject.obs-studio",
    "pl.maketheweb.cleanshotx",
    "com.rogueamoeba.audiohijack",
    "com.superduper.superwhisper",
    "com.goodsnooze.MacWhisper",
    "com.electron.wispr-flow",
    "com.raycast.macos",
];

/// macOS's conferencing service: FaceTime, and iPhone calls taken on the
/// Mac. It also listens when there is no call, so it counts only while it
/// both captures and plays audio.
const SYSTEM_CALLS: &str = "com.apple.avconferenced";

const VIDEO_CALL_APPS: &[&str] = &[
    "us.zoom.xos",
    "com.microsoft.teams2",
    "com.microsoft.teams",
    "Cisco-Systems.Spark",
    "com.webex.meetingmanager",
    "com.apple.FaceTime",
    "com.skype.skype",
];

const AUDIO_CALL_APPS: &[&str] =
    &["com.tinyspeck.slackmacgap", "com.hnc.Discord", "net.whatsapp.WhatsApp", "ru.keepcoder.Telegram", "app.tuple.app"];

const BROWSERS: &[&str] = &[
    "com.google.Chrome",
    "dk.kildahl.cra",
    "com.apple.Safari",
    "com.apple.WebKit.GPU",
    "org.mozilla.firefox",
    "com.microsoft.edgemac",
    "company.thebrowser.Browser",
    "com.brave.Browser",
    "com.vivaldi.Vivaldi",
    "org.chromium.Chromium",
    "com.operasoftware.Opera",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AppKind {
    Granola,
    VideoCall,
    AudioCall,
    Browser,
    /// Anything else, including system listeners (Siri, dictation).
    Other,
}

/// The app whose window shows the call's mute control — the app the call
/// is in, under the same precedence as [`activity`] — or `None` (no call,
/// a Meet call the extension reports, or a browser).
pub fn call_app(signals: &Signals) -> Option<String> {
    if signals.meet.is_some() {
        return None;
    }
    let known = |apps: &[&str]| {
        signals.mic_apps.iter().find_map(|id| apps.iter().find(|app| is_app(id, app)).map(|app| app.to_string()))
    };
    if let Some(app) = known(VIDEO_CALL_APPS).or_else(|| known(AUDIO_CALL_APPS)) {
        return Some(app);
    }
    if signals.mic_apps.iter().any(|id| app_kind(id) == AppKind::Browser) {
        return None;
    }
    if signals.two_way_apps.iter().any(|id| is_app(id, SYSTEM_CALLS)) {
        return Some(FACETIME.into());
    }
    signals.steady_two_way_apps.iter().find(|id| is_unknown_caller(id)).cloned()
}

const FACETIME: &str = "com.apple.FaceTime";

/// What a call app's mute control says about you: `Some(true)` muted.
/// `label` is its title or description, `value` its on/off state when it
/// has one. Controls named for an action ("Unmute" → you are muted) say it
/// by name; a control named "Mute" says it by its value when it has one
/// (on = muted), else by name (it offers to mute, so you are not); one
/// named "Microphone" only by its value (on = not muted).
pub fn mute_state(label: &str, value: Option<i64>) -> Option<bool> {
    let label = label.to_lowercase();
    // Drop shortcut hints such as "Mute audio (⌘⇧A)".
    let label = label.split(['(', '⌘', '\t']).next().unwrap_or("").trim().trim_end_matches(['.', '…']);
    const OTHER_THINGS: &[&str] = &[
        "notification", "notifications", "chat", "chats", "conversation", "conversations", "sound", "sounds", "speaker",
        "speakers", "video", "camera", "everyone", "all", "participant", "participants", "others", "tab", "site",
    ];
    if label.is_empty() || label.split(|c: char| !c.is_alphanumeric()).any(|w| OTHER_THINGS.contains(&w)) {
        return None;
    }
    let on = value.filter(|v| *v == 0 || *v == 1).map(|v| v == 1);
    let one_of = |names: &[&str]| names.contains(&label);
    if label.starts_with("unmute") || one_of(&["turn on microphone", "turn on mic", "mic off", "microphone off", "muted"]) {
        return Some(true);
    }
    if one_of(&["turn off microphone", "turn off mic", "mic on", "microphone on"]) {
        return Some(false);
    }
    if one_of(&["mute", "mute mic", "mute microphone", "mute audio", "mute my audio", "mute myself", "mute yourself", "mute call"]) {
        return Some(on.unwrap_or(false));
    }
    if one_of(&["mic", "microphone"]) {
        return on.map(|on| !on);
    }
    None
}

/// Not a known app, not the system call service, and not a non-call tool.
fn is_unknown_caller(id: &str) -> bool {
    app_kind(id) == AppKind::Other && !is_app(id, SYSTEM_CALLS) && !NOT_CALLS.iter().any(|app| is_app(id, app))
}

/// `id` is `app` or one of its helpers (`app.helper`, `app.helper.Renderer`).
fn is_app(id: &str, app: &str) -> bool {
    id.strip_prefix(app).is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
}

fn app_kind(id: &str) -> AppKind {
    let any = |apps: &[&str]| apps.iter().any(|app| is_app(id, app));
    if is_app(id, GRANOLA_BUNDLE_ID) {
        AppKind::Granola
    } else if any(VIDEO_CALL_APPS) {
        AppKind::VideoCall
    } else if any(AUDIO_CALL_APPS) {
        AppKind::AudioCall
    } else if any(BROWSERS) {
        AppKind::Browser
    } else {
        AppKind::Other
    }
}

/// `shown` is the event the status bar shows (`selection::next_event`); it
/// counts as "on now" from five minutes before its start.
///
/// Without the Meet extension, a call is a call app or browser holding the
/// microphone, and it is "scheduled" when the event on now has a meeting
/// link — a heuristic. With it, the Meet code must match the event's link.
pub fn activity(signals: &Signals, shown: Option<&Event>, now: Instant) -> Activity {
    let kinds: Vec<AppKind> = signals.mic_apps.iter().map(|id| app_kind(id)).collect();
    let has = |kind: AppKind| kinds.contains(&kind);
    let on_now = shown.filter(|e| !e.is_all_day && e.start - EARLY_JOIN <= now && now < e.end);
    let link = on_now.and_then(|e| e.meeting_link.as_ref());

    let call = match &signals.meet {
        Some(meet) => Some(Call {
            kind: CallKind::Video { camera_on: meet.camera_on },
            muted: Some(meet.muted),
            scheduled: link.is_some_and(|l| l.url.as_str().contains(&meet.code)),
        }),
        None if has(AppKind::VideoCall) || has(AppKind::AudioCall) || has(AppKind::Browser) => {
            let scheduled = link.is_some();
            let video = signals.camera_on || has(AppKind::VideoCall) || (has(AppKind::Browser) && scheduled);
            let kind = if video { CallKind::Video { camera_on: signals.camera_on } } else { CallKind::Audio };
            Some(Call { kind, muted: signals.app_muted, scheduled })
        }
        None if signals.two_way_apps.iter().any(|id| is_app(id, SYSTEM_CALLS)) => {
            let kind = if signals.camera_on { CallKind::Video { camera_on: true } } else { CallKind::Audio };
            let scheduled = link.is_some_and(|l| l.url.host_str().is_some_and(|h| h.ends_with("facetime.apple.com")));
            Some(Call { kind, muted: signals.app_muted, scheduled })
        }
        // Any other app talking both ways for a few seconds: a call app we
        // do not know (Signal, Around, a new browser…).
        None if signals.steady_two_way_apps.iter().any(|id| is_unknown_caller(id)) => {
            let kind = if signals.camera_on { CallKind::Video { camera_on: true } } else { CallKind::Audio };
            Some(Call { kind, muted: signals.app_muted, scheduled: link.is_some() })
        }
        None => None,
    };
    Activity { call, recording: has(AppKind::Granola) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{event_in, now, with_link};

    fn signals(apps: &[&str], camera_on: bool) -> Signals {
        Signals { mic_apps: apps.iter().map(|s| s.to_string()).collect(), camera_on, ..Signals::default() }
    }

    fn meet(code: &str, muted: bool, camera_on: bool) -> Option<MeetCall> {
        Some(MeetCall { code: code.into(), muted, camera_on })
    }

    #[test]
    fn idle_and_system_listeners_are_not_calls() {
        let a = activity(&signals(&["com.apple.CoreSpeech", "com.apple.avconferenced"], false), None, now());
        assert_eq!(a, Activity::default());
    }

    #[test]
    fn facetime_and_iphone_calls_count_only_while_two_way() {
        let listening = signals(&["com.apple.avconferenced"], false);
        assert_eq!(activity(&listening, None, now()).call, None);

        let mut phone = listening.clone();
        phone.two_way_apps = vec!["com.apple.avconferenced".into()];
        let call = activity(&phone, None, now()).call.unwrap();
        assert_eq!(call, Call { kind: CallKind::Audio, muted: None, scheduled: false });

        let mut facetime_video = phone.clone();
        facetime_video.camera_on = true;
        assert_eq!(activity(&facetime_video, None, now()).call.unwrap().kind, CallKind::Video { camera_on: true });

        // An app call wins over the system service.
        let mut zoom = phone;
        zoom.mic_apps.push("us.zoom.xos".into());
        assert_eq!(activity(&zoom, None, now()).call.unwrap().kind, CallKind::Video { camera_on: false });
    }

    #[test]
    fn any_app_talking_both_ways_for_a_while_is_a_call() {
        let two_way = |ids: &[&str], steady: bool| {
            let mut s = signals(ids, false);
            s.two_way_apps = ids.iter().map(|s| s.to_string()).collect();
            if steady {
                s.steady_two_way_apps = s.two_way_apps.clone();
            }
            s
        };
        let signal = activity(&two_way(&["org.whispersystems.signal-desktop"], true), None, now()).call.unwrap();
        assert_eq!(signal, Call { kind: CallKind::Audio, muted: None, scheduled: false });
        // Not yet steady: could be a dictation blip.
        assert_eq!(activity(&two_way(&["org.whispersystems.signal-desktop"], false), None, now()).call, None);
        // Recorders, dictation and Siri never count, however long.
        for tool in ["com.granola.app.helper", "com.apple.CoreSpeech", "com.loom.desktop", "com.electron.wispr-flow"] {
            assert_eq!(activity(&two_way(&[tool], true), None, now()).call, None, "{tool}");
        }
        // Camera on makes it a video call.
        let mut video = two_way(&["app.around.desktop"], true);
        video.camera_on = true;
        assert_eq!(activity(&video, None, now()).call.unwrap().kind, CallKind::Video { camera_on: true });
    }

    #[test]
    fn mute_controls_are_read_by_what_they_offer() {
        // Controls named for an action say it by name.
        assert_eq!(mute_state("Unmute", None), Some(true));
        assert_eq!(mute_state("Unmute audio (⌘⇧A)", None), Some(true));
        assert_eq!(mute_state("Unmute call", None), Some(true));
        assert_eq!(mute_state("Mute", None), Some(false));
        assert_eq!(mute_state("Mute mic", None), Some(false));
        assert_eq!(mute_state("Turn on microphone", None), Some(true));
        // A fixed "Mute" or "Microphone" control says it by its value.
        assert_eq!(mute_state("Mute", Some(1)), Some(true));
        assert_eq!(mute_state("Mute", Some(0)), Some(false));
        assert_eq!(mute_state("Microphone", Some(0)), Some(true));
        assert_eq!(mute_state("Microphone", Some(1)), Some(false));
        assert_eq!(mute_state("Microphone", None), None);
        // Other mutes are not your mic.
        for label in ["Mute notifications", "Mute chat", "Mute all", "Mute everyone", "Mute video", "Mute tab", "Sound", ""] {
            assert_eq!(mute_state(label, None), None, "{label}");
        }
    }

    #[test]
    fn the_call_app_follows_the_call() {
        let mut s = signals(&["us.zoom.xos"], false);
        assert_eq!(call_app(&s).as_deref(), Some("us.zoom.xos"));
        s.meet = meet("abc-defg-hij", false, true);
        assert_eq!(call_app(&s), None, "Meet reports itself");
        let browser = signals(&["dk.kildahl.cra.helper"], false);
        assert_eq!(call_app(&browser), None);
        let mut facetime = signals(&["com.apple.avconferenced"], false);
        facetime.two_way_apps = vec!["com.apple.avconferenced".into()];
        assert_eq!(call_app(&facetime).as_deref(), Some("com.apple.FaceTime"));
        let mut other = signals(&["net.whatsapp.WhatsApp"], false);
        assert_eq!(call_app(&other).as_deref(), Some("net.whatsapp.WhatsApp"));
        other.mic_apps = vec!["org.whispersystems.signal-desktop".into()];
        other.two_way_apps = other.mic_apps.clone();
        other.steady_two_way_apps = other.mic_apps.clone();
        assert_eq!(call_app(&other).as_deref(), Some("org.whispersystems.signal-desktop"));
        // And its mute state reaches the call.
        other.app_muted = Some(true);
        assert_eq!(activity(&other, None, now()).call.unwrap().muted, Some(true));
    }

    #[test]
    fn granola_alone_is_recording_without_a_call() {
        let a = activity(&signals(&["com.granola.app.helper"], false), None, now());
        assert_eq!(a, Activity { call: None, recording: true });
    }

    #[test]
    fn audio_and_video_apps() {
        let slack = activity(&signals(&["com.tinyspeck.slackmacgap"], false), None, now()).call.unwrap();
        assert_eq!(slack.kind, CallKind::Audio);
        let zoom = activity(&signals(&["us.zoom.xos"], false), None, now()).call.unwrap();
        assert_eq!(zoom.kind, CallKind::Video { camera_on: false });
        let huddle_with_camera = activity(&signals(&["com.tinyspeck.slackmacgap"], true), None, now()).call.unwrap();
        assert_eq!(huddle_with_camera.kind, CallKind::Video { camera_on: true });
        assert_eq!(zoom.muted, None);
    }

    #[test]
    fn helper_processes_count_but_lookalike_ids_do_not() {
        assert_eq!(app_kind("com.google.Chrome.helper"), AppKind::Browser);
        assert_eq!(app_kind("com.google.Chromecast"), AppKind::Other);
        assert_eq!(app_kind("com.microsoft.teams2"), AppKind::VideoCall);
    }

    #[test]
    fn a_browser_call_is_scheduled_when_the_event_on_now_has_a_link() {
        let event = with_link(event_in("e", -600, 1800));
        let call = activity(&signals(&["dk.kildahl.cra"], false), Some(&event), now()).call.unwrap();
        assert!(call.scheduled);
        assert_eq!(call.kind, CallKind::Video { camera_on: false });

        // Unscheduled browser mic use without a camera reads as audio.
        let call = activity(&signals(&["dk.kildahl.cra"], false), None, now()).call.unwrap();
        assert_eq!(call, Call { kind: CallKind::Audio, muted: None, scheduled: false });
    }

    #[test]
    fn events_count_from_five_minutes_before_start() {
        let soon = with_link(event_in("e", 4 * 60, 1800));
        let later = with_link(event_in("e", 6 * 60, 1800));
        let s = signals(&["us.zoom.xos"], true);
        assert!(activity(&s, Some(&soon), now()).call.unwrap().scheduled);
        assert!(!activity(&s, Some(&later), now()).call.unwrap().scheduled);
    }

    #[test]
    fn meet_reports_mute_camera_and_matches_the_event_by_code() {
        let mut event = event_in("e", -600, 1800);
        event.meeting_link =
            Some(crate::links::MeetingLink { service: None, url: "https://meet.google.com/abc-defg-hij".parse().unwrap() });
        let s = Signals { meet: meet("abc-defg-hij", true, false), ..signals(&["dk.kildahl.cra.helper"], true) };
        let call = activity(&s, Some(&event), now()).call.unwrap();
        assert_eq!(call, Call { kind: CallKind::Video { camera_on: false }, muted: Some(true), scheduled: true });

        let other = Signals { meet: meet("xyz-wxyz-xyz", false, true), ..s };
        assert!(!activity(&other, Some(&event), now()).call.unwrap().scheduled);
    }

    #[test]
    fn recording_during_a_call() {
        let a = activity(&signals(&["us.zoom.xos", "com.granola.app"], true), None, now());
        assert!(a.recording && a.call.is_some());
    }

    #[test]
    fn meet_reports() {
        assert_eq!(parse_meet_report(r#"{"in_call":false}"#), Some(None));
        let call = r#"{"in_call":true,"code":"abc-defg-hij","muted":true,"camera_on":false}"#;
        assert_eq!(parse_meet_report(call), Some(meet("abc-defg-hij", true, false)));
        assert_eq!(parse_meet_report(r#"{"in_call":true,"code":"abc"}"#), None);
        assert_eq!(parse_meet_report(r#"{"in_call":true,"code":"<script>","muted":false,"camera_on":false}"#), None);
        assert_eq!(parse_meet_report("nonsense"), None);
    }
}

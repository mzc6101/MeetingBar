//! Persistence: settings JSON, Google tokens, and a one-time import of the
//! Swift app's preferences.
//!
//! Everything lives in `~/Library/Application Support/MeetingBar/`. The token
//! file is created `0600`.

use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::PathBuf;

use chrono::{DateTime, Utc};
use meetingbar_core::google::Tokens;
use meetingbar_core::model::ProcessedEvent;
use meetingbar_core::settings::{Browser, Provider, Settings, Shortcut, Shortcuts};
use serde::de::DeserializeOwned;

fn dir() -> PathBuf {
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/tmp"));
    home.join("Library/Application Support/MeetingBar")
}

fn settings_path() -> PathBuf {
    dir().join("settings.json")
}

fn tokens_path() -> PathBuf {
    dir().join("google-tokens.json")
}

/// The Swift app's preferences, exported with
/// `defaults export leits.MeetingBar <path>`; imported once, then deleted.
fn legacy_path() -> PathBuf {
    dir().join("legacy-preferences.plist")
}

/// Writes atomically (temp file + rename) with the given mode.
fn write_file(path: &PathBuf, bytes: &[u8], mode: u32) -> std::io::Result<()> {
    fs::create_dir_all(dir())?;
    let tmp = path.with_extension("tmp");
    let mut f = fs::OpenOptions::new().write(true).create(true).truncate(true).mode(mode).open(&tmp)?;
    f.write_all(bytes)?;
    f.sync_all()?;
    fs::set_permissions(&tmp, fs::Permissions::from_mode(mode))?;
    fs::rename(tmp, path)
}

pub fn load_settings() -> Settings {
    let mut settings: Settings = fs::read(settings_path())
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default();
    if !settings.imported_legacy_settings {
        if let Ok(bytes) = fs::read(legacy_path()) {
            if let Ok(plist::Value::Dictionary(dict)) = plist::from_bytes::<plist::Value>(&bytes) {
                import_legacy(&mut settings, &dict);
                settings.imported_legacy_settings = true;
                save_settings(&settings);
                let _ = fs::remove_file(legacy_path());
            }
        }
    }
    settings
}

pub fn save_settings(settings: &Settings) {
    match serde_json::to_vec_pretty(settings) {
        Ok(json) => {
            if let Err(e) = write_file(&settings_path(), &json, 0o644) {
                eprintln!("MeetingBar: cannot save settings: {e}");
            }
        }
        Err(e) => eprintln!("MeetingBar: cannot encode settings: {e}"),
    }
}

pub fn load_tokens() -> Option<Tokens> {
    fs::read(tokens_path()).ok().and_then(|b| serde_json::from_slice(&b).ok())
}

pub fn save_tokens(tokens: &Tokens) {
    if let Ok(json) = serde_json::to_vec(tokens) {
        if let Err(e) = write_file(&tokens_path(), &json, 0o600) {
            eprintln!("MeetingBar: cannot save Google tokens: {e}");
        }
    }
}

pub fn delete_tokens() {
    let _ = fs::remove_file(tokens_path());
}

// MARK: - Legacy (Swift `Defaults`) import

/// Swift's `Defaults` stores Codable values as JSON strings
/// (e.g. `"\"show_under_title\""`) and plain types natively.
fn json_value<T: DeserializeOwned>(dict: &plist::Dictionary, key: &str) -> Option<T> {
    match dict.get(key)? {
        plist::Value::String(s) => serde_json::from_str(s).ok(),
        _ => None,
    }
}

fn bool_value(dict: &plist::Dictionary, key: &str) -> Option<bool> {
    match dict.get(key)? {
        plist::Value::Boolean(b) => Some(*b),
        plist::Value::Integer(i) => i.as_signed().map(|i| i != 0),
        _ => None,
    }
}

fn int_value(dict: &plist::Dictionary, key: &str) -> Option<i64> {
    match dict.get(key)? {
        plist::Value::Integer(i) => i.as_signed(),
        plist::Value::Real(r) => Some(*r as i64),
        plist::Value::String(s) => s.trim_matches('"').parse().ok(),
        _ => None,
    }
}

fn string_value(dict: &plist::Dictionary, key: &str) -> Option<String> {
    match dict.get(key)? {
        plist::Value::String(s) => Some(s.clone()),
        _ => None,
    }
}

fn strings(dict: &plist::Dictionary, key: &str) -> Option<Vec<String>> {
    match dict.get(key)? {
        plist::Value::Array(a) => Some(a.iter().filter_map(|v| v.as_string().map(str::to_owned)).collect()),
        _ => None,
    }
}

/// Arrays of Codable structs are stored as arrays of JSON strings.
fn json_array<T: DeserializeOwned>(dict: &plist::Dictionary, key: &str) -> Option<Vec<T>> {
    Some(strings(dict, key)?.iter().filter_map(|s| serde_json::from_str(s).ok()).collect())
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct LegacyProcessedEvent {
    id: String,
    last_modified_date: Option<f64>,
    event_end_date: f64,
}

/// Swift `Date` encodes as seconds since 2001-01-01.
fn swift_date(secs: f64) -> DateTime<Utc> {
    DateTime::from_timestamp(978_307_200 + secs as i64, 0).unwrap_or_default()
}

fn processed(dict: &plist::Dictionary, key: &str) -> Option<Vec<ProcessedEvent>> {
    let raw: Vec<LegacyProcessedEvent> = json_array(dict, key)?;
    Some(
        raw.into_iter()
            .map(|p| ProcessedEvent {
                id: p.id,
                last_modified: p.last_modified_date.map(swift_date),
                event_end: swift_date(p.event_end_date),
            })
            .collect(),
    )
}

fn import_legacy(s: &mut Settings, d: &plist::Dictionary) {
    macro_rules! set {
        ($field:ident, $value:expr) => {
            if let Some(v) = $value {
                s.$field = v;
            }
        };
    }
    set!(onboarding_completed, bool_value(d, "onboardingCompleted"));
    set!(provider, json_value::<Provider>(d, "eventStoreProvider"));
    if let Some(plist::Value::Dictionary(by_provider)) = d.get("selectedCalendarIDsByProvider") {
        let mut map = BTreeMap::new();
        for (name, ids) in by_provider {
            let provider: Option<Provider> = serde_json::from_value(serde_json::Value::String(name.clone())).ok();
            if let (Some(p), plist::Value::Array(ids)) = (provider, ids) {
                map.insert(p, ids.iter().filter_map(|v| v.as_string().map(str::to_owned)).collect());
            }
        }
        s.selected_calendar_ids = map;
    } else if let Some(ids) = strings(d, "selectedCalendarIDs") {
        s.selected_calendar_ids.insert(s.provider, ids);
    }
    set!(show_events_for_period, json_value(d, "showEventsForPeriod"));

    set!(join_event_notification, bool_value(d, "joinEventNotification"));
    set!(join_event_notification_time, int_value(d, "joinEventNotificationTime").map(|v| v as u32));
    set!(end_of_event_notification, bool_value(d, "endOfEventNotification"));
    set!(end_of_event_notification_time, int_value(d, "endOfEventNotificationTime").map(|v| v as u32));
    set!(fullscreen_notification, bool_value(d, "fullscreenNotification"));
    set!(fullscreen_notification_time, int_value(d, "fullscreenNotificationTime").map(|v| v as u32));
    set!(
        fullscreen_notifications_for_events_without_meeting_link,
        bool_value(d, "fullscreenNotificationsForEventsWithoutMeetingLink")
    );

    set!(event_title_format, json_value(d, "eventTitleFormat"));
    set!(event_time_format, json_value(d, "eventTimeFormat"));
    set!(event_title_icon_format, json_value(d, "eventTitleIconFormat"));
    set!(statusbar_event_title_length, int_value(d, "statusbarEventTitleLength").map(|v| v as usize));
    set!(hide_meeting_title, bool_value(d, "hideMeetingTitle"));
    set!(ongoing_event_visibility, json_value(d, "ongoingEventVisibility"));
    set!(show_event_max_time_until_event_enabled, bool_value(d, "showEventMaxTimeUntilEventEnabled"));
    set!(show_event_max_time_until_event_threshold, int_value(d, "showEventMaxTimeUntilEventThreshold"));

    set!(show_timeline_in_menu, bool_value(d, "showTimelineInMenu"));
    set!(shorten_event_title, bool_value(d, "shortenEventTitle"));
    set!(menu_event_title_length, int_value(d, "menuEventTitleLength").map(|v| v as usize));
    set!(show_event_details, bool_value(d, "showEventDetails"));
    set!(show_meeting_service_icon, bool_value(d, "showMeetingServiceIcon"));
    set!(show_event_calendar_color, bool_value(d, "showEventCalendarColor"));
    set!(show_event_end_time, bool_value(d, "showEventEndTime"));
    set!(time_format, json_value(d, "timeFormat"));

    set!(declined_events_appearance, json_value(d, "declinedEventsAppereance"));
    set!(past_events_appearance, json_value(d, "pastEventsAppereance"));
    set!(personal_events_appearance, json_value(d, "personalEventsAppereance"));
    set!(show_pending_events, json_value(d, "showPendingEvents"));
    set!(show_tentative_events, json_value(d, "showTentativeEvents"));
    set!(all_day_events, json_value(d, "allDayEvents"));
    set!(non_all_day_events, json_value(d, "nonAllDayEvents"));
    set!(filter_event_regexes, strings(d, "filterEventRegexes"));

    set!(bookmarks, json_array(d, "bookmarks"));
    set!(browsers, json_array::<Browser>(d, "browsers"));
    set!(default_browser, json_value(d, "defaultBrowser"));
    if let Some(plist::Value::Dictionary(map)) = d.get("providerBrowsers") {
        s.provider_browsers = map
            .iter()
            .filter_map(|(k, v)| Some((k.clone(), serde_json::from_str(v.as_string()?).ok()?)))
            .collect();
    }
    if let Some(plist::Value::Dictionary(map)) = d.get("providerOpeningModes") {
        s.provider_opening_modes =
            map.iter().filter_map(|(k, v)| Some((k.clone(), v.as_string()?.to_owned()))).collect();
    }
    set!(create_meeting_service, json_value(d, "createMeetingService"));
    set!(create_meeting_service_url, string_value(d, "createMeetingServiceUrl"));
    set!(browser_for_create_meeting, json_value(d, "browserForCreateMeeting"));
    set!(custom_regexes, strings(d, "customRegexes"));

    set!(automatic_event_join, bool_value(d, "automaticEventJoin"));
    set!(automatic_event_join_time, int_value(d, "automaticEventJoinTime").map(|v| v as u32));
    set!(run_join_event_script, bool_value(d, "runAppleScriptWhenJoiningEvent"));
    set!(join_event_script, string_value(d, "joinEventScript"));
    set!(run_event_start_script, bool_value(d, "runEventStartScript"));
    set!(event_start_script_time, int_value(d, "eventStartScriptTime").map(|v| v as u32));
    set!(event_start_script, string_value(d, "eventStartScript"));
    let shortcut = |name: &str| -> Option<Shortcut> {
        let v: serde_json::Value = json_value(d, &format!("KeyboardShortcuts_{name}"))?;
        Some(Shortcut { key_code: v["carbonKeyCode"].as_u64()? as u32, modifiers: v["carbonModifiers"].as_u64()? as u32 })
    };
    s.shortcuts = Shortcuts {
        create_meeting: shortcut("createMeetingShortcut"),
        open_menu: shortcut("openMenuShortcut"),
        join_event: shortcut("joinEventShortcut"),
        open_clipboard: shortcut("openClipboardShortcut"),
        toggle_meeting_title: shortcut("toggleMeetingTitleVisibilityShortcut"),
    };

    set!(dismissed_events, processed(d, "dismissedEvents"));
}

#[cfg(test)]
mod tests {
    use super::*;
    use meetingbar_core::settings::*;

    #[test]
    fn imports_the_swift_preferences_this_user_has() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>browsers</key><array>
    <string>{"arguments":"","deletable":true,"name":"Cra","path":"\/Applications\/Cra.app"}</string>
  </array>
  <key>createMeetingService</key><string>"Google Meet"</string>
  <key>dismissedEvents</key><array><string>{"eventEndDate":819037800,"id":"k1p2"}</string></array>
  <key>eventStoreProvider</key><string>"Google Calendar API"</string>
  <key>eventTimeFormat</key><string>"show_under_title"</string>
  <key>eventTitleFormat</key><string>"show"</string>
  <key>eventTitleIconFormat</key><string>"no_online_session"</string>
  <key>joinEventNotificationTime</key><integer>300</integer>
  <key>onboardingCompleted</key><true/>
  <key>selectedCalendarIDsByProvider</key><dict>
    <key>Google Calendar API</key><array><string>me@example.com</string></array>
    <key>MacOS Calendar App</key><array/>
  </dict>
  <key>showEventDetails</key><true/>
  <key>showEventsForPeriod</key><string>"today_n_tomorrow"</string>
  <key>statusbarEventTitleLength</key><integer>20</integer>
  <key>timeFormat</key><string>"12-hour"</string>
</dict></plist>"#;
        let plist::Value::Dictionary(dict) = plist::from_bytes::<plist::Value>(xml.as_bytes()).unwrap() else {
            panic!("not a dict")
        };
        let mut s = Settings::default();
        import_legacy(&mut s, &dict);

        assert_eq!(s.provider, Provider::Google);
        assert_eq!(s.selected_calendars(), ["me@example.com".to_string()]);
        assert_eq!(s.event_time_format, EventTimeFormat::ShowUnderTitle);
        assert_eq!(s.event_title_format, EventTitleFormat::Show);
        assert_eq!(s.event_title_icon_format, EventTitleIconFormat::None);
        assert_eq!(s.time_format, TimeFormat::AmPm);
        assert_eq!(s.show_events_for_period, ShowEventsForPeriod::TodayAndTomorrow);
        assert_eq!(s.statusbar_event_title_length, 20);
        assert_eq!(s.join_event_notification_time, 300);
        assert_eq!(s.create_meeting_service, CreateMeetingService::Meet);
        assert!(s.show_event_details && s.onboarding_completed);
        assert_eq!(s.browsers[0].name, "Cra");
        assert_eq!(s.browsers[0].path, "/Applications/Cra.app");
        assert_eq!(s.dismissed_events[0].id, "k1p2");
        assert_eq!(s.dismissed_events[0].event_end, swift_date(819037800.0));
    }
}

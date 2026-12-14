//! Every persistent preference (port of `DefaultsKeys.swift` / `Constants.swift`).
//!
//! Policies take `&Settings` directly: it is a plain value, so passing it keeps
//! them pure. Defaults match the Swift app. Serialised as JSON by the app.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::model::ProcessedEvent;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, PartialOrd, Ord)]
pub enum Provider {
    #[default]
    #[serde(rename = "MacOS Calendar App")]
    AppleCalendar,
    #[serde(rename = "Google Calendar API")]
    Google,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShowEventsForPeriod {
    #[default]
    Today,
    #[serde(rename = "today_n_tomorrow")]
    TodayAndTomorrow,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EventTitleFormat {
    #[default]
    Show,
    Generic,
    Dot,
    None,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EventTimeFormat {
    #[default]
    Show,
    ShowUnderTitle,
    Hide,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum EventTitleIconFormat {
    #[serde(rename = "iconCalendar")]
    Calendar,
    #[serde(rename = "AppIcon")]
    AppIcon,
    #[serde(rename = "ms_teams_icon")]
    EventType,
    #[default]
    #[serde(rename = "no_online_session")]
    None,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeclinedEventsAppearance {
    #[default]
    Strikethrough,
    ShowInactive,
    Hide,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AllDayEventsAppearance {
    #[default]
    Show,
    ShowWithMeetingLinkOnly,
    Hide,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NonAllDayEventsAppearance {
    #[default]
    Show,
    ShowInactiveWithoutMeetingLink,
    HideWithoutMeetingLink,
}

/// Pending (needs-action) and tentative events share these choices.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ParticipationAppearance {
    #[default]
    Show,
    ShowInactive,
    ShowUnderlined,
    Hide,
}

/// Past events and personal (no-attendee) events share these choices.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PastEventsAppearance {
    ShowActive,
    #[default]
    ShowInactive,
    Hide,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum OngoingEventVisibility {
    #[serde(rename = "hideImmediateAfter")]
    HideImmediateAfter,
    #[serde(rename = "showTenMinAfter")]
    ShowTenMinAfter,
    #[default]
    #[serde(rename = "showTenMinBeforeNext")]
    ShowTenMinBeforeNext,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum TimeFormat {
    #[serde(rename = "12-hour")]
    AmPm,
    #[default]
    #[serde(rename = "24-hour")]
    Military,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum CreateMeetingService {
    #[serde(rename = "Google Meet")]
    Meet,
    #[default]
    #[serde(rename = "Zoom")]
    Zoom,
    #[serde(rename = "Microsoft Teams")]
    Teams,
    #[serde(rename = "Jam")]
    Jam,
    #[serde(rename = "CoScreen")]
    CoScreen,
    #[serde(rename = "Google Calendar")]
    GoogleCalendar,
    #[serde(rename = "Outlook Live")]
    OutlookLive,
    #[serde(rename = "Outlook Office365")]
    OutlookOffice365,
    #[serde(rename = "Custom url")]
    Url,
}

impl CreateMeetingService {
    pub const ALL: [CreateMeetingService; 9] = [
        Self::Meet,
        Self::Zoom,
        Self::Teams,
        Self::Jam,
        Self::CoScreen,
        Self::GoogleCalendar,
        Self::OutlookLive,
        Self::OutlookOffice365,
        Self::Url,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Meet => "Google Meet",
            Self::Zoom => "Zoom",
            Self::Teams => "Microsoft Teams",
            Self::Jam => "Jam",
            Self::CoScreen => "CoScreen",
            Self::GoogleCalendar => "Google Calendar",
            Self::OutlookLive => "Outlook Live",
            Self::OutlookOffice365 => "Outlook Office365",
            Self::Url => "Custom url",
        }
    }
}

/// Seconds before an event (Swift `TimeBeforeEvent` / `TimeBeforeEventEnd`).
/// "At start" is stored as 5 seconds, like the Swift app.
pub type SecondsBefore = u32;
pub const AT_START: SecondsBefore = 5;
pub const TIME_BEFORE_OPTIONS: [SecondsBefore; 4] = [AT_START, 60, 180, 300];

/// A browser (or app) that opens meeting links. Empty `path` = system default.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default)]
pub struct Browser {
    pub name: String,
    pub path: String,
    pub arguments: String,
    pub deletable: bool,
}

impl Default for Browser {
    fn default() -> Self {
        Browser::system_default()
    }
}

impl Browser {
    pub fn system_default() -> Self {
        Browser { name: "Default Browser".into(), path: String::new(), arguments: String::new(), deletable: false }
    }
    pub fn is_system_default(&self) -> bool {
        self.path.is_empty()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Bookmark {
    pub name: String,
    /// Provider id (= `MeetingService::id()`), kept for icons.
    pub service: String,
    pub url: String,
}

/// A global keyboard shortcut: macOS virtual key code + Carbon modifier mask.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Shortcut {
    pub key_code: u32,
    pub modifiers: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Shortcuts {
    pub create_meeting: Option<Shortcut>,
    pub open_menu: Option<Shortcut>,
    pub join_event: Option<Shortcut>,
    pub open_clipboard: Option<Shortcut>,
    pub toggle_meeting_title: Option<Shortcut>,
}

pub const STATUSBAR_TITLE_LENGTH_MIN: usize = 5;
pub const STATUSBAR_TITLE_LENGTH_MAX: usize = 55;

pub const DEFAULT_JOIN_EVENT_SCRIPT: &str = "# write your script here\ntell application \"Music\" to pause";

pub const DEFAULT_EVENT_START_SCRIPT: &str = r#"# the method to be called with the following parameters for the next meeting.
#
# 1. parameter - eventId (string) - unique identifier of the event
# 2. parameter - title (string) - the title of the event
# 3. parameter - allday (bool) - true for allday events, false for non allday events
# 4. parameter - startDate (date) - needs casting in apple script to output (e.g. startDate as text)
# 5. parameter - endDate (date) - needs casting in apple script to output (e.g. startDate as text)
# 6. parameter - eventLocation (string) - if no location is set, the value will be "EMPTY"
# 7. parameter - repeatingEvent (bool) - true if it is part of an repeating event, false for single event
# 8. parameter - attendeeCount (int32) - number of attendees- 0 for events without attendees
# 9. parameter - meetingUrl (string) - the meeting url, or "EMPTY"
# 10. parameter - meetingService (string), e.g MS Teams or Zoom, or "EMPTY"
# 11. parameter - meetingNotes (string) - the complete event notes, or "EMPTY"

on meetingStart(eventId, title, allday, startDate, endDate, eventLocation, repeatingEvent, attendeeCount, meetingUrl, meetingService, meetingNotes)
	# do something
	return "success"
end meetingStart
"#;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    // General
    pub onboarding_completed: bool,
    pub provider: Provider,
    /// Selected calendar ids per provider.
    pub selected_calendar_ids: BTreeMap<Provider, Vec<String>>,
    pub show_events_for_period: ShowEventsForPeriod,
    pub launch_at_login: bool,

    // Notifications
    pub join_event_notification: bool,
    pub join_event_notification_time: SecondsBefore,
    pub end_of_event_notification: bool,
    pub end_of_event_notification_time: SecondsBefore,
    pub fullscreen_notification: bool,
    pub fullscreen_notification_time: SecondsBefore,
    pub fullscreen_notifications_for_events_without_meeting_link: bool,

    // Status bar appearance
    pub event_title_format: EventTitleFormat,
    pub event_time_format: EventTimeFormat,
    pub event_title_icon_format: EventTitleIconFormat,
    pub statusbar_event_title_length: usize,
    pub hide_meeting_title: bool,
    pub ongoing_event_visibility: OngoingEventVisibility,
    pub show_event_max_time_until_event_enabled: bool,
    /// Minutes.
    pub show_event_max_time_until_event_threshold: i64,

    // Menu appearance
    pub show_timeline_in_menu: bool,
    pub shorten_event_title: bool,
    pub menu_event_title_length: usize,
    pub show_event_details: bool,
    pub show_meeting_service_icon: bool,
    pub show_event_calendar_color: bool,
    /// Show the call glyph (camera, mic, Granola recording) in the status bar.
    pub show_call_status: bool,
    /// "↳" when the next meeting starts within this many minutes of the shown
    /// one ending; 0 turns it off.
    pub back_to_back_minutes: u32,
    /// MeetingBar asked once for Accessibility access (to read call apps'
    /// mute buttons); it does not ask again.
    pub asked_for_accessibility: bool,
    pub show_event_end_time: bool,
    pub time_format: TimeFormat,

    // Which events appear, and how
    pub declined_events_appearance: DeclinedEventsAppearance,
    pub past_events_appearance: PastEventsAppearance,
    pub personal_events_appearance: PastEventsAppearance,
    pub show_pending_events: ParticipationAppearance,
    pub show_tentative_events: ParticipationAppearance,
    pub all_day_events: AllDayEventsAppearance,
    pub non_all_day_events: NonAllDayEventsAppearance,
    pub filter_event_regexes: Vec<String>,

    // Links & opening
    pub bookmarks: Vec<Bookmark>,
    pub browsers: Vec<Browser>,
    pub default_browser: Browser,
    /// Per-provider browser, keyed by `MeetingService::id()`.
    pub provider_browsers: BTreeMap<String, Browser>,
    /// Per-provider opening mode id (app / web / pwa), keyed by provider id.
    pub provider_opening_modes: BTreeMap<String, String>,
    pub create_meeting_service: CreateMeetingService,
    pub create_meeting_service_url: String,
    pub browser_for_create_meeting: Browser,
    pub custom_regexes: Vec<String>,

    // Advanced / automation
    pub automatic_event_join: bool,
    pub automatic_event_join_time: SecondsBefore,
    pub run_join_event_script: bool,
    pub join_event_script: String,
    pub run_event_start_script: bool,
    pub event_start_script_time: SecondsBefore,
    pub event_start_script: String,
    pub shortcuts: Shortcuts,

    // Bookkeeping
    pub dismissed_events: Vec<ProcessedEvent>,
    pub processed_events_for_auto_join: Vec<ProcessedEvent>,
    pub processed_events_for_fullscreen_notification: Vec<ProcessedEvent>,
    pub processed_events_for_event_start_script: Vec<ProcessedEvent>,
    /// Set once the old Swift app's preferences were imported.
    pub imported_legacy_settings: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            onboarding_completed: false,
            provider: Provider::AppleCalendar,
            selected_calendar_ids: BTreeMap::new(),
            show_events_for_period: ShowEventsForPeriod::Today,
            launch_at_login: false,

            join_event_notification: true,
            join_event_notification_time: AT_START,
            end_of_event_notification: true,
            end_of_event_notification_time: AT_START,
            fullscreen_notification: false,
            fullscreen_notification_time: AT_START,
            fullscreen_notifications_for_events_without_meeting_link: false,

            event_title_format: EventTitleFormat::Show,
            event_time_format: EventTimeFormat::Show,
            event_title_icon_format: EventTitleIconFormat::None,
            statusbar_event_title_length: STATUSBAR_TITLE_LENGTH_MAX,
            hide_meeting_title: false,
            ongoing_event_visibility: OngoingEventVisibility::ShowTenMinBeforeNext,
            show_event_max_time_until_event_enabled: false,
            show_event_max_time_until_event_threshold: 60,

            show_timeline_in_menu: true,
            shorten_event_title: true,
            menu_event_title_length: 50,
            show_event_details: false,
            show_meeting_service_icon: true,
            show_event_calendar_color: true,
            show_call_status: true,
            back_to_back_minutes: 15,
            asked_for_accessibility: false,
            show_event_end_time: true,
            time_format: TimeFormat::Military,

            declined_events_appearance: DeclinedEventsAppearance::Strikethrough,
            past_events_appearance: PastEventsAppearance::ShowInactive,
            personal_events_appearance: PastEventsAppearance::ShowActive,
            show_pending_events: ParticipationAppearance::Show,
            show_tentative_events: ParticipationAppearance::Show,
            all_day_events: AllDayEventsAppearance::Show,
            non_all_day_events: NonAllDayEventsAppearance::Show,
            filter_event_regexes: Vec::new(),

            bookmarks: Vec::new(),
            browsers: Vec::new(),
            default_browser: Browser::system_default(),
            provider_browsers: BTreeMap::new(),
            provider_opening_modes: BTreeMap::new(),
            create_meeting_service: CreateMeetingService::Zoom,
            create_meeting_service_url: String::new(),
            browser_for_create_meeting: Browser::system_default(),
            custom_regexes: Vec::new(),

            automatic_event_join: false,
            automatic_event_join_time: AT_START,
            run_join_event_script: false,
            join_event_script: DEFAULT_JOIN_EVENT_SCRIPT.into(),
            run_event_start_script: false,
            event_start_script_time: AT_START,
            event_start_script: DEFAULT_EVENT_START_SCRIPT.into(),
            shortcuts: Shortcuts::default(),

            dismissed_events: Vec::new(),
            processed_events_for_auto_join: Vec::new(),
            processed_events_for_fullscreen_notification: Vec::new(),
            processed_events_for_event_start_script: Vec::new(),
            imported_legacy_settings: false,
        }
    }
}

impl Settings {
    pub fn selected_calendars(&self) -> &[String] {
        self.selected_calendar_ids.get(&self.provider).map(Vec::as_slice).unwrap_or(&[])
    }

    pub fn has_selected_calendars(&self) -> bool {
        !self.selected_calendars().is_empty()
    }

    pub fn is_dismissed(&self, event_id: &str) -> bool {
        self.dismissed_events.iter().any(|d| d.id == event_id)
    }

    /// Browser to open a provider's links with: the per-provider choice, else the default.
    pub fn browser_for_provider(&self, provider_id: &str) -> &Browser {
        self.provider_browsers.get(provider_id).unwrap_or(&self.default_browser)
    }
}

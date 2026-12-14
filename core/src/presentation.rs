//! Status bar title / time / icon decisions (port of `StatusBarPresentation.swift`).

use chrono::Duration;

use crate::activity::Activity;
use crate::links::MeetingService;
use crate::model::{AttendeeStatus, Event, Instant, ProviderHealth};
use crate::settings::{EventTimeFormat, EventTitleFormat, EventTitleIconFormat, ParticipationAppearance, Settings};
use crate::timefmt::duration_abbrev;

/// Title shown instead of the event title when titles are hidden.
pub const GENERIC_TITLE: &str = "Meeting";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TitleMode {
    /// No calendars selected.
    Idle,
    /// Calendars selected, nothing upcoming, provider healthy.
    NoUpcoming,
    /// Nothing to show *and* the provider is unhealthy (auth lost, permission, refresh failed).
    Attention,
    NextEvent,
    AfterThreshold,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StatusBarIcon {
    AppIcon,
    /// Plain calendar glyph (next event beyond the threshold).
    Calendar,
    /// "No upcoming events": a filled check circle (this fork's change;
    /// the Swift app showed a calendar-checkmark).
    AllClear,
    /// Provider needs attention.
    Warning,
    MeetingService(Option<MeetingService>),
    None,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TitleLayout {
    None,
    Inline { show_time: bool },
    /// Title on top, time underneath (two lines).
    Stacked,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TitleStyle {
    Normal,
    Inactive,
    Underlined,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatusBarPresentation {
    pub mode: TitleMode,
    pub title: String,
    /// e.g. "in 5m" / "now (10m left)".
    pub time: String,
    pub tooltip: Option<String>,
    pub icon: StatusBarIcon,
    pub layout: TitleLayout,
    pub title_style: TitleStyle,
    /// Call and Granola state, drawn in place of the icon when active.
    pub activity: Activity,
    /// "↳": another meeting follows the shown one back to back.
    pub then_arrow: bool,
}

/// The title format in force. The legacy `hide_meeting_title` flag means
/// "generic" unless the user already picked a non-default format.
pub fn effective_title_format(settings: &Settings) -> EventTitleFormat {
    if settings.hide_meeting_title && settings.event_title_format == EventTitleFormat::Show {
        EventTitleFormat::Generic
    } else {
        settings.event_title_format
    }
}

/// Whether event titles are replaced by [`GENERIC_TITLE`] (status bar, menu, notifications).
pub fn hides_meeting_title(settings: &Settings) -> bool {
    effective_title_format(settings) == EventTitleFormat::Generic
}

/// The "toggle meeting title" shortcut: shown <-> generic. Clears the legacy flag.
pub fn toggle_meeting_title(settings: &mut Settings) {
    settings.event_title_format = if effective_title_format(settings) == EventTitleFormat::Show { EventTitleFormat::Generic } else { EventTitleFormat::Show };
    settings.hide_meeting_title = false;
}

/// Trims, cuts to `limit` characters (then trims again) and appends "..."
/// when something was cut. A zero limit yields "...". Counts `char`s, not
/// grapheme clusters, so a cut may split a multi-scalar emoji.
pub fn shorten_title(raw: &str, limit: usize) -> String {
    let title = raw.trim();
    if limit == 0 {
        return "...".to_string();
    }
    if title.chars().count() > limit {
        let cut: String = title.chars().take(limit).collect();
        return format!("{}...", cut.trim());
    }
    title.to_string()
}

fn mode(next: Option<&Event>, settings: &Settings, health: &ProviderHealth, now: Instant) -> TitleMode {
    if !settings.has_selected_calendars() {
        return TitleMode::Idle;
    }
    let Some(event) = next else {
        return if health.is_ok() { TitleMode::NoUpcoming } else { TitleMode::Attention };
    };
    let threshold = Duration::minutes(settings.show_event_max_time_until_event_threshold);
    if settings.show_event_max_time_until_event_enabled && event.start - now >= threshold {
        TitleMode::AfterThreshold
    } else {
        TitleMode::NextEvent
    }
}

/// "in 5m" for an upcoming event, "now (10m left)" for an ongoing one. The
/// span starts a minute early so a freshly rolled-over minute does not read short.
fn time_text(event: &Event, now: Instant) -> String {
    if event.is_ongoing(now) {
        format!("now ({} left)", duration_abbrev(now - Duration::seconds(60), event.end))
    } else {
        format!("in {}", duration_abbrev(now - Duration::seconds(60), event.start))
    }
}

fn title_text(event: &Event, settings: &Settings) -> String {
    match effective_title_format(settings) {
        EventTitleFormat::Show => shorten_title(&event.title, settings.statusbar_event_title_length).replace('\n', " "),
        EventTitleFormat::Generic => GENERIC_TITLE.to_string(),
        EventTitleFormat::Dot => "•".to_string(),
        EventTitleFormat::None => String::new(),
    }
}

fn layout(settings: &Settings) -> TitleLayout {
    use EventTimeFormat::{Hide, Show, ShowUnderTitle};
    match (effective_title_format(settings) == EventTitleFormat::None, settings.event_time_format) {
        (true, ShowUnderTitle) => TitleLayout::Inline { show_time: false },
        (true, format) => TitleLayout::Inline { show_time: format == Show },
        (false, Show) => TitleLayout::Inline { show_time: true },
        (false, ShowUnderTitle) => TitleLayout::Stacked,
        (false, Hide) => TitleLayout::Inline { show_time: false },
    }
}

fn title_style(event: &Event, layout: TitleLayout, settings: &Settings) -> TitleStyle {
    let appearance = match event.participation {
        AttendeeStatus::Pending => settings.show_pending_events,
        AttendeeStatus::Tentative => settings.show_tentative_events,
        _ => ParticipationAppearance::Show,
    };
    match appearance {
        ParticipationAppearance::ShowInactive if layout == TitleLayout::Stacked => TitleStyle::Inactive,
        ParticipationAppearance::ShowUnderlined => TitleStyle::Underlined,
        _ => TitleStyle::Normal,
    }
}

/// The icon matrix:
///
/// | mode           | AppIcon format | other formats                  |
/// |----------------|----------------|--------------------------------|
/// | Idle           | app icon       | app icon                       |
/// | NoUpcoming     | app icon       | check circle                   |
/// | Attention      | warning        | warning                        |
/// | AfterThreshold | app icon       | calendar                       |
/// | NextEvent      | app icon       | none / calendar / meeting service per format |
fn icon(mode: TitleMode, next: Option<&Event>, settings: &Settings) -> StatusBarIcon {
    let format = settings.event_title_icon_format;
    let app_icon_format = format == EventTitleIconFormat::AppIcon;
    match mode {
        TitleMode::Idle => StatusBarIcon::AppIcon,
        TitleMode::Attention => StatusBarIcon::Warning,
        TitleMode::NoUpcoming if app_icon_format => StatusBarIcon::AppIcon,
        TitleMode::NoUpcoming => StatusBarIcon::AllClear,
        TitleMode::AfterThreshold if app_icon_format => StatusBarIcon::AppIcon,
        TitleMode::AfterThreshold => StatusBarIcon::Calendar,
        TitleMode::NextEvent => match format {
            EventTitleIconFormat::None => StatusBarIcon::None,
            EventTitleIconFormat::EventType => StatusBarIcon::MeetingService(next.and_then(|e| e.meeting_link.as_ref()).and_then(|l| l.service)),
            EventTitleIconFormat::AppIcon => StatusBarIcon::AppIcon,
            EventTitleIconFormat::Calendar => StatusBarIcon::Calendar,
        },
    }
}

/// What the status bar shows for the event selected by `selection::next_event`.
///
/// Only `NextEvent` carries title, time, tooltip and layout; the other modes
/// are an icon alone. The tooltip is the full title, except when titles are
/// hidden, where it must not leak the title the bar hides.
pub fn status_bar_presentation(next: Option<&Event>, settings: &Settings, health: &ProviderHealth, now: Instant) -> StatusBarPresentation {
    let mode = mode(next, settings, health, now);
    let icon = icon(mode, next, settings);
    match next {
        Some(event) if mode == TitleMode::NextEvent => {
            let layout = layout(settings);
            StatusBarPresentation {
                mode,
                title: title_text(event, settings),
                time: time_text(event, now),
                tooltip: Some(if hides_meeting_title(settings) { GENERIC_TITLE.to_string() } else { event.title.clone() }),
                icon,
                layout,
                title_style: title_style(event, layout, settings),
                activity: Activity::default(),
                then_arrow: false,
            }
        }
        _ => StatusBarPresentation {
            mode,
            title: String::new(),
            time: String::new(),
            tooltip: None,
            icon,
            layout: TitleLayout::None,
            title_style: TitleStyle::Normal,
            activity: Activity::default(),
            then_arrow: false,
        },
    }
}

/// Adds what you are doing (unless call status is off) and the "↳", which
/// only accompanies a shown meeting.
pub fn with_activity(mut p: StatusBarPresentation, activity: Activity, followed: bool, settings: &Settings) -> StatusBarPresentation {
    p.activity = if settings.show_call_status { activity } else { Activity::default() };
    p.then_arrow = followed && p.mode == TitleMode::NextEvent;
    p
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{event_in, now, settings_with_calendar, with_link};

    fn healthy() -> ProviderHealth {
        ProviderHealth::success(now())
    }

    fn sample() -> Event {
        let mut e = event_in("e", 600, 1800);
        e.title = "Weekly sync".into();
        e
    }

    fn present(next: Option<&Event>, settings: &Settings) -> StatusBarPresentation {
        status_bar_presentation(next, settings, &healthy(), now())
    }

    fn with(mut settings: Settings, f: impl FnOnce(&mut Settings)) -> Settings {
        f(&mut settings);
        settings
    }

    fn threshold(enabled: bool, minutes: i64) -> Settings {
        with(settings_with_calendar(), |s| {
            s.show_event_max_time_until_event_enabled = enabled;
            s.show_event_max_time_until_event_threshold = minutes;
        })
    }

    fn mode_for(starts_in: i64, settings: &Settings) -> TitleMode {
        mode(Some(&event_in("e", starts_in, 3600)), settings, &healthy(), now())
    }

    // ---- mode ----

    #[test]
    fn idle_when_no_calendars_selected_regardless_of_event_or_health() {
        let settings = Settings::default();
        assert_eq!(mode(Some(&sample()), &settings, &healthy(), now()), TitleMode::Idle);
        assert_eq!(mode(None, &settings, &ProviderHealth { auth_required: true, ..Default::default() }, now()), TitleMode::Idle);
    }

    #[test]
    fn no_upcoming_when_selected_but_no_event() {
        assert_eq!(mode(None, &settings_with_calendar(), &healthy(), now()), TitleMode::NoUpcoming);
    }

    #[test]
    fn threshold_modes() {
        assert_eq!(mode_for(43_200, &threshold(false, 30)), TitleMode::NextEvent);
        assert_eq!(mode_for(600, &threshold(true, 30)), TitleMode::NextEvent);
        assert_eq!(mode_for(2700, &threshold(true, 30)), TitleMode::AfterThreshold);
        assert_eq!(mode_for(-300, &threshold(true, 30)), TitleMode::NextEvent);
    }

    #[test]
    fn threshold_boundary_is_exclusive() {
        assert_eq!(mode_for(1799, &threshold(true, 30)), TitleMode::NextEvent);
        assert_eq!(mode_for(1800, &threshold(true, 30)), TitleMode::AfterThreshold);
    }

    // ---- attention (fork) ----

    fn unhealthy() -> [ProviderHealth; 3] {
        [
            ProviderHealth { auth_required: true, ..Default::default() },
            ProviderHealth { calendar_permission_required: true, ..Default::default() },
            ProviderHealth { is_stale: true, ..Default::default() },
        ]
    }

    #[test]
    fn nothing_to_show_with_unhealthy_provider_needs_attention() {
        for health in unhealthy() {
            for format in [EventTitleIconFormat::None, EventTitleIconFormat::Calendar, EventTitleIconFormat::EventType, EventTitleIconFormat::AppIcon] {
                let settings = with(settings_with_calendar(), |s| s.event_title_icon_format = format);
                let p = status_bar_presentation(None, &settings, &health, now());
                assert_eq!(p.mode, TitleMode::Attention);
                assert_eq!(p.icon, StatusBarIcon::Warning, "{format:?}");
                assert_eq!((p.title.as_str(), p.time.as_str(), p.tooltip, p.layout), ("", "", None, TitleLayout::None));
            }
        }
    }

    #[test]
    fn stale_data_with_an_event_is_presented_normally() {
        let settings = settings_with_calendar();
        for health in unhealthy() {
            let p = status_bar_presentation(Some(&sample()), &settings, &health, now());
            assert_eq!(p.mode, TitleMode::NextEvent);
            assert_eq!(p.title, "Weekly sync");
        }
    }

    #[test]
    fn idle_stays_idle_even_when_unhealthy() {
        let p = status_bar_presentation(None, &Settings::default(), &unhealthy()[0], now());
        assert_eq!((p.mode, p.icon), (TitleMode::Idle, StatusBarIcon::AppIcon));
    }

    // ---- icon matrix ----

    const FORMATS: [EventTitleIconFormat; 4] = [EventTitleIconFormat::Calendar, EventTitleIconFormat::AppIcon, EventTitleIconFormat::EventType, EventTitleIconFormat::None];

    fn icon_for(mode: TitleMode, format: EventTitleIconFormat, next: Option<&Event>) -> StatusBarIcon {
        icon(mode, next, &with(Settings::default(), |s| s.event_title_icon_format = format))
    }

    #[test]
    fn idle_always_app_icon() {
        for format in FORMATS {
            assert_eq!(icon_for(TitleMode::Idle, format, None), StatusBarIcon::AppIcon, "{format:?}");
        }
    }

    #[test]
    fn no_upcoming_is_a_dot_unless_the_app_icon_format() {
        assert_eq!(icon_for(TitleMode::NoUpcoming, EventTitleIconFormat::AppIcon, None), StatusBarIcon::AppIcon);
        for format in [EventTitleIconFormat::Calendar, EventTitleIconFormat::EventType, EventTitleIconFormat::None] {
            assert_eq!(icon_for(TitleMode::NoUpcoming, format, None), StatusBarIcon::AllClear, "{format:?}");
        }
    }

    #[test]
    fn after_threshold_is_calendar_unless_the_app_icon_format() {
        assert_eq!(icon_for(TitleMode::AfterThreshold, EventTitleIconFormat::AppIcon, None), StatusBarIcon::AppIcon);
        for format in [EventTitleIconFormat::Calendar, EventTitleIconFormat::EventType, EventTitleIconFormat::None] {
            assert_eq!(icon_for(TitleMode::AfterThreshold, format, None), StatusBarIcon::Calendar, "{format:?}");
        }
    }

    #[test]
    fn next_event_icon_follows_the_format() {
        let e = sample();
        assert_eq!(icon_for(TitleMode::NextEvent, EventTitleIconFormat::None, Some(&e)), StatusBarIcon::None);
        assert_eq!(icon_for(TitleMode::NextEvent, EventTitleIconFormat::AppIcon, Some(&e)), StatusBarIcon::AppIcon);
        assert_eq!(icon_for(TitleMode::NextEvent, EventTitleIconFormat::Calendar, Some(&e)), StatusBarIcon::Calendar);
        // No link, or a link without a recognised service: no service icon.
        assert_eq!(icon_for(TitleMode::NextEvent, EventTitleIconFormat::EventType, Some(&e)), StatusBarIcon::MeetingService(None));
        let linked = with_link(sample());
        assert_eq!(icon_for(TitleMode::NextEvent, EventTitleIconFormat::EventType, Some(&linked)), StatusBarIcon::MeetingService(None));
    }

    // ---- title ----

    fn title_with(raw: &str, f: impl FnOnce(&mut Settings)) -> String {
        let mut e = sample();
        e.title = raw.into();
        title_text(&e, &with(Settings::default(), f))
    }

    #[test]
    fn show_title_shortens_and_replaces_newlines() {
        assert_eq!(title_with("  Very long\nmeeting title  ", |s| s.statusbar_event_title_length = 11), "Very long m...");
    }

    #[test]
    fn title_formats() {
        assert_eq!(title_with("x", |s| s.event_title_format = EventTitleFormat::Generic), "Meeting");
        assert_eq!(title_with("x", |s| s.event_title_format = EventTitleFormat::Dot), "•");
        assert_eq!(title_with("x", |s| s.event_title_format = EventTitleFormat::None), "");
        assert_eq!(title_with("פגישת צוות", |_| {}), "פגישת צוות");
    }

    #[test]
    fn legacy_hide_flag_means_generic_unless_another_format_is_chosen() {
        assert_eq!(title_with("x", |s| s.hide_meeting_title = true), "Meeting");
        assert_eq!(title_with("x", |s| {
            s.hide_meeting_title = true;
            s.event_title_format = EventTitleFormat::Dot;
        }), "•");
    }

    #[test]
    fn shorten_title_edge_cases() {
        assert_eq!(shorten_title("Weekly sync", 0), "...");
        assert_eq!(shorten_title("  short  ", 55), "short");
        assert_eq!(shorten_title("exactly10!", 10), "exactly10!");
        assert_eq!(shorten_title("ab cdefgh", 3), "ab...");
    }

    #[test]
    fn toggle_swaps_show_and_generic_and_clears_the_legacy_flag() {
        let mut s = Settings::default();
        toggle_meeting_title(&mut s);
        assert!(hides_meeting_title(&s));
        toggle_meeting_title(&mut s);
        assert_eq!(s.event_title_format, EventTitleFormat::Show);
        let mut legacy = Settings { hide_meeting_title: true, ..Default::default() };
        toggle_meeting_title(&mut legacy);
        assert!(!hides_meeting_title(&legacy) && !legacy.hide_meeting_title);
        let mut dot = Settings { event_title_format: EventTitleFormat::Dot, ..Default::default() };
        toggle_meeting_title(&mut dot);
        assert_eq!(dot.event_title_format, EventTitleFormat::Show);
    }

    // ---- time text ----

    #[test]
    fn upcoming_and_ongoing_time_text() {
        // Measured from a minute before now: 10 minutes out reads 11m.
        assert_eq!(time_text(&event_in("e", 600, 1800), now()), "in 11m");
        assert_eq!(time_text(&event_in("e", -300, 1200), now()), "now (16m left)");
        assert_eq!(time_text(&event_in("e", 7200, 600), now()), "in 2h 1m");
    }

    // ---- presentation ----

    #[test]
    fn rtl_title_with_inline_time() {
        let mut e = sample();
        e.title = "פגישת צוות".into();
        let p = present(Some(&e), &settings_with_calendar());
        assert_eq!((p.title.as_str(), p.layout), ("פגישת צוות", TitleLayout::Inline { show_time: true }));
    }

    #[test]
    fn time_under_title_is_stacked() {
        let settings = with(settings_with_calendar(), |s| s.event_time_format = EventTimeFormat::ShowUnderTitle);
        let p = present(Some(&sample()), &settings);
        assert_eq!(p.layout, TitleLayout::Stacked);
        assert!(!p.time.is_empty());
    }

    #[test]
    fn full_title_and_no_icon_when_icon_disabled() {
        let long = "Very long meeting title ".repeat(8);
        let settings = with(settings_with_calendar(), |s| s.statusbar_event_title_length = 200);
        let mut e = with_link(sample());
        e.title = long.clone();
        let p = present(Some(&e), &settings);
        assert_eq!((p.icon, p.title), (StatusBarIcon::None, long.trim().to_string()));
    }

    #[test]
    fn hidden_title_format_and_time_leave_an_empty_inline_title() {
        let settings = with(settings_with_calendar(), |s| {
            s.event_title_format = EventTitleFormat::None;
            s.event_time_format = EventTimeFormat::Hide;
        });
        let p = present(Some(&sample()), &settings);
        assert_eq!((p.title.as_str(), p.icon, p.layout), ("", StatusBarIcon::None, TitleLayout::Inline { show_time: false }));
    }

    #[test]
    fn layout_matrix() {
        let layout_for = |format, time| layout(&with(Settings::default(), |s| {
            s.event_title_format = format;
            s.event_time_format = time;
        }));
        use EventTimeFormat::{Hide, Show, ShowUnderTitle};
        assert_eq!(layout_for(EventTitleFormat::None, ShowUnderTitle), TitleLayout::Inline { show_time: false });
        assert_eq!(layout_for(EventTitleFormat::None, Show), TitleLayout::Inline { show_time: true });
        assert_eq!(layout_for(EventTitleFormat::None, Hide), TitleLayout::Inline { show_time: false });
        assert_eq!(layout_for(EventTitleFormat::Show, Hide), TitleLayout::Inline { show_time: false });
        assert_eq!(layout_for(EventTitleFormat::Dot, ShowUnderTitle), TitleLayout::Stacked);
    }

    #[test]
    fn participation_styles() {
        let styled = |status, appearance, time| {
            let mut e = sample();
            e.participation = status;
            let settings = with(settings_with_calendar(), |s| {
                s.show_pending_events = appearance;
                s.show_tentative_events = appearance;
                s.event_time_format = time;
            });
            present(Some(&e), &settings).title_style
        };
        use ParticipationAppearance::{ShowInactive, ShowUnderlined};
        // Inactive only applies to the stacked layout.
        assert_eq!(styled(AttendeeStatus::Pending, ShowInactive, EventTimeFormat::ShowUnderTitle), TitleStyle::Inactive);
        assert_eq!(styled(AttendeeStatus::Pending, ShowInactive, EventTimeFormat::Show), TitleStyle::Normal);
        assert_eq!(styled(AttendeeStatus::Tentative, ShowUnderlined, EventTimeFormat::Show), TitleStyle::Underlined);
        assert_eq!(styled(AttendeeStatus::Accepted, ShowUnderlined, EventTimeFormat::Show), TitleStyle::Normal);
    }

    #[test]
    fn non_event_modes_are_an_icon_alone() {
        let idle = present(Some(&sample()), &Settings::default());
        assert_eq!((idle.mode, idle.title.as_str(), idle.time.as_str(), idle.tooltip, idle.layout), (TitleMode::Idle, "", "", None, TitleLayout::None));

        let none = present(None, &settings_with_calendar());
        assert_eq!((none.mode, none.icon, none.title.as_str()), (TitleMode::NoUpcoming, StatusBarIcon::AllClear, ""));

        let far = with(threshold(true, 30), |s| s.event_title_icon_format = EventTitleIconFormat::EventType);
        let p = present(Some(&event_in("far", 3600, 1800)), &far);
        assert_eq!((p.mode, p.title.as_str(), p.icon), (TitleMode::AfterThreshold, "", StatusBarIcon::Calendar));
    }

    #[test]
    fn no_upcoming_with_app_icon_format_keeps_the_app_icon() {
        let settings = with(settings_with_calendar(), |s| s.event_title_icon_format = EventTitleIconFormat::AppIcon);
        assert_eq!(present(None, &settings).icon, StatusBarIcon::AppIcon);
    }

    #[test]
    fn tooltip_is_the_title_unless_titles_are_hidden() {
        let mut e = sample();
        e.title = "Secret".into();
        assert_eq!(present(Some(&e), &settings_with_calendar()).tooltip.as_deref(), Some("Secret"));
        let dot = with(settings_with_calendar(), |s| s.event_title_format = EventTitleFormat::Dot);
        assert_eq!(present(Some(&e), &dot).tooltip.as_deref(), Some("Secret"));
        let hidden = with(settings_with_calendar(), |s| s.event_title_format = EventTitleFormat::Generic);
        let p = present(Some(&e), &hidden);
        assert_eq!((p.title.as_str(), p.tooltip.as_deref()), ("Meeting", Some("Meeting")));
    }

    #[test]
    fn activity_and_then_arrow() {
        use crate::activity::{Call, CallKind};
        let event = sample();
        let settings = settings_with_calendar();
        let active = Activity { call: Some(Call { kind: CallKind::Audio, muted: None, scheduled: false }), recording: true };

        let shown = with_activity(present(Some(&event), &settings), active, true, &settings);
        assert_eq!((shown.activity, shown.then_arrow), (active, true));

        // The arrow needs a shown meeting; activity shows in any mode.
        let none = with_activity(present(None, &settings), active, true, &settings);
        assert_eq!((none.activity, none.then_arrow), (active, false));

        let off = with(settings, |s| s.show_call_status = false);
        assert_eq!(with_activity(present(Some(&event), &off), active, false, &off).activity, Activity::default());
    }
}

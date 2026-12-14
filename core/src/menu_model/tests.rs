//! Ports of `MenuBuilderTests.swift` (behaviour, not AppKit plumbing) and `TimelineLogicTests.swift`.

use chrono::{Duration, FixedOffset, TimeZone, Utc};
use url::Url;

use super::timeline::Span;
use super::*;
use crate::links::MeetingLink;
use crate::model::{Attendee, AttendeeStatus, Calendar, EventStatus, Organizer};
use crate::settings::{
    DeclinedEventsAppearance, NonAllDayEventsAppearance, ParticipationAppearance, PastEventsAppearance, TimeFormat,
};

fn tz() -> FixedOffset {
    FixedOffset::east_opt(0).unwrap()
}

/// Wednesday 15 January 2025, 12:00 UTC.
fn now() -> Instant {
    Utc.with_ymd_and_hms(2025, 1, 15, 12, 0, 0).unwrap()
}

fn at(minutes: i64) -> Instant {
    now() + Duration::minutes(minutes)
}

fn event(id: &str, start: i64, end: i64) -> Event {
    Event {
        id: id.into(),
        last_modified: None,
        calendar: Calendar {
            id: "cal".into(),
            title: "Work".into(),
            source: "unknown".into(),
            email: None,
            color: Rgb(10, 20, 30),
        },
        title: format!("Event {id}"),
        status: EventStatus::Confirmed,
        participation: AttendeeStatus::Accepted,
        meeting_link: None,
        alternate_links: Vec::new(),
        organizer: None,
        url: None,
        conference_url: None,
        calendar_open_url: None,
        notes: None,
        location: None,
        start: at(start),
        end: at(end),
        is_all_day: false,
        recurrent: false,
        attendees: Vec::new(),
    }
}

fn link(url: &str) -> MeetingLink {
    MeetingLink { service: Some(MeetingService::Other), url: Url::parse(url).unwrap() }
}

fn with_link(mut e: Event) -> Event {
    e.meeting_link = Some(link("https://example.com/j/1"));
    e
}

fn attendee(name: &str, status: AttendeeStatus, optional: bool) -> Attendee {
    Attendee::new(None, Some(name.into()), status, optional, false)
}

fn settings() -> Settings {
    let mut s = Settings::default();
    s.selected_calendar_ids.insert(Provider::AppleCalendar, vec!["cal".into()]);
    s
}

fn menu_with(events: &[Event], next: Option<&Event>, settings: &Settings, health: &ProviderHealth) -> Vec<MenuItem> {
    let input = MenuInput {
        events,
        next_event: next,
        settings,
        health,
        provider: Provider::AppleCalendar,
        now: now(),
        fantastical_installed: false,
        activity: Default::default(),
        granola_installed: false,
    };
    build(&input, &tz())
}

fn menu(events: &[Event], next: Option<&Event>, settings: &Settings) -> Vec<MenuItem> {
    menu_with(events, next, settings, &ProviderHealth::success(now()))
}

fn rows(items: &[MenuItem]) -> Vec<&Row> {
    items.iter().filter_map(|i| if let MenuItem::Row(r) = i { Some(r) } else { None }).collect()
}

fn titles(items: &[MenuItem]) -> Vec<String> {
    rows(items).iter().map(|r| r.plain_title()).collect()
}

fn find<'a>(items: &'a [MenuItem], title: &str) -> Option<&'a Row> {
    rows(items).into_iter().find(|r| r.title == title)
}

fn find_action<'a>(items: &'a [MenuItem], action: &MenuAction) -> Option<&'a Row> {
    rows(items).into_iter().find(|r| r.action.as_ref() == Some(action))
}

fn submenu<'a>(items: &'a [MenuItem], title: &str) -> &'a [MenuItem] {
    find(items, title).and_then(|r| r.submenu.as_deref()).unwrap_or_else(|| panic!("no submenu {title}"))
}

fn summary(items: &[MenuItem]) -> Option<&MeetingSummary> {
    items.iter().find_map(|i| if let MenuItem::Summary(s) = i { Some(s) } else { None })
}

fn timeline(items: &[MenuItem]) -> Option<&DayTimeline> {
    items.iter().find_map(|i| if let MenuItem::Timeline(t) = i { Some(t) } else { None })
}

/// The row of the first event in a one-event menu (by its title).
fn event_row(event: &Event, settings: &Settings) -> Option<Row> {
    let items = menu(std::slice::from_ref(event), None, settings);
    rows(&items).into_iter().find(|r| r.time.is_some()).cloned()
}

fn details(event: &Event, settings: &Settings) -> Vec<MenuItem> {
    let settings = Settings { show_event_details: true, ..settings.clone() };
    event_row(event, &settings).and_then(|r| r.submenu).expect("details submenu")
}

fn health(f: impl FnOnce(&mut ProviderHealth)) -> ProviderHealth {
    let mut h = ProviderHealth::default();
    f(&mut h);
    h
}

// Provider warnings (StatusBarMenuState mapping) --------------------------------

#[test]
fn warning_mapping() {
    use status::{warning, Warning};
    let apple = Provider::AppleCalendar;
    let google = Provider::Google;

    assert_eq!(warning(google, &ProviderHealth::success(now())), None);
    assert_eq!(warning(google, &ProviderHealth::default()), None);
    let auth = health(|h| {
        h.is_stale = true;
        h.auth_required = true;
        h.last_error = Some("Reconnect Google Calendar".into());
    });
    assert_eq!(warning(google, &auth), Some(Warning::AuthRequired));
    let denied = health(|h| h.calendar_permission_required = true);
    assert_eq!(warning(apple, &denied), Some(Warning::PermissionRequired));
    // Permission is an EventKit concept: Google ignores the flag.
    assert_eq!(warning(google, &denied), None);
    // Permission wins over staleness, even after earlier successes.
    let lost = ProviderHealth::failure(&ProviderHealth::success(now()), now(), "denied".into(), false, true);
    assert_eq!(warning(apple, &lost), Some(Warning::PermissionRequired));
    let stale = ProviderHealth::failure(&ProviderHealth::success(at(-5)), now(), "offline".into(), false, false);
    assert_eq!(warning(apple, &stale), Some(Warning::Stale));
    let failed = health(|h| h.last_error = Some("boom".into()));
    assert_eq!(warning(apple, &failed), Some(Warning::RefreshFailed));
}

// Meeting control ----------------------------------------------------------------

#[test]
fn control_without_event_offers_the_matching_fix() {
    let cases = [
        (health(|h| h.auth_required = true), "Google Calendar needs to be reconnected", MenuAction::ReconnectProvider),
        (
            health(|h| h.calendar_permission_required = true),
            "Calendar permission is required",
            MenuAction::GrantCalendarPermission,
        ),
        (health(|h| h.last_error = Some("x".into())), "Calendar refresh failed", MenuAction::RefreshSources),
        (ProviderHealth::success(now()), "No upcoming meetings", MenuAction::RefreshSources),
    ];
    for (health, message, action) in cases {
        let items = menu_with(&[], None, &settings(), &health);
        let message_row = find(&items, message).unwrap_or_else(|| panic!("missing {message}"));
        assert!(message_row.style.bold && !message_row.enabled);
        assert!(find_action(&items, &action).is_some(), "missing {action:?}");
    }
}

#[test]
fn control_without_calendars_offers_preferences() {
    let items = menu(&[], None, &Settings::default());
    assert!(find(&items, "No calendars selected").is_some());
    let select = find(&items, "Select Calendars in Preferences").unwrap();
    assert_eq!(select.action, Some(MenuAction::OpenPreferences));
    // No date sections without calendars.
    assert!(find(&items, "Nothing for today").is_none());
}

#[test]
fn control_stale_replaces_no_upcoming_message() {
    let stale = ProviderHealth::failure(&ProviderHealth::success(at(-5)), now(), "offline".into(), false, false);
    let items = menu_with(&[], None, &settings(), &stale);
    let message = find(&items, "Calendar refresh failed — showing last known data").unwrap();
    assert!(!message.style.bold);
    assert!(find(&items, "No upcoming meetings").is_none());
    assert!(find_action(&items, &MenuAction::RefreshSources).is_some());

    // ...but "no calendars selected" still takes precedence.
    let items = menu_with(&[], None, &Settings::default(), &stale);
    assert!(find(&items, "No calendars selected").is_some());
}

#[test]
fn control_keeps_cached_event_alongside_warning() {
    let next = with_link(event("cached", 5, 30));
    let auth = health(|h| {
        h.is_stale = true;
        h.auth_required = true;
    });
    let items = menu_with(std::slice::from_ref(&next), Some(&next), &settings(), &auth);
    assert!(summary(&items).is_some());
    assert!(find(&items, "Google Calendar needs to be reconnected").is_some());
    assert!(find_action(&items, &MenuAction::ReconnectProvider).is_some());
}

#[test]
fn summary_carries_join_and_actions_for_event_with_link() {
    let mut next = with_link(event("joinable", 5, 30));
    next.calendar_open_url = Some("https://calendar.google.com/event?eid=abc".into());
    let settings = Settings { show_timeline_in_menu: false, ..settings() };
    let items = menu(std::slice::from_ref(&next), Some(&next), &settings);

    let card = summary(&items).unwrap();
    assert_eq!(card.join, Some(MenuAction::JoinEvent { event_id: "joinable".into() }));
    assert_eq!(card.section_title, "Next meeting");
    assert_eq!(items.iter().position(|i| matches!(i, MenuItem::Summary(_))), Some(0));

    let actions = submenu(&items, "More actions");
    assert!(find(&items, "More actions").unwrap().style.secondary);
    let id = "joinable".to_string();
    assert!(find_action(actions, &MenuAction::CopyMeetingLink { event_id: id.clone() }).is_some());
    assert!(find_action(actions, &MenuAction::DismissEvent { event_id: id.clone() }).is_some());
    assert!(find_action(actions, &MenuAction::EmailAttendees { event_id: id }).is_some());
    let open = find(actions, "Open in Calendar App").unwrap();
    assert_eq!(open.action, Some(MenuAction::OpenUrl("https://calendar.google.com/event?eid=abc".into())));
}

#[test]
fn summary_without_link_hides_join_and_link_actions() {
    let next = event("no-link", 5, 30);
    let items = menu(std::slice::from_ref(&next), Some(&next), &settings());
    assert_eq!(summary(&items).unwrap().join, None);
    let actions = submenu(&items, "More actions");
    assert!(find(actions, "Copy meeting link").is_none());
    assert!(find(actions, "Open in Calendar App").is_none());
    assert!(find(actions, "Dismiss meeting").is_some());
}

#[test]
fn summary_deduplicates_metadata() {
    let mut next = with_link(event("metadata", 5, 30));
    let same = "same@example.com";
    next.calendar = Calendar {
        id: "dup".into(),
        title: same.into(),
        source: same.into(),
        email: Some(same.into()),
        color: Rgb::default(),
    };
    next.organizer = Some(Organizer::new(Some(same.to_uppercase()), Some(same.into())));
    let items = menu(std::slice::from_ref(&next), Some(&next), &settings());
    let card = summary(&items).unwrap();
    assert_eq!(card.metadata, ["12:05 – 12:30", "Other", same]);
    assert_eq!(card.metadata_text(), "12:05 – 12:30 • Other • same@example.com");
}

#[test]
fn summary_account_skips_unknown_source() {
    let mut next = event("account", 5, 30);
    next.calendar.source = "unknown".into();
    next.organizer = Some(Organizer::new(Some("host@example.com".into()), None));
    let items = menu(std::slice::from_ref(&next), Some(&next), &settings());
    assert_eq!(summary(&items).unwrap().metadata, ["12:05 – 12:30", "host@example.com", "Work"]);
}

#[test]
fn summary_countdown_and_current_meeting() {
    let upcoming = event("up", 25, 55);
    let items = menu(std::slice::from_ref(&upcoming), Some(&upcoming), &settings());
    let card = summary(&items).unwrap();
    assert_eq!(card.countdown.as_deref(), Some("in 25m"));
    assert_eq!(card.section_title_text(), "Next meeting • in 25m");

    let running = event("run", -5, 20);
    let items = menu(std::slice::from_ref(&running), Some(&running), &settings());
    let card = summary(&items).unwrap();
    assert_eq!(card.countdown, None);
    assert_eq!(card.section_title_text(), "Current meeting");

    let mut all_day = event("day", 60, 120);
    all_day.is_all_day = true;
    let items = menu(std::slice::from_ref(&all_day), Some(&all_day), &settings());
    let card = summary(&items).unwrap();
    assert_eq!(card.countdown, None);
    assert_eq!(card.metadata[0], "All day");
}

#[test]
fn summary_keeps_title_when_status_bar_title_is_generic() {
    let next = event("privacy", 5, 30);
    let settings = Settings { event_title_format: EventTitleFormat::Generic, ..settings() };
    let items = menu(std::slice::from_ref(&next), Some(&next), &settings);
    assert_eq!(summary(&items).unwrap().event_title, "Event privacy");
}

// Timeline -----------------------------------------------------------------------

#[test]
fn timeline_needs_preference_and_todays_events() {
    let today = event("today", 5, 30);
    let tomorrow = event("tomorrow", 24 * 60 + 5, 24 * 60 + 30);

    assert!(timeline(&menu(std::slice::from_ref(&today), None, &settings())).is_some());
    assert!(timeline(&menu(std::slice::from_ref(&tomorrow), None, &settings())).is_none());
    let disabled = Settings { show_timeline_in_menu: false, ..settings() };
    assert!(timeline(&menu(std::slice::from_ref(&today), None, &disabled)).is_none());
}

#[test]
fn timeline_precedes_summary_and_highlights_next_event() {
    let next = with_link(event("timeline-next", 5, 30));
    let other = event("other", 60, 90);
    let events = [next.clone(), other];
    let items = menu(&events, Some(&next), &settings());

    assert!(matches!(items[0], MenuItem::Timeline(_)));
    assert!(matches!(items[1], MenuItem::Summary(_)));
    let timeline = timeline(&items).unwrap();
    let segment = |id: &str| timeline.segments.iter().find(|s| s.event_id == id).unwrap();
    assert!(segment("timeline-next").highlighted);
    assert_eq!(segment("timeline-next").title, "Event timeline-next");
    assert!(!segment("other").highlighted);
}

#[test]
fn timeline_skips_hidden_events() {
    let mut declined = event("declined", 5, 30);
    declined.participation = AttendeeStatus::Declined;
    let shown = event("shown", 60, 90);
    let settings = Settings { declined_events_appearance: DeclinedEventsAppearance::Hide, ..settings() };
    let items = menu(&[declined, shown], None, &settings);
    let ids: Vec<_> = timeline(&items).unwrap().segments.iter().map(|s| s.event_id.as_str()).collect();
    assert_eq!(ids, ["shown"]);
}

#[test]
fn timeline_clips_events_to_the_day() {
    // 22:00; the window is 19:00-04:00, so midnight sits 5/9 of the way along.
    let late_now = Utc.with_ymd_and_hms(2025, 1, 15, 22, 0, 0).unwrap();
    let mut late = event("late", 0, 0);
    late.start = late_now + Duration::hours(1);
    late.end = late_now + Duration::hours(4);
    let events = [late];
    let (settings, health) = (settings(), ProviderHealth::success(late_now));
    let input = MenuInput {
        events: &events,
        next_event: None,
        settings: &settings,
        health: &health,
        provider: Provider::AppleCalendar,
        now: late_now,
        fantastical_installed: false,
        activity: Default::default(),
        granola_installed: false,
    };
    let items = build(&input, &tz());
    let segment = &timeline(&items).unwrap().segments[0];
    assert!((segment.start - 4.0 / 9.0).abs() < 1e-9);
    assert!((segment.end - 5.0 / 9.0).abs() < 1e-9);
}

// Timeline layout (TimelineLogicTests) --------------------------------------------

fn span(start: i64, end: i64) -> Span {
    Span {
        event_id: format!("{start}-{end}"),
        title: String::new(),
        color: Rgb::default(),
        highlighted: false,
        start: at(start),
        end: at(end),
    }
}

fn layout(spans: Vec<Span>) -> DayTimeline {
    DayTimeline::new(spans, now(), &tz(), TimeFormat::Military)
}

#[test]
fn row_packing_without_overlap_uses_one_row() {
    let t = layout(vec![span(0, 10), span(20, 30)]);
    assert_eq!(t.rows, 1);
    assert!(t.segments.iter().all(|s| s.row == 0));
}

#[test]
fn row_packing_with_overlap_spreads_across_rows() {
    let t = layout(vec![span(0, 50), span(30, 60), span(70, 90)]);
    assert_eq!(t.rows, 2);
    assert_eq!(t.segments.iter().map(|s| s.row).collect::<Vec<_>>(), [0, 1, 0]);
}

#[test]
fn row_packing_drops_segments_outside_the_window() {
    let t = layout(vec![span(-4 * 60, -3 * 60), span(6 * 60, 7 * 60), span(0, 10)]);
    assert_eq!(t.segments.len(), 1);
    assert_eq!(t.rows, 1);
    assert_eq!(layout(Vec::new()).rows, 0);
}

#[test]
fn positions_are_fractions_of_the_window_and_clamped() {
    // The window is 09:00-18:00: "now" sits a third in, 13:30 in the middle.
    let t = layout(vec![span(-3 * 60, 6 * 60), span(-10 * 60, 90), span(90, 24 * 60)]);
    assert!((t.now - 1.0 / 3.0).abs() < 1e-9);
    assert_eq!((t.segments[0].start, t.segments[0].end), (0.0, 1.0));
    assert_eq!(t.segments[1].start, 0.0);
    assert!((t.segments[1].end - 0.5).abs() < 1e-9);
    assert!((t.segments[2].start - 0.5).abs() < 1e-9);
    assert_eq!(t.segments[2].end, 1.0);
}

#[test]
fn hour_ticks_are_hourly_and_cover_the_window() {
    let t = layout(Vec::new());
    let labels: Vec<_> = t.ticks.iter().map(|t| t.label.as_str()).collect();
    assert_eq!(labels, ["09", "10", "11", "12", "13", "14", "15", "16", "17", "18"]);
    assert_eq!(t.ticks[0].position, 0.0);
    assert_eq!(t.ticks[9].position, 1.0);
    let step = t.ticks[1].position - t.ticks[0].position;
    assert!(t.ticks.windows(2).all(|w| (w[1].position - w[0].position - step).abs() < 1e-9));
}

#[test]
fn hour_ticks_follow_local_hours_and_time_format() {
    // India (+05:30): local hours fall on the half hour in UTC.
    let india = FixedOffset::east_opt(5 * 3600 + 1800).unwrap();
    let t = DayTimeline::new(Vec::new(), at(15), &india, TimeFormat::AmPm);
    let labels: Vec<_> = t.ticks.iter().map(|t| t.label.as_str()).collect();
    assert_eq!(labels.first(), Some(&"3 PM"));
    assert_eq!(labels.last(), Some(&"11 PM"));
    assert!(t.ticks[0].position > 0.0 && t.ticks[0].position < 0.12);
}

// Date sections ------------------------------------------------------------------

#[test]
fn date_section_has_header_and_sorted_events() {
    let e1 = event("1", 60, 90);
    let e2 = event("2", 120, 150);
    let items = menu(&[e2, e1], None, &settings());
    let all = titles(&items);
    let header = all.iter().position(|t| t == "Today (Wed, 15 Jan)").expect("header");
    assert_eq!(all[header + 1], "13:00–13:30\tEvent 1");
    assert_eq!(all[header + 2], "14:00–14:30\tEvent 2");
    let header_row = find(&items, "Today (Wed, 15 Jan)").unwrap();
    assert!(header_row.style.section_header && !header_row.enabled);
}

#[test]
fn empty_day_says_nothing_for_today() {
    let items = menu(&[], None, &settings());
    let nothing = find(&items, "Nothing for today").unwrap();
    assert!(!nothing.enabled);
    assert_eq!(nothing.style, Style::default());
}

#[test]
fn empty_today_is_subdued_when_tomorrow_has_events() {
    let tomorrow = event("t", 24 * 60, 24 * 60 + 30);
    let items = menu(&[tomorrow], None, &settings());
    let nothing = find(&items, "Nothing for today").unwrap();
    assert!(nothing.style.inactive && nothing.style.secondary);
}

#[test]
fn today_and_tomorrow_period_adds_second_section() {
    let settings = Settings { show_events_for_period: ShowEventsForPeriod::TodayAndTomorrow, ..settings() };
    let tomorrow = event("t", 24 * 60, 24 * 60 + 30);
    let items = menu(&[tomorrow], None, &settings);
    let all = titles(&items);
    assert!(all.contains(&"Nothing for today".to_string()));
    let header = all.iter().position(|t| t == "Tomorrow (Thu, 16 Jan)").expect("tomorrow header");
    assert_eq!(all[header + 1], "12:00–12:30\tEvent t");
}

// Event rows ---------------------------------------------------------------------

#[test]
fn time_column_variants() {
    let plain = event("a", 60, 90);
    assert_eq!(event_row(&plain, &settings()).unwrap().plain_title(), "13:00–13:30\tEvent a");

    let no_end = Settings { show_event_end_time: false, ..settings() };
    assert_eq!(event_row(&plain, &no_end).unwrap().plain_title(), "13:00\tEvent a");

    let am_pm = Settings { time_format: TimeFormat::AmPm, ..settings() };
    assert_eq!(event_row(&plain, &am_pm).unwrap().plain_title(), "1:00 PM–1:30 PM\tEvent a");

    let mut all_day = event("d", 60, 24 * 60);
    all_day.is_all_day = true;
    let row = event_row(&all_day, &settings()).unwrap();
    assert_eq!(row.time, Some(TimeColumn { start: "All day".into(), end: None }));
    assert_eq!(row.plain_title(), "All day\tEvent d");
}

#[test]
fn long_titles_shorten_and_dismissed_ones_are_marked() {
    let mut long = event("long", 60, 90);
    long.title = "A very long meeting title indeed".into();
    let short = Settings { menu_event_title_length: 10, ..settings() };
    assert_eq!(event_row(&long, &short).unwrap().title, "A very lon...");
    assert_eq!(event_row(&long, &short).unwrap().tooltip.as_deref(), Some("A very long meeting title indeed"));

    let full = Settings { shorten_event_title: false, ..short.clone() };
    assert_eq!(event_row(&long, &full).unwrap().title, "A very long meeting title indeed");

    let dismissed = Settings {
        dismissed_events: vec![crate::model::ProcessedEvent::of(&long)],
        shorten_event_title: false,
        ..settings()
    };
    assert_eq!(event_row(&long, &dismissed).unwrap().title, "[dismissed] A very long meeting title indeed");
}

#[test]
fn event_rows_join_by_id_and_have_tooltip_without_details() {
    let e = event("click", 60, 90);
    let row = event_row(&e, &settings()).unwrap();
    assert_eq!(row.action, Some(MenuAction::JoinEvent { event_id: "click".into() }));
    assert!(row.enabled && row.submenu.is_none());
    assert_eq!(row.tooltip.as_deref(), Some("Event click"));
}

#[test]
fn declined_event_hidden_or_struck_through() {
    let mut e = event("D", 10, 20);
    e.participation = AttendeeStatus::Declined;
    let hide = Settings { declined_events_appearance: DeclinedEventsAppearance::Hide, ..settings() };
    assert!(event_row(&e, &hide).is_none());

    let strike = event_row(&e, &settings()).unwrap();
    assert!(strike.style.strikethrough && !strike.style.inactive);
    let inactive = Settings { declined_events_appearance: DeclinedEventsAppearance::ShowInactive, ..settings() };
    let grey = event_row(&e, &inactive).unwrap();
    assert!(grey.style.inactive && !grey.style.strikethrough);

    let mut canceled = event("C", 10, 20);
    canceled.status = EventStatus::Canceled;
    assert!(event_row(&canceled, &hide).is_none());
    assert!(event_row(&canceled, &settings()).unwrap().style.strikethrough);
}

#[test]
fn hidden_past_and_personal_events() {
    let past = event("past", -60, -30);
    let hide_past = Settings { past_events_appearance: PastEventsAppearance::Hide, ..settings() };
    assert!(event_row(&past, &hide_past).is_none());

    let personal = event("me", 10, 20);
    let hide_personal = Settings { personal_events_appearance: PastEventsAppearance::Hide, ..settings() };
    assert!(event_row(&personal, &hide_personal).is_none());
    let mut with_guest = personal.clone();
    with_guest.attendees = vec![attendee("Alice", AttendeeStatus::Accepted, false)];
    assert!(event_row(&with_guest, &hide_personal).is_some());

    let inactive = Settings { personal_events_appearance: PastEventsAppearance::ShowInactive, ..settings() };
    assert!(event_row(&personal, &inactive).unwrap().style.inactive);
}

#[test]
fn participation_appearance_styles() {
    let mut pending = event("P", 10, 20);
    pending.participation = AttendeeStatus::Pending;
    let underlined = Settings { show_pending_events: ParticipationAppearance::ShowUnderlined, ..settings() };
    assert!(event_row(&pending, &underlined).unwrap().style.underline);
    let inactive = Settings { show_pending_events: ParticipationAppearance::ShowInactive, ..settings() };
    assert!(event_row(&pending, &inactive).unwrap().style.inactive);
    assert_eq!(event_row(&pending, &settings()).unwrap().style, Style::default());

    let mut tentative = event("T", 10, 20);
    tentative.participation = AttendeeStatus::Tentative;
    // The pending setting does not affect tentative events.
    assert_eq!(event_row(&tentative, &underlined).unwrap().style, Style::default());
    let tentative_underlined =
        Settings { show_tentative_events: ParticipationAppearance::ShowUnderlined, ..settings() };
    assert!(event_row(&tentative, &tentative_underlined).unwrap().style.underline);
}

#[test]
fn non_all_day_without_link_can_be_inactive() {
    let settings =
        Settings { non_all_day_events: NonAllDayEventsAppearance::ShowInactiveWithoutMeetingLink, ..settings() };
    assert!(event_row(&event("n", 10, 20), &settings).unwrap().style.inactive);
    assert!(!event_row(&with_link(event("l", 10, 20)), &settings).unwrap().style.inactive);
    let mut all_day = event("d", 10, 20);
    all_day.is_all_day = true;
    assert!(!event_row(&all_day, &settings).unwrap().style.inactive);
}

#[test]
fn running_event_is_bold_with_marker() {
    let running = event("RUN", -5, 15);
    let row = event_row(&running, &settings()).unwrap();
    assert!(row.style.bold && row.running_marker);

    // Declined events keep running but are not emphasised.
    let mut declined = event("RUN-D", -5, 15);
    declined.participation = AttendeeStatus::Declined;
    let row = event_row(&declined, &settings()).unwrap();
    assert!(!row.style.bold && !row.running_marker);

    // Quirk kept from Swift: underlined tentative events switch off bold.
    let tentative = Settings { show_tentative_events: ParticipationAppearance::ShowUnderlined, ..settings() };
    let row = event_row(&running, &tentative).unwrap();
    assert!(!row.style.bold && row.running_marker);
}

#[test]
fn upcoming_event_has_no_running_emphasis() {
    let row = event_row(&event("UP", 10, 20), &settings()).unwrap();
    assert!(!row.style.bold && !row.running_marker && !row.style.inactive && !row.icon_dimmed);
}

#[test]
fn past_event_is_dimmed_by_default() {
    let past = event("PAST", -20, -10);
    let row = event_row(&past, &settings()).unwrap();
    assert!(row.style.inactive && row.icon_dimmed && !row.style.bold);

    let active = Settings { past_events_appearance: PastEventsAppearance::ShowActive, ..settings() };
    let row = event_row(&past, &active).unwrap();
    assert!(!row.style.inactive && !row.icon_dimmed);
}

#[test]
fn event_icon_follows_the_two_preferences() {
    let color = Rgb(10, 20, 30);
    let plain = event("plain", 10, 20);
    let linked = with_link(event("linked", 10, 20));
    let service = Some(MeetingService::Other);
    let icon = |e: &Event, service_icon: bool, calendar_color: bool| {
        let s = Settings {
            show_meeting_service_icon: service_icon,
            show_event_calendar_color: calendar_color,
            ..settings()
        };
        event_row(e, &s).unwrap().icon
    };

    assert_eq!(icon(&plain, true, true), Some(Icon::Dot(color)));
    assert_eq!(icon(&linked, true, true), Some(Icon::Service { service, badge: Some(color) }));
    assert_eq!(icon(&plain, true, false), Some(Icon::Service { service: None, badge: None }));
    assert_eq!(icon(&linked, true, false), Some(Icon::Service { service, badge: None }));
    assert_eq!(icon(&linked, false, true), Some(Icon::Dot(color)));
    assert_eq!(icon(&linked, false, false), None);
}

// Details submenu ------------------------------------------------------------------

#[test]
fn details_submenu_has_title_view_and_status() {
    let mut e = event("DET", 10, 20);
    e.attendees = vec![attendee("Alice", AttendeeStatus::Accepted, false)];
    let items = details(&e, &settings());
    assert_eq!(items[0], MenuItem::Text { text: "Event DET".into(), heading: true });
    assert!(find(&items, "Status:  👍 Accepted").is_some());
}

#[test]
fn details_preserve_established_fields_and_actions() {
    let mut e = with_link(event("FULL", 10, 40));
    e.notes = Some("Agenda and decisions".into());
    e.location = Some("Conference Room 5".into());
    e.organizer = Some(Organizer::new(Some("host@example.com".into()), Some("Meeting Host".into())));
    e.attendees = vec![attendee("Guest", AttendeeStatus::Accepted, false)];
    e.calendar_open_url = Some("ical://ekevent/FULL".into());
    let mut settings = settings();
    settings.selected_calendar_ids.insert(Provider::AppleCalendar, vec!["a".into(), "b".into()]);
    let items = details(&e, &settings);

    assert!(find(&items, "Status:  👍 Accepted").is_some());
    assert!(find(&items, "12:10 - 12:40 (30 minutes)").is_some());
    assert!(find(&items, "Calendar: Work").is_some());
    assert!(find(&items, "Location:").is_some());
    assert!(items.contains(&MenuItem::Text { text: "Conference Room 5".into(), heading: false }));
    assert!(find(&items, "Organizer: Meeting Host").is_some());
    assert!(find(&items, "Notes:").is_some());
    assert!(items.contains(&MenuItem::Text { text: "Agenda and decisions".into(), heading: false }));
    assert!(find(&items, "Attendees (1)").is_some());
    let id = "FULL".to_string();
    assert!(find_action(&items, &MenuAction::CopyMeetingLink { event_id: id.clone() }).is_some());
    assert!(find_action(&items, &MenuAction::DismissEvent { event_id: id.clone() }).is_some());
    assert!(find_action(&items, &MenuAction::EmailAttendees { event_id: id }).is_some());
    assert!(find_action(&items, &MenuAction::OpenUrl("ical://ekevent/FULL".into())).is_some());
}

#[test]
fn details_omit_empty_sections() {
    // Single calendar, no location/organizer/notes/attendees, all-day.
    let mut e = event("MIN", 10, 20);
    e.is_all_day = true;
    e.location = Some(String::new());
    e.notes = Some(String::new());
    let items = details(&e, &settings());
    for missing in ["Location:", "Notes:", "Organizer: ", "Calendar: Work"] {
        assert!(rows(&items).iter().all(|r| !r.title.starts_with(missing)), "unexpected {missing}");
    }
    assert!(rows(&items).iter().all(|r| !r.title.contains("minutes") && !r.title.starts_with("Attendees")));
}

#[test]
fn details_status_for_unusual_responses() {
    let status = |participation, event_status| {
        let mut e = event("S", 10, 20);
        e.participation = participation;
        e.status = event_status;
        titles(&details(&e, &settings())).into_iter().find(|t| t.starts_with("Status:")).unwrap()
    };
    assert_eq!(status(AttendeeStatus::Unknown, EventStatus::None), "Status:  ❔ Unknown");
    assert_eq!(status(AttendeeStatus::Pending, EventStatus::None), "Status:  ⏳ Pending");
    assert_eq!(status(AttendeeStatus::Tentative, EventStatus::None), "Status:  ☝️ Tentative");
    assert_eq!(status(AttendeeStatus::Declined, EventStatus::None), "Status:  👎 Declined");
    assert_eq!(status(AttendeeStatus::Delegated, EventStatus::Confirmed), "Status:  ❔ (confirmed)");
}

#[test]
fn details_offer_undismiss_for_dismissed_event() {
    let e = with_link(event("DISMISSED", 10, 20));
    let settings = Settings { dismissed_events: vec![crate::model::ProcessedEvent::of(&e)], ..settings() };
    let items = details(&e, &settings);
    let id = "DISMISSED".to_string();
    assert!(find_action(&items, &MenuAction::UndismissEvent { event_id: id.clone() }).is_some());
    assert!(find_action(&items, &MenuAction::DismissEvent { event_id: id }).is_none());
}

#[test]
fn details_offer_fantastical_when_installed() {
    let e = event("FANTASTICAL", 10, 20);
    let settings = Settings { show_event_details: true, ..settings() };
    let events = [e.clone()];
    let mut input = MenuInput {
        events: &events,
        next_event: None,
        settings: &settings,
        health: &ProviderHealth::success(now()),
        provider: Provider::AppleCalendar,
        now: now(),
        fantastical_installed: true,
        activity: Default::default(),
        granola_installed: false,
    };
    let items = build(&input, &tz());
    let row = rows(&items).into_iter().find(|r| r.submenu.is_some() && r.time.is_some()).unwrap();
    let action = MenuAction::OpenInFantastical { event_id: "FANTASTICAL".into() };
    assert!(find_action(row.submenu.as_ref().unwrap(), &action).is_some());

    input.fantastical_installed = false;
    let items = build(&input, &tz());
    let row = rows(&items).into_iter().find(|r| r.submenu.is_some() && r.time.is_some()).unwrap();
    assert!(find_action(row.submenu.as_ref().unwrap(), &action).is_none());
}

#[test]
fn details_attendees_show_role_status_and_declined_style() {
    let mut e = event("ATT", 10, 20);
    let mut me = attendee("Me", AttendeeStatus::Accepted, false);
    me.is_current_user = true;
    e.attendees = vec![
        attendee("Pending", AttendeeStatus::Pending, false),
        attendee("Declined", AttendeeStatus::Declined, true),
        me,
        attendee("Tentative", AttendeeStatus::Tentative, false),
    ];
    let items = details(&e, &settings());
    let attendee_rows: Vec<_> = rows(&items).into_iter().filter(|r| r.title.starts_with("- ")).collect();
    // Sorted by response: pending, accepted, declined, tentative.
    let all: Vec<_> = attendee_rows.iter().map(|r| r.title.as_str()).collect();
    assert_eq!(all, ["- Pending  [?]", "- Me (you) ", "- Declined* ", "- Tentative  [tentative]"]);
    let declined = attendee_rows.iter().find(|r| r.title.contains("Declined*")).unwrap();
    assert!(declined.style.strikethrough);
    assert!(attendee_rows.iter().filter(|r| r.style.strikethrough).count() == 1);
}

// Join section -------------------------------------------------------------------

#[test]
fn join_section_titles_depend_on_whether_the_event_started() {
    let current = event("c", -1, 10);
    let upcoming = event("n", 5, 30);
    let items = menu(std::slice::from_ref(&current), Some(&current), &settings());
    assert_eq!(find(&items, "Join current event meeting").unwrap().action, Some(MenuAction::JoinNextMeeting));
    assert!(find(&items, "Join next event meeting").is_none());
    assert!(find(submenu(&items, "Quick Actions"), "Dismiss current meeting").is_some());

    let items = menu(std::slice::from_ref(&upcoming), Some(&upcoming), &settings());
    assert!(find(&items, "Join next event meeting").is_some());
    assert!(find(submenu(&items, "Quick Actions"), "Dismiss next meeting").is_some());
}

#[test]
fn join_section_without_event_has_create_and_quick_actions() {
    let items = menu(&[], None, &settings());
    let all = titles(&items);
    let create = all.iter().position(|t| t == "Create meeting").unwrap();
    assert_eq!(all[create + 1], "Quick Actions");
    assert_eq!(all[create - 1], "Nothing for today");
    assert_eq!(find(&items, "Create meeting").unwrap().action, Some(MenuAction::CreateMeeting));
    let quick = titles(submenu(&items, "Quick Actions"));
    assert_eq!(quick, ["Open meeting from clipboard", "Hide meeting title", "Refresh sources"]);
}

#[test]
fn join_section_offers_alternate_meeting_links() {
    let mut next = with_link(event("ALT", 5, 30));
    next.alternate_links =
        vec![link("https://us02web.zoom.us/j/12345?pwd=abcdef"), link("https://teams.microsoft.com/l/x")];
    let items = menu(std::slice::from_ref(&next), Some(&next), &settings());

    let alternates = submenu(&items, "Join with other link");
    assert_eq!(titles(alternates), ["Other - us02web.zoom.us", "Other - teams.microsoft.com"]);
    let first = rows(alternates)[0];
    assert_eq!(first.action, Some(MenuAction::JoinWithAlternateLink { event_id: "ALT".into(), index: 0 }));
    assert_eq!(first.tooltip.as_deref(), Some("https://us02web.zoom.us/j/12345?pwd=abcdef"));
    assert_eq!(
        rows(alternates)[1].action,
        Some(MenuAction::JoinWithAlternateLink { event_id: "ALT".into(), index: 1 })
    );
}

#[test]
fn quick_actions_include_dismiss_and_remove_all() {
    let next = event("Q", 1, 15);
    let mut settings = settings();
    settings.dismissed_events = vec![crate::model::ProcessedEvent::of(&event("123", 0, 5))];
    let items = menu(std::slice::from_ref(&next), Some(&next), &settings);
    let quick = submenu(&items, "Quick Actions");
    assert!(find_action(quick, &MenuAction::DismissNextMeeting).is_some());
    assert!(find_action(quick, &MenuAction::RemoveAllDismissals).is_some());

    let items = menu(std::slice::from_ref(&next), Some(&next), &self::settings());
    assert!(find_action(submenu(&items, "Quick Actions"), &MenuAction::RemoveAllDismissals).is_none());
}

#[test]
fn quick_actions_toggle_title_wording_follows_status_bar_format() {
    let toggle = |format| {
        let settings = Settings { event_title_format: format, ..settings() };
        let items = menu(&[], None, &settings);
        let row = rows(submenu(&items, "Quick Actions"))
            .into_iter()
            .find(|r| r.action == Some(MenuAction::ToggleMeetingTitle))
            .map(|r| r.title.clone());
        row
    };
    assert_eq!(toggle(EventTitleFormat::Show).as_deref(), Some("Hide meeting title"));
    assert_eq!(toggle(EventTitleFormat::Generic).as_deref(), Some("Show meeting title"));
    assert_eq!(toggle(EventTitleFormat::Dot), None);
    assert_eq!(toggle(EventTitleFormat::None), None);
}

#[test]
fn recorded_shortcuts_show_as_key_equivalents() {
    let shortcut = |code| Some(Shortcut { key_code: code, modifiers: 256 });
    let mut settings = settings();
    settings.shortcuts.create_meeting = shortcut(1);
    settings.shortcuts.open_clipboard = shortcut(2);
    settings.shortcuts.toggle_meeting_title = shortcut(3);
    let items = menu(&[], None, &settings);
    assert_eq!(find(&items, "Create meeting").unwrap().key, Some(Key::Shortcut(shortcut(1).unwrap())));
    let quick = submenu(&items, "Quick Actions");
    assert_eq!(find(quick, "Open meeting from clipboard").unwrap().key, Some(Key::Shortcut(shortcut(2).unwrap())));
    assert_eq!(find(quick, "Hide meeting title").unwrap().key, Some(Key::Shortcut(shortcut(3).unwrap())));
}

// Preferences and bookmarks --------------------------------------------------------

#[test]
fn preferences_section_has_preferences_and_quit_only() {
    let items = menu(&[], None, &settings());
    let tail: Vec<_> = rows(&items).into_iter().rev().take(2).collect();
    assert_eq!(tail[0].title, "Quit MeetingBar");
    assert_eq!(tail[0].key, Some(Key::Command('q')));
    assert_eq!(tail[0].action, Some(MenuAction::Quit));
    assert_eq!(tail[1].title, "Preferences…");
    assert_eq!(tail[1].key, Some(Key::Command(',')));
    assert_eq!(tail[1].action, Some(MenuAction::OpenPreferences));
    let all = titles(&items);
    assert!(all.iter().all(|t| t != "What's new?" && t != "Rate App"));
}

fn bookmark(name: &str) -> Bookmark {
    Bookmark { name: name.into(), service: "url".into(), url: format!("https://example.com/{name}") }
}

#[test]
fn bookmarks_inline_when_three_or_fewer() {
    let items = bookmarks_section(&[bookmark("Zoom"), bookmark("Meet")]);
    let header = rows(&items)[0];
    assert!(header.style.bold && !header.enabled && header.submenu.is_none());
    assert_eq!(titles(&items), ["Bookmarks", "Zoom", "Meet"]);
    assert_eq!(rows(&items)[1].action, Some(MenuAction::OpenBookmark(bookmark("Zoom"))));
}

#[test]
fn bookmarks_go_to_submenu_when_more_than_three() {
    let all: Vec<_> = (1..=4).map(|i| bookmark(&format!("BM{i}"))).collect();
    let items = bookmarks_section(&all);
    assert_eq!(items.len(), 1);
    let header = rows(&items)[0];
    assert!(header.enabled);
    let sub = header.submenu.as_ref().unwrap();
    assert_eq!(sub.len(), 4);
    assert_eq!(rows(sub)[2].action, Some(MenuAction::OpenBookmark(all[2].clone())));
}

#[test]
fn bookmarks_appear_between_join_and_preferences() {
    let settings = Settings { bookmarks: vec![bookmark("Docs")], ..settings() };
    let all = titles(&menu(&[], None, &settings));
    let pos = |t: &str| all.iter().position(|x| x == t).unwrap();
    assert!(pos("Quick Actions") < pos("Bookmarks") && pos("Bookmarks") < pos("Preferences…"));
}

// Whole menu -----------------------------------------------------------------------

#[test]
fn plain_snapshot() {
    let e1 = event("S1", 30, 60);
    let e2 = event("S2", 120, 135);
    let next = e1.clone();
    let items = menu(&[e1, e2], Some(&next), &settings());
    assert_eq!(
        titles(&items),
        [
            "More actions",
            "Today (Wed, 15 Jan)",
            "12:30–13:00\tEvent S1",
            "14:00–14:15\tEvent S2",
            "Join next event meeting",
            "Create meeting",
            "Quick Actions",
            "Preferences…",
            "Quit MeetingBar",
        ]
    );
    // Separators sit between the sections.
    let separators = items.iter().filter(|i| **i == MenuItem::Separator).count();
    assert_eq!(separators, 3);
}

/// Raycast script commands click these top-level items by exact title.
#[test]
fn raycast_items_are_top_level_with_exact_titles() {
    let top_level = |items: &[MenuItem], title: &str| rows(items).iter().any(|r| r.title == title && r.enabled);

    let upcoming = event("next", 10, 40);
    let items = menu(std::slice::from_ref(&upcoming), Some(&upcoming), &settings());
    assert!(top_level(&items, "Join next event meeting"));
    assert!(!top_level(&items, "Join current event meeting"));
    assert!(top_level(&items, "Create meeting"));

    let running = event("now", -10, 20);
    let items = menu(std::slice::from_ref(&running), Some(&running), &settings());
    assert!(top_level(&items, "Join current event meeting"));
    assert!(!top_level(&items, "Join next event meeting"));
    assert!(top_level(&items, "Create meeting"));

    // Without a next event there is nothing to join, but "Create meeting" is always there,
    // whatever the calendar state.
    for (settings, health) in [
        (settings(), ProviderHealth::success(now())),
        (Settings::default(), ProviderHealth::default()),
        (settings(), health(|h| h.auth_required = true)),
    ] {
        let items = menu_with(&[], None, &settings, &health);
        assert!(top_level(&items, "Create meeting"));
        assert!(!top_level(&items, "Join next event meeting") && !top_level(&items, "Join current event meeting"));
    }
}

// Granola and back-to-back ---------------------------------------------------------

fn input_with<'a>(events: &'a [Event], next: Option<&'a Event>, settings: &'a Settings, health: &'a ProviderHealth, activity: crate::activity::Activity, granola: bool) -> MenuInput<'a> {
    MenuInput {
        events,
        next_event: next,
        settings,
        health,
        provider: Provider::AppleCalendar,
        now: now(),
        fantastical_installed: false,
        activity,
        granola_installed: granola,
    }
}

#[test]
fn granola_row_follows_calls_meetings_and_recording() {
    use crate::activity::{Activity, Call, CallKind};
    let (s, health) = (settings(), ProviderHealth::success(now()));
    let on_now = with_link(event("on", -10, 30));
    let later = with_link(event("later", 60, 90));
    let call = Activity { call: Some(Call { kind: CallKind::Audio, muted: None, scheduled: false }), recording: false };
    let titles_for = |next: Option<&Event>, activity: Activity, granola: bool| {
        let events: Vec<Event> = next.into_iter().cloned().collect();
        titles(&build(&input_with(&events, next, &s, &health, activity, granola), &tz()))
    };
    let has = |t: &[String], title: &str| t.iter().any(|x| x == title);

    assert!(has(&titles_for(Some(&on_now), Activity::default(), true), "Record with Granola"));
    assert!(has(&titles_for(None, call, true), "Record with Granola"));
    assert!(!has(&titles_for(Some(&later), Activity::default(), true), "Record with Granola"));
    assert!(!has(&titles_for(Some(&on_now), call, false), "Record with Granola"));
    let recording = titles_for(None, Activity { recording: true, ..Activity::default() }, true);
    assert!(has(&recording, "Recording in Granola — Open notes") && !has(&recording, "Record with Granola"));
}

#[test]
fn following_menu_shows_the_next_meeting_and_its_gap() {
    let (s, health) = (settings(), ProviderHealth::success(now()));
    let mut shown = event("shown", -10, 30); // minutes
    shown.title = "Weekly sync".into();
    let mut next = with_link(event("next", 33, 63)); // 3 min after `shown` ends
    next.title = "Design review".into();
    let events = [shown.clone(), next.clone()];
    let input = input_with(&events, Some(&shown), &s, &health, Default::default(), false);
    let items = following_menu(&input, Then::AfterEvent { shown: &shown, next: &next }, &tz());
    let t = titles(&items);
    assert_eq!(t[0], "Right after Weekly sync");
    assert!(t[1].ends_with("Design review"), "{t:?}");
    // Counted from a minute early, like the status bar's "in 34m".
    assert_eq!(t[2], "in 34m · starts 3 min after this one ends");
    assert!(find_action(&items, &MenuAction::JoinEvent { event_id: "next".into() }).is_some());
    assert_eq!(t.last().unwrap(), "Join Design review");
}

#[test]
fn following_menu_after_an_unscheduled_call() {
    let (s, health) = (settings(), ProviderHealth::success(now()));
    let mut next = with_link(event("next", 12, 42)); // minutes
    next.title = "Design review".into();
    let events = [next.clone()];
    let input = input_with(&events, Some(&next), &s, &health, Default::default(), false);
    let t = titles(&following_menu(&input, Then::AfterCall { next: &next }, &tz()));
    assert_eq!(t[0], "After this call");
    assert!(t[1].ends_with("Design review"), "{t:?}");
    assert_eq!(t[2], "in 13m");
    assert_eq!(t.last().unwrap(), "Join Design review");
}


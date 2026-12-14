//! Which events are eligible at all (port of `EventFiltering.swift` + adapter).

use regex::Regex;

use crate::model::{AttendeeStatus, Event};
use crate::settings::{AllDayEventsAppearance, DeclinedEventsAppearance, NonAllDayEventsAppearance, ParticipationAppearance, Settings};

/// Drops events the user's settings hide: title filter regexes, all-day /
/// no-link rules, and pending / tentative / declined events set to "hide".
/// Canceled events stay (selection handles them). Order is preserved.
/// Invalid regexes are ignored.
pub fn filter_events(events: Vec<Event>, settings: &Settings) -> Vec<Event> {
    let patterns: Vec<Regex> = settings.filter_event_regexes.iter().filter_map(|p| Regex::new(p).ok()).collect();
    events.into_iter().filter(|event| !is_hidden(event, settings, &patterns)).collect()
}

fn is_hidden(event: &Event, settings: &Settings, patterns: &[Regex]) -> bool {
    let has_link = event.meeting_link.is_some();
    let hidden_by_kind = if event.is_all_day {
        match settings.all_day_events {
            AllDayEventsAppearance::Show => false,
            AllDayEventsAppearance::ShowWithMeetingLinkOnly => !has_link,
            AllDayEventsAppearance::Hide => true,
        }
    } else {
        settings.non_all_day_events == NonAllDayEventsAppearance::HideWithoutMeetingLink && !has_link
    };
    let hidden_by_response = match event.participation {
        AttendeeStatus::Pending => settings.show_pending_events == ParticipationAppearance::Hide,
        AttendeeStatus::Tentative => settings.show_tentative_events == ParticipationAppearance::Hide,
        AttendeeStatus::Declined => settings.declined_events_appearance == DeclinedEventsAppearance::Hide,
        _ => false,
    };
    hidden_by_kind || hidden_by_response || patterns.iter().any(|p| p.is_match(&event.title))
}

/// Collapses events fetched through several calendars into one per id, in
/// first-seen order. The copy that resolved the current user's attendee entry
/// wins, since only it carries the user's real RSVP.
pub fn dedup_by_id(events: Vec<Event>) -> Vec<Event> {
    let resolved = |e: &Event| e.attendees.iter().any(|a| a.is_current_user);
    let mut kept: Vec<Event> = Vec::with_capacity(events.len());
    for event in events {
        match kept.iter_mut().find(|k| k.id == event.id) {
            Some(existing) if resolved(&event) && !resolved(existing) => *existing = event,
            Some(_) => {}
            None => kept.push(event),
        }
    }
    kept
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Attendee, EventStatus};
    use crate::testing::{event_in, with_link};

    fn ev(id: &str) -> Event {
        with_link(event_in(id, 600, 1800))
    }

    fn ids(events: Vec<Event>, settings: &Settings) -> Vec<String> {
        filter_events(events, settings).into_iter().map(|e| e.id).collect()
    }

    fn participating(id: &str, status: AttendeeStatus) -> Event {
        let mut e = ev(id);
        e.participation = status;
        e
    }

    #[test]
    fn keeps_everything_by_default() {
        assert_eq!(ids(vec![ev("past"), ev("future")], &Settings::default()), ["past", "future"]);
    }

    #[test]
    fn hides_declined_when_set_to_hide() {
        let settings = Settings { declined_events_appearance: DeclinedEventsAppearance::Hide, ..Default::default() };
        assert_eq!(ids(vec![participating("declined", AttendeeStatus::Declined), ev("ok")], &settings), ["ok"]);
        // Strikethrough keeps them.
        let kept = ids(vec![participating("declined", AttendeeStatus::Declined)], &Settings::default());
        assert_eq!(kept, ["declined"]);
    }

    #[test]
    fn hides_all_day_events_when_hide() {
        let mut all_day = ev("allDay");
        all_day.is_all_day = true;
        let settings = Settings { all_day_events: AllDayEventsAppearance::Hide, ..Default::default() };
        assert_eq!(ids(vec![all_day, ev("nonAllDay")], &settings), ["nonAllDay"]);
    }

    #[test]
    fn hides_non_all_day_events_without_link() {
        let mut all_day = event_in("allDay", 0, 86_400);
        all_day.is_all_day = true;
        let settings = Settings { non_all_day_events: NonAllDayEventsAppearance::HideWithoutMeetingLink, ..Default::default() };
        assert_eq!(ids(vec![all_day, event_in("nonAllDay", 600, 1800)], &settings), ["allDay"]);
    }

    #[test]
    fn show_inactive_without_link_still_passes_the_filter() {
        let settings = Settings { non_all_day_events: NonAllDayEventsAppearance::ShowInactiveWithoutMeetingLink, ..Default::default() };
        assert_eq!(ids(vec![event_in("noLink", 600, 1800)], &settings), ["noLink"]);
    }

    #[test]
    fn hides_pending_events_only_when_hide() {
        let pending = || participating("pending", AttendeeStatus::Pending);
        let hide = Settings { show_pending_events: ParticipationAppearance::Hide, ..Default::default() };
        assert_eq!(ids(vec![pending(), ev("confirmed")], &hide), ["confirmed"]);
        let inactive = Settings { show_pending_events: ParticipationAppearance::ShowInactive, ..Default::default() };
        assert_eq!(ids(vec![pending()], &inactive), ["pending"]);
    }

    #[test]
    fn hides_tentative_events_only_when_hide() {
        let tentative = || participating("tentative", AttendeeStatus::Tentative);
        let hide = Settings { show_tentative_events: ParticipationAppearance::Hide, ..Default::default() };
        assert_eq!(ids(vec![tentative(), ev("confirmed")], &hide), ["confirmed"]);
        assert_eq!(ids(vec![tentative()], &Settings::default()), ["tentative"]);
    }

    #[test]
    fn shows_all_day_with_link_only_when_setting_enabled() {
        let all_day = |id: &str, link: bool| {
            let mut e = if link { ev(id) } else { event_in(id, 600, 1800) };
            e.is_all_day = true;
            e
        };
        let settings = Settings { all_day_events: AllDayEventsAppearance::ShowWithMeetingLinkOnly, ..Default::default() };
        let events = vec![all_day("allDayWithLink", true), all_day("allDayWithoutLink", false), ev("nonAllDay")];
        assert_eq!(ids(events, &settings), ["allDayWithLink", "nonAllDay"]);
    }

    #[test]
    fn keeps_canceled_events_because_selection_handles_them() {
        let mut canceled = ev("canceled");
        canceled.status = EventStatus::Canceled;
        assert_eq!(ids(vec![canceled, ev("confirmed")], &Settings::default()), ["canceled", "confirmed"]);
    }

    #[test]
    fn excludes_events_matching_a_regex() {
        let mut first = ev("filterout1");
        first.title = "filterout".into();
        let mut second = ev("filterout2");
        second.title = "filterout".into();
        let settings = Settings { filter_event_regexes: vec!["filterout".into()], ..Default::default() };
        assert_eq!(ids(vec![first, second, ev("other")], &settings), ["other"]);
    }

    #[test]
    fn invalid_regexes_are_ignored() {
        let settings = Settings { filter_event_regexes: vec!["(".into(), "^other$".into()], ..Default::default() };
        assert_eq!(ids(vec![ev("keep"), ev("other")], &settings), ["keep"]);
    }

    fn copy(id: &str, resolved: bool, status: AttendeeStatus) -> Event {
        let mut e = ev(id);
        if resolved {
            e.attendees.push(Attendee::new(Some("me@example.com".into()), None, status, false, true));
            e.participation = status;
        }
        e
    }

    #[test]
    fn dedup_prefers_the_copy_that_resolved_the_current_user() {
        let events = vec![
            copy("a", false, AttendeeStatus::Unknown),
            copy("b", true, AttendeeStatus::Accepted),
            copy("a", true, AttendeeStatus::Declined),
            copy("b", false, AttendeeStatus::Unknown),
        ];
        let deduped = dedup_by_id(events);
        let summary: Vec<_> = deduped.iter().map(|e| (e.id.as_str(), e.participation)).collect();
        assert_eq!(summary, [("a", AttendeeStatus::Declined), ("b", AttendeeStatus::Accepted)]);
    }

    #[test]
    fn dedup_keeps_the_first_copy_when_both_or_neither_resolved() {
        let both = dedup_by_id(vec![copy("a", true, AttendeeStatus::Accepted), copy("a", true, AttendeeStatus::Declined)]);
        assert_eq!(both[0].participation, AttendeeStatus::Accepted);
        let neither = dedup_by_id(vec![copy("a", false, AttendeeStatus::Unknown), copy("a", false, AttendeeStatus::Unknown)]);
        assert_eq!(neither.len(), 1);
    }
}

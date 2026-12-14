//! Picks the current-or-next event (port of `EventSelection.swift` + adapter)
//! and the date range the app fetches.

use chrono::{Duration, TimeZone};

use crate::model::{AttendeeStatus, Event, EventStatus, Instant};
use crate::settings::{NonAllDayEventsAppearance, OngoingEventVisibility, ParticipationAppearance, PastEventsAppearance, Settings, ShowEventsForPeriod};
use crate::timefmt::start_of_day_after;

/// Events that ended within this long of `now` no longer count (refresh grace).
const ENDED_GRACE: Duration = Duration::minutes(1);
/// How long an ongoing event stays selected ("ten minutes after" / "before next").
const HANDOFF: Duration = Duration::minutes(10);

/// Calendar days covered by the show-period setting.
fn period_days(period: ShowEventsForPeriod) -> i64 {
    match period {
        ShowEventsForPeriod::Today => 1,
        ShowEventsForPeriod::TodayAndTomorrow => 2,
    }
}

/// `[start, end)` the app fetches and shows: local midnight today to local
/// midnight after today (or tomorrow). Calendar days, so DST days are 23/25 h.
pub fn fetch_range<Tz: TimeZone>(settings: &Settings, now: Instant, tz: &Tz) -> (Instant, Instant) {
    (start_of_day_after(now, 0, tz), start_of_day_after(now, period_days(settings.show_events_for_period), tz))
}

/// Hidden-from-"next" rule shared by pending and tentative events: unlike
/// the list filter, "show inactive" also skips them here.
fn skipped_as_next(appearance: ParticipationAppearance) -> bool {
    matches!(appearance, ParticipationAppearance::Hide | ParticipationAppearance::ShowInactive)
}

/// The event the status bar shows and "Join" targets, honouring dismissals,
/// the show-period, ongoing-visibility, participation and link settings.
///
/// Ties on start time keep input order; input need not be sorted. An ongoing
/// event hands off to the next one only once that starts within ten minutes.
pub fn next_event<'a, Tz: TimeZone>(events: &'a [Event], settings: &Settings, now: Instant, tz: &Tz) -> Option<&'a Event> {
    let window_start = now + ENDED_GRACE;
    let window_end = fetch_range(settings, now, tz).1;
    let visibility = settings.ongoing_event_visibility;

    let mut candidates: Vec<&Event> = events
        .iter()
        .filter(|e| e.end > window_start && e.start < window_end)
        .filter(|e| can_be_next(e, settings))
        .collect();
    candidates.sort_by_key(|e| e.start); // stable: ties keep source order

    let mut selected: Option<&Event> = None;
    for event in candidates {
        let skip = (visibility == OngoingEventVisibility::HideImmediateAfter && event.start < now)
            || (visibility == OngoingEventVisibility::ShowTenMinAfter && now >= event.start + HANDOFF);
        if skip {
            continue;
        }
        match selected {
            None => selected = Some(event),
            // A future selection is never replaced by a later future event.
            Some(current) if visibility == OngoingEventVisibility::ShowTenMinBeforeNext && current.start <= now && event.start < now + HANDOFF => {
                selected = Some(event);
            }
            Some(_) => break,
        }
    }
    selected
}

/// Whether an event may be "the next meeting" at all, whatever the time:
/// not dismissed, all-day, canceled, declined, hidden by its response, a
/// personal event (when those are hidden) or linkless (when links are required).
fn can_be_next(event: &Event, settings: &Settings) -> bool {
    let include_personal = settings.personal_events_appearance == PastEventsAppearance::ShowActive;
    let link_required = matches!(
        settings.non_all_day_events,
        NonAllDayEventsAppearance::ShowInactiveWithoutMeetingLink | NonAllDayEventsAppearance::HideWithoutMeetingLink
    );
    // A dismissal lapses once the event is edited. Records without a
    // version (all Google dismissals of the Swift app, whose parser
    // never read `updated`) match any version.
    let dismissed = settings
        .dismissed_events
        .iter()
        .any(|d| d.id == event.id && (d.last_modified.is_none() || d.last_modified == event.last_modified));
    let skipped_response = match event.participation {
        AttendeeStatus::Declined => true,
        AttendeeStatus::Pending => skipped_as_next(settings.show_pending_events),
        AttendeeStatus::Tentative => skipped_as_next(settings.show_tentative_events),
        _ => false,
    };
    (include_personal || !event.attendees.is_empty())
        && !dismissed
        && !event.is_all_day
        && !(link_required && event.meeting_link.is_none())
        && event.status != EventStatus::Canceled
        && !skipped_response
}

/// The meeting that follows `shown` back to back — starting at most
/// `settings.back_to_back_minutes` after `shown` ends, or overlapping it —
/// under the same rules as [`next_event`]. Drives the "↳" in the status bar.
pub fn right_after<'a>(shown: &Event, events: &'a [Event], settings: &Settings) -> Option<&'a Event> {
    if settings.back_to_back_minutes == 0 {
        return None;
    }
    let latest_start = shown.end + Duration::minutes(i64::from(settings.back_to_back_minutes));
    events
        .iter()
        .filter(|e| e.id != shown.id && e.start > shown.start && e.start <= latest_start)
        .filter(|e| can_be_next(e, settings))
        .min_by_key(|e| e.start)
}

/// What the status bar's "then" arrow points at.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Then<'a> {
    /// `next` follows the shown meeting back to back ([`right_after`]).
    AfterEvent { shown: &'a Event, next: &'a Event },
    /// You are on a call that is not on the calendar, and `next` — the
    /// meeting the status bar shows — starts within the back-to-back window.
    AfterCall { next: &'a Event },
}

/// The arrow's target, if any. `on_unscheduled_call`: a call is on that is
/// not the shown meeting.
pub fn then_event<'a>(
    shown: Option<&'a Event>,
    events: &'a [Event],
    on_unscheduled_call: bool,
    settings: &Settings,
    now: Instant,
) -> Option<Then<'a>> {
    let shown = shown?;
    let window = Duration::minutes(i64::from(settings.back_to_back_minutes));
    if settings.back_to_back_minutes > 0 && on_unscheduled_call && shown.start > now && shown.start <= now + window {
        return Some(Then::AfterCall { next: shown });
    }
    right_after(shown, events, settings).map(|next| Then::AfterEvent { shown, next })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::ProcessedEvent;
    use crate::testing::{at, event, event_in, now, utc, with_link, Kyiv2026};
    use chrono::FixedOffset;

    fn base() -> Settings {
        Settings { personal_events_appearance: PastEventsAppearance::ShowActive, show_events_for_period: ShowEventsForPeriod::TodayAndTomorrow, ..Default::default() }
    }

    /// A joinable event with attendees (so it survives "no personal events").
    fn ev(id: &str, starts_in: i64) -> Event {
        with_link(event_in(id, starts_in, 3600))
    }

    fn pick(events: &[Event], settings: &Settings) -> Option<String> {
        next_event(events, settings, now(), &utc()).map(|e| e.id.clone())
    }

    fn with(settings: Settings, f: impl FnOnce(&mut Settings)) -> Settings {
        let mut s = settings;
        f(&mut s);
        s
    }

    #[test]
    fn selection_is_invariant_to_provider_arrival_order() {
        let events = vec![ev("later", 1800), ev("soonest", 300), ev("middle", 900)];
        for shift in 0..events.len() {
            let mut rotated = events.clone();
            rotated.rotate_left(shift);
            assert_eq!(pick(&rotated, &base()).as_deref(), Some("soonest"));
            rotated.reverse();
            assert_eq!(pick(&rotated, &base()).as_deref(), Some("soonest"));
        }
    }

    #[test]
    fn equal_start_times_keep_source_order() {
        let (first, second) = (ev("primary", 300), ev("shared", 300));
        assert_eq!(pick(&[first.clone(), second.clone()], &base()).as_deref(), Some("primary"));
        assert_eq!(pick(&[second, first], &base()).as_deref(), Some("shared"));
    }

    #[test]
    fn picks_soonest_future_event() {
        assert_eq!(pick(&[ev("1", 300), ev("2", 100)], &base()).as_deref(), Some("2"));
    }

    #[test]
    fn today_period_excludes_tomorrow() {
        let tomorrow = {
            let start_of_tomorrow = start_of_day_after(now(), 1, &utc());
            with_link(event("TOMORROW", start_of_tomorrow + Duration::hours(1), start_of_tomorrow + Duration::hours(2)))
        };
        let today = with(base(), |s| s.show_events_for_period = ShowEventsForPeriod::Today);
        assert_eq!(pick(std::slice::from_ref(&tomorrow), &today), None);
        assert_eq!(pick(std::slice::from_ref(&tomorrow), &base()).as_deref(), Some("TOMORROW"));
    }

    #[test]
    fn skips_events_ending_inside_the_refresh_grace_window() {
        let almost_ended = with_link(event_in("ALMOST_DONE", -300, 330));
        assert_eq!(pick(&[almost_ended, ev("FUTURE", 300)], &base()).as_deref(), Some("FUTURE"));
    }

    #[test]
    fn skips_personal_events_unless_show_active() {
        let personal = ev("PERSONAL", 100);
        let mut meeting = ev("MEETING", 200);
        meeting.attendees.push(crate::model::Attendee::new(Some("a@b.c".into()), None, AttendeeStatus::Accepted, false, false));
        let events = [personal, meeting];
        let no_personal = with(base(), |s| s.personal_events_appearance = PastEventsAppearance::ShowInactive);
        assert_eq!(pick(&events, &no_personal).as_deref(), Some("MEETING"));
        let hidden = with(base(), |s| s.personal_events_appearance = PastEventsAppearance::Hide);
        assert_eq!(pick(&events, &hidden).as_deref(), Some("MEETING"));
        assert_eq!(pick(&events, &base()).as_deref(), Some("PERSONAL"));
    }

    #[test]
    fn link_requirement_comes_from_non_all_day_setting() {
        let no_link = event_in("A", 50, 3600);
        let events = [no_link, ev("B", 150)];
        assert_eq!(pick(&events, &base()).as_deref(), Some("A"));
        for appearance in [NonAllDayEventsAppearance::ShowInactiveWithoutMeetingLink, NonAllDayEventsAppearance::HideWithoutMeetingLink] {
            let settings = with(base(), |s| s.non_all_day_events = appearance);
            assert_eq!(pick(&events, &settings).as_deref(), Some("B"), "{appearance:?}");
        }
    }

    #[test]
    fn returns_none_if_all_candidates_lack_a_required_link() {
        let settings = with(base(), |s| s.non_all_day_events = NonAllDayEventsAppearance::HideWithoutMeetingLink);
        assert_eq!(pick(&[event_in("X", 100, 3600), event_in("Y", 200, 3600)], &settings), None);
    }

    #[test]
    fn skips_canceled_and_declined_events() {
        let mut canceled = ev("C", 50);
        canceled.status = EventStatus::Canceled;
        let mut declined = ev("D", 60);
        declined.participation = AttendeeStatus::Declined;
        assert_eq!(pick(&[canceled, declined, ev("G", 100)], &base()).as_deref(), Some("G"));
    }

    #[test]
    fn skips_dismissed_event_until_it_is_modified() {
        let modified = at(-60);
        let mut dismissed = ev("DISMISSED", 100);
        dismissed.last_modified = Some(modified);
        let dismissal = |last_modified| ProcessedEvent { id: "DISMISSED".into(), last_modified: Some(last_modified), event_end: at(3700) };

        let settings = with(base(), |s| s.dismissed_events = vec![dismissal(modified)]);
        assert_eq!(pick(&[dismissed.clone(), ev("GOOD", 200)], &settings).as_deref(), Some("GOOD"));

        let stale = with(base(), |s| s.dismissed_events = vec![dismissal(at(-120))]);
        assert_eq!(pick(&[dismissed.clone()], &stale).as_deref(), Some("DISMISSED"));

        let unversioned = ProcessedEvent { id: "DISMISSED".into(), last_modified: None, event_end: at(3700) };
        let legacy = with(base(), |s| s.dismissed_events = vec![unversioned]);
        assert_eq!(pick(&[dismissed, ev("GOOD", 200)], &legacy).as_deref(), Some("GOOD"));
    }

    #[test]
    fn skips_all_day_events() {
        let mut all_day = event_in("ALLDAY", 100, 86_500);
        all_day.is_all_day = true;
        assert_eq!(pick(&[all_day, ev("TIMED", 200)], &base()).as_deref(), Some("TIMED"));
    }

    #[test]
    fn pending_and_tentative_are_skipped_on_hide_or_show_inactive() {
        let respond = |status| {
            let mut e = ev("R", 100);
            e.participation = status;
            e
        };
        for (status, set) in [
            (AttendeeStatus::Pending, (|s: &mut Settings, a| s.show_pending_events = a) as fn(&mut Settings, ParticipationAppearance)),
            (AttendeeStatus::Tentative, |s, a| s.show_tentative_events = a),
        ] {
            for (appearance, skipped) in [
                (ParticipationAppearance::Show, false),
                (ParticipationAppearance::ShowUnderlined, false),
                (ParticipationAppearance::ShowInactive, true),
                (ParticipationAppearance::Hide, true),
            ] {
                let settings = with(base(), |s| set(s, appearance));
                let expected = if skipped { Some("ACCEPTED") } else { Some("R") };
                assert_eq!(pick(&[respond(status), ev("ACCEPTED", 200)], &settings).as_deref(), expected, "{status:?} {appearance:?}");
            }
        }
    }

    fn visibility(v: OngoingEventVisibility) -> Settings {
        with(base(), |s| s.ongoing_event_visibility = v)
    }

    #[test]
    fn hide_immediate_after_skips_started_event() {
        let settings = visibility(OngoingEventVisibility::HideImmediateAfter);
        assert_eq!(pick(&[ev("RUNNING", -60), ev("FUTURE", 300)], &settings).as_deref(), Some("FUTURE"));
    }

    #[test]
    fn show_ten_min_after_hides_event_after_the_ten_minute_mark() {
        let settings = visibility(OngoingEventVisibility::ShowTenMinAfter);
        assert_eq!(pick(&[ev("RUNNING", -300)], &settings).as_deref(), Some("RUNNING"));
        assert_eq!(pick(&[ev("RUNNING", -660), ev("FUTURE", 300)], &settings).as_deref(), Some("FUTURE"));
        // Exactly ten minutes in is already hidden.
        assert_eq!(pick(&[ev("RUNNING", -600)], &settings), None);
    }

    #[test]
    fn ten_min_before_next_switches_only_when_next_is_close() {
        assert_eq!(pick(&[ev("RUNNING", -300), ev("NEXT", 300)], &base()).as_deref(), Some("NEXT"));
        assert_eq!(pick(&[ev("RUNNING", -300), ev("FAR", 700)], &base()).as_deref(), Some("RUNNING"));
        assert_eq!(pick(&[ev("RUNNING", -300)], &base()).as_deref(), Some("RUNNING"));
    }

    #[test]
    fn ten_min_before_next_chooses_soonest_future_meeting() {
        let (soon, later) = (ev("SOON", 120), ev("LATER", 300));
        assert_eq!(pick(&[soon.clone(), later.clone()], &base()).as_deref(), Some("SOON"));
        assert_eq!(pick(&[later, soon], &base()).as_deref(), Some("SOON"));
    }

    #[test]
    fn does_not_advance_beyond_the_first_future_meeting() {
        let (running, soon, later) = (ev("RUNNING", -300), ev("SOON", 120), ev("LATER", 300));
        assert_eq!(pick(&[running.clone(), soon.clone(), later.clone()], &base()).as_deref(), Some("SOON"));
        assert_eq!(pick(&[later, running, soon], &base()).as_deref(), Some("SOON"));
    }

    #[test]
    fn unsorted_future_candidates_cannot_hide_the_nearest_meeting() {
        assert_eq!(pick(&[ev("MIDDLE", 720), ev("FAR", 900), ev("NEAR", 120)], &base()).as_deref(), Some("NEAR"));
    }

    #[test]
    fn overlapping_ongoing_meetings_hand_off_to_the_soonest_upcoming() {
        let events = [ev("LATER", 240), ev("SECOND", -120), ev("NEAR", 120), ev("FIRST", -300)];
        assert_eq!(pick(&events, &base()).as_deref(), Some("NEAR"));
    }

    // ---- fetch_range (CalendarDateRangeTests) ----

    fn range<Tz: TimeZone>(period: ShowEventsForPeriod, now: &str, tz: &Tz) -> (Instant, Instant) {
        let settings = Settings { show_events_for_period: period, ..Default::default() };
        fetch_range(&settings, now.parse().unwrap(), tz)
    }

    fn utc_at(s: &str) -> Instant {
        s.parse().unwrap()
    }

    #[test]
    fn today_uses_the_calendar_day_rather_than_24_hours() {
        let (from, to) = range(ShowEventsForPeriod::Today, "2026-10-18T20:30:00Z", &Kyiv2026); // 23:30 local
        assert_eq!((from, to), (utc_at("2026-10-17T21:00:00Z"), utc_at("2026-10-18T21:00:00Z")));
    }

    #[test]
    fn tomorrow_period_covers_the_spring_dst_transition() {
        let (from, to) = range(ShowEventsForPeriod::TodayAndTomorrow, "2026-03-28T10:00:00Z", &Kyiv2026);
        assert_eq!((from, to), (utc_at("2026-03-27T22:00:00Z"), utc_at("2026-03-29T21:00:00Z")));
        assert_eq!(to - from, Duration::hours(47));
    }

    #[test]
    fn today_covers_the_autumn_dst_transition() {
        let (from, to) = range(ShowEventsForPeriod::Today, "2026-10-25T10:00:00Z", &Kyiv2026);
        assert_eq!((from, to), (utc_at("2026-10-24T21:00:00Z"), utc_at("2026-10-25T22:00:00Z")));
        assert_eq!(to - from, Duration::hours(25));
    }

    #[test]
    fn the_same_instant_uses_the_injected_time_zone() {
        let now = utc_at("2026-10-18T23:30:00Z");
        let kyiv = range(ShowEventsForPeriod::Today, "2026-10-18T23:30:00Z", &Kyiv2026);
        let la = range(ShowEventsForPeriod::Today, "2026-10-18T23:30:00Z", &FixedOffset::west_opt(7 * 3600).unwrap());
        assert_ne!(kyiv.0, la.0);
        assert!(kyiv.0 <= now && now < kyiv.1);
        assert!(la.0 <= now && now < la.1);
    }

    #[test]
    fn midnight_belongs_to_the_next_day() {
        let before = range(ShowEventsForPeriod::Today, "2026-10-18T20:59:59Z", &Kyiv2026);
        let after = range(ShowEventsForPeriod::Today, "2026-10-18T21:00:00Z", &Kyiv2026);
        assert_eq!(before.1, after.0);
    }

    #[test]
    fn right_after_finds_back_to_back_meetings_only() {
        let settings = with(base(), |s| s.back_to_back_minutes = 15);
        let shown = ev("shown", 300); // 5m from now, an hour long
        let after = |gap_minutes: i64, id: &str| ev(id, 300 + 3600 + gap_minutes * 60);
        let pick_after = |events: &[Event]| right_after(&shown, events, &settings).map(|e| e.id.clone());

        assert_eq!(pick_after(&[shown.clone(), after(3, "near")]), Some("near".into()));
        assert_eq!(pick_after(&[shown.clone(), after(15, "edge")]), Some("edge".into()));
        assert_eq!(pick_after(&[shown.clone(), after(16, "far")]), None);
        assert_eq!(pick_after(&[shown.clone(), after(-10, "overlap")]), Some("overlap".into()));
        assert_eq!(pick_after(&[shown.clone(), after(10, "second"), after(2, "first")]), Some("first".into()));
        // Never the shown event itself, nor one that starts before it.
        assert_eq!(pick_after(&[shown.clone(), ev("earlier", 0)]), None);
    }

    #[test]
    fn right_after_uses_the_next_event_rules_and_can_be_off() {
        let shown = ev("shown", 300);
        let mut declined = ev("declined", 300 + 3600);
        declined.participation = AttendeeStatus::Declined;
        let dismissed = ev("dismissed", 300 + 3600);
        let settings = with(base(), |s| {
            s.back_to_back_minutes = 15;
            s.dismissed_events.push(ProcessedEvent { id: "dismissed".into(), last_modified: None, event_end: at(0) });
        });
        assert_eq!(right_after(&shown, &[declined, dismissed.clone()], &settings), None);

        let off = with(base(), |s| s.back_to_back_minutes = 0);
        assert_eq!(right_after(&shown, &[dismissed], &off), None);
    }

    #[test]
    fn then_points_past_an_unscheduled_call_to_a_meeting_starting_soon() {
        let settings = with(base(), |s| s.back_to_back_minutes = 15);
        let soon = ev("soon", 10 * 60);
        let later = ev("later", 40 * 60);
        let pick = |shown: &Event, on_call: bool| match then_event(Some(shown), std::slice::from_ref(shown), on_call, &settings, now()) {
            Some(Then::AfterCall { next }) => Some(next.id.clone()),
            _ => None,
        };
        assert_eq!(pick(&soon, true), Some("soon".into()));
        assert_eq!(pick(&soon, false), None, "no call, nothing to come after");
        assert_eq!(pick(&later, true), None, "outside the window");

        let started = ev("started", -60);
        assert_eq!(pick(&started, true), None, "already on: the call is beside it, not before it");
        let off = with(base(), |s| s.back_to_back_minutes = 0);
        assert_eq!(then_event(Some(&soon), std::slice::from_ref(&soon), true, &off, now()), None);
    }

    #[test]
    fn then_falls_back_to_the_meeting_right_after() {
        let settings = with(base(), |s| s.back_to_back_minutes = 15);
        let shown = ev("shown", 300);
        let next = ev("next", 300 + 3600 + 120);
        let events = [shown.clone(), next.clone()];
        assert_eq!(then_event(Some(&events[0]), &events, false, &settings, now()), Some(Then::AfterEvent { shown: &events[0], next: &events[1] }));
        assert_eq!(then_event(None, &events, true, &settings, now()), None);
    }
}

//! Per-event timed actions: fullscreen notification, auto-join and the
//! start script (port of `EventActionPolicy.swift`).
//!
//! An action fires inside a window before the event starts and is recorded in
//! a processed list, so repeated refreshes do not fire it twice. A record only
//! stops firing while the event's `last_modified` is unchanged.

use chrono::Duration;

use crate::model::{Event, Instant, ProcessedEvent};

/// How far past the start an action may still fire when `allows_recently_started`.
const RECENTLY_STARTED: Duration = Duration::seconds(15);

/// The firing window and link requirement of one action kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ActionConfig {
    /// Upper bound of the window, before the event starts.
    pub action_time: Duration,
    /// The action may still fire in the first 15 seconds after the start
    /// (fullscreen, auto-join); the start script only runs strictly before.
    pub allows_recently_started: bool,
    /// Skip the side effect without a meeting link, but still record the
    /// event so it is not retried (auto-join).
    pub requires_meeting_link: bool,
}

/// Outcome of [`evaluate`]: the processed list to store and whether to act.
///
/// Commit `updated_processed` only if the side effect succeeded or was not
/// required (`!should_fire`); a failed side effect must be retried.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Decision {
    pub updated_processed: Vec<ProcessedEvent>,
    pub should_fire: bool,
}

/// Whether an event gets a fullscreen notification: always with a link,
/// without one only for timed events when the user opted in.
pub fn fullscreen_eligible(has_link: bool, is_all_day: bool, enabled: bool, include_without_link: bool) -> bool {
    enabled && (has_link || (include_without_link && !is_all_day))
}

/// `None` when nothing needs to change: the event is outside the action
/// window, or already processed at its current `last_modified`.
pub fn evaluate(event: &Event, config: &ActionConfig, processed: &[ProcessedEvent], now: Instant) -> Option<Decision> {
    let until_start = event.start - now;
    let lower_bound = if config.allows_recently_started { -RECENTLY_STARTED } else { Duration::zero() };
    let within_window = until_start > lower_bound && until_start <= config.action_time;
    // All-day events have an exclusive end (next midnight): half-open, like `cleanup_expired`.
    let all_day_active = event.is_all_day && event.start <= now && now < event.end;
    if !(within_window || all_day_active) {
        return None;
    }
    let matched = processed.iter().find(|p| p.id == event.id);
    if matched.is_some_and(|p| p.last_modified == event.last_modified) {
        return None;
    }
    let mut updated_processed: Vec<ProcessedEvent> = processed.iter().filter(|p| p.id != event.id).cloned().collect();
    updated_processed.push(ProcessedEvent::of(event));
    Some(Decision { updated_processed, should_fire: !config.requires_meeting_link || event.meeting_link.is_some() })
}

/// Drops records of events that have already ended.
pub fn cleanup_expired(processed: &mut Vec<ProcessedEvent>, now: Instant) {
    processed.retain(|p| p.event_end > now);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{at, event_in, now, with_link};

    const FULLSCREEN_LIKE: ActionConfig = ActionConfig { action_time: Duration::seconds(60), allows_recently_started: true, requires_meeting_link: true };
    const SCRIPT_LIKE: ActionConfig = ActionConfig { action_time: Duration::seconds(60), allows_recently_started: false, requires_meeting_link: true };

    fn starting_in(secs: i64, link: bool) -> Event {
        let mut e = event_in("evt-1", secs, 1800);
        e.last_modified = Some(at(-100_000_000));
        if link { with_link(e) } else { e }
    }

    fn ids(decision: Option<Decision>) -> Option<Vec<String>> {
        decision.map(|d| d.updated_processed.into_iter().map(|p| p.id).collect())
    }

    #[test]
    fn fullscreen_eligibility() {
        assert!(fullscreen_eligible(true, false, true, false));
        assert!(!fullscreen_eligible(false, false, true, false));
        assert!(fullscreen_eligible(false, false, true, true));
        assert!(!fullscreen_eligible(false, true, true, true));
        assert!(!fullscreen_eligible(true, false, false, true));
    }

    #[test]
    fn cleanup_expired_drops_ended_entries() {
        let record = |id: &str, end| ProcessedEvent { id: id.into(), last_modified: None, event_end: end };
        let mut processed = vec![record("ended", at(-1)), record("ending-now", at(0)), record("active", at(60))];
        cleanup_expired(&mut processed, now());
        assert_eq!(processed.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(), ["active"]);
    }

    #[test]
    fn outside_the_window_nothing_happens() {
        assert_eq!(evaluate(&starting_in(120, true), &FULLSCREEN_LIKE, &[], now()), None);
    }

    #[test]
    fn fires_inside_the_window_and_at_its_boundary() {
        let d = evaluate(&starting_in(30, true), &FULLSCREEN_LIKE, &[], now()).unwrap();
        assert!(d.should_fire);
        assert_eq!(d.updated_processed, [ProcessedEvent::of(&starting_in(30, true))]);
        assert!(evaluate(&starting_in(60, true), &FULLSCREEN_LIKE, &[], now()).is_some());
    }

    #[test]
    fn window_is_open_at_the_start_end_and_compares_sub_second_offsets() {
        assert!(evaluate(&starting_in(0, true), &SCRIPT_LIKE, &[], now()).is_none());
        let mut barely_ahead = starting_in(0, true);
        barely_ahead.start = now() + Duration::milliseconds(350);
        assert!(evaluate(&barely_ahead, &SCRIPT_LIKE, &[], now()).is_some());
        assert!(evaluate(&starting_in(-15, true), &FULLSCREEN_LIKE, &[], now()).is_none());
        assert!(evaluate(&starting_in(-14, true), &FULLSCREEN_LIKE, &[], now()).is_some());
    }

    #[test]
    fn recently_started_depends_on_config() {
        assert!(evaluate(&starting_in(-10, true), &FULLSCREEN_LIKE, &[], now()).is_some());
        assert!(evaluate(&starting_in(-10, true), &SCRIPT_LIKE, &[], now()).is_none());
    }

    #[test]
    fn all_day_event_is_active_for_its_half_open_range() {
        let all_day = |start, end| {
            let mut e = with_link(event_in("all-day", start, end - start));
            e.is_all_day = true;
            e
        };
        assert!(evaluate(&all_day(-3600, 3600), &FULLSCREEN_LIKE, &[], now()).is_some());
        // At its exclusive end the event is over.
        assert!(evaluate(&all_day(-86_400, 0), &FULLSCREEN_LIKE, &[], now()).is_none());
    }

    #[test]
    fn already_processed_event_is_skipped() {
        let event = starting_in(30, true);
        assert_eq!(evaluate(&event, &FULLSCREEN_LIKE, &[ProcessedEvent::of(&event)], now()), None);
    }

    #[test]
    fn reschedule_reprocesses_and_replaces_the_record() {
        let event = starting_in(30, true);
        let mut stale = ProcessedEvent::of(&event);
        stale.last_modified = Some(at(-100_003_600));
        let other = ProcessedEvent { id: "other".into(), last_modified: None, event_end: at(900) };
        let d = evaluate(&event, &FULLSCREEN_LIKE, &[stale, other.clone()], now()).unwrap();
        assert_eq!(d.updated_processed, [other, ProcessedEvent::of(&event)]);
    }

    #[test]
    fn missing_link_records_without_firing() {
        for config in [FULLSCREEN_LIKE, SCRIPT_LIKE] {
            let d = evaluate(&starting_in(30, false), &config, &[], now()).unwrap();
            assert!(!d.should_fire);
            assert_eq!(ids(Some(d)), Some(vec!["evt-1".to_string()]));
        }
    }

    #[test]
    fn link_not_required_fires_without_link() {
        let config = ActionConfig { requires_meeting_link: false, ..SCRIPT_LIKE };
        assert!(evaluate(&starting_in(30, false), &config, &[], now()).unwrap().should_fire);
    }
}

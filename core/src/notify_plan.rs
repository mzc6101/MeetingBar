//! Deterministic notification / timed-action plans
//! (port of `NotificationPlanner.swift`, the runner's bookkeeping and the pure
//! parts of `NotificationScheduler.swift` / `SnoozeService.swift`).
//!
//! The app reconciles [`plan`] against the OS idempotently: a pending request
//! with the same `id` is the same request; its content is [`notification_title`]
//! plus [`notification_body`], so replace it when that changes. In-app actions
//! (fullscreen, auto-join, start script) run through [`run_due_actions`] on each
//! refresh and through [`run_action`] when a planned timer fires.

use chrono::Duration;

use crate::actions::{self, ActionConfig};
use crate::model::{Event, EventStatus, Instant, ProcessedEvent, AttendeeStatus};
use crate::presentation::{hides_meeting_title, GENERIC_TITLE};
use crate::settings::{SecondsBefore, Settings};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NotificationKind {
    EventStart,
    EventEnd,
    Fullscreen,
    AutoJoin,
    ScriptOnStart,
}

impl NotificationKind {
    /// Kinds the app performs itself instead of posting a system notification.
    pub const IN_APP_ACTIONS: [NotificationKind; 3] = [Self::Fullscreen, Self::AutoJoin, Self::ScriptOnStart];

    pub fn is_in_app_action(self) -> bool {
        Self::IN_APP_ACTIONS.contains(&self)
    }

    /// The Swift raw value, part of every plan id.
    fn name(self) -> &'static str {
        match self {
            Self::EventStart => "eventStart",
            Self::EventEnd => "eventEnd",
            Self::Fullscreen => "fullscreen",
            Self::AutoJoin => "autoJoin",
            Self::ScriptOnStart => "scriptOnStart",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct PlannedNotification {
    /// Stable identity `event|anchor-unix-seconds|kind|offset`: unchanged by
    /// refreshes that do not move the event or change the setting, so
    /// reconciling is idempotent. The app adds its own namespace prefix.
    pub id: String,
    pub kind: NotificationKind,
    pub event_id: String,
    pub fire_at: Instant,
}

/// Whether a kind is on, and how many seconds before its anchor it fires.
struct Action {
    enabled: bool,
    offset: SecondsBefore,
}

fn action(settings: &Settings, kind: NotificationKind) -> Action {
    let (enabled, offset) = match kind {
        NotificationKind::EventStart => (settings.join_event_notification, settings.join_event_notification_time),
        NotificationKind::EventEnd => (settings.end_of_event_notification, settings.end_of_event_notification_time),
        NotificationKind::Fullscreen => (settings.fullscreen_notification, settings.fullscreen_notification_time),
        NotificationKind::AutoJoin => (settings.automatic_event_join, settings.automatic_event_join_time),
        // The Swift app also needs a script file; here the script text must be non-empty.
        NotificationKind::ScriptOnStart => (settings.run_event_start_script && !settings.event_start_script.trim().is_empty(), settings.event_start_script_time),
    };
    Action { enabled, offset }
}

fn anchor(event: &Event, kind: NotificationKind) -> Instant {
    if kind == NotificationKind::EventEnd { event.end } else { event.start }
}

/// Events notifications and actions apply to: not dismissed, canceled or declined.
fn is_actionable(event: &Event, settings: &Settings) -> bool {
    !settings.is_dismissed(&event.id) && event.status != EventStatus::Canceled && event.participation != AttendeeStatus::Declined
}

fn fullscreen_applies(event: &Event, settings: &Settings, enabled: bool) -> bool {
    actions::fullscreen_eligible(event.meeting_link.is_some(), event.is_all_day, enabled, settings.fullscreen_notifications_for_events_without_meeting_link)
}

/// Everything that should be pending right now, sorted by fire time.
///
/// All-day events are not planned (a midnight notification is useless);
/// [`run_due_actions`] covers them while they are ongoing. Reminders whose
/// fire time has passed are omitted.
pub fn plan(events: &[Event], settings: &Settings, now: Instant) -> Vec<PlannedNotification> {
    let mut planned = Vec::new();
    for event in events.iter().filter(|e| !e.is_all_day && is_actionable(e, settings)) {
        for kind in [NotificationKind::EventStart, NotificationKind::EventEnd, NotificationKind::Fullscreen, NotificationKind::AutoJoin, NotificationKind::ScriptOnStart] {
            let Action { enabled, offset } = action(settings, kind);
            if !enabled || (kind == NotificationKind::Fullscreen && !fullscreen_applies(event, settings, enabled)) {
                continue;
            }
            let anchor = anchor(event, kind);
            let fire_at = anchor - Duration::seconds(offset.into());
            if fire_at > now {
                let id = format!("{}|{}|{}|{}", event.id, anchor.timestamp(), kind.name(), offset);
                planned.push(PlannedNotification { id, kind, event_id: event.id.clone(), fire_at });
            }
        }
    }
    planned.sort_by(|a, b| a.fire_at.cmp(&b.fire_at).then_with(|| a.id.cmp(&b.id)));
    planned
}

// ---- in-app actions ----

fn action_config(kind: NotificationKind, offset: SecondsBefore) -> Option<ActionConfig> {
    let (allows_recently_started, requires_meeting_link) = match kind {
        NotificationKind::Fullscreen => (true, false),
        NotificationKind::AutoJoin => (true, true),
        NotificationKind::ScriptOnStart => (false, false),
        NotificationKind::EventStart | NotificationKind::EventEnd => return None,
    };
    Some(ActionConfig { action_time: Duration::seconds(offset.into()), allows_recently_started, requires_meeting_link })
}

fn processed(settings: &Settings, kind: NotificationKind) -> &[ProcessedEvent] {
    match kind {
        NotificationKind::Fullscreen => &settings.processed_events_for_fullscreen_notification,
        NotificationKind::AutoJoin => &settings.processed_events_for_auto_join,
        NotificationKind::ScriptOnStart => &settings.processed_events_for_event_start_script,
        NotificationKind::EventStart | NotificationKind::EventEnd => &[],
    }
}

fn processed_mut(settings: &mut Settings, kind: NotificationKind) -> Option<&mut Vec<ProcessedEvent>> {
    match kind {
        NotificationKind::Fullscreen => Some(&mut settings.processed_events_for_fullscreen_notification),
        NotificationKind::AutoJoin => Some(&mut settings.processed_events_for_auto_join),
        NotificationKind::ScriptOnStart => Some(&mut settings.processed_events_for_event_start_script),
        NotificationKind::EventStart | NotificationKind::EventEnd => None,
    }
}

/// Drops processed records of events that have ended. Call before [`run_due_actions`].
pub fn cleanup_processed(settings: &mut Settings, now: Instant) {
    for kind in NotificationKind::IN_APP_ACTIONS {
        if let Some(records) = processed_mut(settings, kind) {
            actions::cleanup_expired(records, now);
        }
    }
}

/// Performs one in-app action if it is enabled, inside its window and not yet
/// done for this version of the event. `perform` does the side effect and
/// returns whether it happened; the event is recorded as processed only if it
/// did (or no side effect was needed, e.g. auto-join without a link), so a
/// refused action is retried on the next refresh.
pub fn run_action(kind: NotificationKind, event: &Event, settings: &mut Settings, now: Instant, perform: &mut impl FnMut(NotificationKind, &Event) -> bool) {
    let Action { enabled, offset } = action(settings, kind);
    if !enabled || (kind == NotificationKind::Fullscreen && !fullscreen_applies(event, settings, enabled)) {
        return;
    }
    let Some(config) = action_config(kind, offset) else { return };
    let Some(decision) = actions::evaluate(event, &config, processed(settings, kind), now) else { return };
    if decision.should_fire && !perform(kind, event) {
        return;
    }
    if let Some(records) = processed_mut(settings, kind) {
        *records = decision.updated_processed;
    }
}

/// Runs every in-app action that is due now, for each actionable event in turn
/// (including all-day events, which fire while ongoing). Sequential, so each
/// event sees the records the previous one left behind.
pub fn run_due_actions(events: &[Event], settings: &mut Settings, now: Instant, mut perform: impl FnMut(NotificationKind, &Event) -> bool) {
    for event in events {
        if !is_actionable(event, settings) {
            continue;
        }
        for kind in NotificationKind::IN_APP_ACTIONS {
            run_action(kind, event, settings, now, &mut perform);
        }
    }
}

// ---- notification content ----

/// Title of a system notification or snooze: the event title, or "Meeting" when titles are hidden.
pub fn notification_title<'a>(event: &'a Event, settings: &Settings) -> &'a str {
    if hides_meeting_title(settings) { GENERIC_TITLE } else { &event.title }
}

/// Body of a system notification of this kind (empty for in-app actions).
pub fn notification_body(kind: NotificationKind, settings: &Settings) -> &'static str {
    match kind {
        NotificationKind::EventStart => match settings.join_event_notification_time {
            60 => "The event starts in one minute",
            180 => "The event starts in three minutes",
            300 => "The event starts in five minutes",
            _ => "The event starts soon",
        },
        NotificationKind::EventEnd => match settings.end_of_event_notification_time {
            60 => "The event ends in one minute",
            180 => "The event ends in three minutes",
            300 => "The event ends in five minutes",
            _ => "The event ends soon",
        },
        _ => "",
    }
}

/// Body of a snoozed event-start notification.
pub const SNOOZED_BODY: &str = "The event has started";

/// Whether delivered notifications are obsolete: reminders are on, calendars
/// are selected, and there is no event left to show.
pub fn should_clear_delivered(next: Option<&Event>, settings: &Settings) -> bool {
    settings.join_event_notification && settings.has_selected_calendars() && next.is_none()
}

// ---- snooze ----

/// A snooze choice on an event-start notification.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Snooze {
    UntilStart,
    Minutes(u32),
}

impl Snooze {
    /// The choices the notification offers.
    pub const OPTIONS: [Snooze; 5] = [Self::UntilStart, Self::Minutes(5), Self::Minutes(10), Self::Minutes(15), Self::Minutes(30)];
}

/// How long from `now` until the snoozed notification fires. Never below half
/// a second: the OS rejects non-positive triggers.
pub fn snooze_delay(event_start: Instant, snooze: Snooze, now: Instant) -> Duration {
    let delay = match snooze {
        Snooze::UntilStart => event_start - now,
        Snooze::Minutes(m) => Duration::minutes(m.into()),
    };
    delay.max(Duration::milliseconds(500))
}


#[cfg(test)]
mod tests {
    use super::*;
    use crate::presentation::toggle_meeting_title;
    use crate::testing::{at, event_in, now, settings_with_calendar, with_link};
    use std::collections::HashSet;

    const ALL_KINDS: [NotificationKind; 5] = [
        NotificationKind::EventStart,
        NotificationKind::EventEnd,
        NotificationKind::Fullscreen,
        NotificationKind::AutoJoin,
        NotificationKind::ScriptOnStart,
    ];

    /// Every kind on, with the Swift tests' offsets (start 60, end 300, others 5/5/60).
    fn all_enabled() -> Settings {
        Settings {
            join_event_notification: true,
            join_event_notification_time: 60,
            end_of_event_notification: true,
            end_of_event_notification_time: 300,
            fullscreen_notification: true,
            fullscreen_notification_time: 5,
            automatic_event_join: true,
            automatic_event_join_time: 5,
            run_event_start_script: true,
            event_start_script_time: 60,
            ..Default::default()
        }
    }

    fn all_disabled() -> Settings {
        Settings { join_event_notification: false, end_of_event_notification: false, ..Default::default() }
    }

    /// Only `kind` enabled, firing `offset` seconds before its anchor.
    fn only(kind: NotificationKind, offset: SecondsBefore) -> Settings {
        let mut s = all_disabled();
        match kind {
            NotificationKind::EventStart => (s.join_event_notification, s.join_event_notification_time) = (true, offset),
            NotificationKind::EventEnd => (s.end_of_event_notification, s.end_of_event_notification_time) = (true, offset),
            NotificationKind::Fullscreen => (s.fullscreen_notification, s.fullscreen_notification_time) = (true, offset),
            NotificationKind::AutoJoin => (s.automatic_event_join, s.automatic_event_join_time) = (true, offset),
            NotificationKind::ScriptOnStart => (s.run_event_start_script, s.event_start_script_time) = (true, offset),
        }
        s
    }

    fn ev(id: &str, starts_in: i64) -> Event {
        with_link(event_in(id, starts_in, 1800))
    }

    fn ids(plans: &[PlannedNotification]) -> HashSet<String> {
        plans.iter().map(|p| p.id.clone()).collect()
    }

    fn kinds(plans: &[PlannedNotification]) -> Vec<NotificationKind> {
        plans.iter().map(|p| p.kind).collect()
    }

    // ---- plan (NotificationPlanningPolicyTests) ----

    #[test]
    fn membership_does_not_depend_on_event_order() {
        let events = vec![ev("later", 1800), ev("early", 600), ev("middle", 1200)];
        let forward = plan(&events, &all_enabled(), now());
        let reversed: Vec<Event> = events.into_iter().rev().collect();
        let reverse = plan(&reversed, &all_enabled(), now());
        assert_eq!(forward, reverse);
        assert_eq!(forward.len(), 15);
    }

    #[test]
    fn rescheduling_one_meeting_keeps_the_others_ids() {
        let id_set = |plans: &[PlannedNotification], event: &str| ids(&plans.iter().filter(|p| p.event_id == event).cloned().collect::<Vec<_>>());
        let before = plan(&[ev("stable", 600), ev("moving", 1200)], &all_enabled(), now());
        let after = plan(&[ev("stable", 600), ev("moving", 1500)], &all_enabled(), now());
        assert_eq!(id_set(&before, "stable"), id_set(&after, "stable"));
        assert_ne!(id_set(&before, "moving"), id_set(&after, "moving"));
    }

    #[test]
    fn nothing_without_events_or_when_everything_is_disabled() {
        assert!(plan(&[], &all_enabled(), now()).is_empty());
        assert!(plan(&[ev("e", 600)], &all_disabled(), now()).is_empty());
    }

    #[test]
    fn all_five_kinds_for_one_future_event() {
        let plans = plan(&[ev("e", 600)], &all_enabled(), now());
        assert_eq!(kinds(&plans).into_iter().collect::<HashSet<_>>(), ALL_KINDS.into_iter().collect());
    }

    #[test]
    fn no_link_event_plans_fullscreen_only_when_opted_in() {
        let no_link = event_in("e", 600, 1800);
        assert!(!kinds(&plan(std::slice::from_ref(&no_link), &all_enabled(), now())).contains(&NotificationKind::Fullscreen));
        let opted_in = Settings { fullscreen_notifications_for_events_without_meeting_link: true, ..only(NotificationKind::Fullscreen, 5) };
        assert_eq!(kinds(&plan(&[no_link], &opted_in, now())), [NotificationKind::Fullscreen]);
    }

    #[test]
    fn no_link_event_plans_the_start_script() {
        let plans = plan(&[event_in("e", 600, 1800)], &only(NotificationKind::ScriptOnStart, 60), now());
        assert_eq!(kinds(&plans), [NotificationKind::ScriptOnStart]);
        assert_eq!(plans[0].fire_at, at(540));
        let joinable = plan(&[ev("e", 600)], &only(NotificationKind::ScriptOnStart, 60), now());
        assert_eq!(kinds(&joinable), [NotificationKind::ScriptOnStart]);
    }

    #[test]
    fn script_needs_script_text() {
        let settings = Settings { event_start_script: "  \n".into(), ..only(NotificationKind::ScriptOnStart, 60) };
        assert!(plan(&[ev("e", 600)], &settings, now()).is_empty());
    }

    #[test]
    fn filtered_events_plan_nothing_even_without_a_link() {
        let mut canceled = event_in("canceled", 600, 1800);
        canceled.status = EventStatus::Canceled;
        let mut declined = event_in("declined", 600, 1800);
        declined.participation = AttendeeStatus::Declined;
        let mut all_day = event_in("allday", 600, 1800);
        all_day.is_all_day = true;
        let settings = Settings { dismissed_events: vec![ProcessedEvent::of(&event_in("dismissed", 600, 1800))], ..only(NotificationKind::ScriptOnStart, 60) };
        let events = [event_in("dismissed", 600, 1800), canceled, declined, all_day];
        assert!(plan(&events, &settings, now()).is_empty());
    }

    #[test]
    fn fire_time_is_anchor_minus_offset() {
        let event = event_in("e", 600, 1800);
        let plans = plan(&[with_link(event.clone())], &all_enabled(), now());
        let fire = |kind| plans.iter().find(|p| p.kind == kind).unwrap().fire_at;
        assert_eq!(fire(NotificationKind::EventStart), event.start - Duration::seconds(60));
        assert_eq!(fire(NotificationKind::EventEnd), event.end - Duration::seconds(300));
        assert_eq!(fire(NotificationKind::Fullscreen), event.start - Duration::seconds(5));
        assert_eq!(fire(NotificationKind::AutoJoin), event.start - Duration::seconds(5));
        assert_eq!(fire(NotificationKind::ScriptOnStart), event.start - Duration::seconds(60));
    }

    #[test]
    fn reminders_in_the_past_are_skipped() {
        let plans = plan(&[event_in("e", -30, 600)], &all_enabled(), now());
        assert_eq!(kinds(&plans), [NotificationKind::EventEnd]);
        // A fire time of exactly now is already past.
        assert!(plan(&[event_in("e", 60, 600)], &only(NotificationKind::EventStart, 60), now()).is_empty());
    }

    #[test]
    fn back_to_back_events_are_both_planned() {
        let plans = plan(&[event_in("A", 600, 1800), event_in("B", 2400, 1800)], &all_enabled(), now());
        assert_eq!(plans.iter().map(|p| p.event_id.as_str()).collect::<HashSet<_>>(), HashSet::from(["A", "B"]));
    }

    #[test]
    fn output_is_sorted_by_fire_time() {
        let plans = plan(&[ev("far", 7200), ev("near", 600)], &all_enabled(), now());
        assert!(plans.windows(2).all(|w| w[0].fire_at <= w[1].fire_at));
    }

    #[test]
    fn id_is_stable_and_follows_the_swift_format() {
        let event = ev("evt", 600);
        let first = plan(std::slice::from_ref(&event), &only(NotificationKind::AutoJoin, 5), now());
        assert_eq!(first, plan(std::slice::from_ref(&event), &only(NotificationKind::AutoJoin, 5), now()));
        assert_eq!(first[0].id, format!("evt|{}|autoJoin|5", event.start.timestamp()));
        // Modifying the event without moving it keeps the plan identity.
        let mut modified = event;
        modified.last_modified = Some(at(-10));
        assert_eq!(first[0].id, plan(&[modified], &only(NotificationKind::AutoJoin, 5), now())[0].id);
    }

    #[test]
    fn id_changes_with_start_time_kind_and_offset() {
        let id = |event: &Event, settings: &Settings| plan(std::slice::from_ref(event), settings, now())[0].id.clone();
        let base = id(&ev("e", 600), &only(NotificationKind::EventStart, 60));
        assert_ne!(base, id(&ev("e", 900), &only(NotificationKind::EventStart, 60)));
        assert_ne!(base, id(&ev("e", 600), &only(NotificationKind::EventStart, 180)));
        assert_ne!(base, id(&ev("e", 600), &only(NotificationKind::AutoJoin, 60)));
        let all = plan(&[ev("e", 600)], &all_enabled(), now());
        assert_eq!(ids(&all).len(), all.len());
    }

    // ---- content ----

    #[test]
    fn titles_and_bodies() {
        let mut event = ev("e", 600);
        event.title = "Planning".into();
        let mut settings = all_enabled();
        assert_eq!(notification_title(&event, &settings), "Planning");
        toggle_meeting_title(&mut settings);
        assert_eq!(notification_title(&event, &settings), "Meeting");

        for (offset, start, end) in [
            (5, "The event starts soon", "The event ends soon"),
            (60, "The event starts in one minute", "The event ends in one minute"),
            (180, "The event starts in three minutes", "The event ends in three minutes"),
            (300, "The event starts in five minutes", "The event ends in five minutes"),
        ] {
            let s = Settings { join_event_notification_time: offset, end_of_event_notification_time: offset, ..Default::default() };
            assert_eq!(notification_body(NotificationKind::EventStart, &s), start);
            assert_eq!(notification_body(NotificationKind::EventEnd, &s), end);
        }
        assert_eq!(notification_body(NotificationKind::Fullscreen, &settings), "");
    }

    #[test]
    fn delivered_notifications_clear_only_with_calendars_reminders_and_no_event() {
        let settings = settings_with_calendar();
        let event = ev("e", 600);
        assert!(should_clear_delivered(None, &settings));
        assert!(!should_clear_delivered(Some(&event), &settings));
        assert!(!should_clear_delivered(None, &Settings::default()));
        assert!(!should_clear_delivered(None, &Settings { join_event_notification: false, ..settings }));
    }

    // ---- in-app actions (scheduler tests) ----

    /// Runs due actions, recording what `perform` was asked to do.
    fn run(events: &[Event], settings: &mut Settings, now: Instant, accept: bool) -> Vec<(NotificationKind, String)> {
        let mut performed = Vec::new();
        run_due_actions(events, settings, now, |kind, event| {
            performed.push((kind, event.id.clone()));
            accept
        });
        performed
    }

    fn record_ids(records: &[ProcessedEvent]) -> Vec<&str> {
        records.iter().map(|p| p.id.as_str()).collect()
    }

    #[test]
    fn auto_join_past_due_within_the_window_fires_immediately() {
        let mut settings = only(NotificationKind::AutoJoin, 60);
        let performed = run(&[ev("A", 2)], &mut settings, now(), true);
        assert_eq!(performed, [(NotificationKind::AutoJoin, "A".to_string())]);
        assert_eq!(record_ids(&settings.processed_events_for_auto_join), ["A"]);
    }

    #[test]
    fn all_day_event_triggers_auto_join_while_active() {
        let mut all_day = with_link(event_in("AllDay", -3600, 7200));
        all_day.is_all_day = true;
        let mut settings = only(NotificationKind::AutoJoin, 60);
        assert_eq!(run(&[all_day], &mut settings, now(), true).len(), 1);
        assert_eq!(record_ids(&settings.processed_events_for_auto_join), ["AllDay"]);
    }

    #[test]
    fn auto_join_without_a_link_records_without_performing() {
        let mut settings = only(NotificationKind::AutoJoin, 60);
        assert!(run(&[event_in("NoLink", 30, 1800)], &mut settings, now(), true).is_empty());
        assert_eq!(record_ids(&settings.processed_events_for_auto_join), ["NoLink"]);
    }

    #[test]
    fn fullscreen_is_deduplicated_by_the_processed_list() {
        let mut event = ev("A", 20);
        event.last_modified = Some(at(-100));
        let mut settings = only(NotificationKind::Fullscreen, 60);
        settings.processed_events_for_fullscreen_notification = vec![ProcessedEvent::of(&event)];
        assert!(run(&[event.clone()], &mut settings, now(), true).is_empty());
        // Modified since: it fires again.
        event.last_modified = Some(at(-50));
        assert_eq!(run(&[event], &mut settings, now(), true).len(), 1);
        assert_eq!(settings.processed_events_for_fullscreen_notification.len(), 1);
    }

    #[test]
    fn a_rejected_action_is_not_recorded_and_retries() {
        let mut settings = only(NotificationKind::Fullscreen, 60);
        let events = [ev("A", 20)];
        assert_eq!(run(&events, &mut settings, now(), false).len(), 1);
        assert!(settings.processed_events_for_fullscreen_notification.is_empty());
        assert_eq!(run(&events, &mut settings, now(), true).len(), 1);
        assert_eq!(record_ids(&settings.processed_events_for_fullscreen_notification), ["A"]);
    }

    #[test]
    fn fullscreen_without_a_link_needs_the_opt_in() {
        let no_link = [event_in("NoLink", 20, 1800)];
        let mut default = only(NotificationKind::Fullscreen, 60);
        assert!(run(&no_link, &mut default, now(), true).is_empty());
        assert!(default.processed_events_for_fullscreen_notification.is_empty());

        let mut opted_in = Settings { fullscreen_notifications_for_events_without_meeting_link: true, ..only(NotificationKind::Fullscreen, 60) };
        assert_eq!(run(&no_link, &mut opted_in, now(), true), [(NotificationKind::Fullscreen, "NoLink".to_string())]);
        assert_eq!(record_ids(&opted_in.processed_events_for_fullscreen_notification), ["NoLink"]);
    }

    #[test]
    fn start_script_without_a_link_runs_once_across_refreshes() {
        let mut settings = only(NotificationKind::ScriptOnStart, 60);
        let events = [event_in("due-script", 30, 1800)];
        assert_eq!(run(&events, &mut settings, now(), true), [(NotificationKind::ScriptOnStart, "due-script".to_string())]);
        assert!(run(&events, &mut settings, now(), true).is_empty());
        assert_eq!(record_ids(&settings.processed_events_for_event_start_script), ["due-script"]);
    }

    #[test]
    fn start_script_does_not_run_after_the_start() {
        let mut settings = only(NotificationKind::ScriptOnStart, 60);
        assert!(run(&[event_in("started", -5, 1800)], &mut settings, now(), true).is_empty());
    }

    #[test]
    fn dismissed_canceled_and_declined_events_run_no_actions() {
        let dismissed = event_in("dismissed-script", 30, 1800);
        let mut canceled = event_in("canceled", 30, 1800);
        canceled.status = EventStatus::Canceled;
        let mut declined = event_in("declined", 30, 1800);
        declined.participation = AttendeeStatus::Declined;
        let mut settings = Settings { dismissed_events: vec![ProcessedEvent::of(&dismissed)], ..only(NotificationKind::ScriptOnStart, 60) };
        assert!(run(&[dismissed, canceled, declined], &mut settings, now(), true).is_empty());
        assert!(settings.processed_events_for_event_start_script.is_empty());
    }

    #[test]
    fn disabled_actions_do_nothing_and_cleanup_prunes_ended_records() {
        let mut settings = all_disabled();
        assert!(run(&[ev("A", 2)], &mut settings, now(), true).is_empty());

        let record = |id: &str, end| ProcessedEvent { id: id.into(), last_modified: None, event_end: at(end) };
        settings.processed_events_for_auto_join = vec![record("old", -5), record("live", 500)];
        settings.processed_events_for_fullscreen_notification = vec![record("old", 0)];
        settings.processed_events_for_event_start_script = vec![record("live", 1)];
        cleanup_processed(&mut settings, now());
        assert_eq!(record_ids(&settings.processed_events_for_auto_join), ["live"]);
        assert!(settings.processed_events_for_fullscreen_notification.is_empty());
        assert_eq!(record_ids(&settings.processed_events_for_event_start_script), ["live"]);
    }

    #[test]
    fn a_timer_firing_later_runs_the_single_action() {
        let mut settings = only(NotificationKind::Fullscreen, 5);
        let event = ev("timer", 120);
        let mut calls = 0;
        // Fire time reached: 5 s before start.
        run_action(NotificationKind::Fullscreen, &event, &mut settings, at(115), &mut |_, _| {
            calls += 1;
            true
        });
        assert_eq!(calls, 1);
        // System notifications are not in-app actions.
        run_action(NotificationKind::EventStart, &event, &mut settings, at(115), &mut |_, _| panic!("not an in-app action"));
    }

    // ---- snooze ----

    #[test]
    fn snooze_delays() {
        let start = at(600);
        assert_eq!(snooze_delay(start, Snooze::UntilStart, now()), Duration::seconds(600));
        assert_eq!(snooze_delay(start, Snooze::Minutes(5), now()), Duration::seconds(300));
        assert_eq!(snooze_delay(start, Snooze::Minutes(30), now()), Duration::seconds(1800));
        // Already started: floor at half a second.
        assert_eq!(snooze_delay(at(-60), Snooze::UntilStart, now()), Duration::milliseconds(500));
        assert_eq!(Snooze::OPTIONS.len(), 5);
    }
}

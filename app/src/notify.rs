//! System notifications: event-start/-end reminders (reconciled with the
//! plan from `notify_plan`), their Join/Dismiss/Snooze actions, and plain
//! informational messages.

use std::collections::HashMap;

use block2::RcBlock;
use chrono::Utc;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Bool, ProtocolObject};
use objc2::Message;
use objc2_app_kit::{NSAlert, NSApplication};
use objc2_foundation::{NSArray, NSBundle, NSDictionary, NSError, NSSet, NSString};
use objc2_user_notifications::{
    UNAuthorizationOptions, UNMutableNotificationContent, UNNotification, UNNotificationAction, UNNotificationActionOptions,
    UNNotificationCategory, UNNotificationCategoryOptions, UNNotificationDefaultActionIdentifier,
    UNNotificationInterruptionLevel, UNNotificationRequest, UNNotificationResponse, UNNotificationSound,
    UNTimeIntervalNotificationTrigger, UNUserNotificationCenter,
};

use meetingbar_core::model::{Event, Instant};
use meetingbar_core::notify_plan::{self, NotificationKind, PlannedNotification, Snooze};
use meetingbar_core::settings::Settings;

use crate::app::App;
use crate::delegate::Delegate;
use crate::util::{ns, on_main};

const PLAN_PREFIX: &str = "mb-plan-";
const SNOOZE_PREFIX: &str = "mb-snooze-";
const EVENT_CATEGORY: &str = "EVENT";
const SNOOZE_CATEGORY: &str = "SNOOZE_EVENT";
const JOIN_ACTION: &str = "JOIN_ACTION";
const DISMISS_ACTION: &str = "DISMISS_ACTION";
const EVENT_ID_KEY: &str = "eventID";

fn snooze_action_id(snooze: Snooze) -> String {
    match snooze {
        Snooze::UntilStart => "SNOOZE_UNTIL_START_TIME".into(),
        Snooze::Minutes(m) => format!("SNOOZE_FOR_{m}_MIN"),
    }
}

fn snooze_title(snooze: Snooze) -> String {
    match snooze {
        Snooze::UntilStart => "Snooze until start time".into(),
        Snooze::Minutes(m) => format!("Snooze for {m} min"),
    }
}

/// The notification center exists only for a bundled app (not `cargo run`).
fn center() -> Option<Retained<UNUserNotificationCenter>> {
    NSBundle::mainBundle().bundleIdentifier()?;
    Some(UNUserNotificationCenter::currentNotificationCenter())
}

pub struct Notifier {
    /// Pending plan notifications we scheduled: id → (title, body).
    scheduled: HashMap<String, (String, String)>,
}

impl Notifier {
    pub fn new(delegate: &Delegate) -> Notifier {
        if let Some(center) = center() {
            center.setDelegate(Some(ProtocolObject::from_ref(delegate)));
            let handler = RcBlock::new(|_granted: Bool, _error: *mut NSError| {});
            center.requestAuthorizationWithOptions_completionHandler(
                UNAuthorizationOptions::Alert | UNAuthorizationOptions::Sound | UNAuthorizationOptions::Badge,
                &handler,
            );
            register_categories(&center);
            // Plans are rebuilt from scratch; snoozes survive.
            remove_pending_with_prefix(&center, PLAN_PREFIX);
        }
        Notifier { scheduled: HashMap::new() }
    }

    /// Makes the pending system notifications match `plans`: adds new or
    /// changed ones, removes those no longer planned. Idempotent.
    pub fn reconcile(&mut self, plans: &[PlannedNotification], events: &[Event], settings: &Settings, now: Instant) {
        let Some(center) = center() else { return };
        let mut wanted: HashMap<String, (String, String)> = HashMap::new();
        for plan in plans.iter().filter(|p| !p.kind.is_in_app_action()) {
            let Some(event) = events.iter().find(|e| e.id == plan.event_id) else { continue };
            let id = format!("{PLAN_PREFIX}{}", plan.id);
            let content = (
                notify_plan::notification_title(event, settings).to_string(),
                notify_plan::notification_body(plan.kind, settings).to_string(),
            );
            if self.scheduled.get(&id) != Some(&content) {
                let category = (plan.kind == NotificationKind::EventStart).then_some(EVENT_CATEGORY);
                let delay = (plan.fire_at - now).num_milliseconds() as f64 / 1000.0;
                add(&center, &id, &content.0, &content.1, category, &event.id, delay);
            }
            wanted.insert(id, content);
        }
        let stale: Vec<Retained<NSString>> = self.scheduled.keys().filter(|id| !wanted.contains_key(*id)).map(|id| ns(id)).collect();
        if !stale.is_empty() {
            center.removePendingNotificationRequestsWithIdentifiers(&NSArray::from_retained_slice(&stale));
        }
        self.scheduled = wanted;
    }

    /// Forgets what was scheduled, so the next reconcile adds everything.
    pub fn forget_scheduled(&mut self) {
        self.scheduled.clear();
    }

    /// Removes delivered meeting reminders (plans and snoozes) once no
    /// meeting is left; one-off messages ("No upcoming meetings") stay.
    pub fn clear_delivered(&self) {
        let Some(center) = center() else { return };
        let center2 = center.clone();
        let handler = RcBlock::new(move |delivered: std::ptr::NonNull<NSArray<UNNotification>>| {
            let delivered = unsafe { delivered.as_ref() };
            let ids: Vec<Retained<NSString>> = delivered
                .iter()
                .map(|n| n.request().identifier())
                .filter(|id| {
                    let id = id.to_string();
                    id.starts_with(PLAN_PREFIX) || id.starts_with(SNOOZE_PREFIX)
                })
                .collect();
            if !ids.is_empty() {
                center2.removeDeliveredNotificationsWithIdentifiers(&NSArray::from_retained_slice(&ids));
            }
        });
        center.getDeliveredNotificationsWithCompletionHandler(&handler);
    }
}

fn register_categories(center: &UNUserNotificationCenter) {
    let action = |id: &str, title: &str| {
        UNNotificationAction::actionWithIdentifier_title_options(&ns(id), &ns(title), UNNotificationActionOptions::Foreground)
    };
    let join = action(JOIN_ACTION, "Join");
    let dismiss = action(DISMISS_ACTION, "Dismiss");
    let snoozes = |include_until_start: bool| {
        Snooze::OPTIONS
            .iter()
            .filter(|s| include_until_start || **s != Snooze::UntilStart)
            .map(|s| action(&snooze_action_id(*s), &snooze_title(*s)))
            .collect::<Vec<_>>()
    };
    let category = |id: &str, include_until_start: bool| {
        let mut actions = vec![join.clone(), dismiss.clone()];
        actions.extend(snoozes(include_until_start));
        UNNotificationCategory::categoryWithIdentifier_actions_intentIdentifiers_hiddenPreviewsBodyPlaceholder_options(
            &ns(id),
            &NSArray::from_retained_slice(&actions),
            &NSArray::new(),
            &ns(""),
            UNNotificationCategoryOptions::CustomDismissAction | UNNotificationCategoryOptions::HiddenPreviewsShowTitle,
        )
    };
    let categories = [category(EVENT_CATEGORY, true), category(SNOOZE_CATEGORY, false)];
    center.setNotificationCategories(&NSSet::from_retained_slice(&categories));
}

/// Removes our pending requests with `prefix`, then has the app reconcile
/// from scratch (the purge is asynchronous and may race a first reconcile).
fn remove_pending_with_prefix(center: &UNUserNotificationCenter, prefix: &'static str) {
    let center2 = center.retain();
    let handler = RcBlock::new(move |requests: std::ptr::NonNull<NSArray<UNNotificationRequest>>| {
        let requests = unsafe { requests.as_ref() };
        let ids: Vec<Retained<NSString>> =
            requests.iter().map(|r| r.identifier()).filter(|id| id.to_string().starts_with(prefix)).collect();
        if !ids.is_empty() {
            center2.removePendingNotificationRequestsWithIdentifiers(&NSArray::from_retained_slice(&ids));
        }
        on_main(|| crate::app::with_app(|app| app.resync_notifications()));
    });
    center.getPendingNotificationRequestsWithCompletionHandler(&handler);
}

#[allow(clippy::too_many_arguments)]
fn add(center: &UNUserNotificationCenter, id: &str, title: &str, body: &str, category: Option<&str>, event_id: &str, delay_secs: f64) {
    let content = UNMutableNotificationContent::new();
    content.setTitle(&ns(title));
    content.setBody(&ns(body));
    content.setSound(Some(&UNNotificationSound::defaultSound()));
    content.setInterruptionLevel(UNNotificationInterruptionLevel::TimeSensitive);
    content.setThreadIdentifier(&ns("meetingbar"));
    if let Some(category) = category {
        content.setCategoryIdentifier(&ns(category));
    }
    let value = ns(event_id);
    let info = NSDictionary::from_slices(&[&*ns(EVENT_ID_KEY)], &[&*value as &AnyObject]);
    let info: Retained<NSDictionary> = unsafe { Retained::cast_unchecked(info) };
    unsafe { content.setUserInfo(&info) };
    let trigger = UNTimeIntervalNotificationTrigger::triggerWithTimeInterval_repeats(delay_secs.max(0.5), false);
    let request = UNNotificationRequest::requestWithIdentifier_content_trigger(&ns(id), &content, Some(&trigger));
    center.addNotificationRequest_withCompletionHandler(&request, None);
}

/// A one-off informational notification (the Swift `AppMessageCenter`).
pub fn post_message(title: &str, body: &str) {
    match center() {
        Some(center) => {
            let id = format!("mb-message-{}", Utc::now().timestamp_millis());
            let content = UNMutableNotificationContent::new();
            content.setTitle(&ns(title));
            content.setBody(&ns(body));
            let request = UNNotificationRequest::requestWithIdentifier_content_trigger(&ns(&id), &content, None);
            center.addNotificationRequest_withCompletionHandler(&request, None);
        }
        None => eprintln!("MeetingBar: {title}: {body}"),
    }
}

/// A modal alert, shown on the next run-loop turn (never inside an app borrow).
pub fn alert(title: &str, message: &str) {
    let (title, message) = (title.to_string(), message.to_string());
    on_main(move || {
        let mtm = objc2::MainThreadMarker::new().expect("main queue");
        let alert = NSAlert::new(mtm);
        alert.setMessageText(&ns(&title));
        alert.setInformativeText(&ns(&message));
        NSApplication::sharedApplication(mtm).activate();
        alert.runModal();
    });
}

/// The action and event id of a notification response.
pub fn response_parts(response: &UNNotificationResponse) -> (String, Option<String>) {
    let action = response.actionIdentifier().to_string();
    let info = response.notification().request().content().userInfo();
    let event_id = info
        .objectForKey(&*ns(EVENT_ID_KEY) as &AnyObject)
        .and_then(|v| v.downcast::<NSString>().ok())
        .map(|s| s.to_string());
    (action, event_id)
}

pub fn handle_response(app: &mut App, action: &str, event_id: Option<&str>) {
    let Some(event_id) = event_id else { return };
    let default_action = unsafe { UNNotificationDefaultActionIdentifier }.to_string();
    if action == JOIN_ACTION || action == default_action {
        app.join_by_id(event_id);
    } else if action == DISMISS_ACTION {
        app.dismiss_by_id(event_id);
    } else if let Some(snooze) = Snooze::OPTIONS.into_iter().find(|s| snooze_action_id(*s) == action) {
        let Some(event) = app.event(event_id).cloned() else { return };
        let Some(center) = center() else { return };
        let delay = notify_plan::snooze_delay(event.start, snooze, Utc::now());
        add(
            &center,
            &format!("{SNOOZE_PREFIX}{event_id}"),
            notify_plan::notification_title(&event, &app.settings),
            notify_plan::SNOOZED_BODY,
            Some(SNOOZE_CATEGORY),
            event_id,
            delay.num_milliseconds() as f64 / 1000.0,
        );
    }
}

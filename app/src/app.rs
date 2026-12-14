//! The application controller (Swift `AppModel` + `CalendarSync`): owns the
//! settings, the last good events and provider health, and coordinates the
//! status bar, menu, notifications and timed actions.
//!
//! Lives on the main thread in a thread-local; background work posts results
//! back with [`util::on_main`].

use std::cell::RefCell;
use std::sync::Arc;

use chrono::{Local, Timelike, Utc};
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2::MainThreadMarker;
use objc2_app_kit::NSApplication;

use meetingbar_core::filtering::{dedup_by_id, filter_events};
use meetingbar_core::google::{GoogleError, Session};
use meetingbar_core::links::{self, create_meeting_link, opening_action, MeetingLink, OpeningAction};
use meetingbar_core::menu_model::{self, MenuAction, MenuInput};
use meetingbar_core::model::{Calendar, Event, Instant, ProcessedEvent, ProviderHealth};
use meetingbar_core::notify_plan::{self, NotificationKind};
use meetingbar_core::activity::{self, Activity, MeetCall, Signals};
use meetingbar_core::presentation::{status_bar_presentation, toggle_meeting_title, with_activity};
use meetingbar_core::selection::{fetch_range, next_event, then_event};
use meetingbar_core::settings::{Provider, Settings};

use crate::delegate::Delegate;
use crate::statusbar::StatusBar;
use crate::{callwatch, eventkit, fullscreen, google, hotkeys, menu, notify, open, prefs, scripts, store, util};

/// Swift refreshes every 3 minutes, plus on wake, settings changes and demand.
const REFRESH_INTERVAL_SECS: i64 = 180;
/// A Meet report not repeated for this long is dropped: the extension re-sends
/// every 20 s during a call (hidden tabs may slow that to once a minute), so
/// longer silence means the host went away.
const MEET_REPORT_TTL_SECS: i64 = 150;

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

/// Runs `f` with the app. Re-entrant calls (AppKit calling back while the
/// app is borrowed, e.g. from a modal loop) are deferred to the next run-loop
/// turn instead of panicking.
pub fn with_app(f: impl FnOnce(&mut App) + 'static) {
    APP.with(|cell| match cell.try_borrow_mut() {
        Ok(mut guard) => {
            if let Some(app) = guard.as_mut() {
                f(app);
            }
        }
        Err(_) => {
            let f = SendBox(Box::new(f));
            util::on_main(move || {
                let f = f;
                with_app(f.0)
            });
        }
    });
}

/// Moves a main-thread closure through GCD's main queue (which only ever runs
/// it on the main thread, where it came from).
struct SendBox(Box<dyn FnOnce(&mut App)>);
unsafe impl Send for SendBox {}

/// The status item's button, for clicking it outside any app borrow (a click
/// runs the menu's tracking loop, during which the menu is rebuilt).
pub fn status_button() -> Option<Retained<objc2_app_kit::NSStatusBarButton>> {
    APP.with(|cell| cell.try_borrow().ok()?.as_ref()?.status.button())
}

pub fn install(app: App) {
    APP.with(|cell| *cell.borrow_mut() = Some(app));
}

pub struct App {
    pub mtm: MainThreadMarker,
    pub delegate: Retained<Delegate>,
    pub settings: Settings,
    /// Last good events from the provider (deduplicated, sorted by start).
    events: Vec<Event>,
    /// Calendars the active provider offers (for Preferences).
    pub calendars: Vec<Calendar>,
    pub health: ProviderHealth,
    status: StatusBar,
    /// Menu actions of the current menu, indexed by `NSMenuItem.tag`.
    menu_actions: Vec<MenuAction>,
    pub google: google::GoogleState,
    /// Bumped per refresh; late results of older refreshes are dropped.
    sync_generation: u64,
    last_refresh: Option<Instant>,
    last_minute: Option<u32>,
    notifier: notify::Notifier,
    hotkeys: hotkeys::Hotkeys,
    pub prefs: Option<prefs::Prefs>,
    fullscreen: Vec<fullscreen::Fullscreen>,
    /// Microphone, camera and Meet state, and what they add up to.
    call_watch: callwatch::CallWatch,
    signals: Signals,
    /// Reads the call app's mute control (Accessibility).
    mute_watch: crate::axmute::MuteWatch,
    /// The app the call is in, whose mute control is read, and what the
    /// reader last saw there (for the call-status log).
    mute_app: Option<String>,
    mute_detail: String,
    /// When each app started both capturing and playing audio.
    two_way_since: std::collections::HashMap<String, Instant>,
    /// When the Meet extension last reported; it re-sends every 20 s in a call.
    meet_seen: Option<Instant>,
    activity: Activity,
}

impl App {
    pub fn new(mtm: MainThreadMarker, delegate: Retained<Delegate>) -> App {
        let settings = store::load_settings();
        let status = StatusBar::new(mtm, ProtocolObject::from_ref(&*delegate));
        let notifier = notify::Notifier::new(&delegate);
        let hotkeys = hotkeys::Hotkeys::new();
        let google = google::GoogleState::restore();
        App {
            mtm,
            delegate,
            settings,
            events: Vec::new(),
            calendars: Vec::new(),
            health: ProviderHealth::default(),
            status,
            menu_actions: Vec::new(),
            google,
            sync_generation: 0,
            last_refresh: None,
            last_minute: None,
            notifier,
            hotkeys,
            prefs: None,
            fullscreen: Vec::new(),
            call_watch: callwatch::CallWatch::start(|| with_app(|app| app.calls_changed())),
            signals: Signals::default(),
            two_way_since: Default::default(),
            mute_watch: crate::axmute::MuteWatch::start(|muted, detail| with_app(move |app| app.app_mute_changed(muted, detail))),
            mute_app: None,
            mute_detail: String::new(),
            meet_seen: None,
            activity: Activity::default(),
        }
    }

    pub fn start(&mut self) {
        self.hotkeys.register(&self.settings.shortcuts);
        crate::meet::install_host_manifests();
        if self.settings.show_call_status && !self.settings.asked_for_accessibility && !crate::axmute::trusted() {
            // Once: Accessibility lets MeetingBar read call apps' mute buttons.
            self.settings.asked_for_accessibility = true;
            store::save_settings(&self.settings);
            crate::axmute::request_access();
        }
        self.calls_changed();
        self.update_ui(); // the first draw, even when no call changed anything
        self.refresh();
        if !self.settings.onboarding_completed || !self.settings.has_selected_calendars() {
            self.show_preferences();
        }
    }

    // MARK: - Derived state

    /// Events after the user's filters, in display order.
    pub fn visible_events(&self) -> Vec<Event> {
        filter_events(self.events.clone(), &self.settings)
    }

    fn now() -> Instant {
        Utc::now()
    }

    // MARK: - Refresh

    /// Fetches calendars and events from the active provider. Results land in
    /// [`App::apply_fetch`]; a failure keeps the last good events.
    pub fn refresh(&mut self) {
        self.sync_generation += 1;
        let generation = self.sync_generation;
        let now = Self::now();
        self.last_refresh = Some(now);
        let (from, to) = fetch_range(&self.settings, now, &Local);
        let selected = self.settings.selected_calendars().to_vec();
        let regexes = self.settings.custom_regexes.clone();

        match self.settings.provider {
            Provider::Google => {
                let Some(session) = self.google.session.clone() else {
                    self.apply_fetch(generation, Err(FetchError::AuthRequired("Not signed in to Google".into())));
                    return;
                };
                std::thread::spawn(move || {
                    let result = fetch_google(&session, &selected, from, to, &regexes);
                    util::on_main(move || with_app(move |app| app.apply_fetch(generation, result)));
                });
            }
            Provider::AppleCalendar => {
                let result = eventkit::fetch(&selected, from, to, &regexes);
                self.apply_fetch(generation, result);
            }
        }
    }

    fn apply_fetch(&mut self, generation: u64, result: Result<Fetched, FetchError>) {
        if generation != self.sync_generation {
            return; // superseded by a newer refresh or a provider switch
        }
        let now = Self::now();
        let shown_in_prefs = |app: &App| {
            let h = &app.health;
            (app.calendars.clone(), h.is_ok(), h.last_error.clone(), h.auth_required, h.calendar_permission_required)
        };
        let before = shown_in_prefs(self);
        match result {
            Ok(fetched) => {
                let mut events = dedup_by_id(fetched.events);
                events.sort_by(|a, b| a.start.cmp(&b.start).then(a.end.cmp(&b.end)));
                self.events = events;
                self.calendars = fetched.calendars;
                self.health = ProviderHealth::success(now);
            }
            Err(error) => {
                let (auth, permission) = match &error {
                    FetchError::AuthRequired(_) => (true, false),
                    FetchError::PermissionRequired(_) => (false, true),
                    FetchError::Transient(_) => (false, false),
                };
                if auth || permission {
                    // These invalidate what we know: nothing to show until fixed.
                    self.events.clear();
                }
                self.health = ProviderHealth::failure(&self.health, now, error.to_string(), auth, permission);
            }
        }
        self.prune_dismissals(now);
        self.update_ui();
        // Rebuilding Preferences would discard text being edited there.
        if shown_in_prefs(self) != before {
            prefs::refresh(self);
        }
    }

    fn prune_dismissals(&mut self, now: Instant) {
        let before = self.settings.dismissed_events.len();
        self.settings.dismissed_events.retain(|d| d.event_end > now);
        if self.settings.dismissed_events.len() != before {
            store::save_settings(&self.settings);
        }
    }

    // MARK: - Ticking

    /// Called every few seconds: redraws on minute boundaries, refreshes on
    /// schedule, and runs due in-app actions.
    pub fn tick(&mut self) {
        let now = Self::now();
        let minute = Local::now().minute();
        if self.last_refresh.is_none_or(|t| (now - t).num_seconds() >= REFRESH_INTERVAL_SECS) {
            self.refresh();
        }
        let meet_stale = self.meet_seen.is_some_and(|t| (now - t).num_seconds() > MEET_REPORT_TTL_SECS);
        if self.signals.meet.is_some() && meet_stale {
            // The host went away without saying so (killed, browser crash).
            self.signals.meet = None;
            self.update_ui();
        }
        if self.last_minute != Some(minute) {
            self.last_minute = Some(minute);
            self.update_ui();
        } else {
            self.run_due_actions();
        }
    }

    pub fn resync_notifications(&mut self) {
        self.notifier.forget_scheduled();
        self.update_ui();
    }

    /// Re-renders the status item and reconciles notifications and actions.
    pub fn update_ui(&mut self) {
        let now = Self::now();
        let visible = self.visible_events();
        let next = next_event(&visible, &self.settings, now, &Local);
        self.watch_call_app();
        let activity = activity::activity(&self.signals, next, now);
        if activity != self.activity {
            crate::calllog::record(&activity, &self.signals, &self.mute_line());
        }
        self.activity = activity;
        let followed = then_event(next, &visible, self.on_unscheduled_call(), &self.settings, now).is_some();
        let presentation =
            with_activity(status_bar_presentation(next, &self.settings, &self.health, now), self.activity, followed, &self.settings);
        let meeting_on = next.is_some_and(|e| e.start - chrono::Duration::minutes(5) <= now && now < e.end);
        self.status.render(&presentation, meeting_on, self.mtm);

        let plans = notify_plan::plan(&visible, &self.settings, now);
        self.notifier.reconcile(&plans, &visible, &self.settings, now);
        if notify_plan::should_clear_delivered(next, &self.settings) {
            self.notifier.clear_delivered();
        }
        self.run_due_actions();
    }

    fn run_due_actions(&mut self) {
        let now = Self::now();
        let visible = self.visible_events();
        let before = (
            self.settings.processed_events_for_auto_join.clone(),
            self.settings.processed_events_for_fullscreen_notification.clone(),
            self.settings.processed_events_for_event_start_script.clone(),
        );
        notify_plan::cleanup_processed(&mut self.settings, now);
        let mut due: Vec<(NotificationKind, Event)> = Vec::new();
        notify_plan::run_due_actions(&visible, &mut self.settings, now, |kind, event| {
            due.push((kind, event.clone()));
            true
        });
        let after = (
            &self.settings.processed_events_for_auto_join,
            &self.settings.processed_events_for_fullscreen_notification,
            &self.settings.processed_events_for_event_start_script,
        );
        if (&before.0, &before.1, &before.2) != after {
            store::save_settings(&self.settings);
        }
        for (kind, event) in due {
            match kind {
                NotificationKind::Fullscreen => self.show_fullscreen(&event),
                NotificationKind::AutoJoin => self.join(&event),
                NotificationKind::ScriptOnStart => {
                    if let Err(e) = scripts::run_event_start(&self.settings.event_start_script, &event) {
                        notify::alert("AppleScript error", &e);
                    }
                }
                NotificationKind::EventStart | NotificationKind::EventEnd => {}
            }
        }
    }

    // MARK: - Calls

    /// The microphone or camera changed: re-read them.
    pub fn calls_changed(&mut self) {
        let reading = self.call_watch.read();
        let now = Self::now();
        self.two_way_since.retain(|id, _| reading.two_way_apps.contains(id));
        for id in &reading.two_way_apps {
            self.two_way_since.entry(id.clone()).or_insert(now);
        }
        let steady_two_way_apps = reading
            .two_way_apps
            .iter()
            .filter(|id| self.two_way_since.get(*id).is_some_and(|t| (now - *t).num_seconds() >= activity::STEADY_TWO_WAY_SECS))
            .cloned()
            .collect();
        let signals = Signals {
            mic_apps: reading.mic_apps,
            two_way_apps: reading.two_way_apps,
            steady_two_way_apps,
            camera_on: reading.camera_on,
            meet: self.signals.meet.clone(),
            app_muted: self.signals.app_muted,
        };
        if signals != self.signals {
            self.signals = signals;
            self.update_ui();
        }
    }

    /// On a call that is not the meeting the status bar shows (and call
    /// status is on): the "then" arrow may point past it.
    fn on_unscheduled_call(&self) -> bool {
        self.settings.show_call_status && self.activity.call.is_some_and(|call| !call.scheduled)
    }

    /// Points the mute reader at the app the call is in (none for Meet,
    /// which reports itself, or when there is no call).
    fn watch_call_app(&mut self) {
        let app = if self.settings.show_call_status { activity::call_app(&self.signals) } else { None };
        if app == self.mute_app {
            return;
        }
        let pid = app.as_deref().and_then(open::running_pid);
        self.mute_detail = match (&app, pid) {
            (Some(_), None) => "not running".into(),
            _ => String::new(),
        };
        self.mute_app = app;
        self.mute_watch.set_target(pid);
        if pid.is_none() {
            self.signals.app_muted = None;
        }
    }

    /// The call app's mute control changed (`None`: unknown); `detail` is
    /// what the reader saw.
    pub fn app_mute_changed(&mut self, muted: Option<bool>, detail: String) {
        // A late report from a call that already ended.
        if self.mute_app.is_none() {
            return;
        }
        let detail_changed = self.mute_detail != detail;
        self.mute_detail = detail;
        if self.signals.app_muted != muted {
            self.signals.app_muted = muted;
            self.update_ui();
        } else if detail_changed {
            crate::calllog::note(&format!("mute button: {}", self.mute_line()));
        }
    }

    /// The call app and what its mute control showed, for the log.
    fn mute_line(&self) -> String {
        match &self.mute_app {
            Some(app) if self.mute_detail.is_empty() => app.clone(),
            Some(app) => format!("{app}: {}", self.mute_detail),
            None => "none".into(),
        }
    }

    /// The Meet extension reported a call (`None`: no call any more).
    pub fn meet_changed(&mut self, meet: Option<MeetCall>) {
        self.meet_seen = Some(Self::now());
        if self.signals.meet != meet {
            self.signals.meet = meet;
            self.update_ui();
        }
    }

    // MARK: - Menu

    /// Rebuilds the status menu (called by AppKit right before it opens):
    /// just the meeting right after, when the click landed on the "↳".
    pub fn rebuild_menu(&mut self) {
        let now = Self::now();
        let visible = self.visible_events();
        let next = next_event(&visible, &self.settings, now, &Local);
        let input = MenuInput {
            events: &visible,
            next_event: next,
            settings: &self.settings,
            health: &self.health,
            provider: self.settings.provider,
            now,
            fantastical_installed: open::app_path("com.flexibits.fantastical2.mac").is_some(),
            activity: self.activity,
            granola_installed: open::app_path(activity::GRANOLA_BUNDLE_ID).is_some(),
        };
        let then = then_event(next, &visible, self.on_unscheduled_call(), &self.settings, now);
        let items = match then {
            Some(then) if self.status.clicked_then_arrow(self.mtm) => menu_model::following_menu(&input, then, &Local),
            _ => menu_model::build(&input, &Local),
        };
        self.menu_actions = menu::render(&self.status.menu, &items, &self.delegate, self.mtm);
    }

    pub fn menu_action(&mut self, tag: isize) {
        if let Some(action) = usize::try_from(tag).ok().and_then(|i| self.menu_actions.get(i)).cloned() {
            self.perform(action);
        }
    }

    pub fn perform(&mut self, action: MenuAction) {
        let now = Self::now();
        let visible = self.visible_events();
        let find = |id: &str| self.events.iter().find(|e| e.id == id).cloned();
        match action {
            MenuAction::JoinEvent { event_id } => {
                if let Some(event) = find(&event_id) {
                    self.join(&event);
                }
            }
            MenuAction::JoinWithAlternateLink { event_id, index } => {
                if let Some(link) = find(&event_id).and_then(|e| e.alternate_links.get(index).cloned()) {
                    self.open_link(&link, None);
                }
            }
            MenuAction::JoinNextMeeting => self.join_next(),
            MenuAction::CreateMeeting => self.create_meeting(),
            MenuAction::OpenMeetingFromClipboard => self.open_from_clipboard(),
            MenuAction::DismissEvent { event_id } => {
                if let Some(event) = find(&event_id) {
                    self.dismiss(&event);
                }
            }
            MenuAction::UndismissEvent { event_id } => {
                self.settings.dismissed_events.retain(|d| d.id != event_id);
                self.settings_changed();
            }
            MenuAction::DismissNextMeeting => {
                if let Some(event) = next_event(&visible, &self.settings, now, &Local).cloned() {
                    self.dismiss(&event);
                }
            }
            MenuAction::RemoveAllDismissals => {
                self.settings.dismissed_events.clear();
                self.settings_changed();
            }
            MenuAction::ToggleMeetingTitle => {
                toggle_meeting_title(&mut self.settings);
                self.settings_changed();
            }
            MenuAction::RefreshSources => self.refresh(),
            MenuAction::ReconnectProvider => self.google_sign_in(true),
            MenuAction::GrantCalendarPermission => eventkit::request_access(),
            MenuAction::OpenPreferences => self.show_preferences(),
            MenuAction::Quit => NSApplication::sharedApplication(self.mtm).terminate(None),
            MenuAction::CopyMeetingLink { event_id } => {
                if let Some(link) = find(&event_id).and_then(|e| e.meeting_link) {
                    util::copy_to_clipboard(link.url.as_str());
                }
            }
            MenuAction::EmailAttendees { event_id } => {
                if let Some(event) = find(&event_id) {
                    open::email_attendees(&event);
                }
            }
            MenuAction::OpenInFantastical { event_id } => {
                if let Some(event) = find(&event_id) {
                    open::in_fantastical(&event);
                }
            }
            MenuAction::OpenBookmark(bookmark) => {
                let service = links::MeetingService::from_id(&bookmark.service);
                if let Ok(url) = url::Url::parse(&bookmark.url) {
                    self.open_link(&MeetingLink { service, url }, None);
                }
            }
            MenuAction::OpenUrl(url) => {
                util::open_url(&url);
            }
            // Granola's own deep link: a new note that starts transcribing.
            MenuAction::RecordWithGranola => {
                util::open_url("granola://new-document?creation_source=meetingbar");
            }
            MenuAction::OpenGranola => {
                util::open_url("granola://");
            }
        }
    }

    // MARK: - Actions

    /// Joins the current-or-next event (menu, notification, URL scheme, hotkey).
    pub fn join_next(&mut self) {
        let visible = self.visible_events();
        match next_event(&visible, &self.settings, Self::now(), &Local).cloned() {
            Some(event) => self.join(&event),
            None => notify::post_message("No upcoming meetings", "There is no current or next meeting to join."),
        }
    }

    pub fn join(&mut self, event: &Event) {
        match opening_action(event.meeting_link.as_ref(), event.url.as_deref(), &event.title, self.settings.run_join_event_script) {
            OpeningAction::OpenMeetingLink { link, run_join_script } => {
                if run_join_script {
                    if let Err(e) = scripts::run(&self.settings.join_event_script) {
                        notify::alert("AppleScript error", &e);
                    }
                }
                self.open_link(link, None);
            }
            OpeningAction::OpenEventUrl(url) => {
                util::open_url(url);
            }
            OpeningAction::NotifyMissingLink { title } => notify::post_message(
                &format!("Ouch! Can't join the {title}"),
                "Link not found, or your meeting service is not yet supported",
            ),
        }
    }

    fn open_link(&self, link: &MeetingLink, explicit_browser: Option<&meetingbar_core::settings::Browser>) {
        let plan = match explicit_browser {
            Some(browser) => links::open_plan_in(link, browser, &self.settings, &open::Apps),
            None => links::open_plan(link, &self.settings, &open::Apps),
        };
        open::execute(&plan);
    }

    pub fn create_meeting(&mut self) {
        match create_meeting_link(self.settings.create_meeting_service, &self.settings.create_meeting_service_url) {
            Some(link) => self.open_link(&link, Some(&self.settings.browser_for_create_meeting.clone())),
            None => notify::post_message(
                "Can't create a meeting",
                "Set a valid custom URL for creating meetings in Preferences → Links.",
            ),
        }
    }

    pub fn open_from_clipboard(&mut self) {
        let text = util::clipboard_text().unwrap_or_default();
        match links::detect_in_text(&text, &self.settings.custom_regexes) {
            Some(link) => self.open_link(&link, None),
            None => notify::post_message(
                "No meeting link in the clipboard",
                "Copy a meeting link, then choose \"Open meeting from clipboard\" again.",
            ),
        }
    }

    pub fn dismiss(&mut self, event: &Event) {
        if !self.settings.is_dismissed(&event.id) {
            self.settings.dismissed_events.push(ProcessedEvent::of(event));
        }
        self.settings_changed();
    }

    pub fn dismiss_by_id(&mut self, event_id: &str) {
        if let Some(event) = self.events.iter().find(|e| e.id == event_id).cloned() {
            self.dismiss(&event);
        }
    }

    pub fn join_by_id(&mut self, event_id: &str) {
        match self.events.iter().find(|e| e.id == event_id).cloned() {
            Some(event) => self.join(&event),
            None => self.join_next(),
        }
    }

    pub fn event(&self, event_id: &str) -> Option<&Event> {
        self.events.iter().find(|e| e.id == event_id)
    }

    fn show_fullscreen(&mut self, event: &Event) {
        self.fullscreen.retain(|w| w.is_visible());
        self.fullscreen.push(fullscreen::Fullscreen::show(event, &self.settings, &self.delegate, self.mtm));
    }

    pub fn join_fullscreen_event(&mut self) {
        let event_id = self.fullscreen.first().map(|w| w.event_id.clone());
        self.close_fullscreen();
        if let Some(event_id) = event_id {
            self.join_by_id(&event_id);
        }
    }

    pub fn close_fullscreen(&mut self) {
        for window in self.fullscreen.drain(..) {
            window.close();
        }
    }

    // MARK: - Settings & providers

    /// Persists settings and re-derives everything from them.
    pub fn settings_changed(&mut self) {
        store::save_settings(&self.settings);
        self.hotkeys.register(&self.settings.shortcuts);
        self.update_ui();
    }

    /// For changes that alter what must be fetched (provider, calendars,
    /// period, custom link regexes).
    pub fn settings_changed_refetch(&mut self) {
        self.settings_changed();
        self.refresh();
    }

    pub fn set_provider(&mut self, provider: Provider) {
        if self.settings.provider == provider {
            return;
        }
        self.settings.provider = provider;
        self.events.clear();
        self.calendars.clear();
        self.health = ProviderHealth::default();
        if provider == Provider::AppleCalendar {
            eventkit::request_access();
        }
        self.settings_changed_refetch();
    }

    pub fn google_sign_in(&mut self, force_consent: bool) {
        self.google.sign_in(force_consent);
    }

    /// Called on the main thread when a sign-in attempt finishes.
    pub fn google_signed_in(&mut self, result: Result<Arc<Session>, GoogleError>) {
        match result {
            Ok(session) => {
                self.google.session = Some(session);
                if self.settings.provider != Provider::Google {
                    self.set_provider(Provider::Google);
                } else {
                    self.refresh();
                }
            }
            Err(GoogleError::Cancelled) => {}
            Err(e) => notify::alert("Google sign-in failed", &e.to_string()),
        }
        prefs::refresh(self);
    }

    pub fn google_sign_out(&mut self) {
        self.google.sign_out();
        self.events.clear();
        self.calendars.clear();
        self.refresh();
    }

    pub fn show_preferences(&mut self) {
        prefs::show(self);
    }

    /// The system woke, the clock/time zone changed or the screen unlocked.
    pub fn system_changed(&mut self) {
        self.last_minute = None;
        self.calls_changed(); // audio devices can change across sleep
        self.refresh();
    }
}

// MARK: - Fetching

pub struct Fetched {
    pub calendars: Vec<Calendar>,
    pub events: Vec<Event>,
}

#[derive(Debug)]
pub enum FetchError {
    AuthRequired(String),
    PermissionRequired(String),
    Transient(String),
}

impl std::fmt::Display for FetchError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            FetchError::AuthRequired(m) | FetchError::PermissionRequired(m) | FetchError::Transient(m) => f.write_str(m),
        }
    }
}

fn fetch_google(session: &Session, selected: &[String], from: Instant, to: Instant, regexes: &[String]) -> Result<Fetched, FetchError> {
    let map = |e: GoogleError| match e {
        GoogleError::AuthRequired(m) => FetchError::AuthRequired(m),
        other => FetchError::Transient(other.to_string()),
    };
    let calendars = session.calendars().map_err(map)?;
    let chosen: Vec<Calendar> = calendars.iter().filter(|c| selected.contains(&c.id)).cloned().collect();
    let events = if chosen.is_empty() { Vec::new() } else { session.events(&chosen, from, to, regexes, &Local).map_err(map)? };
    Ok(Fetched { calendars, events })
}

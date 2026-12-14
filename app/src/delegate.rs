//! The one Objective-C class: application, menu and notification-center
//! delegate, and target of every menu item, button, timer and URL event.
//! Each method forwards to [`App`] through [`with_app`].

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2::{define_class, msg_send, sel, MainThreadMarker, MainThreadOnly, Message};
use objc2_app_kit::{NSApplication, NSApplicationDelegate, NSMenu, NSMenuDelegate, NSMenuItem, NSWorkspace};
use objc2_foundation::{
    NSAppleEventDescriptor, NSAppleEventManager, NSCalendarDayChangedNotification, NSDistributedNotificationCenter,
    NSNotification, NSNotificationCenter, NSNotificationSuspensionBehavior, NSObject, NSObjectProtocol, NSString,
    NSSystemClockDidChangeNotification, NSSystemTimeZoneDidChangeNotification, NSTimer,
};
use objc2_user_notifications::{
    UNNotification, UNNotificationPresentationOptions, UNNotificationResponse, UNUserNotificationCenter,
    UNUserNotificationCenterDelegate,
};

use crate::app::{self, with_app, App};
use crate::notify;

/// `kInternetEventClass` / `kAEGetURL` ('GURL') and `keyDirectObject` ('----').
const GURL: u32 = u32::from_be_bytes(*b"GURL");
const DIRECT_OBJECT: u32 = u32::from_be_bytes(*b"----");

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "MBDelegate"]
    pub struct Delegate;

    unsafe impl NSObjectProtocol for Delegate {}

    unsafe impl NSApplicationDelegate for Delegate {
        #[unsafe(method(applicationDidFinishLaunching:))]
        fn did_finish_launching(&self, _notification: &NSNotification) {
            let mtm = self.mtm();
            app::install(App::new(mtm, self.retain()));
            self.observe_system();
            let timer = unsafe {
                NSTimer::scheduledTimerWithTimeInterval_target_selector_userInfo_repeats(5.0, self, sel!(tick:), None, true)
            };
            timer.setTolerance(1.0);
            with_app(|app| app.start());
        }

        #[unsafe(method(applicationShouldHandleReopen:hasVisibleWindows:))]
        fn should_reopen(&self, _app: &NSApplication, _visible: bool) -> bool {
            with_app(|app| app.show_preferences());
            false
        }
    }

    unsafe impl NSMenuDelegate for Delegate {
        #[unsafe(method(menuNeedsUpdate:))]
        fn menu_needs_update(&self, menu: &NSMenu) {
            // Only the status menu itself is rebuilt (submenus are static).
            if unsafe { menu.supermenu() }.is_none() {
                with_app(|app| app.rebuild_menu());
            }
        }
    }

    unsafe impl UNUserNotificationCenterDelegate for Delegate {
        #[unsafe(method(userNotificationCenter:willPresentNotification:withCompletionHandler:))]
        fn will_present(
            &self,
            _center: &UNUserNotificationCenter,
            _notification: &UNNotification,
            handler: &block2::DynBlock<dyn Fn(UNNotificationPresentationOptions)>,
        ) {
            handler.call((UNNotificationPresentationOptions::Banner
                | UNNotificationPresentationOptions::List
                | UNNotificationPresentationOptions::Sound,));
        }

        #[unsafe(method(userNotificationCenter:didReceiveNotificationResponse:withCompletionHandler:))]
        fn did_receive(
            &self,
            _center: &UNUserNotificationCenter,
            response: &UNNotificationResponse,
            handler: &block2::DynBlock<dyn Fn()>,
        ) {
            let (action, event_id) = notify::response_parts(response);
            with_app(move |app| notify::handle_response(app, &action, event_id.as_deref()));
            handler.call(());
        }
    }

    impl Delegate {
        #[unsafe(method(menuAction:))]
        fn menu_action(&self, sender: &NSMenuItem) {
            let tag = sender.tag();
            with_app(move |app| app.menu_action(tag));
        }

        #[unsafe(method(tick:))]
        fn tick(&self, _timer: &NSTimer) {
            with_app(|app| app.tick());
        }

        #[unsafe(method(systemChanged:))]
        fn system_changed(&self, _notification: &NSNotification) {
            with_app(|app| app.system_changed());
        }

        /// A report from the Google Meet extension, via `meetingbar-meet-host`.
        #[unsafe(method(meetChanged:))]
        fn meet_changed(&self, notification: &NSNotification) {
            let json = notification.object().and_then(|o| o.downcast::<NSString>().ok()).map(|s| s.to_string());
            if let Some(report) = json.as_deref().and_then(meetingbar_core::activity::parse_meet_report) {
                with_app(move |app| app.meet_changed(report));
            }
        }

        #[unsafe(method(handleGetURLEvent:withReplyEvent:))]
        fn handle_url(&self, event: &NSAppleEventDescriptor, _reply: &NSAppleEventDescriptor) {
            let url = event.paramDescriptorForKeyword(DIRECT_OBJECT).and_then(|d| d.stringValue());
            if let Some(url) = url {
                let url = url.to_string();
                with_app(move |app| handle_url(app, &url));
            }
        }

        /// Fullscreen notification and Preferences buttons route here by tag.
        #[unsafe(method(buttonAction:))]
        fn button_action(&self, sender: &AnyObject) {
            let tag: isize = unsafe { msg_send![sender, tag] };
            let sender = sender.retain();
            with_app(move |app| crate::ui_action(app, tag, &sender));
        }
    }
);

impl Delegate {
    pub fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(());
        unsafe { msg_send![super(this), init] }
    }

    pub fn as_menu_delegate(&self) -> &ProtocolObject<dyn NSMenuDelegate> {
        ProtocolObject::from_ref(self)
    }

    /// Refresh on wake, unlock, clock/time-zone/day changes and calendar edits,
    /// and receive `meetingbar://` URLs.
    fn observe_system(&self) {
        let workspace = NSWorkspace::sharedWorkspace().notificationCenter();
        let default = NSNotificationCenter::defaultCenter();
        unsafe {
            for name in [
                objc2_app_kit::NSWorkspaceDidWakeNotification,
                objc2_app_kit::NSWorkspaceSessionDidBecomeActiveNotification,
            ] {
                workspace.addObserver_selector_name_object(self, sel!(systemChanged:), Some(name), None);
            }
            for name in [
                NSSystemTimeZoneDidChangeNotification,
                NSCalendarDayChangedNotification,
                NSSystemClockDidChangeNotification,
                objc2_event_kit::EKEventStoreChangedNotification,
            ] {
                default.addObserver_selector_name_object(self, sel!(systemChanged:), Some(name), None);
            }
            NSDistributedNotificationCenter::defaultCenter().addObserver_selector_name_object_suspensionBehavior(
                self,
                sel!(meetChanged:),
                Some(&crate::util::ns(crate::meet::NOTIFICATION)),
                None,
                NSNotificationSuspensionBehavior::DeliverImmediately,
            );
            NSAppleEventManager::sharedAppleEventManager().setEventHandler_andSelector_forEventClass_andEventID(
                self,
                sel!(handleGetURLEvent:withReplyEvent:),
                GURL,
                GURL,
            );
        }
    }
}

/// `meetingbar://` automation, e.g. for Raycast quicklinks or scripts:
/// `open meetingbar://join`.
fn handle_url(app: &mut App, url: &str) {
    let command = url.strip_prefix("meetingbar://").unwrap_or("").trim_end_matches('/');
    match command {
        "preferences" | "settings" => app.show_preferences(),
        "join" | "join-next" => app.join_next(),
        "create-meeting" | "create" => app.create_meeting(),
        "open-clipboard" => app.open_from_clipboard(),
        "dismiss" | "dismiss-next" => app.perform(meetingbar_core::menu_model::MenuAction::DismissNextMeeting),
        "toggle-title" => app.perform(meetingbar_core::menu_model::MenuAction::ToggleMeetingTitle),
        "refresh" => app.refresh(),
        _ => {}
    }
}

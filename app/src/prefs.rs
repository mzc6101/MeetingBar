//! The Preferences window: General, Calendars, Appearance, Notifications,
//! Links and Advanced tabs, built from plain AppKit controls.
//!
//! Every control is bound to a closure (by `tag`) that updates the settings;
//! structural changes (provider, calendars, browsers, bookmarks, shortcuts)
//! rebuild the window, keeping the selected tab.

use std::rc::Rc;

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Sel};
use objc2::{msg_send, sel, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSApplication, NSBackingStoreType, NSButton, NSColor, NSControlStateValueOn, NSEvent, NSEventMask, NSFont,
    NSLayoutAttribute, NSOpenPanel, NSPopUpButton, NSScrollView, NSStackView, NSTabView, NSTabViewItem, NSTextField,
    NSTextView, NSUserInterfaceLayoutOrientation, NSView, NSWindow, NSWindowStyleMask,
};
use objc2_foundation::{NSArray, NSEdgeInsets, NSPoint, NSRect, NSSize, NSString};

use meetingbar_core::links::{self, MeetingService, OpeningMode};
use meetingbar_core::model::Calendar;
use meetingbar_core::settings::*;

use crate::app::{with_app, App};
use crate::hotkeys;
use crate::util::{ns, on_main};
use crate::{login, notify, scripts};

/// Tags below this belong to other windows (see `ui_action`).
const TAG_BASE: isize = 2000;
const WIDTH: f64 = 700.0;
const HEIGHT: f64 = 600.0;
const LABEL_WIDTH: f64 = 230.0;

type Handler = Rc<dyn Fn(&mut App, &AnyObject)>;

pub struct Prefs {
    window: Retained<NSWindow>,
    handlers: Vec<Handler>,
    selected_tab: isize,
    recording: Option<Retained<AnyObject>>,
}

impl Prefs {
    pub fn new(app: &App) -> Prefs {
        let mtm = app.mtm;
        let style = NSWindowStyleMask::Titled | NSWindowStyleMask::Closable | NSWindowStyleMask::Miniaturizable;
        let window = unsafe {
            NSWindow::initWithContentRect_styleMask_backing_defer(
                NSWindow::alloc(mtm),
                NSRect::new(NSPoint::ZERO, NSSize::new(WIDTH, HEIGHT)),
                style,
                NSBackingStoreType::Buffered,
                false,
            )
        };
        unsafe { window.setReleasedWhenClosed(false) };
        window.setTitle(&ns("MeetingBar Preferences"));
        window.center();
        Prefs { window, handlers: Vec::new(), selected_tab: 0, recording: None }
    }
}

/// Shows (building on first use) and focuses the window.
pub fn show(app: &mut App) {
    if app.prefs.is_none() {
        app.prefs = Some(Prefs::new(app));
    }
    rebuild(app);
    if let Some(prefs) = &app.prefs {
        NSApplication::sharedApplication(app.mtm).activate();
        prefs.window.makeKeyAndOrderFront(None);
    }
}

/// Re-renders an open window from the current state.
pub fn refresh(app: &mut App) {
    if app.prefs.as_ref().is_some_and(|p| p.window.isVisible()) {
        rebuild(app);
    }
}

fn rebuild(app: &mut App) {
    let Some(mut prefs) = app.prefs.take() else { return };
    if let Some(item) = prefs.window.contentView().and_then(|v| v.subviews().firstObject()) {
        if let Ok(tabs) = item.downcast::<NSTabView>() {
            if let Some(selected) = tabs.selectedTabViewItem() {
                prefs.selected_tab = tabs.indexOfTabViewItem(&selected);
            }
        }
    }
    prefs.handlers.clear();
    let mut b = Builder { mtm: app.mtm, target: Retained::into_super(app.delegate.clone()), handlers: Vec::new() };
    let tabs = NSTabView::new(app.mtm);
    tabs.setFrame(NSRect::new(NSPoint::new(8.0, 8.0), NSSize::new(WIDTH - 16.0, HEIGHT - 16.0)));
    for (label, rows) in [
        ("General", general(&mut b, app)),
        ("Calendars", calendars(&mut b, app)),
        ("Appearance", appearance(&mut b, app)),
        ("Notifications", notifications(&mut b, app)),
        ("Links", links_tab(&mut b, app)),
        ("Advanced", advanced(&mut b, app)),
    ] {
        let item = NSTabViewItem::new();
        item.setLabel(&ns(label));
        item.setView(Some(&scroll(rows, app.mtm)));
        tabs.addTabViewItem(&item);
    }
    tabs.selectTabViewItemAtIndex(prefs.selected_tab.max(0));
    let content = NSView::initWithFrame(NSView::alloc(app.mtm), NSRect::new(NSPoint::ZERO, NSSize::new(WIDTH, HEIGHT)));
    content.addSubview(&tabs);
    prefs.window.setContentView(Some(&content));
    prefs.handlers = b.handlers;
    app.prefs = Some(prefs);
}

/// A control in the window fired.
pub fn handle(app: &mut App, tag: isize, sender: &AnyObject) {
    let handler = app.prefs.as_ref().and_then(|p| p.handlers.get((tag - TAG_BASE) as usize).cloned());
    if let Some(handler) = handler {
        handler(app, sender);
    }
}

fn scroll(rows: Vec<Retained<NSView>>, mtm: MainThreadMarker) -> Retained<NSScrollView> {
    let stack = NSStackView::stackViewWithViews(&NSArray::from_retained_slice(&rows), mtm);
    stack.setOrientation(NSUserInterfaceLayoutOrientation::Vertical);
    stack.setAlignment(NSLayoutAttribute::Leading);
    stack.setSpacing(10.0);
    stack.setEdgeInsets(NSEdgeInsets { top: 16.0, left: 16.0, bottom: 16.0, right: 16.0 });
    let size = NSSize::new(WIDTH - 40.0, stack.fittingSize().height);
    stack.setFrame(NSRect::new(NSPoint::ZERO, size));
    // A flipped document view starts at the top, scrolled to the top.
    let document = FlippedView::new(mtm, size);
    document.addSubview(&stack);
    let scroll = NSScrollView::initWithFrame(NSScrollView::alloc(mtm), NSRect::new(NSPoint::ZERO, NSSize::new(WIDTH - 40.0, HEIGHT - 60.0)));
    scroll.setHasVerticalScroller(true);
    scroll.setDrawsBackground(false);
    scroll.setDocumentView(Some(&document));
    scroll
}

objc2::define_class!(
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "MBFlippedView"]
    struct FlippedView;

    impl FlippedView {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }
    }
);

impl FlippedView {
    fn new(mtm: MainThreadMarker, size: NSSize) -> Retained<FlippedView> {
        let this = Self::alloc(mtm).set_ivars(());
        unsafe { msg_send![super(this), initWithFrame: NSRect::new(NSPoint::ZERO, size)] }
    }
}

// MARK: - Controls

fn label(mtm: MainThreadMarker, text: &str) -> Retained<NSTextField> {
    NSTextField::labelWithString(&ns(text), mtm)
}

fn header(mtm: MainThreadMarker, text: &str) -> Retained<NSView> {
    let label = label(mtm, text);
    label.setFont(Some(&NSFont::boldSystemFontOfSize(13.0)));
    view(label)
}

fn note(mtm: MainThreadMarker, text: &str) -> Retained<NSView> {
    let label = NSTextField::wrappingLabelWithString(&ns(text), mtm);
    label.setFont(Some(&NSFont::systemFontOfSize(11.0)));
    label.setTextColor(Some(&NSColor::secondaryLabelColor()));
    label.setPreferredMaxLayoutWidth(WIDTH - 80.0);
    view(label)
}

/// "Label:   [controls…]".
fn row(mtm: MainThreadMarker, title: &str, controls: Vec<Retained<NSView>>) -> Retained<NSView> {
    let l = label(mtm, title);
    l.setAlignment(objc2_app_kit::NSTextAlignment::Right);
    let l = view(l);
    unsafe {
        let width: Retained<AnyObject> = msg_send![&*l, widthAnchor];
        let c: Retained<AnyObject> = msg_send![&*width, constraintEqualToConstant: LABEL_WIDTH];
        let _: () = msg_send![&*c, setActive: true];
    }
    let mut views = vec![l];
    views.extend(controls);
    let stack = NSStackView::stackViewWithViews(&NSArray::from_retained_slice(&views), mtm);
    stack.setSpacing(8.0);
    view(stack)
}

fn hstack(mtm: MainThreadMarker, views: Vec<Retained<NSView>>) -> Retained<NSView> {
    let stack = NSStackView::stackViewWithViews(&NSArray::from_retained_slice(&views), mtm);
    stack.setSpacing(8.0);
    view(stack)
}


/// Upcasts a control to `NSView` (every caller passes an `NSView` subclass).
fn view<T: objc2::ClassType>(v: Retained<T>) -> Retained<NSView> {
    unsafe { Retained::cast_unchecked(v) }
}

struct Builder {
    mtm: MainThreadMarker,
    target: Retained<NSObject>,
    handlers: Vec<Handler>,
}

use objc2_foundation::NSObject;

impl Builder {
    fn bind(&mut self, control: &AnyObject, handler: impl Fn(&mut App, &AnyObject) + 'static) {
        let tag = TAG_BASE + self.handlers.len() as isize;
        self.handlers.push(Rc::new(handler));
        let action: Sel = sel!(buttonAction:);
        unsafe {
            let _: () = msg_send![control, setTag: tag];
            let _: () = msg_send![control, setTarget: &*self.target];
            let _: () = msg_send![control, setAction: action];
        }
    }

    fn checkbox(&mut self, title: &str, on: bool, set: impl Fn(&mut App, bool) + 'static) -> Retained<NSView> {
        let b = unsafe { NSButton::checkboxWithTitle_target_action(&ns(title), None, None, self.mtm) };
        b.setState(if on { NSControlStateValueOn } else { 0 });
        self.bind(&b, move |app, sender| {
            let state: isize = unsafe { msg_send![sender, state] };
            set(app, state == NSControlStateValueOn);
        });
        view(b)
    }

    fn button(&mut self, title: &str, action: impl Fn(&mut App) + 'static) -> Retained<NSView> {
        let b = unsafe { NSButton::buttonWithTitle_target_action(&ns(title), None, None, self.mtm) };
        self.bind(&b, move |app, _| action(app));
        view(b)
    }

    fn popup(&mut self, options: &[String], selected: Option<usize>, set: impl Fn(&mut App, usize) + 'static) -> Retained<NSView> {
        let p = NSPopUpButton::initWithFrame_pullsDown(NSPopUpButton::alloc(self.mtm), NSRect::ZERO, false);
        let titles: Vec<Retained<NSString>> = options.iter().map(|o| ns(o)).collect();
        p.addItemsWithTitles(&NSArray::from_retained_slice(&titles));
        p.selectItemAtIndex(selected.map_or(-1, |i| i as isize));
        self.bind(&p, move |app, sender| {
            let index: isize = unsafe { msg_send![sender, indexOfSelectedItem] };
            if index >= 0 {
                set(app, index as usize);
            }
        });
        view(p)
    }

    /// A popup over enum values; saves and re-derives on change.
    fn choice<T: Copy + PartialEq + 'static>(
        &mut self,
        options: &[(T, &str)],
        current: T,
        set: fn(&mut Settings, T),
        refetch: bool,
    ) -> Retained<NSView> {
        let values: Vec<T> = options.iter().map(|(v, _)| *v).collect();
        let labels: Vec<String> = options.iter().map(|(_, l)| l.to_string()).collect();
        let selected = values.iter().position(|v| *v == current);
        self.popup(&labels, selected, move |app, i| {
            set(&mut app.settings, values[i]);
            if refetch { app.settings_changed_refetch() } else { app.settings_changed() }
        })
    }

    fn time_before(&mut self, current: SecondsBefore, set: fn(&mut Settings, SecondsBefore), at: &str) -> Retained<NSView> {
        let options = [(AT_START, at), (60, "1 minute before"), (180, "3 minutes before"), (300, "5 minutes before")];
        let current = if TIME_BEFORE_OPTIONS.contains(&current) { current } else { AT_START };
        self.choice(&options, current, set, false)
    }

    /// A text field that commits on Return or when it loses focus.
    fn text(&mut self, value: &str, placeholder: &str, width: f64, set: impl Fn(&mut App, String) + 'static) -> Retained<NSView> {
        let f = NSTextField::textFieldWithString(&ns(value), self.mtm);
        f.setPlaceholderString(Some(&ns(placeholder)));
        if let Some(cell) = f.cell() {
            cell.setSendsActionOnEndEditing(true);
        }
        unsafe {
            let width_anchor: Retained<AnyObject> = msg_send![&*f, widthAnchor];
            let c: Retained<AnyObject> = msg_send![&*width_anchor, constraintEqualToConstant: width];
            let _: () = msg_send![&*c, setActive: true];
        }
        self.bind(&f, move |app, sender| {
            let s: Retained<NSString> = unsafe { msg_send![sender, stringValue] };
            set(app, s.to_string());
        });
        view(f)
    }

    fn number(&mut self, value: i64, min: i64, max: i64, set: impl Fn(&mut App, i64) + 'static) -> Retained<NSView> {
        self.text(&value.to_string(), "", 50.0, move |app, s| {
            if let Ok(n) = s.trim().parse::<i64>() {
                set(app, n.clamp(min, max));
                if n < min || n > max {
                    refresh(app);
                }
            } else {
                refresh(app);
            }
        })
    }

    /// A multi-line plain-text editor with a Save button.
    fn editor(&mut self, value: &str, height: f64, save_title: &str, save: impl Fn(&mut App, String) + 'static) -> Vec<Retained<NSView>> {
        let scroll = NSTextView::scrollableTextView(self.mtm);
        scroll.setFrameSize(NSSize::new(WIDTH - 80.0, height));
        unsafe {
            for (anchor, value) in [(sel!(widthAnchor), WIDTH - 80.0), (sel!(heightAnchor), height)] {
                let a: Retained<AnyObject> = msg_send![&*scroll, performSelector: anchor];
                let c: Retained<AnyObject> = msg_send![&*a, constraintEqualToConstant: value];
                let _: () = msg_send![&*c, setActive: true];
            }
        }
        scroll.setBorderType(objc2_app_kit::NSBorderType::BezelBorder);
        let text_view: Retained<NSTextView> = scroll.documentView().map(|v| unsafe { Retained::cast_unchecked(v) }).expect("text view");
        text_view.setRichText(false);
        text_view.setAutomaticQuoteSubstitutionEnabled(false);
        text_view.setAutomaticDashSubstitutionEnabled(false);
        text_view.setAllowsUndo(true);
        text_view.setFont(Some(&NSFont::monospacedSystemFontOfSize_weight(12.0, 0.0)));
        text_view.setString(&ns(value));
        let tv = text_view.clone();
        let button = self.button(save_title, move |app| save(app, tv.string().to_string()));
        vec![view(scroll), button]
    }
}

fn lines(text: &str) -> Vec<String> {
    text.lines().map(str::trim).filter(|l| !l.is_empty()).map(String::from).collect()
}

// MARK: - General

fn general(b: &mut Builder, app: &App) -> Vec<Retained<NSView>> {
    let s = &app.settings;
    let mut rows = vec![header(b.mtm, "General")];
    rows.push(b.checkbox("Launch MeetingBar at login", login::is_enabled() || s.launch_at_login, |app, on| {
        if let Err(e) = login::set_enabled(on) {
            notify::alert("Can't change the login item", &e);
        }
        app.settings.launch_at_login = login::is_enabled();
        app.settings_changed();
        refresh(app);
    }));

    rows.push(header(b.mtm, "Keyboard Shortcuts"));
    let shortcuts: [(&str, ShortcutField); 5] = [
        ("Open menu:", |s| &mut s.open_menu),
        ("Join next meeting:", |s| &mut s.join_event),
        ("Create meeting:", |s| &mut s.create_meeting),
        ("Join meeting from clipboard:", |s| &mut s.open_clipboard),
        ("Toggle title visibility in status bar:", |s| &mut s.toggle_meeting_title),
    ];
    let recording = app.prefs.as_ref().is_some_and(|p| p.recording.is_some());
    for (label, field) in shortcuts {
        let mut copy = s.shortcuts.clone();
        let current = *field(&mut copy);
        let title = match current {
            Some(shortcut) => hotkeys::describe(shortcut),
            None => "Record Shortcut".into(),
        };
        let record = b.button(&title, move |app| record_shortcut(app, field));
        let clear = b.button("Clear", move |app| {
            *field(&mut app.settings.shortcuts) = None;
            app.settings_changed();
            refresh(app);
        });
        rows.push(row(b.mtm, label, vec![record, clear]));
    }
    rows.push(note(b.mtm, if recording {
        "Press the new shortcut (with ⌘, ⌃ or ⌥), or Esc to cancel."
    } else {
        "Shortcuts work everywhere while MeetingBar is running."
    }));

    rows.push(header(b.mtm, "About"));
    rows.push(note(b.mtm, &format!(
        "MeetingBar {} — a Rust rewrite of MeetingBar, the open-source app by Andrii Leitsius.",
        env!("CARGO_PKG_VERSION")
    )));
    rows.push(hstack(b.mtm, vec![
        b.button("GitHub", |_| {
            crate::util::open_url("https://github.com/leits/MeetingBar");
        }),
        b.button("Quit MeetingBar", |app| NSApplication::sharedApplication(app.mtm).terminate(None)),
    ]));
    rows
}

type ShortcutField = fn(&mut Shortcuts) -> &mut Option<Shortcut>;

/// Captures the next key press with a modifier as the shortcut for `field`.
fn record_shortcut(app: &mut App, field: ShortcutField) {
    let Some(prefs) = app.prefs.as_mut() else { return };
    if let Some(monitor) = prefs.recording.take() {
        unsafe { NSEvent::removeMonitor(&monitor) };
    }
    let handler = RcBlock::new(move |event: std::ptr::NonNull<NSEvent>| -> *mut NSEvent {
        let event = unsafe { event.as_ref() };
        let code = event.keyCode() as u32;
        let modifiers = hotkeys::carbon_modifiers(event.modifierFlags());
        let cancel = code == 53;
        // Shift alone is not enough for a global shortcut.
        let accept = !cancel && modifiers & !0x200 != 0;
        if cancel || accept {
            on_main(move || {
                with_app(move |app| {
                    if let Some(monitor) = app.prefs.as_mut().and_then(|p| p.recording.take()) {
                        unsafe { NSEvent::removeMonitor(&monitor) };
                    }
                    if accept {
                        *field(&mut app.settings.shortcuts) = Some(Shortcut { key_code: code, modifiers });
                        app.settings_changed();
                    }
                    refresh(app);
                })
            });
            return std::ptr::null_mut();
        }
        event as *const NSEvent as *mut NSEvent
    });
    prefs.recording = unsafe { NSEvent::addLocalMonitorForEventsMatchingMask_handler(NSEventMask::KeyDown, &handler) };
    refresh(app);
}

// MARK: - Calendars

fn calendars(b: &mut Builder, app: &App) -> Vec<Retained<NSView>> {
    let s = &app.settings;
    let mut rows = vec![header(b.mtm, "Calendar Source")];
    let providers = [(Provider::Google, "Google Calendar"), (Provider::AppleCalendar, "macOS Calendar")];
    let labels: Vec<String> = providers.iter().map(|(_, l)| l.to_string()).collect();
    let selected = providers.iter().position(|(p, _)| *p == s.provider);
    rows.push(row(b.mtm, 
        "Select calendar source:",
        vec![b.popup(&labels, selected, move |app, i| {
            app.set_provider(providers[i].0);
            refresh(app);
        })],
    ));

    match s.provider {
        Provider::Google => {
            let account = match (app.google.email(), app.google.is_signing_in()) {
                (_, true) => "Waiting for Google sign-in in your browser…".to_string(),
                (Some(email), false) => format!("Signed in as {email}"),
                (None, false) if app.google.session.is_some() => "Signed in".to_string(),
                (None, false) => "Not signed in".to_string(),
            };
            let mut controls = vec![view(label(b.mtm, &account))];
            if app.google.session.is_some() {
                controls.push(b.button("Change Google Account", |app| {
                    app.google_sign_in(true);
                    refresh(app);
                }));
                controls.push(b.button("Sign Out", |app| {
                    app.google_sign_out();
                    refresh(app);
                }));
            } else {
                controls.push(b.button("Sign in with Google", |app| {
                    app.google_sign_in(true);
                    refresh(app);
                }));
            }
            rows.push(row(b.mtm, "Google account:", controls));
        }
        Provider::AppleCalendar => {
            if app.health.calendar_permission_required {
                rows.push(row(b.mtm, 
                    "Access:",
                    vec![b.button("Grant Calendar Access", |_| crate::eventkit::request_access())],
                ));
            }
        }
    }
    let status = if app.health.is_ok() {
        match app.health.last_successful_refresh {
            Some(t) => format!("Updated at {}", t.with_timezone(&chrono::Local).format("%H:%M")),
            None => "Not updated yet".into(),
        }
    } else {
        app.health.last_error.clone().unwrap_or_else(|| "Can't update meetings".into())
    };
    rows.push(row(b.mtm, "Status:", vec![view(label(b.mtm, &status)), b.button("Refresh", |app| app.refresh())]));

    rows.push(header(b.mtm, "Select calendars to show meetings in the menu bar"));
    if app.calendars.is_empty() {
        rows.push(note(b.mtm, "No calendars yet. Connect a calendar source above."));
    }
    let mut sources: Vec<&str> = app.calendars.iter().map(|c| c.source.as_str()).collect();
    sources.dedup();
    for source in sources {
        rows.push(view(label(b.mtm, if source.is_empty() { "Calendars" } else { source })));
        for calendar in app.calendars.iter().filter(|c| c.source == source) {
            rows.push(calendar_checkbox(b, calendar, s));
        }
    }
    let missing: Vec<String> = s
        .selected_calendars()
        .iter()
        .filter(|id| !app.calendars.is_empty() && !app.calendars.iter().any(|c| &c.id == *id))
        .cloned()
        .collect();
    if !missing.is_empty() {
        rows.push(note(b.mtm, &format!("Unavailable selected calendars: {}", missing.join(", "))));
        rows.push(b.button("Remove unavailable calendars", move |app| {
            let provider = app.settings.provider;
            if let Some(ids) = app.settings.selected_calendar_ids.get_mut(&provider) {
                ids.retain(|id| !missing.contains(id));
            }
            app.settings_changed_refetch();
            refresh(app);
        }));
    }
    rows
}

fn calendar_checkbox(b: &mut Builder, calendar: &Calendar, s: &Settings) -> Retained<NSView> {
    let id = calendar.id.clone();
    let on = s.selected_calendars().contains(&calendar.id);
    let row = b.checkbox(&calendar.title, on, move |app, on| {
        let provider = app.settings.provider;
        let ids = app.settings.selected_calendar_ids.entry(provider).or_default();
        ids.retain(|x| x != &id);
        if on {
            ids.push(id.clone());
        }
        app.settings_changed_refetch();
    });
    let dot = NSTextField::labelWithString(&ns("●"), b.mtm);
    dot.setTextColor(Some(&crate::util::color(calendar.color)));
    hstack(b.mtm, vec![view(dot), row])
}

// MARK: - Appearance

fn appearance(b: &mut Builder, app: &App) -> Vec<Retained<NSView>> {
    use EventTitleFormat as F;
    let s = &app.settings;
    let mut rows = vec![header(b.mtm, "Status bar")];
    rows.push(row(b.mtm, 
        "Icon:",
        vec![b.choice(
            &[
                (EventTitleIconFormat::Calendar, "Calendar"),
                (EventTitleIconFormat::AppIcon, "MeetingBar"),
                (EventTitleIconFormat::EventType, "Event-specific icon (e.g. MS Teams)"),
                (EventTitleIconFormat::None, "No icon"),
            ],
            s.event_title_icon_format,
            |s, v| s.event_title_icon_format = v,
            false,
        )],
    ));
    let length = s.statusbar_event_title_length as i64;
    rows.push(row(b.mtm, 
        "Title:",
        vec![
            b.choice(
                &[(F::Show, "event title"), (F::Generic, "generic title (Meeting)"), (F::Dot, "dot (•)"), (F::None, "hide")],
                presentation_title_format(s),
                |s, v| {
                    s.event_title_format = v;
                    s.hide_meeting_title = false;
                },
                false,
            ),
            view(label(b.mtm, "shorten to")),
            b.number(length, STATUSBAR_TITLE_LENGTH_MIN as i64, STATUSBAR_TITLE_LENGTH_MAX as i64, |app, n| {
                app.settings.statusbar_event_title_length = n as usize;
                app.settings_changed();
            }),
            view(label(b.mtm, "characters")),
        ],
    ));
    rows.push(row(b.mtm, 
        "Time:",
        vec![b.choice(
            &[
                (EventTimeFormat::Show, "show"),
                (EventTimeFormat::ShowUnderTitle, "show under title"),
                (EventTimeFormat::Hide, "hide"),
            ],
            s.event_time_format,
            |s, v| s.event_time_format = v,
            false,
        )],
    ));
    rows.push(row(b.mtm, 
        "Show the next event only within:",
        vec![
            b.checkbox("", s.show_event_max_time_until_event_enabled, |app, on| {
                app.settings.show_event_max_time_until_event_enabled = on;
                app.settings_changed();
            }),
            b.number(s.show_event_max_time_until_event_threshold, 1, 720, |app, n| {
                app.settings.show_event_max_time_until_event_threshold = n;
                app.settings_changed();
            }),
            view(label(b.mtm, "minutes")),
        ],
    ));
    rows.push(row(b.mtm, 
        "Ongoing event:",
        vec![b.choice(
            &[
                (OngoingEventVisibility::HideImmediateAfter, "hide after start"),
                (OngoingEventVisibility::ShowTenMinAfter, "hide 10 min after start"),
                (OngoingEventVisibility::ShowTenMinBeforeNext, "hide 10 min before next event"),
            ],
            s.ongoing_event_visibility,
            |s, v| s.ongoing_event_visibility = v,
            false,
        )],
    ));

    rows.push(b.checkbox("Show call status: camera, mic and Granola recording", s.show_call_status, |app, on| {
        app.settings.show_call_status = on;
        app.settings_changed();
    }));
    rows.push(row(b.mtm,
        "Back-to-back meetings:",
        vec![b.choice(
            &[(0, "off"), (5, "↳ when the next starts within 5 min"), (10, "↳ within 10 min"), (15, "↳ within 15 min"), (30, "↳ within 30 min")],
            if [0, 5, 10, 15, 30].contains(&s.back_to_back_minutes) { s.back_to_back_minutes } else { 15 },
            |s, v| s.back_to_back_minutes = v,
            false,
        )],
    ));
    rows.push(header(b.mtm, "Menu"));
    rows.push(row(b.mtm, 
        "Shorten event titles to:",
        vec![
            b.checkbox("", s.shorten_event_title, |app, on| {
                app.settings.shorten_event_title = on;
                app.settings_changed();
            }),
            b.number(s.menu_event_title_length as i64, 5, 200, |app, n| {
                app.settings.menu_event_title_length = n as usize;
                app.settings_changed();
            }),
            view(label(b.mtm, "characters")),
        ],
    ));
    for (title, on, set) in [
        ("Show event details as a submenu", s.show_event_details, (|s: &mut Settings, v| s.show_event_details = v) as fn(&mut Settings, bool)),
        ("Show the day timeline", s.show_timeline_in_menu, |s, v| s.show_timeline_in_menu = v),
        ("Show meeting service icons", s.show_meeting_service_icon, |s, v| s.show_meeting_service_icon = v),
        ("Show calendar colours", s.show_event_calendar_color, |s, v| s.show_event_calendar_color = v),
        ("Show end times", s.show_event_end_time, |s, v| s.show_event_end_time = v),
    ] {
        rows.push(b.checkbox(title, on, move |app, on| {
            set(&mut app.settings, on);
            app.settings_changed();
        }));
    }
    rows.push(row(b.mtm, 
        "Time format:",
        vec![b.choice(&[(TimeFormat::AmPm, "12-hour (AM/PM)"), (TimeFormat::Military, "24-hour")], s.time_format, |s, v| s.time_format = v, false)],
    ));

    rows.push(header(b.mtm, "Events"));
    rows.push(row(b.mtm, 
        "Show events for:",
        vec![b.choice(
            &[(ShowEventsForPeriod::Today, "today"), (ShowEventsForPeriod::TodayAndTomorrow, "today and tomorrow")],
            s.show_events_for_period,
            |s, v| s.show_events_for_period = v,
            true,
        )],
    ));
    rows.push(row(b.mtm, 
        "All-day events:",
        vec![b.choice(
            &[
                (AllDayEventsAppearance::Show, "show"),
                (AllDayEventsAppearance::ShowWithMeetingLinkOnly, "show only those with meeting links"),
                (AllDayEventsAppearance::Hide, "hide"),
            ],
            s.all_day_events,
            |s, v| s.all_day_events = v,
            false,
        )],
    ));
    rows.push(row(b.mtm, 
        "Events without meeting links:",
        vec![b.choice(
            &[
                (NonAllDayEventsAppearance::Show, "show"),
                (NonAllDayEventsAppearance::ShowInactiveWithoutMeetingLink, "show as inactive"),
                (NonAllDayEventsAppearance::HideWithoutMeetingLink, "hide"),
            ],
            s.non_all_day_events,
            |s, v| s.non_all_day_events = v,
            false,
        )],
    ));
    let participation = [
        (ParticipationAppearance::Show, "show"),
        (ParticipationAppearance::ShowUnderlined, "show as underlined"),
        (ParticipationAppearance::ShowInactive, "show as inactive"),
        (ParticipationAppearance::Hide, "hide"),
    ];
    rows.push(row(b.mtm, "Pending events:", vec![b.choice(&participation, s.show_pending_events, |s, v| s.show_pending_events = v, false)]));
    rows.push(row(b.mtm, "Tentative events:", vec![b.choice(&participation, s.show_tentative_events, |s, v| s.show_tentative_events = v, false)]));
    rows.push(row(b.mtm, 
        "Declined events:",
        vec![b.choice(
            &[
                (DeclinedEventsAppearance::Strikethrough, "show with strikethrough"),
                (DeclinedEventsAppearance::ShowInactive, "show as inactive"),
                (DeclinedEventsAppearance::Hide, "hide"),
            ],
            s.declined_events_appearance,
            |s, v| s.declined_events_appearance = v,
            false,
        )],
    ));
    let past = [
        (PastEventsAppearance::ShowActive, "show"),
        (PastEventsAppearance::ShowInactive, "show as inactive"),
        (PastEventsAppearance::Hide, "hide"),
    ];
    rows.push(row(b.mtm, "Past events:", vec![b.choice(&past, s.past_events_appearance, |s, v| s.past_events_appearance = v, false)]));
    rows.push(row(b.mtm, 
        "Events without guests:",
        vec![b.choice(&past, s.personal_events_appearance, |s, v| s.personal_events_appearance = v, false)],
    ));
    rows
}

fn presentation_title_format(s: &Settings) -> EventTitleFormat {
    meetingbar_core::presentation::effective_title_format(s)
}

// MARK: - Notifications

fn notifications(b: &mut Builder, app: &App) -> Vec<Retained<NSView>> {
    let s = &app.settings;
    let mut rows = vec![header(b.mtm, "Meeting Alerts")];
    rows.push(row(b.mtm, 
        "Notify before an event starts:",
        vec![
            b.checkbox("", s.join_event_notification, |app, on| {
                app.settings.join_event_notification = on;
                app.settings_changed();
            }),
            b.time_before(s.join_event_notification_time, |s, v| s.join_event_notification_time = v, "when event starts"),
        ],
    ));
    rows.push(row(b.mtm, 
        "Notify before an event ends:",
        vec![
            b.checkbox("", s.end_of_event_notification, |app, on| {
                app.settings.end_of_event_notification = on;
                app.settings_changed();
            }),
            b.time_before(s.end_of_event_notification_time, |s, v| s.end_of_event_notification_time = v, "when event ends"),
        ],
    ));
    rows.push(row(b.mtm, 
        "Fullscreen notification:",
        vec![
            b.checkbox("", s.fullscreen_notification, |app, on| {
                app.settings.fullscreen_notification = on;
                app.settings_changed();
            }),
            b.time_before(s.fullscreen_notification_time, |s, v| s.fullscreen_notification_time = v, "when event starts"),
        ],
    ));
    rows.push(row(b.mtm, 
        "",
        vec![b.checkbox(
            "Also for events without meeting links",
            s.fullscreen_notifications_for_events_without_meeting_link,
            |app, on| {
                app.settings.fullscreen_notifications_for_events_without_meeting_link = on;
                app.settings_changed();
            },
        )],
    ));
    rows.push(header(b.mtm, "Automatic Joining"));
    rows.push(row(b.mtm, 
        "Join meetings automatically:",
        vec![
            b.checkbox("", s.automatic_event_join, |app, on| {
                app.settings.automatic_event_join = on;
                app.settings_changed();
            }),
            b.time_before(s.automatic_event_join_time, |s, v| s.automatic_event_join_time = v, "when event starts"),
        ],
    ));
    rows.push(note(b.mtm, "Notifications need permission in System Settings → Notifications → MeetingBar."));
    rows
}

// MARK: - Links

/// Services that get a per-service "open with" choice.
fn configurable_services() -> Vec<MeetingService> {
    let mut services = vec![MeetingService::Meet, MeetingService::Zoom, MeetingService::Teams];
    for s in MeetingService::ALL {
        if !s.opening_modes().is_empty() && !services.contains(s) {
            services.push(*s);
        }
    }
    services
}

fn links_tab(b: &mut Builder, app: &App) -> Vec<Retained<NSView>> {
    let s = &app.settings;
    let browsers: Vec<Browser> = std::iter::once(Browser::system_default()).chain(s.browsers.iter().cloned()).collect();
    let browser_label = |b: &Browser| if b.is_system_default() { "Default Browser".to_string() } else { b.name.clone() };
    let labels: Vec<String> = browsers.iter().map(browser_label).collect();

    let mut rows = vec![header(b.mtm, "Open meeting links")];
    let selected = browsers.iter().position(|x| x == &s.default_browser);
    let all = browsers.clone();
    rows.push(row(b.mtm, 
        "Default browser for meeting links:",
        vec![b.popup(&labels, selected.or(Some(0)), move |app, i| {
            app.settings.default_browser = all[i].clone();
            app.settings_changed();
        })],
    ));
    rows.push(note(b.mtm, "These choices override the default browser for each meeting service."));
    for service in configurable_services() {
        let modes: Vec<OpeningMode> = service.opening_modes().to_vec();
        let mut options = vec!["Default browser setting".to_string()];
        options.extend(labels.iter().cloned());
        options.extend(modes.iter().map(|m| m.label().to_string()));
        let resolved = links::resolve_opening(Some(service), None, s);
        let has_override = s.provider_browsers.contains_key(service.id()) || s.provider_opening_modes.contains_key(service.id());
        let selected = match (resolved.mode, has_override) {
            (Some(mode), _) => modes.iter().position(|m| *m == mode).map(|i| 1 + browsers.len() + i),
            (None, true) => browsers.iter().position(|x| x == &resolved.browser).map(|i| 1 + i),
            (None, false) => Some(0),
        };
        let all = browsers.clone();
        rows.push(row(b.mtm, 
            &format!("{}:", service.name()),
            vec![b.popup(&options, selected, move |app, i| {
                let id = service.id().to_string();
                app.settings.provider_opening_modes.remove(&id);
                app.settings.provider_browsers.remove(&id);
                if (1..=all.len()).contains(&i) {
                    app.settings.provider_browsers.insert(id, all[i - 1].clone());
                } else if i > all.len() {
                    app.settings.provider_opening_modes.insert(id, modes[i - 1 - all.len()].id().to_string());
                }
                app.settings_changed();
            })],
        ));
    }

    rows.push(header(b.mtm, "Browsers"));
    for (index, browser) in s.browsers.iter().enumerate() {
        let mut controls = vec![view(label(b.mtm, &format!("{}  ({})", browser.name, browser.path)))];
        if browser.deletable {
            controls.push(b.button("Remove", move |app| {
                if index < app.settings.browsers.len() {
                    app.settings.browsers.remove(index);
                }
                app.settings_changed();
                refresh(app);
            }));
        }
        rows.push(hstack(b.mtm, controls));
    }
    rows.push(b.button("Add Browser…", |_| on_main(add_browser)));

    rows.push(header(b.mtm, "Create meetings"));
    let services: Vec<(CreateMeetingService, &str)> = CreateMeetingService::ALL.iter().map(|c| (*c, c.label())).collect();
    rows.push(row(b.mtm, 
        "Create meetings via:",
        vec![b.choice(&services, s.create_meeting_service, |s, v| s.create_meeting_service = v, false)],
    ));
    if s.create_meeting_service == CreateMeetingService::Url {
        rows.push(row(b.mtm, 
            "Custom URL:",
            vec![b.text(&s.create_meeting_service_url, "https://…", 300.0, |app, v| {
                app.settings.create_meeting_service_url = v.trim().to_string();
                app.settings_changed();
            })],
        ));
    }
    let selected = browsers.iter().position(|x| x == &s.browser_for_create_meeting);
    let all = browsers.clone();
    rows.push(row(b.mtm, 
        "Use web browser:",
        vec![b.popup(&labels, selected.or(Some(0)), move |app, i| {
            app.settings.browser_for_create_meeting = all[i].clone();
            app.settings_changed();
        })],
    ));
    rows.push(note(b.mtm, "Tip: Google Meet supports choosing the account in the URL, e.g. https://meet.google.com/new?authuser=1"));

    rows.push(header(b.mtm, "Bookmarks"));
    if s.bookmarks.is_empty() {
        rows.push(note(b.mtm, "You don't have any bookmarks yet."));
    }
    for (index, bookmark) in s.bookmarks.iter().enumerate() {
        rows.push(hstack(b.mtm, vec![
            view(label(b.mtm, &format!("{} — {}", bookmark.name, bookmark.url))),
            b.button("Delete", move |app| {
                if index < app.settings.bookmarks.len() {
                    app.settings.bookmarks.remove(index);
                }
                app.settings_changed();
                refresh(app);
            }),
        ]));
    }
    rows.push(new_bookmark(b));
    rows
}

/// Name and link fields with an Add button; the service is detected from the link.
fn new_bookmark(b: &mut Builder) -> Retained<NSView> {
    let name = NSTextField::textFieldWithString(&ns(""), b.mtm);
    name.setPlaceholderString(Some(&ns("Name")));
    let link = NSTextField::textFieldWithString(&ns(""), b.mtm);
    link.setPlaceholderString(Some(&ns("Link or phone number")));
    for (field, width) in [(&name, 140.0), (&link, 260.0)] {
        unsafe {
            let a: Retained<AnyObject> = msg_send![&**field, widthAnchor];
            let c: Retained<AnyObject> = msg_send![&*a, constraintEqualToConstant: width];
            let _: () = msg_send![&*c, setActive: true];
        }
    }
    let (n, l) = (name.clone(), link.clone());
    let add = b.button("Add Bookmark", move |app| {
        let (name, url) = (n.stringValue().to_string(), l.stringValue().to_string());
        let (name, url) = (name.trim(), url.trim());
        if name.is_empty() || url.is_empty() {
            notify::alert("Can't add bookmark", "Enter a name and a link.");
            return;
        }
        let service = links::detect_in_text(url, &app.settings.custom_regexes).and_then(|l| l.service);
        let service = service.map_or(String::new(), |s| s.id().to_string());
        if let Some(existing) = app.settings.bookmarks.iter().find(|b| b.url == url) {
            notify::alert("Can't add bookmark", &format!("{} already has this link:\n{}", existing.name, url));
            return;
        }
        app.settings.bookmarks.push(Bookmark { name: name.into(), service, url: url.into() });
        app.settings_changed();
        refresh(app);
    });
    hstack(b.mtm, vec![view(name), view(link), add])
}

/// Picks an app (or executable) to open links with. Runs outside any app
/// borrow because the open panel is modal.
fn add_browser() {
    let Some(mtm) = MainThreadMarker::new() else { return };
    let panel = NSOpenPanel::openPanel(mtm);
    panel.setCanChooseFiles(true);
    panel.setCanChooseDirectories(false);
    panel.setAllowsMultipleSelection(false);
    panel.setDirectoryURL(crate::util::url("file:///Applications/").as_deref());
    panel.setMessage(Some(&ns("Choose a browser or app to open meeting links with")));
    if panel.runModal() != 1 {
        return;
    }
    let Some(path) = panel.URL().and_then(|u| u.path()).map(|p| p.to_string()) else { return };
    let name = std::path::Path::new(&path).file_stem().map_or(path.clone(), |s| s.to_string_lossy().into_owned());
    with_app(move |app| {
        if !app.settings.browsers.iter().any(|b| b.path == path) {
            app.settings.browsers.push(Browser { name, path, arguments: String::new(), deletable: true });
            app.settings_changed();
        }
        refresh(app);
    });
}

// MARK: - Advanced

fn advanced(b: &mut Builder, app: &App) -> Vec<Retained<NSView>> {
    let s = &app.settings;
    let mut rows = vec![note(b.mtm, "These settings are intended for advanced users.")];

    rows.push(header(b.mtm, "Google Meet extension"));
    rows.push(note(
        b.mtm,
        "Shows when you are muted or your camera is off in Meet. In Cra or Chrome: Extensions → Developer mode → Load unpacked, then choose this folder.",
    ));
    rows.push(b.button("Show Extension Folder", |_| {
        if let Some(dir) = crate::meet::extension_dir() {
            crate::util::open_url(&format!("file://{}", dir.display()).replace(' ', "%20"));
        }
    }));
    rows.push(header(b.mtm, "Mute in other call apps"));
    rows.push(note(
        b.mtm,
        if crate::axmute::trusted() {
            "On. During a call in an app other than a browser, MeetingBar reads that app's mute button, when the app shows one. Nothing else in the app is kept."
        } else {
            "Off. To show when you are muted in call apps other than Google Meet, MeetingBar needs Accessibility access to read the app's mute button during a call."
        },
    ));
    if !crate::axmute::trusted() {
        rows.push(b.button("Allow Accessibility Access…", |_| {
            crate::axmute::request_access();
            crate::util::open_url("x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility");
        }));
    }
    rows.push(note(b.mtm, "Each change of call status is logged on this Mac, with what MeetingBar saw, to trace a wrong status."));
    rows.push(b.button("Show Call Status Log", |_| {
        if let Some(log) = crate::calllog::path().filter(|p| p.exists()) {
            crate::util::open_url(&format!("file://{}", log.display()).replace(' ', "%20"));
        }
    }));

    rows.push(header(b.mtm, "AppleScript Hooks"));
    rows.push(b.checkbox("Run AppleScript when joining a meeting", s.run_join_event_script, |app, on| {
        app.settings.run_join_event_script = on;
        app.settings_changed();
    }));
    rows.extend(b.editor(&s.join_event_script, 90.0, "Save Join Script", |app, text| {
        app.settings.join_event_script = text;
        app.settings_changed();
    }));
    rows.push(row(b.mtm, 
        "Run AppleScript before events:",
        vec![
            b.checkbox("", s.run_event_start_script, |app, on| {
                app.settings.run_event_start_script = on;
                app.settings_changed();
            }),
            b.time_before(s.event_start_script_time, |s, v| s.event_start_script_time = v, "when event starts"),
            b.button("Test on Next Event", |app| {
                let next = meetingbar_core::selection::next_event(
                    &app.visible_events(),
                    &app.settings,
                    chrono::Utc::now(),
                    &chrono::Local,
                )
                .cloned();
                match next {
                    Some(event) => match scripts::run_event_start(&app.settings.event_start_script, &event) {
                        Ok(()) => notify::alert("Script ran", &format!("meetingStart ran for “{}”.", event.title)),
                        Err(e) => notify::alert("AppleScript error", &e),
                    },
                    None => notify::alert("No next event", "There is no upcoming event to test the script on."),
                }
            }),
        ],
    ));
    rows.extend(b.editor(&s.event_start_script, 160.0, "Save Event-Start Script", |app, text| {
        app.settings.event_start_script = text;
        app.settings_changed();
    }));
    rows.push(note(b.mtm, "Event-start scripts also run for events without meeting links. Join scripts run only when joining a meeting."));

    rows.push(header(b.mtm, "Regex Filters"));
    rows.push(view(label(b.mtm, "Hide events whose title matches (one regex per line):")));
    rows.extend(b.editor(&s.filter_event_regexes.join("\n"), 60.0, "Save Filters", |app, text| {
        app.settings.filter_event_regexes = lines(&text);
        app.settings_changed();
    }));
    rows.push(view(label(b.mtm, "Custom regexes for meeting links (one per line):")));
    rows.extend(b.editor(&s.custom_regexes.join("\n"), 60.0, "Save Link Regexes", |app, text| {
        app.settings.custom_regexes = lines(&text);
        app.settings_changed_refetch();
    }));
    let sample = NSTextField::textFieldWithString(&ns(""), b.mtm);
    sample.setPlaceholderString(Some(&ns("Paste sample event text")));
    unsafe {
        let a: Retained<AnyObject> = msg_send![&*sample, widthAnchor];
        let c: Retained<AnyObject> = msg_send![&*a, constraintEqualToConstant: 360.0];
        let _: () = msg_send![&*c, setActive: true];
    }
    let field = sample.clone();
    let test = b.button("Test Regex", move |app| {
        let text = field.stringValue().to_string();
        match links::detect_in_text(&text, &app.settings.custom_regexes) {
            Some(link) => notify::alert("Matched", link.url.as_str()),
            None => notify::alert("No match", "No meeting link found in the sample text."),
        }
    });
    rows.push(hstack(b.mtm, vec![view(sample), test]));
    rows
}

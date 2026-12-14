//! Global keyboard shortcuts through Carbon's `RegisterEventHotKey` (what the
//! Swift KeyboardShortcuts package uses), so they work without Accessibility
//! permission.

use std::ffi::c_void;

use objc2_app_kit::NSEventModifierFlags;

use meetingbar_core::settings::{Shortcut, Shortcuts};

use crate::app::{with_app, App};

type OSStatus = i32;
type EventTargetRef = *mut c_void;
type EventHandlerCallRef = *mut c_void;
type EventRef = *mut c_void;
type EventHotKeyRef = *mut c_void;
type EventHandlerUPP = extern "C" fn(EventHandlerCallRef, EventRef, *mut c_void) -> OSStatus;

#[repr(C)]
#[derive(Clone, Copy)]
struct EventTypeSpec {
    event_class: u32,
    event_kind: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct EventHotKeyID {
    signature: u32,
    id: u32,
}

#[link(name = "Carbon", kind = "framework")]
extern "C" {
    fn GetApplicationEventTarget() -> EventTargetRef;
    fn InstallEventHandler(
        target: EventTargetRef,
        handler: EventHandlerUPP,
        num_types: u32,
        list: *const EventTypeSpec,
        user_data: *mut c_void,
        out_ref: *mut *mut c_void,
    ) -> OSStatus;
    fn RegisterEventHotKey(
        key_code: u32,
        modifiers: u32,
        id: EventHotKeyID,
        target: EventTargetRef,
        options: u32,
        out_ref: *mut EventHotKeyRef,
    ) -> OSStatus;
    fn UnregisterEventHotKey(hot_key: EventHotKeyRef) -> OSStatus;
    fn GetEventParameter(
        event: EventRef,
        name: u32,
        desired_type: u32,
        actual_type: *mut u32,
        buffer_size: usize,
        actual_size: *mut usize,
        data: *mut c_void,
    ) -> OSStatus;
}

const fn code(c: &[u8; 4]) -> u32 {
    u32::from_be_bytes(*c)
}
const SIGNATURE: u32 = code(b"MtBr");
const K_EVENT_HOT_KEY_PRESSED: u32 = 5;

/// Carbon modifier bits.
const CMD: u32 = 0x100;
const SHIFT: u32 = 0x200;
const OPTION: u32 = 0x800;
const CONTROL: u32 = 0x1000;

#[derive(Clone, Copy)]
enum HotkeyAction {
    CreateMeeting = 1,
    OpenMenu,
    JoinEvent,
    OpenClipboard,
    ToggleMeetingTitle,
}

impl HotkeyAction {
    fn from_id(id: u32) -> Option<Self> {
        use HotkeyAction::*;
        [CreateMeeting, OpenMenu, JoinEvent, OpenClipboard, ToggleMeetingTitle].into_iter().find(|a| *a as u32 == id)
    }

    fn run(self, app: &mut App) {
        use meetingbar_core::menu_model::MenuAction;
        match self {
            HotkeyAction::CreateMeeting => app.create_meeting(),
            HotkeyAction::OpenMenu => {}
            HotkeyAction::JoinEvent => app.join_next(),
            HotkeyAction::OpenClipboard => app.open_from_clipboard(),
            HotkeyAction::ToggleMeetingTitle => app.perform(MenuAction::ToggleMeetingTitle),
        }
    }
}

extern "C" fn on_hotkey(_call: EventHandlerCallRef, event: EventRef, _data: *mut c_void) -> OSStatus {
    let mut id = EventHotKeyID::default();
    let status = unsafe {
        GetEventParameter(
            event,
            code(b"----"),
            code(b"hkid"),
            std::ptr::null_mut(),
            std::mem::size_of::<EventHotKeyID>(),
            std::ptr::null_mut(),
            &mut id as *mut _ as *mut c_void,
        )
    };
    if status == 0 && id.signature == SIGNATURE {
        match HotkeyAction::from_id(id.id) {
            // Clicked outside any app borrow: the menu's tracking loop runs inside the click.
            Some(HotkeyAction::OpenMenu) => {
                if let Some(button) = crate::app::status_button() {
                    unsafe { button.performClick(None) };
                }
            }
            Some(action) => with_app(move |app| action.run(app)),
            None => {}
        }
    }
    0
}

pub struct Hotkeys {
    registered: Vec<EventHotKeyRef>,
    current: Option<Shortcuts>,
}

impl Hotkeys {
    pub fn new() -> Hotkeys {
        let spec = EventTypeSpec { event_class: code(b"keyb"), event_kind: K_EVENT_HOT_KEY_PRESSED };
        unsafe {
            InstallEventHandler(GetApplicationEventTarget(), on_hotkey, 1, &spec, std::ptr::null_mut(), std::ptr::null_mut());
        }
        Hotkeys { registered: Vec::new(), current: None }
    }

    /// Registers the shortcuts, replacing earlier ones (no-op when unchanged).
    pub fn register(&mut self, shortcuts: &Shortcuts) {
        if self.current.as_ref() == Some(shortcuts) {
            return;
        }
        for hot_key in self.registered.drain(..) {
            unsafe { UnregisterEventHotKey(hot_key) };
        }
        let all = [
            (shortcuts.create_meeting, HotkeyAction::CreateMeeting),
            (shortcuts.open_menu, HotkeyAction::OpenMenu),
            (shortcuts.join_event, HotkeyAction::JoinEvent),
            (shortcuts.open_clipboard, HotkeyAction::OpenClipboard),
            (shortcuts.toggle_meeting_title, HotkeyAction::ToggleMeetingTitle),
        ];
        for (shortcut, action) in all {
            let Some(shortcut) = shortcut else { continue };
            let mut hot_key: EventHotKeyRef = std::ptr::null_mut();
            let id = EventHotKeyID { signature: SIGNATURE, id: action as u32 };
            let status = unsafe {
                RegisterEventHotKey(shortcut.key_code, shortcut.modifiers, id, GetApplicationEventTarget(), 0, &mut hot_key)
            };
            if status == 0 {
                self.registered.push(hot_key);
            }
        }
        self.current = Some(shortcuts.clone());
    }
}

/// Converts between Cocoa modifier flags and Carbon's bits.
pub fn carbon_modifiers(flags: NSEventModifierFlags) -> u32 {
    let mut m = 0;
    if flags.contains(NSEventModifierFlags::Command) {
        m |= CMD;
    }
    if flags.contains(NSEventModifierFlags::Shift) {
        m |= SHIFT;
    }
    if flags.contains(NSEventModifierFlags::Option) {
        m |= OPTION;
    }
    if flags.contains(NSEventModifierFlags::Control) {
        m |= CONTROL;
    }
    m
}

fn cocoa_modifiers(carbon: u32) -> NSEventModifierFlags {
    let mut flags = NSEventModifierFlags::empty();
    for (bit, flag) in [
        (CMD, NSEventModifierFlags::Command),
        (SHIFT, NSEventModifierFlags::Shift),
        (OPTION, NSEventModifierFlags::Option),
        (CONTROL, NSEventModifierFlags::Control),
    ] {
        if carbon & bit != 0 {
            flags |= flag;
        }
    }
    flags
}

/// ANSI virtual key codes of the keys a shortcut can use, with their label.
const KEYS: &[(u32, &str)] = &[
    (0, "a"), (11, "b"), (8, "c"), (2, "d"), (14, "e"), (3, "f"), (5, "g"), (4, "h"), (34, "i"),
    (38, "j"), (40, "k"), (37, "l"), (46, "m"), (45, "n"), (31, "o"), (35, "p"), (12, "q"), (15, "r"),
    (1, "s"), (17, "t"), (32, "u"), (9, "v"), (13, "w"), (7, "x"), (16, "y"), (6, "z"),
    (29, "0"), (18, "1"), (19, "2"), (20, "3"), (21, "4"), (23, "5"), (22, "6"), (26, "7"), (28, "8"), (25, "9"),
    (27, "-"), (24, "="), (33, "["), (30, "]"), (41, ";"), (39, "'"), (43, ","), (47, "."), (44, "/"),
    (42, "\\"), (50, "`"), (49, " "),
    (122, "\u{F704}"), (120, "\u{F705}"), (99, "\u{F706}"), (118, "\u{F707}"), (96, "\u{F708}"), (97, "\u{F709}"),
    (98, "\u{F70A}"), (100, "\u{F70B}"), (101, "\u{F70C}"), (109, "\u{F70D}"), (103, "\u{F70E}"), (111, "\u{F70F}"),
];

pub fn key_label(key_code: u32) -> Option<&'static str> {
    KEYS.iter().find(|(c, _)| *c == key_code).map(|(_, l)| *l)
}

/// A shortcut as a menu item key equivalent.
pub fn menu_equivalent(shortcut: Shortcut) -> Option<(String, NSEventModifierFlags)> {
    Some((key_label(shortcut.key_code)?.to_string(), cocoa_modifiers(shortcut.modifiers)))
}

/// "⌃⌥⇧⌘K", for Preferences.
pub fn describe(shortcut: Shortcut) -> String {
    let m = shortcut.modifiers;
    let mut s = String::new();
    for (bit, glyph) in [(CONTROL, "⌃"), (OPTION, "⌥"), (SHIFT, "⇧"), (CMD, "⌘")] {
        if m & bit != 0 {
            s.push_str(glyph);
        }
    }
    let key = match key_label(shortcut.key_code) {
        Some(" ") => "Space".to_string(),
        Some(k) => match k.chars().next() {
            Some(c @ '\u{F704}'..='\u{F70F}') => format!("F{}", c as u32 - 0xF703),
            _ => k.to_uppercase(),
        },
        None => format!("key {}", shortcut.key_code),
    };
    s + &key
}

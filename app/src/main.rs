//! MeetingBar: your next meeting in the macOS menu bar.

mod app;
mod axmute;
mod calllog;
mod callwatch;
mod delegate;
mod eventkit;
mod fullscreen;
mod google;
mod hotkeys;
mod login;
mod meet;
mod menu;
mod notify;
mod open;
mod prefs;
mod scripts;
mod statusbar;
mod store;
mod util;

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2::{sel, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{NSApplication, NSApplicationActivationPolicy, NSMenu, NSMenuItem};

use crate::app::App;
use crate::util::ns;

fn main() {
    let mtm = MainThreadMarker::new().expect("runs on the main thread");
    let app = NSApplication::sharedApplication(mtm);
    app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);
    app.setMainMenu(Some(&main_menu(mtm)));
    let delegate = delegate::Delegate::new(mtm);
    app.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
    app.run();
}

/// An app and Edit menu: copy/paste in Preferences' text fields, and a second
/// menu bar so the status item is `menu bar item 1 of menu bar 2` for
/// Raycast's AppleScripts.
fn main_menu(mtm: MainThreadMarker) -> Retained<NSMenu> {
    let item = |title: &str, action: objc2::runtime::Sel, key: &str| unsafe {
        NSMenuItem::initWithTitle_action_keyEquivalent(NSMenuItem::alloc(mtm), &ns(title), Some(action), &ns(key))
    };
    let submenu = |title: &str, items: Vec<Retained<NSMenuItem>>| {
        let menu = NSMenu::initWithTitle(NSMenu::alloc(mtm), &ns(title));
        for i in &items {
            menu.addItem(i);
        }
        let holder = NSMenuItem::new(mtm);
        holder.setSubmenu(Some(&menu));
        holder
    };
    let main = NSMenu::new(mtm);
    main.addItem(&submenu(
        "MeetingBar",
        vec![item("Close Window", sel!(performClose:), "w"), item("Quit MeetingBar", sel!(terminate:), "q")],
    ));
    main.addItem(&submenu(
        "Edit",
        vec![
            item("Undo", sel!(undo:), "z"),
            item("Cut", sel!(cut:), "x"),
            item("Copy", sel!(copy:), "c"),
            item("Paste", sel!(paste:), "v"),
            item("Select All", sel!(selectAll:), "a"),
        ],
    ));
    main
}

/// Buttons and controls of the fullscreen notification and Preferences.
pub fn ui_action(app: &mut App, tag: isize, sender: &AnyObject) {
    match tag {
        fullscreen::TAG_JOIN => app.join_fullscreen_event(),
        fullscreen::TAG_CLOSE => app.close_fullscreen(),
        _ => prefs::handle(app, tag, sender),
    }
}

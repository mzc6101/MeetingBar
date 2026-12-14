//! Performs [`OpenPlan`]s, and the other ways of opening things (mail,
//! Fantastical).

use std::process::Command;

use chrono::Local;
use objc2_app_kit::{NSRunningApplication, NSWorkspace};

use meetingbar_core::links::{AppLocator, OpenPlan, OpenStep};
use meetingbar_core::model::Event;
use meetingbar_core::settings::Browser;

use crate::{notify, util};

/// Installed apps, as Launch Services knows them.
pub struct Apps;

impl AppLocator for Apps {
    fn app_path_for_bundle_id(&self, bundle_id: &str) -> Option<String> {
        app_path(bundle_id)
    }
}

pub fn app_path(bundle_id: &str) -> Option<String> {
    let url = NSWorkspace::sharedWorkspace().URLForApplicationWithBundleIdentifier(&util::ns(bundle_id))?;
    url.path().map(|p| p.to_string())
}

/// The process of a running app, matching `bundle_id` or, for a helper
/// such as `com.example.App.helper`, the app it belongs to.
pub fn running_pid(bundle_id: &str) -> Option<i32> {
    let mut id = bundle_id;
    loop {
        let apps = NSRunningApplication::runningApplicationsWithBundleIdentifier(&util::ns(id));
        if let Some(app) = apps.iter().next() {
            return Some(app.processIdentifier());
        }
        id = &id[..id.rfind('.')?];
        if !id.contains('.') {
            return None;
        }
    }
}

/// Tries each step until one works, off the main thread (launching apps can
/// take a moment). Unavailable apps are reported as they fail.
pub fn execute(plan: &OpenPlan) {
    let steps = plan.steps.clone();
    std::thread::spawn(move || {
        for step in steps {
            let (ok, app) = match &step {
                OpenStep::Browser { url, browser } => (open_in(url.as_str(), browser), named(browser)),
                OpenStep::NativeScheme { url, app } => (open_default(url.as_str()), app.map(str::to_string)),
                OpenStep::App { app_path, url, app } => (open_with_app(url.as_str(), app_path), app.map(str::to_string)),
            };
            if ok {
                return;
            }
            if let Some(app) = app {
                util::on_main(move || {
                    notify::post_message(&format!("{app} is not available"), "Trying another way to open the meeting.")
                });
            }
        }
        util::on_main(|| notify::post_message("Can't open the meeting", "The default browser can't open this link."));
    });
}

fn named(browser: &Browser) -> Option<String> {
    (!browser.is_system_default()).then(|| browser.name.clone())
}

pub fn open_default(url: &str) -> bool {
    util::url(url).is_some_and(|u| NSWorkspace::sharedWorkspace().openURL(&u))
}

fn open_with_app(url: &str, app_path: &str) -> bool {
    Command::new("/usr/bin/open").arg("-a").arg(app_path).arg(url).status().is_ok_and(|s| s.success())
}

/// A browser is an `.app` bundle, or an executable given the URL as its argument.
fn open_in(url: &str, browser: &Browser) -> bool {
    if browser.is_system_default() {
        return open_default(url);
    }
    if browser.path.ends_with(".app") {
        let mut command = Command::new("/usr/bin/open");
        command.arg("-a").arg(&browser.path).arg(url);
        let args: Vec<&str> = browser.arguments.split_whitespace().collect();
        if !args.is_empty() {
            command.arg("--args").args(args);
        }
        command.status().is_ok_and(|s| s.success())
    } else {
        Command::new(&browser.path).arg(url).spawn().is_ok()
    }
}

/// A new mail to the attendees, titled after the event.
pub fn email_attendees(event: &Event) {
    let emails: Vec<&str> = event.attendees.iter().filter_map(|a| a.email.as_deref()).collect();
    let mut url = url::Url::parse("mailto:").expect("static URL");
    url.set_path(&emails.join(","));
    url.query_pairs_mut().append_pair("subject", &event.title);
    open_default(url.as_str());
}

pub fn in_fantastical(event: &Event) {
    let mut url = url::Url::parse("x-fantastical3://show").expect("static URL");
    url.query_pairs_mut()
        .append_pair("date", &event.start.with_timezone(&Local).format("%Y-%m-%d").to_string())
        .append_pair("title", &event.title);
    open_default(url.as_str());
}

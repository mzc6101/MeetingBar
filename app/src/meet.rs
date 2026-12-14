//! The app's side of the Google Meet extension (`extension/meet`):
//! registers the native-messaging host (`meetingbar-meet-host`, a separate
//! binary so no second "MeetingBar" process appears) with each installed
//! Chromium browser and keeps a copy of the extension to load. Reports
//! arrive as distributed notifications ([`NOTIFICATION`]).

use std::path::PathBuf;

pub use meetingbar_core::activity::MEET_NOTIFICATION as NOTIFICATION;

/// The native-messaging host name the extension connects to.
const HOST_NAME: &str = "io.github.mzc6101.meetingbar";
/// Fixed by the public key in the extension's manifest.
const EXTENSION_ID: &str = "comgagphhdcbmahkhefibgdhbcmfmbfj";
const HOST_BINARY: &str = "meetingbar-meet-host";

/// Where each Chromium browser looks for native-messaging hosts, under
/// `~/Library/Application Support`; only browsers that exist get one.
const BROWSERS: &[&str] =
    &["Cra/Chromium", "Google/Chrome", "Chromium", "BraveSoftware/Brave-Browser", "Arc/User Data", "Microsoft Edge", "Vivaldi"];

fn support_dir() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("HOME")?).join("Library/Application Support"))
}

/// The extension folder to "Load unpacked" from: a stable copy outside the
/// app bundle (whose contents Finder's open panel hides).
pub fn extension_dir() -> Option<PathBuf> {
    Some(support_dir()?.join("MeetingBar/Meet Extension"))
}

/// Registers this app as the host for each installed Chromium browser and
/// refreshes the extension copy. Only from an installed bundle, so the
/// registration never points at a build folder.
pub fn install_host_manifests() {
    let Ok(exe) = std::env::current_exe() else { return };
    let host = exe.with_file_name(HOST_BINARY);
    if !exe.to_string_lossy().contains(".app/Contents/MacOS/") || !host.exists() {
        return;
    }
    let Some(support) = support_dir() else { return };
    let manifest = serde_json::json!({
        "name": HOST_NAME,
        "description": "MeetingBar: Google Meet call state",
        "path": host,
        "type": "stdio",
        "allowed_origins": [format!("chrome-extension://{EXTENSION_ID}/")],
    });
    let Ok(text) = serde_json::to_string_pretty(&manifest) else { return };
    for browser in BROWSERS {
        let root = support.join(browser);
        if !root.is_dir() {
            continue;
        }
        let path = root.join("NativeMessagingHosts").join(format!("{HOST_NAME}.json"));
        write_if_changed(&path, text.as_bytes());
    }

    let bundled = crate::util::resource_path("meet-extension");
    if let (Some(from), Some(to)) = (bundled, extension_dir()) {
        for file in ["manifest.json", "content.js", "background.js"] {
            if let Ok(bytes) = std::fs::read(from.join(file)) {
                write_if_changed(&to.join(file), &bytes);
            }
        }
    }
}

fn write_if_changed(path: &std::path::Path, bytes: &[u8]) {
    if std::fs::read(path).is_ok_and(|current| current == bytes) {
        return;
    }
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let _ = std::fs::write(path, bytes);
}

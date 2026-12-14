//! A small local log of call-status changes, so a wrong status can be traced
//! to what MeetingBar saw: one line per change (app ids on the mic, camera,
//! the Meet report, the call app's mute button), in `~/Library/Logs/MeetingBar/call-status.log`, rotated
//! at 256 KB. Never sent anywhere.

use std::io::Write;
use std::path::PathBuf;

use chrono::Local;
use meetingbar_core::activity::{Activity, CallKind, Signals};

const MAX_BYTES: u64 = 256 * 1024;

pub fn path() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("HOME")?).join("Library/Logs/MeetingBar/call-status.log"))
}

/// Appends the new status and the signals behind it; `mute` is the call
/// app and what its mute control showed.
pub fn record(activity: &Activity, signals: &Signals, mute: &str) {
    note(&format!("{}  |  {}  mute button [{mute}]", describe(activity), signals_line(signals)));
}

/// Appends one line.
pub fn note(text: &str) {
    let Some(path) = path() else { return };
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if std::fs::metadata(&path).is_ok_and(|m| m.len() > MAX_BYTES) {
        let _ = std::fs::rename(&path, path.with_extension("1.log"));
    }
    let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(&path) else { return };
    let _ = writeln!(file, "{}  {text}", Local::now().format("%Y-%m-%d %H:%M:%S"));
}

fn describe(activity: &Activity) -> String {
    let mut parts = Vec::new();
    match activity.call {
        None => parts.push("no call".to_string()),
        Some(call) => {
            parts.push(match call.kind {
                CallKind::Audio => "audio call".into(),
                CallKind::Video { camera_on: true } => "video call".into(),
                CallKind::Video { camera_on: false } => "video call, camera off".into(),
            });
            parts.push(match call.muted {
                Some(true) => "muted".into(),
                Some(false) => "unmuted".into(),
                None => "mute unknown".into(),
            });
            if call.scheduled {
                parts.push("scheduled".into());
            }
        }
    }
    if activity.recording {
        parts.push("Granola recording".into());
    }
    parts.join(", ")
}

fn signals_line(s: &Signals) -> String {
    let meet = match &s.meet {
        Some(m) => format!("in call (muted {}, camera {})", m.muted, m.camera_on),
        None => "none".into(),
    };
    let app_mute = match s.app_muted {
        Some(true) => "muted",
        Some(false) => "unmuted",
        None => "unknown",
    };
    format!(
        "mic {:?}  two-way {:?}  steady {:?}  camera {}  meet {}  app {}",
        s.mic_apps,
        s.two_way_apps,
        s.steady_two_way_apps,
        if s.camera_on { "on" } else { "off" },
        meet,
        app_mute
    )
}

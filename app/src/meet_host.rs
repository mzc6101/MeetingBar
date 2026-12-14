//! `meetingbar-meet-host`: the native-messaging host the browser starts for
//! the MeetingBar Google Meet extension while a Meet tab is in a call.
//!
//! Reads the extension's messages (4-byte native-endian length, then JSON)
//! from stdin and passes each to the running MeetingBar app as a distributed
//! notification; reports "no call" when the browser closes the pipe.

use std::io::Read;

use objc2_foundation::{NSDistributedNotificationCenter, NSString};

use meetingbar_core::activity::MEET_NOTIFICATION;

fn post(json: &str) {
    let center = NSDistributedNotificationCenter::defaultCenter();
    unsafe {
        center.postNotificationName_object_userInfo_deliverImmediately(
            &NSString::from_str(MEET_NOTIFICATION),
            Some(&NSString::from_str(json)),
            None,
            true,
        );
    }
}

fn main() {
    let mut stdin = std::io::stdin().lock();
    let mut length = [0u8; 4];
    while stdin.read_exact(&mut length).is_ok() {
        let length = u32::from_ne_bytes(length) as usize;
        if length > 4096 {
            break;
        }
        let mut message = vec![0u8; length];
        if stdin.read_exact(&mut message).is_err() {
            break;
        }
        if let Ok(json) = String::from_utf8(message) {
            post(&json);
        }
    }
    post(r#"{"in_call":false}"#);
}

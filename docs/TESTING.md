# Testing

```bash
make test     # cargo test --workspace
make lint     # cargo clippy --workspace --all-targets -D warnings
make install  # build MeetingBar.app and install it in /Applications
```

## What to run

| Change | Run |
| --- | --- |
| Anything in `core/` | `cargo test -p meetingbar-core` (pure, fast, fixed clocks and time zones) |
| Settings import (`app/src/store.rs`) | `cargo test -p meetingbar` |
| Anything in `app/` | `make lint`, then `make install` and check the behaviour by hand |

Put a rule's edge cases in `core` tests, where they are cheap and
deterministic; use the running app to check wiring.

## Manual checks

- **Status item**: next event inline and stacked; the check-mark circle when
  calendars are selected and nothing is upcoming; the warning icon after
  signing out.
- **Call status**: join a call (video, audio-only, camera off) and watch the
  capsule. Without a live Meet call, start `meetingbar-meet-host` yourself and
  write a 4-byte native-endian length plus
  `{"in_call":true,"code":"abc-defg-hij","muted":true,"camera_on":false}` to
  its stdin; closing stdin ends the call. Start and stop a Granola recording for
  the red dot.
- **Mute in other apps** (Accessibility granted): on a call in Zoom, Slack,
  Teams or FaceTime, toggle mute in the app; the capsule's mic follows within
  about 1.5 s. The log's `mute button [...]` names the call app and the
  control read (role, label, value), or "no mute control found" / "not
  running". The label rules are unit-tested in `activity` (`mute_state`).
- **When a call status looks wrong**: Preferences → Advanced → Show Call Status
  Log lists each change with the app ids MeetingBar saw on the mic and speakers.
- **↳**: with a meeting that starts within 15 minutes of the shown one ending
  (or, on a call that is not on the calendar, a meeting starting within 15
  minutes), a click on the ↳ opens the "Right after" / "After this call" menu; a click on the title, the
  hotkey and Raycast's scripts open the full menu.
- **Google**: Preferences → Calendars → Sign in with Google completes in the
  browser and lists calendars; Refresh updates the status line.
- **Raycast**: run Raycast's MeetingBar script commands (or the same
  AppleScript with `osascript`): Join Meeting reports "No meetings found" when
  nothing is upcoming and joins otherwise; Create Meeting opens a new meeting.
- **Notifications**: Join, Dismiss and Snooze on an event-start notification.
- **Shortcuts**: record one in Preferences → General and press it from
  another app.

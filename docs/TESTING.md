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

- **Status item**: next event inline and stacked; the dot when calendars are
  selected and nothing is upcoming; the warning icon after signing out.
- **Google**: Preferences → Calendars → Sign in with Google completes in the
  browser and lists calendars; Refresh updates the status line.
- **Raycast**: run Raycast's MeetingBar script commands (or the same
  AppleScript with `osascript`): Join Meeting reports "No meetings found" when
  nothing is upcoming and joins otherwise; Create Meeting opens a new meeting.
- **Notifications**: Join, Dismiss and Snooze on an event-start notification.
- **Shortcuts**: record one in Preferences → General and press it from
  another app.

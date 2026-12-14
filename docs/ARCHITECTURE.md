# Architecture

MeetingBar is a Cargo workspace:

```
core/            meetingbar-core   decisions and Google Calendar, no AppKit (unit-tested)
app/             meetingbar        the macOS app (binary MeetingBar) and the Meet
                                   messaging host (binary meetingbar-meet-host)
extension/meet/                    the Google Meet browser extension (MV3)
```

`core` computes *what* to show and do; `app` renders it and performs it. The
code is authoritative; this page is a map.

## core

| Module | What it owns |
| --- | --- |
| `model` | `Calendar`, `RawEvent` → `Event` (all-day detection, link detection on construction), attendees, `ProcessedEvent` (dismissals and done actions), `ProviderHealth`. |
| `settings` | Every preference, with serde names equal to the Swift app's raw values, plus defaults. |
| `timefmt` | Clock times ("9:00 AM"/"09:00"), abbreviated durations, day boundaries. |
| `google/` | `sign_in` (loopback redirect on 127.0.0.1, PKCE S256, state check), `Session` (token refresh, calendar list, paged events), JSON parsing, error policy. Blocking; the app calls it off the main thread. |
| `links/` | 70+ meeting services (`services.rs`), link detection and ranking across conference data, location, URL and notes (`detect.rs`), enterprise redirect unwrapping, HTML note cleanup, and `opening.rs`: which browser, app or URL scheme to try, in order (`OpenPlan`). |
| `filtering` | Hide/dim rules (declined, pending, tentative, all-day, linkless, regex filters) and dedup. |
| `selection` | `fetch_range` and `next_event`: the current/next meeting; `right_after`: the meeting that starts within `back_to_back_minutes` of the shown one ending; `then_event`: what the status bar's arrow points at (`Then::AfterEvent`, or `Then::AfterCall` when an unscheduled call is on and the shown meeting starts within the window). |
| `activity` | `activity`: turns `Signals` (apps using the mic, those also playing audio, camera on, the Meet extension's report, the call app's mute button) and the shown event into the call status (`Call`: audio/video, camera, muted, scheduled) and whether Granola is recording. Any other app that captures and plays audio for `STEADY_TWO_WAY_SECS` (3 s) counts too, except recorders and dictation tools (`NOT_CALLS`). FaceTime and iPhone calls run in `com.apple.avconferenced`, which also listens outside calls, so it counts only while it both captures and plays audio. `parse_meet_report` validates the extension's JSON. |
| `activity` (mute) | `call_app`: which app's window holds the call's mute control (FaceTime for `avconferenced`); `mute_state`: reads a control's role, label and value ("Unmute" → muted; toggles named "Mute"/"Microphone"; "Mute notifications/chat/everyone" ignored). |
| `presentation` | `status_bar_presentation`: title, time, icon, layout and style of the status item, including the check-mark circle (`AllClear`) when calendars are selected and nothing is upcoming, and a warning icon when the provider is unhealthy. `with_activity` adds the call status and the ↳ flag. |
| `menu_model/` | The whole menu as data (`MenuItem`, `Row`, `MenuAction`): summary card, timeline, day sections, event rows with details submenus, Join/Create/Quick Actions, Record with Granola, status rows. `following_menu`: the small menu behind the ↳ ("Right after …" or "After this call"). |
| `notify_plan` | Deterministic notification plan (`PlannedNotification` with stable ids) and the in-app timed actions (fullscreen, auto-join, event-start script) with their processed records. |
| `actions` | The window and dedup rules behind those timed actions. |

## app

| Module | What it does |
| --- | --- |
| `main.rs` | NSApplication (accessory), main menu (so the status item is `menu bar item 1 of menu bar 2`), delegate. |
| `delegate.rs` | The one Objective-C class `MBDelegate`: app/menu/notification-center delegate, target of menu items, buttons and timers, `meetingbar://` URL handler, wake/clock/day/EventKit change observers, Meet reports (`meetChanged:`). |
| `app.rs` | `App`, in a main-thread thread-local reached with `with_app`. Refresh (every 3 minutes, on wake, on demand, on settings changes) with a generation counter; last-good events kept on transient failures; `update_ui` re-renders the status item and reconciles notifications; menu actions; joining. |
| `statusbar.rs` | Renders `StatusBarPresentation` into the `NSStatusItem`, including the call capsule (SF Symbols composited in a drawing handler) and the then-arrow (`arrow.turn.down.right`, bold). With the arrow, the title is drawn into the image in both layouts. The menu is attached permanently so accessibility clicks (Raycast) open it; `clicked_then_arrow` tells a real click on the ↳ (pointer over it, HID mouse-down within 1.5 s) from everything else. |
| `callwatch.rs` | Which apps use the mic (CoreAudio per-process `IsRunningInput`, bundle id), which of those also play audio (`IsRunningOutput`), and whether a camera is on (CoreMediaIO). macOS never fires listeners on the per-process flags, so it listens to every audio device's and camera's `DeviceIsRunningSomewhere` (plus the process and device lists) and, only while the mic or a camera is in use, re-reads every 2 s from a parked thread. No permission needed. |
| `axmute.rs` | The call app's mute state, through the Accessibility API: `activity::call_app` names the app (none for Meet or a browser), a parked thread wakes only during a call, finds the first button, checkbox or switch whose label `activity::mute_state` reads (bounded search, then once per 6 s while none is found), and re-reads that one control every 1.5 s. Messaging times out at 0.5 s. Sets `AXManualAccessibility` on Electron apps for the call and clears it after. Results go to `Signals.app_muted`. Asks for access once (`asked_for_accessibility`). |
| `calllog.rs` | Appends one line per call-status change, with the signals behind it, to `~/Library/Logs/MeetingBar/call-status.log` (rotated at 256 KB); Preferences → Advanced opens it. |
| `meet.rs` | Registers `meetingbar-meet-host` as native-messaging host `io.github.mzc6101.meetingbar` in each Chromium browser's `NativeMessagingHosts`, and copies the bundled extension to `~/Library/Application Support/MeetingBar/Meet Extension`. |
| `meet_host.rs` | Binary `meetingbar-meet-host`: the browser starts it while a Meet tab is in a call; it forwards each length-prefixed JSON message as the distributed notification `io.github.mzc6101.MeetingBar.meet`, and "not in a call" when the pipe closes. |
| `menu.rs` | Renders `menu_model` items into `NSMenu` 1:1; item tags index the `MenuAction`s. |
| `google.rs` | The OAuth client (embedded at build time from `secrets/google_oauth_client.json` by `build.rs`), the session, sign-in in a background thread. |
| `eventkit.rs` | macOS Calendar provider. |
| `open.rs` | Executes `OpenPlan`s (`NSWorkspace`, `open -a`), mail to attendees, Fantastical. |
| `notify.rs` | `UNUserNotificationCenter`: categories (Join, Dismiss, Snooze), reconciliation of `mb-plan-*` requests, responses, info messages and alerts. |
| `fullscreen.rs`, `scripts.rs`, `hotkeys.rs`, `login.rs` | Fullscreen reminder window, AppleScripts (`meetingStart` handler), Carbon global hotkeys, `SMAppService` launch at login. |
| `prefs.rs` | The Preferences window (General, Calendars, Appearance, Notifications, Links, Advanced). Controls bind to closures by tag. |
| `store.rs` | `~/Library/Application Support/MeetingBar/settings.json`, Google tokens in `google-tokens.json` (mode 0600), and the one-time import of the Swift app's preferences from `legacy-preferences.plist`. |

## Flows

**Refresh.** `App::refresh` bumps the generation, computes the range with
`selection::fetch_range`, and fetches (Google in a background thread). Results
go to `apply_fetch`, which ignores stale generations, keeps last-good events on
transient errors, clears them on auth/permission errors, and updates
`ProviderHealth`. Then `update_ui`.

**Rendering.** `update_ui`: `filter_events` → `next_event` →
`status_bar_presentation` → `StatusBar::render`; `notify_plan::plan` →
`Notifier::reconcile`; due in-app actions. The menu is rebuilt from
`menu_model::build` in `menuNeedsUpdate:`, right before it opens.

**Call status.** `CallWatch` listeners and Meet reports update `App::signals`
(`calls_changed`, `meet_changed`); `update_ui` runs `activity::activity` and
`with_activity`, and the status item re-renders only if the result changed.
`menuNeedsUpdate:` builds `following_menu` instead of the full menu when
`clicked_then_arrow` is true.

**Joining.** `opening_action` picks the meeting link, the event URL, or a "no
link" message; `open_plan` turns a link into ordered steps honouring the
default browser, per-service browsers and opening modes; `open::execute` tries
them in order off the main thread.

## Automation contracts

- Raycast's MeetingBar script commands click `menu bar item 1 of menu bar 2`
  of process "MeetingBar" and then the top-level items **Join current event
  meeting**, **Join next event meeting** or **Create meeting**. Keep those
  titles, top-level, and the menu permanently attached. The ↳ stays inside the
  one status item; an accessibility press always gets the full menu.
- Meet extension: id `comgagphhdcbmahkhefibgdhbcmfmbfj` (fixed by the `key`
  in its manifest), host `io.github.mzc6101.meetingbar`, messages
  `{"in_call": bool, "code"?, "muted"?, "camera_on"?}`.
- Signing: `scripts/install.sh` signs with "MeetingBar Local Signing" from
  `secrets/signing.keychain-db` when `scripts/make-signing-identity.sh` has
  made it, so the designated requirement (identifier + certificate) and with it
  the Accessibility grant stay the same across builds; else ad hoc.
- `meetingbar://` URLs: `preferences`, `join`, `create-meeting`,
  `open-clipboard`, `dismiss`, `toggle-title`, `refresh`.
- Event-start AppleScript: `meetingStart(eventId, title, allday, startDate,
  endDate, eventLocation, repeatingEvent, attendeeCount, meetingUrl,
  meetingService, meetingNotes, calendarName, calendarSource, attendees)`.

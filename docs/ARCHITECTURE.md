# Architecture

MeetingBar is a Cargo workspace:

```
core/   meetingbar-core   decisions and Google Calendar, no AppKit (unit-tested)
app/    meetingbar        the macOS app: AppKit via objc2, side effects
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
| `selection` | `fetch_range` and `next_event`: the current/next meeting. |
| `presentation` | `status_bar_presentation`: title, time, icon, layout and style of the status item, including the **dot** when calendars are selected and nothing is upcoming, and a warning icon when the provider is unhealthy. |
| `menu_model/` | The whole menu as data (`MenuItem`, `Row`, `MenuAction`): summary card, timeline, day sections, event rows with details submenus, Join/Create/Quick Actions, status rows. |
| `notify_plan` | Deterministic notification plan (`PlannedNotification` with stable ids) and the in-app timed actions (fullscreen, auto-join, event-start script) with their processed records. |
| `actions` | The window and dedup rules behind those timed actions. |

## app

| Module | What it does |
| --- | --- |
| `main.rs` | NSApplication (accessory), main menu (so the status item is `menu bar item 1 of menu bar 2`), delegate. |
| `delegate.rs` | The one Objective-C class `MBDelegate`: app/menu/notification-center delegate, target of menu items, buttons and timers, `meetingbar://` URL handler, wake/clock/day/EventKit change observers. |
| `app.rs` | `App`, in a main-thread thread-local reached with `with_app`. Refresh (every 3 minutes, on wake, on demand, on settings changes) with a generation counter; last-good events kept on transient failures; `update_ui` re-renders the status item and reconciles notifications; menu actions; joining. |
| `statusbar.rs` | Renders `StatusBarPresentation` into the `NSStatusItem`. The menu is attached permanently so accessibility clicks (Raycast) open it. |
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

**Joining.** `opening_action` picks the meeting link, the event URL, or a "no
link" message; `open_plan` turns a link into ordered steps honouring the
default browser, per-service browsers and opening modes; `open::execute` tries
them in order off the main thread.

## Automation contracts

- Raycast's MeetingBar script commands click `menu bar item 1 of menu bar 2`
  of process "MeetingBar" and then the top-level items **Join current event
  meeting**, **Join next event meeting** or **Create meeting**. Keep those
  titles, top-level, and the menu permanently attached.
- `meetingbar://` URLs: `preferences`, `join`, `create-meeting`,
  `open-clipboard`, `dismiss`, `toggle-title`, `refresh`.
- Event-start AppleScript: `meetingStart(eventId, title, allday, startDate,
  endDate, eventLocation, repeatingEvent, attendeeCount, meetingUrl,
  meetingService, meetingNotes, calendarName, calendarSource, attendees)`.

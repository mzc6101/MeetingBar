# MeetingBar — Project Context

This document provides long-lived product and engineering context for people and coding agents working on MeetingBar. It is independent of any AI tool, task, branch, or release cycle.

**Authority:** The checked-out source code and tests are authoritative for current behavior. Use [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md) for implementation details, [`CONTRIBUTING.md`](CONTRIBUTING.md) for contributor workflow, and `Makefile` / CI workflows for validation commands. Do not assume that an issue, PR, proposal, or this document accurately describes the current branch without verification.

## Product

[MeetingBar](https://github.com/leits/MeetingBar) is a free, open-source macOS menu-bar app that shows a user's current or next calendar meeting and provides quick ways to join, inspect, or prepare for it. It reads Apple Calendar through EventKit and Google Calendar through a direct integration. This fork is a Rust rewrite of the Swift app. The app also supports meeting-service links, reminders, shortcuts, and automation.

### Core promise: a trustworthy meeting entrypoint

- **Right meeting:** Select the correct current/next event according to user settings and event status.
- **Fresh information:** Refresh reliably; preserve the last known usable calendar state across transient provider failures.
- **Explicit failure states:** Never treat missing permissions, lost authorization, failed refresh, or stale data as an ordinary empty calendar.
- **Visible and usable:** Keep the menu-bar entrypoint useful within native macOS layout and interaction constraints; degrade gracefully where possible.
- **Correct action:** Detect and open the intended meeting URL, preserving required parameters and using predictable browser/native-app fallbacks.

MeetingBar is a small, native-feeling macOS utility, not a general-purpose calendar client or meeting workspace. Simplicity and reliable defaults matter more than an ever-growing set of preferences.

### Product decision rules

1. Prioritize reliability and correctness, then regression protection, maintainability, product improvements, and finally visual polish.
2. Prefer fixing common behavior for everyone over exposing a preference for a narrow edge case.
3. Add settings only when there is a meaningful, recurring user choice that is understandable and worth maintaining.
4. Preserve backward compatibility, including existing preferences and saved user data, unless a deliberate migration is part of the change.
5. Evaluate feature proposals separately from implementation quality: a technically sound PR is not necessarily the right product decision.
6. Avoid expanding feature scope or architecture without a concrete benefit to users or maintainability.

The primary maintainer is Andrii Leitsius. Development and review time are limited; favor focused, reviewable contributions over ambitious rewrites.

## Engineering map

MeetingBar is written in Rust: a Cargo workspace with two crates.

- `core/` (`meetingbar-core`) holds every decision: models, settings, Google Calendar (OAuth and API), meeting-link detection and opening plans, filtering, selection, status-bar presentation, menu model and notification planning. It has no AppKit dependency and is covered by unit tests.
- `app/` (`meetingbar`, binary `MeetingBar`) is the macOS shell. It renders `core`'s decisions with AppKit through `objc2`, and performs the side effects: EventKit, notifications, opening URLs, AppleScript, hotkeys, launch at login and persistence.

The following is an orientation map, **not** a substitute for reading the current code:

| Area | Current seams | Responsibility |
| --- | --- | --- |
| Lifecycle and OS wiring | `app/src/main.rs`, `delegate.rs` | NSApplication, the one Objective-C delegate class, timers, wake/clock observers, `meetingbar://` URLs. |
| Application state and actions | `app/src/app.rs` (`App`) | Settings, last-good events, provider health, refresh generations, menu actions and joins. |
| Calendar providers | `core/src/google/`, `app/src/google.rs`, `app/src/eventkit.rs` | Google OAuth (loopback + PKCE) and paged API; EventKit reads; mapping to `RawEvent`/`Event`. |
| Event model | `core/src/model.rs` | Normalized events, calendars, attendees, provider health. |
| Selection and filtering | `core/src/filtering.rs`, `selection.rs` | Which events are shown, and which one is current/next. |
| Meeting links and opening | `core/src/links/` (detection, services, `opening.rs`), `app/src/open.rs` | Detect and rank links; decide an `OpenPlan`; the app executes it. |
| Notifications and timed actions | `core/src/notify_plan.rs`, `actions.rs`, `app/src/notify.rs`, `fullscreen.rs`, `scripts.rs` | Deterministic plans; reconcile OS requests; fullscreen, auto-join and script actions. |
| Status bar and menu | `core/src/presentation.rs`, `menu_model/`, `app/src/statusbar.rs`, `menu.rs` | Presentation and menu as data; AppKit rendering 1:1. |
| Call status | `core/src/activity.rs`, `app/src/callwatch.rs`, `meet.rs`, `meet_host.rs`, `extension/meet/` | Mic/camera use and Meet reports → the call capsule and Granola state. |
| Settings and storage | `core/src/settings.rs`, `app/src/store.rs`, `prefs.rs` | Preferences with Swift-compatible values, JSON persistence, one-time import of the Swift app's preferences, the Preferences window. |

### Architectural conventions

- **UI triggers actions; `App` coordinates; `core` decides; the `app` modules perform OS and network effects.**
- `core` functions take explicit inputs (`&Settings`, `now`, a time zone) and return data. Keep AppKit, EventKit, notifications, Keychain, AppleScript and file I/O out of `core`.
- The app is single-threaded on the main thread; background work (Google fetches, sign-in, opening apps) posts results back with `util::on_main`, and stale refresh results are dropped by generation.
- Do not introduce a new abstraction merely to follow a pattern; it must isolate a decision, an integration, or an owned workflow.

## High-risk behavior and regression boundaries

### Calendar freshness and providers

A failed refresh must not silently erase previously valid meetings. Account authentication failures, per-calendar access failures, missing EventKit read permission, connectivity problems, and genuinely empty results must remain distinguishable. When changing provider operations, examine refresh serialization, timeout/cancellation, provider switching, token persistence and stale-result publication.

### Selection and filtering

Current/next selection affects the status-bar title, menu join target, notification planning, scripts and automation. Test ongoing and overlapping events, soonest-upcoming ordering, all-day and declined/canceled events, pending/tentative handling, dismissals, link requirements, day boundaries and time thresholds. Use an explicit fixed clock.

### Meeting-link detection and opening

Calendar invites can contain multiple links, wrapped enterprise redirect URLs, HTML notes and provider-specific conference data. Preserve source precedence and meeting tokens (for example Zoom passwords), reject malformed candidates safely, and avoid accidentally launching the wrong service or opening twice. Detection and execution should stay separate.

### Notifications and delayed actions

Notification planning should be deterministic; scheduling should reconcile the desired state against the OS and remain idempotent. Repeated refresh, dismissal, settings changes, sleep/wake, overlapping and back-to-back meetings must not lose alerts or trigger actions twice. Test cancellation and ordering around asynchronous operations.

### Status bar and native macOS behavior

The status item must remain useful under long titles, small available menu-bar width, stacked/inline layouts, different display configurations, light/dark and active/inactive appearances. Test both presentation decisions and AppKit layout/geometry, native click handling and accessibility. Programmatic geometry tests cannot replace all manual multi-display and VoiceOver checks.

### Compatibility-sensitive changes

Treat settings migrations, the menu titles Raycast's scripts click ("Join current event meeting", "Join next event meeting", "Create meeting"), automation/AppleScript contracts, URL schemes, dependencies, `app/bundle/Info.plist`, signing and installation behavior as high-risk even if a change looks small.

## Testing approach

| Test layer | Location / command | Best for |
| --- | --- | --- |
| Unit tests | `#[cfg(test)]` modules in `core/src/`; `cargo test -p meetingbar-core` | Filtering/selection, link detection and opening, Google parsing and OAuth policies, planning, presentation and menu decisions. |
| App tests | `app/src/`; `cargo test -p meetingbar` | Settings import from the Swift app. |
| Manual macOS checks | `scripts/install.sh`, then use the app | Real calendar permissions/OAuth, installed meeting apps, status item, Raycast scripts, accessibility. |

- Default to deterministic tests with fixture data, fake providers/sinks and fixed time. Avoid network-dependent or real-calendar tests as routine CI coverage.
- Put a rule's edge cases in the lowest level that can exercise them accurately. Add a smaller number of integration tests to verify wiring and state propagation; do not duplicate whole matrices at every layer.
- Protect both successful behavior and failure recovery. For a refactor, add characterization tests before moving behavior.
- Coverage is a signal, not a quality target by itself. Favor tests that fail for meaningful regressions over tests that merely exercise lines or mock implementation details.
- Be precise about verification: passing CI does not prove actual multi-display appearance, real accessibility behavior, OAuth callback handling or signed builds.

## Working with changes and contributions

1. Locate the existing owner of the behavior and trace inputs, settings changes, events and side effects before editing.
2. Distinguish the root cause from the visible symptom, including recovery and stale/error-state behavior.
3. Choose the smallest change that fixes the real problem without introducing hidden coupling or extra preferences.
4. Identify the regression surface and write targeted tests at the appropriate layer.
5. Keep PRs coherent. Separate independent features, broad refactors and release-sensitive configuration changes.
6. In reviews, distinguish merge blockers from optional follow-up work and say what was actually verified.
7. When adapting a contributor's work, preserve authorship and original commit history where practical; do not silently replace credit.

Contributor feedback should be clear and specific, respectful without unnecessary formalism. An issue or open PR is evidence of a proposal or report, not proof that a behavior is desired or a change should be merged.

## Reference documents

- [README](README.md) — product overview and user installation.
- [Architecture](docs/ARCHITECTURE.md) — detailed current component map, ownership and integration flows.
- [Testing](docs/TESTING.md) — what to run for which change.
- [Contributing](CONTRIBUTING.md) — contributor setup and validation.
- [Makefile](Makefile) and [CI workflows](.github/workflows) — executable validation definitions.
- [GitHub Releases](https://github.com/leits/MeetingBar/releases) — published version notes; check relevant tags/branches rather than assuming a particular release state.

Do not copy detailed code trees, package versions, issue lists, build numbers, coverage figures, or release snapshots into this file. Verify such details in the current repository when needed.
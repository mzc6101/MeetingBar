[![Stand With Ukraine](https://raw.githubusercontent.com/vshymanskyy/StandWithUkraine/main/banner-direct-single.svg)](https://stand-with-ukraine.pp.ua)

[![GitHub license](https://img.shields.io/github/license/leits/MeetingBar.svg)](LICENSE)

**MeetingBar** is a lightweight macOS menu-bar app that shows your current or next calendar meeting and lets you join it in one click.

It keeps meetings visible in the status bar, detects meeting links from calendar events, supports macOS Calendar and Google Calendar, and works with 50+ meeting services including Google Meet, Zoom, Microsoft Teams, Webex, and Discord.

MeetingBar is free, open source, and privacy-respecting.

> **This fork is a Rust rewrite** of [leits/MeetingBar](https://github.com/leits/MeetingBar). It keeps the original's meeting features, imports its preferences and works with its Raycast commands. It is English-only, and has no Shortcuts (App Intents) actions, in-app purchases or onboarding screens. It reads Google Calendar through *your own* Google Cloud OAuth client, shows a check-mark circle in the menu bar when nothing is upcoming, and adds a live call status (below).

<img src="https://github.com/leits/MeetingBar/blob/master/screenshot.png" width="700">

## Install

MeetingBar requires **macOS 14 or later** and a [Rust toolchain](https://rustup.rs).

1. **Google Calendar (optional).** In the [Google Cloud console](https://console.cloud.google.com), create a project, enable the *Google Calendar API*, configure the OAuth consent screen (External; scopes `openid`, `email`, `calendar.calendarlist.readonly`, `calendar.events.readonly`), and create an OAuth client of type **Desktop app**. Save it as `secrets/google_oauth_client.json`:

   ```json
   { "client_id": "….apps.googleusercontent.com", "client_secret": "…" }
   ```

   The file is gitignored and embedded at build time. Without it, the app still works with macOS Calendar.

2. **Build and install:**

   ```bash
   make install   # builds MeetingBar.app and installs it in /Applications
   ```

   The app is signed with a local identity when you have made one (`scripts/make-signing-identity.sh`, once; it lives in the git-ignored `secrets/`), so macOS permissions such as Accessibility survive rebuilds; otherwise it is ad-hoc signed and macOS forgets them on every install. The first time it launches, it imports the Swift app's preferences if `~/Library/Application Support/MeetingBar/legacy-preferences.plist` exists. Export them with `defaults export leits.MeetingBar <that path>`.

## Calendar providers

MeetingBar works with:

* **macOS Calendar**: use any calendar account synchronized with Calendar.app, including iCloud, Google, Exchange, Office 365, Yahoo, AOL, and others.
* **Google Calendar**: connect Google Calendar directly from MeetingBar.

After installation, MeetingBar opens Preferences so you can choose your calendar source and calendars.

## Features

### See what is next

* Show the current or next meeting in the macOS status bar.
* Display meeting title, time, countdown, icon, or meeting service.
* Show upcoming events from today and tomorrow in the menu.
* Filter all-day, declined, tentative, pending, or linkless events.
* Shorten long meeting titles to keep the menu bar readable.

### Know where your call stands

* The menu-bar icon becomes a small capsule while you are in a call: a video camera (struck through when your camera is off) or a phone for audio-only calls (FaceTime and iPhone calls taken on the Mac included), with a calendar behind it when the call is the meeting on your calendar.
* The capsule's mic is struck through when you are muted. In Google Meet this needs the bundled browser extension: Preferences → Advanced → **Show Extension Folder**, then Extensions → Developer mode → **Load unpacked** in Cra, Chrome, Brave, Arc, Edge or Vivaldi. In other call apps (Zoom, Slack, Teams, FaceTime…), MeetingBar reads the app's own mute button during the call, when the app shows one. This needs Accessibility access (asked once at launch; Preferences → Advanced otherwise); the call-status log records which control it read.
* A red dot shows that [Granola](https://www.granola.ai) is recording, however the recording was started. During a call or a scheduled meeting the menu offers **Record with Granola**.
* A **↳** after the title means another meeting starts within 15 minutes of this one ending, or, during a call that is not on your calendar, that the meeting shown starts within 15 minutes. Click it to see which one, when, and join it. The window can be changed or turned off in Preferences → Appearance.
* Calls are detected from which apps macOS reports using the microphone and speakers, and whether a camera is on: known call apps and browsers right away, any other app that talks both ways after a few seconds. Each change is logged on your Mac (Preferences → Advanced → Show Call Status Log) so a wrong status can be traced. MeetingBar never captures audio or video, so it needs no microphone or camera permission.

### Join meetings faster

* Join the current or next online meeting with one click.
* Join the nearest meeting with a global keyboard shortcut.
* Create ad-hoc meetings from your preferred meeting service.
* Open meeting links in a preferred browser or native app per service.
* Open event details in macOS Calendar or Fantastical.

### Get meeting reminders

* Receive macOS notifications before meetings.
* Use full-screen reminders for important meeting starts.
* Dismiss meeting notifications when you no longer need them.
* Configure reminders around your own workflow.

### Customize and automate

* Bookmark recurring meetings and access them quickly.
* Launch MeetingBar automatically at login.
* Automate with `meetingbar://` URLs (`join`, `create-meeting`, `open-clipboard`, `dismiss`, `toggle-title`, `refresh`, `preferences`) and AppleScript.
* Run custom AppleScript, for example to pause music when joining a meeting.

## Supported meeting services

MeetingBar supports more than 50 meeting services, including:

Google Meet, Zoom, Microsoft Teams, Webex, GoToMeeting, Skype, Discord, Jitsi, RingCentral, BlueJeans, Whereby, Slack Huddle, FaceTime, LiveKit Meet, Meetecho, StreamYard, and many others.

See the [full supported services list](https://github.com/leits/MeetingBar/discussions/108).

## Privacy

MeetingBar has no server and collects no data. Calendar data stays on your Mac. See [PRIVACY.md](PRIVACY.md).

## Troubleshooting

If meetings do not appear, links are not detected, or Google Calendar needs reconnecting, check the [FAQ](../../wiki/FAQ), install the [latest release](https://github.com/leits/MeetingBar/releases/latest), or [open an issue](https://github.com/leits/MeetingBar/issues/new).

Useful details for bug reports:

* MeetingBar version
* macOS version
* Calendar provider: macOS Calendar or Google Calendar
* Meeting service: Zoom, Google Meet, Microsoft Teams, Webex, etc.
* Whether the event is recurring or one-off
* Whether the event is accepted, tentative, pending, declined, or canceled
* Sanitized event title, description, location, and URL fields
* Whether manual refresh changes the behavior
* Screenshots or logs when available

## Third-party integrations

* [Raycast commands](https://github.com/raycast/script-commands/tree/master/commands#meetingbar): Join Meeting and Create Meeting work unchanged.
* [Granola](https://www.granola.ai): recording status in the icon, and Record with Granola in the menu.
* Google Meet: the extension in `extension/meet` reports mute and camera state.

## Contributing

MeetingBar is open source and welcomes focused fixes, meeting service integrations, translations, reliability improvements, and documentation updates.

See [CONTRIBUTING.md](CONTRIBUTING.md) for details.

## Credits

MeetingBar was created by [leits](https://github.com/leits) (Andrii Leitsius) in Swift. This fork rewrites it in Rust with [objc2](https://github.com/madsmtm/objc2) for AppKit, EventKit and UserNotifications, [ureq](https://github.com/algesten/ureq) for HTTP and [chrono](https://github.com/chronotope/chrono) for time.

App logo made by [Miroslav Rajkovic](https://www.rajkovic.co/).

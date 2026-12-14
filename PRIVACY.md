# Privacy Policy

MeetingBar is a macOS menu-bar app that shows your upcoming calendar meetings.
It has no server and no analytics. Everything it does happens on your Mac.

## What it reads

- **Google Calendar** (only if you connect it): your calendar list and the
  events of the calendars you select, read-only
  (`calendar.calendarlist.readonly`, `calendar.events.readonly`), plus your
  email address (`openid email`) to show which account is connected.
- **macOS Calendar** (only if you choose it and grant access): the events of
  the calendars you select.
- **Call status**: which apps macOS reports as using the microphone, and
  whether a camera is on. MeetingBar never captures audio or video.
- **Google Meet** (only if you install the MeetingBar extension): on
  `meet.google.com`, whether you are in a call, the meeting code, and whether
  your mic and camera are on. The extension passes this to the app on your Mac
  through the browser's native messaging, and nowhere else.

## What it stores

On your Mac only, in `~/Library/Application Support/MeetingBar/`: your
preferences, the Google access and refresh tokens (readable only by your
user account), and a copy of the Meet extension. A log of call-status changes (time, status, the ids of the apps using the mic and whether the call app's mute button showed you muted; no audio, no event details) is kept in `~/Library/Logs/MeetingBar/`. Event and call data are kept
in memory and never written to disk. So that the Meet extension can reach the
app, MeetingBar registers its messaging host
(`io.github.mzc6101.meetingbar.json`) in the `NativeMessagingHosts` folder of
each Chromium browser you have.

## Accessibility access

With your permission, while you are on a call in an app other than a browser,
MeetingBar reads that app's mute button (its label, such as "Mute" or
"Unmute", or its on/off state) to show whether you are muted. It looks only
in that app's windows, only during the call, and keeps nothing but muted or
not. It never clicks or changes anything in other apps. For Electron apps
(Slack, Discord, Teams) it turns on the app's accessibility tree for the call
and back off after.

## What it sends

Requests go directly from your Mac to Google's APIs
(`oauth2.googleapis.com`, `www.googleapis.com`) to sign in and read your
calendar. Nothing is sent to the developer or any third party. Opening a
meeting link opens it in the browser or meeting app you chose.

## Your control

Sign out in Preferences → Calendars to revoke MeetingBar's Google access and
delete the tokens. You can also revoke it at
<https://myaccount.google.com/permissions>. Deleting the folder above removes
everything MeetingBar stored.

## Google API data

MeetingBar's use of information received from Google APIs adheres to the
[Google API Services User Data Policy](https://developers.google.com/terms/api-services-user-data-policy),
including the Limited Use requirements.

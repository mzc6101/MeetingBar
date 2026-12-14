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

## What it stores

On your Mac only, in `~/Library/Application Support/MeetingBar/`: your
preferences, and the Google access and refresh tokens (readable only by your
user account). Event data is kept in memory and never written to disk.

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

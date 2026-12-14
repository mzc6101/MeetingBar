//! The status-item menu as plain data (port of `MenuBuilder.swift`,
//! `StatusBarMenuState.swift`, `MeetingSummaryView` and the day timeline).
//!
//! [`build`] is pure: the app renders the returned items 1:1 into an `NSMenu`
//! and routes each [`MenuAction`] back to the controller. English only.
//!
//! Fork changes from the Swift menu: no "What's new?" / "Rate App" rows, and
//! the "Join current/next event meeting" row is part of the menu (Raycast
//! script commands click it by title).

mod events;
mod status;
mod summary;
mod timeline;

#[cfg(test)]
mod tests;

use std::fmt::Display;

use chrono::{Days, Duration, NaiveDate, NaiveTime, TimeZone, Utc};

use crate::activity::Activity;
use crate::links::MeetingService;
use crate::model::{Event, Instant, ProviderHealth, Rgb};
use crate::presentation::{hides_meeting_title, shorten_title};
use crate::selection::Then;
use crate::timefmt::duration_abbrev;
use crate::settings::{Bookmark, EventTitleFormat, Provider, Settings, Shortcut, ShowEventsForPeriod};

pub use summary::MeetingSummary;
pub use timeline::{DayTimeline, HourTick, TimelineSegment};

/// Everything the menu depends on.
pub struct MenuInput<'a> {
    /// Visible events, already filtered and sorted.
    pub events: &'a [Event],
    /// The event "Join" targets, chosen by `selection::next_event`.
    pub next_event: Option<&'a Event>,
    pub settings: &'a Settings,
    pub health: &'a ProviderHealth,
    /// The active calendar provider.
    pub provider: Provider,
    pub now: Instant,
    /// Whether Fantastical is installed ("Open in Fantastical").
    pub fantastical_installed: bool,
    /// Call and Granola state, for the Granola row.
    pub activity: Activity,
    /// Whether Granola is installed.
    pub granola_installed: bool,
}

/// What a menu row does when chosen. Events are referenced by id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MenuAction {
    JoinEvent {
        event_id: String,
    },
    /// Join via the event's `alternate_links[index]`.
    JoinWithAlternateLink {
        event_id: String,
        index: usize,
    },
    /// Join the event the status bar shows (current or next).
    JoinNextMeeting,
    CreateMeeting,
    OpenMeetingFromClipboard,
    DismissEvent {
        event_id: String,
    },
    UndismissEvent {
        event_id: String,
    },
    /// Dismiss the event the status bar shows.
    DismissNextMeeting,
    RemoveAllDismissals,
    ToggleMeetingTitle,
    RefreshSources,
    ReconnectProvider,
    GrantCalendarPermission,
    OpenPreferences,
    Quit,
    CopyMeetingLink {
        event_id: String,
    },
    EmailAttendees {
        event_id: String,
    },
    OpenInFantastical {
        event_id: String,
    },
    OpenBookmark(Bookmark),
    /// Open a URL in the default browser (an event's calendar URL).
    OpenUrl(String),
    /// Start a Granola note with transcription.
    RecordWithGranola,
    OpenGranola,
}

/// A menu entry, rendered top to bottom.
#[derive(Debug, Clone, PartialEq)]
pub enum MenuItem {
    Separator,
    Row(Row),
    /// Wrapped multi-line text (event title, location, notes) in a custom view.
    Text {
        text: String,
        heading: bool,
    },
    /// The "current / next meeting" card.
    Summary(MeetingSummary),
    /// The day timeline strip.
    Timeline(DayTimeline),
}

/// A standard `NSMenuItem`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Row {
    /// Plain title; event rows keep their time column apart (see [`Row::plain_title`]).
    pub title: String,
    /// Event rows: the tab-aligned time column in front of the title.
    pub time: Option<TimeColumn>,
    pub style: Style,
    pub icon: Option<Icon>,
    /// The icon is tinted like disabled text (past events shown inactive).
    pub icon_dimmed: bool,
    /// A running event: the renderer appends the "running" icon after the title.
    pub running_marker: bool,
    pub enabled: bool,
    pub tooltip: Option<String>,
    pub key: Option<Key>,
    pub submenu: Option<Vec<MenuItem>>,
    pub action: Option<MenuAction>,
}

impl Row {
    /// A greyed-out, non-interactive row.
    fn info(title: impl Into<String>) -> Row {
        Row { title: title.into(), ..Row::default() }
    }

    fn action(title: impl Into<String>, action: MenuAction) -> Row {
        Row { enabled: true, action: Some(action), ..Row::info(title) }
    }

    fn submenu(title: impl Into<String>, items: Vec<MenuItem>) -> Row {
        Row { enabled: true, submenu: Some(items), ..Row::info(title) }
    }

    /// The `NSMenuItem.title`: `"start–end<TAB>title"` for event rows.
    pub fn plain_title(&self) -> String {
        match &self.time {
            Some(time) => format!("{}\t{}", time.plain(), self.title),
            None => self.title.clone(),
        }
    }
}

impl From<Row> for MenuItem {
    fn from(row: Row) -> MenuItem {
        MenuItem::Row(row)
    }
}

/// Text styling; all flags off is the plain menu font.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Style {
    pub bold: bool,
    /// Disabled-text colour.
    pub inactive: bool,
    pub strikethrough: bool,
    /// Dotted underline.
    pub underline: bool,
    /// Smaller font, secondary colour.
    pub secondary: bool,
    pub section_header: bool,
}

/// "10:00–10:30" / "All day": the start leads, the end is de-emphasised.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TimeColumn {
    pub start: String,
    /// `None` for all-day events or when end times are hidden.
    pub end: Option<String>,
}

impl TimeColumn {
    pub fn plain(&self) -> String {
        match &self.end {
            Some(end) => format!("{}–{end}", self.start),
            None => self.start.clone(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Icon {
    /// A filled dot in the calendar's colour.
    Dot(Rgb),
    /// A meeting-service icon (`None` = the generic "no online session"
    /// placeholder) with an optional calendar-colour dot in its corner.
    Service { service: Option<MeetingService>, badge: Option<Rgb> },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    /// This character with the Command modifier.
    Command(char),
    /// A user-recorded global shortcut.
    Shortcut(Shortcut),
}

/// Shared context while building one menu.
struct Ctx<'a, Tz: TimeZone> {
    input: &'a MenuInput<'a>,
    tz: &'a Tz,
    today: NaiveDate,
}

/// Builds the whole status-item menu.
pub fn build<Tz: TimeZone>(input: &MenuInput, tz: &Tz) -> Vec<MenuItem>
where
    Tz::Offset: Display,
{
    let today = input.now.with_timezone(tz).date_naive();
    let cx = Ctx { input, tz, today };
    let settings = input.settings;

    let mut items = cx.top_section();
    if cx.selected_calendar_count() > 0 {
        let tomorrow = today + Days::new(1);
        let today_events = cx.events_starting_on(today);
        let tomorrow_events = cx.events_starting_on(tomorrow);
        match settings.show_events_for_period {
            ShowEventsForPeriod::Today => {
                let subdue = today_events.is_empty() && !tomorrow_events.is_empty();
                items.extend(cx.date_section(today, "Today", today_events, subdue));
            }
            ShowEventsForPeriod::TodayAndTomorrow => {
                items.extend(cx.date_section(today, "Today", today_events, false));
                items.push(MenuItem::Separator);
                items.extend(cx.date_section(tomorrow, "Tomorrow", tomorrow_events, false));
            }
        }
    }
    items.push(MenuItem::Separator);
    items.extend(cx.join_section());
    if !settings.bookmarks.is_empty() {
        items.push(MenuItem::Separator);
        items.extend(bookmarks_section(&settings.bookmarks));
    }
    items.push(MenuItem::Separator);
    items.extend(preferences_section());
    items
}

impl<Tz: TimeZone> Ctx<'_, Tz>
where
    Tz::Offset: Display,
{
    fn selected_calendar_count(&self) -> usize {
        self.input.settings.selected_calendar_ids.get(&self.input.provider).map_or(0, Vec::len)
    }

    /// Events that start on the given local day.
    fn events_starting_on(&self, date: NaiveDate) -> Vec<&Event> {
        let on_day = |e: &&Event| e.start.with_timezone(self.tz).date_naive() == date;
        self.input.events.iter().filter(on_day).collect()
    }

    /// Local midnight of `date` (an hour later if midnight does not exist).
    fn start_of_day(&self, date: NaiveDate) -> Instant {
        let midnight = date.and_time(NaiveTime::MIN);
        let local = self
            .tz
            .from_local_datetime(&midnight)
            .earliest()
            .or_else(|| self.tz.from_local_datetime(&(midnight + Duration::hours(1))).earliest());
        local.map_or(self.input.now, |t| t.with_timezone(&Utc))
    }

    // Top section ------------------------------------------------------------

    fn top_section(&self) -> Vec<MenuItem> {
        let mut items: Vec<MenuItem> = self.timeline().into_iter().collect();
        items.extend(self.meeting_control_section());
        items.push(MenuItem::Separator);
        items
    }

    /// The summary card and warnings, or the reason there is no meeting.
    fn meeting_control_section(&self) -> Vec<MenuItem> {
        let warning = status::warning(self.input.provider, self.input.health);
        if let Some(event) = self.input.next_event {
            let actions = Row {
                style: Style { secondary: true, ..Style::default() },
                ..Row::submenu("More actions", self.event_actions(event))
            };
            let mut items = vec![MenuItem::Summary(self.summary(event)), actions.into()];
            items.extend(warning.into_iter().flat_map(status::Warning::items));
            return items;
        }
        let has_calendars = self.selected_calendar_count() > 0;
        match warning {
            // A stale refresh replaces the generic "nothing upcoming" message.
            Some(status::Warning::Stale) if has_calendars => status::Warning::Stale.items(),
            Some(w) if w != status::Warning::Stale => w.empty_items(),
            _ if !has_calendars => status::empty_items(
                "No calendars selected",
                "Select Calendars in Preferences",
                MenuAction::OpenPreferences,
            ),
            _ => status::empty_items("No upcoming meetings", "Refresh sources", MenuAction::RefreshSources),
        }
    }

    // Date sections ----------------------------------------------------------

    fn date_section(&self, date: NaiveDate, title: &str, mut events: Vec<&Event>, subdue_empty: bool) -> Vec<MenuItem> {
        let header = Row {
            style: Style { section_header: true, ..Style::default() },
            ..Row::info(format!("{title} ({})", date.format("%a, %-d %b")))
        };
        let mut items = vec![header.into()];
        events.sort_by_key(|e| e.start);
        if events.is_empty() {
            let style = Style { secondary: subdue_empty, inactive: subdue_empty, ..Style::default() };
            items.push(Row { style, ..Row::info(format!("Nothing for {}", title.to_lowercase())) }.into());
        }
        items.extend(events.into_iter().filter_map(|e| self.event_row(e)));
        items
    }

    // Join section -----------------------------------------------------------

    fn join_section(&self) -> Vec<MenuItem> {
        let settings = self.input.settings;
        let next = self.input.next_event;
        let started = |e: &Event| e.start < self.input.now;
        let mut items = Vec::new();

        if let Some(event) = next {
            let title = if started(event) { "Join current event meeting" } else { "Join next event meeting" };
            items.push(Row::action(title, MenuAction::JoinNextMeeting).into());
            items.extend(self.alternate_links_row(event).map(MenuItem::from));
        }
        items.extend(self.granola_row().map(MenuItem::from));

        items.push(
            Row {
                key: settings.shortcuts.create_meeting.map(Key::Shortcut),
                ..Row::action("Create meeting", MenuAction::CreateMeeting)
            }
            .into(),
        );

        let mut quick = Vec::new();
        if let Some(event) = next {
            let title = if started(event) { "Dismiss current meeting" } else { "Dismiss next meeting" };
            quick.push(Row::action(title, MenuAction::DismissNextMeeting));
        }
        if !settings.dismissed_events.is_empty() {
            quick.push(Row::action("Remove all dismissals", MenuAction::RemoveAllDismissals));
        }
        quick.push(Row {
            key: settings.shortcuts.open_clipboard.map(Key::Shortcut),
            ..Row::action("Open meeting from clipboard", MenuAction::OpenMeetingFromClipboard)
        });
        let toggle_title = match settings.event_title_format {
            EventTitleFormat::Show => Some("Hide meeting title"),
            EventTitleFormat::Generic => Some("Show meeting title"),
            EventTitleFormat::Dot | EventTitleFormat::None => None,
        };
        quick.extend(toggle_title.map(|title| Row {
            key: settings.shortcuts.toggle_meeting_title.map(Key::Shortcut),
            ..Row::action(title, MenuAction::ToggleMeetingTitle)
        }));
        quick.push(Row::action("Refresh sources", MenuAction::RefreshSources));

        items.push(Row::submenu("Quick Actions", quick.into_iter().map(MenuItem::from).collect()).into());
        items
    }
}

impl<Tz: TimeZone> Ctx<'_, Tz>
where
    Tz::Offset: Display,
{
    /// "Record with Granola" while in a call or a meeting that is on, or
    /// "Recording in Granola" while it records (however that started).
    fn granola_row(&self) -> Option<Row> {
        let input = self.input;
        if !input.granola_installed {
            return None;
        }
        if input.activity.recording {
            return Some(Row {
                icon: Some(Icon::Dot(RECORDING_RED)),
                tooltip: Some("Open Granola".into()),
                ..Row::action("Recording in Granola — Open notes", MenuAction::OpenGranola)
            });
        }
        let meeting_on = input.next_event.is_some_and(|e| e.start - Duration::minutes(5) <= input.now && input.now < e.end);
        (input.activity.call.is_some() || meeting_on).then(|| Row::action("Record with Granola", MenuAction::RecordWithGranola))
    }
}

/// The red of the recording dot.
pub const RECORDING_RED: Rgb = Rgb(0xEE, 0x3B, 0x33);

/// The small menu the status bar's "↳" opens: the meeting that comes next
/// (after the shown one, or after your unscheduled call), how soon it
/// starts, and how it joins.
pub fn following_menu<Tz: TimeZone>(input: &MenuInput, then: Then, tz: &Tz) -> Vec<MenuItem>
where
    Tz::Offset: Display,
{
    let cx = Ctx { input, tz, today: input.now.with_timezone(tz).date_naive() };
    let name = |e: &Event| {
        if hides_meeting_title(input.settings) { "this meeting".to_string() } else { shorten_title(&e.title, 40) }
    };
    let (heading, following) = match then {
        Then::AfterEvent { shown, next } => (format!("Right after {}", name(shown)), next),
        Then::AfterCall { next } => ("After this call".to_string(), next),
    };
    let header = Row { style: Style { section_header: true, ..Style::default() }, ..Row::info(heading) };
    let mut items: Vec<MenuItem> = vec![header.into()];
    items.extend(cx.event_row(following));

    let when = if following.start <= input.now {
        "now".to_string()
    } else {
        format!("in {}", duration_abbrev(input.now - Duration::seconds(60), following.start))
    };
    let detail = match then {
        Then::AfterEvent { shown, .. } => match (following.start - shown.end).num_minutes() {
            m if m < 0 => format!("{when} · overlaps by {} min", -m),
            0 => format!("{when} · starts as this one ends"),
            m => format!("{when} · starts {m} min after this one ends"),
        },
        Then::AfterCall { .. } => when,
    };
    items.push(Row { style: Style { secondary: true, ..Style::default() }, ..Row::info(detail) }.into());
    if following.meeting_link.is_some() {
        items.push(MenuItem::Separator);
        items.push(Row::action(format!("Join {}", name(following)), MenuAction::JoinEvent { event_id: following.id.clone() }).into());
    }
    items
}

/// Inline under a bold header for up to three bookmarks, else a submenu.
fn bookmarks_section(bookmarks: &[Bookmark]) -> Vec<MenuItem> {
    let rows = bookmarks.iter().map(|b| Row::action(b.name.clone(), MenuAction::OpenBookmark(b.clone())).into());
    if bookmarks.len() > 3 {
        return vec![Row::submenu("Bookmarks", rows.collect()).into()];
    }
    let header = Row { style: Style { bold: true, ..Style::default() }, ..Row::info("Bookmarks") };
    std::iter::once(header.into()).chain(rows).collect()
}

fn preferences_section() -> Vec<MenuItem> {
    let preferences =
        Row { key: Some(Key::Command(',')), ..Row::action("Preferences…", MenuAction::OpenPreferences) };
    let quit = Row { key: Some(Key::Command('q')), ..Row::action("Quit MeetingBar", MenuAction::Quit) };
    vec![preferences.into(), quit.into()]
}


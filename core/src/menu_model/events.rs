//! Event rows, their styling and the details submenu.

use std::fmt::Display;

use chrono::TimeZone;

use crate::links;
use crate::model::{Attendee, AttendeeStatus, Event, EventStatus};
use crate::settings::{
    DeclinedEventsAppearance, NonAllDayEventsAppearance, ParticipationAppearance, PastEventsAppearance,
};
use crate::timefmt;

use crate::presentation::shorten_title;

use super::{Ctx, Icon, MenuAction, MenuItem, Row, Style, TimeColumn};

impl<Tz: TimeZone> Ctx<'_, Tz>
where
    Tz::Offset: Display,
{
    /// "10:00" and "10:30", or "All day" and nothing.
    pub(super) fn time_texts(&self, event: &Event) -> (String, String) {
        if event.is_all_day {
            return ("All day".into(), String::new());
        }
        let format = self.input.settings.time_format;
        (timefmt::clock(event.start, self.tz, format), timefmt::clock(event.end, self.tz, format))
    }

    /// Whether the user's settings let the event appear in the menu.
    pub(super) fn is_shown(&self, event: &Event) -> bool {
        let settings = self.input.settings;
        let declined = event.participation == AttendeeStatus::Declined || event.status == EventStatus::Canceled;
        let hidden_declined = declined && settings.declined_events_appearance == DeclinedEventsAppearance::Hide;
        let hidden_past = event.end < self.input.now && settings.past_events_appearance == PastEventsAppearance::Hide;
        let hidden_personal =
            event.attendees.is_empty() && settings.personal_events_appearance == PastEventsAppearance::Hide;
        !(hidden_declined || hidden_past || hidden_personal)
    }

    /// `None` when the event is hidden.
    pub(super) fn event_row(&self, event: &Event) -> Option<MenuItem> {
        if !self.is_shown(event) {
            return None;
        }
        let settings = self.input.settings;
        let (start, end) = self.time_texts(event);
        let time = TimeColumn { start, end: (!event.is_all_day && settings.show_event_end_time).then_some(end) };
        let (style, active) = self.base_style(event);
        let mut row = Row {
            title: self.menu_title(event),
            time: Some(time),
            style,
            icon: self.icon(event),
            ..Row::action("", MenuAction::JoinEvent { event_id: event.id.clone() })
        };
        self.apply_timing(&mut row, event, active);

        if settings.show_event_details {
            row.submenu = Some(self.details(event));
        } else {
            row.tooltip = Some(event.title.clone());
        }
        Some(row.into())
    }

    fn menu_title(&self, event: &Event) -> String {
        let settings = self.input.settings;
        let mut title = if settings.shorten_event_title {
            shorten_title(&event.title, settings.menu_event_title_length)
        } else {
            event.title.clone()
        };
        if settings.is_dismissed(&event.id) {
            title = format!("[dismissed] {title}");
        }
        title
    }

    /// Service icon and/or calendar colour, per the two menu preferences.
    fn icon(&self, event: &Event) -> Option<Icon> {
        let settings = self.input.settings;
        let color = settings.show_event_calendar_color.then_some(event.calendar.color);
        match (settings.show_meeting_service_icon, &event.meeting_link) {
            (false, _) => color.map(Icon::Dot),
            // Without a link keep the icon column aligned: colour dot, else the placeholder.
            (true, None) => Some(color.map_or(Icon::Service { service: None, badge: None }, Icon::Dot)),
            (true, Some(link)) => Some(Icon::Service { service: link.service, badge: color }),
        }
    }

    /// Style from the event's response, calendar and settings, plus whether
    /// it still counts as active (not declined / canceled / personal-inactive).
    fn base_style(&self, event: &Event) -> (Style, bool) {
        let settings = self.input.settings;
        let mut style = Style::default();
        let mut active = true;

        if event.participation == AttendeeStatus::Declined || event.status == EventStatus::Canceled {
            if settings.declined_events_appearance == DeclinedEventsAppearance::ShowInactive {
                style.inactive = true;
            } else {
                style.strikethrough = true;
            }
            active = false;
        }
        if !event.is_all_day
            && settings.non_all_day_events == NonAllDayEventsAppearance::ShowInactiveWithoutMeetingLink
            && event.meeting_link.is_none()
        {
            style.inactive = true;
        }
        let mut participation = |status, appearance| {
            if event.participation != status {
                return;
            }
            match appearance {
                ParticipationAppearance::ShowInactive => style.inactive = true,
                ParticipationAppearance::ShowUnderlined => style.underline = true,
                ParticipationAppearance::Show | ParticipationAppearance::Hide => {}
            }
        };
        participation(AttendeeStatus::Pending, settings.show_pending_events);
        participation(AttendeeStatus::Tentative, settings.show_tentative_events);
        if event.attendees.is_empty() && settings.personal_events_appearance == PastEventsAppearance::ShowInactive {
            style.inactive = true;
            active = false;
        }
        (style, active)
    }

    /// Past events may be dimmed; running ones are bold with a marker.
    fn apply_timing(&self, row: &mut Row, event: &Event, active: bool) {
        let (settings, now) = (self.input.settings, self.input.now);
        if event.status == EventStatus::Canceled {
            return;
        }
        if event.end < now {
            if settings.past_events_appearance == PastEventsAppearance::ShowInactive {
                row.style.inactive = true;
                row.icon_dimmed = true;
            }
        } else if event.start < now && event.end > now {
            row.style.bold = active && settings.show_tentative_events != ParticipationAppearance::ShowUnderlined;
            row.running_marker = active;
        }
    }

    // Details submenu --------------------------------------------------------

    fn details(&self, event: &Event) -> Vec<MenuItem> {
        let mut items = vec![MenuItem::Text { text: event.title.clone(), heading: true }, MenuItem::Separator];

        let status = match event.participation {
            AttendeeStatus::Accepted => " 👍 Accepted".into(),
            AttendeeStatus::Declined => " 👎 Declined".into(),
            AttendeeStatus::Tentative => " ☝️ Tentative".into(),
            AttendeeStatus::Pending => " ⏳ Pending".into(),
            AttendeeStatus::Unknown => " ❔ Unknown".into(),
            _ => format!(" ❔ ({})", format!("{:?}", event.status).to_lowercase()),
        };
        items.push(Row::info(format!("Status: {status}")).into());
        items.push(MenuItem::Separator);

        if !event.is_all_day {
            let (start, end) = self.time_texts(event);
            let minutes = (event.end - event.start).num_minutes();
            items.push(Row::info(format!("{start} - {end} ({minutes} minutes)")).into());
            items.push(MenuItem::Separator);
        }
        if self.selected_calendar_count() > 1 {
            items.push(Row::info(format!("Calendar: {}", event.calendar.title)).into());
            items.push(MenuItem::Separator);
        }
        if let Some(location) = event.location.as_ref().filter(|l| !l.is_empty()) {
            items.push(Row::info("Location:").into());
            items.push(MenuItem::Text { text: location.clone(), heading: false });
            items.push(MenuItem::Separator);
        }
        if let Some(organizer) = &event.organizer {
            items.push(Row::info(format!("Organizer: {}", organizer.name)).into());
            items.push(MenuItem::Separator);
        }
        let notes = event.notes.as_deref().map(links::clean_notes).filter(|n| !n.is_empty());
        if let Some(notes) = notes {
            items.push(Row::info("Notes:").into());
            items.push(MenuItem::Text { text: notes, heading: false });
            items.push(MenuItem::Separator);
        }
        if !event.attendees.is_empty() {
            let mut attendees: Vec<&Attendee> = event.attendees.iter().collect();
            attendees.sort_by_key(|a| a.status as u8);
            items.push(Row::info(format!("Attendees ({})", attendees.len())).into());
            items.extend(attendees.into_iter().map(|a| attendee_row(a).into()));
            items.push(MenuItem::Separator);
        }
        items.extend(self.event_actions(event));
        items
    }

    /// Actions on one event; the details submenu and the "More actions" card submenu share them.
    pub(super) fn event_actions(&self, event: &Event) -> Vec<MenuItem> {
        let id = || event.id.clone();
        let mut items: Vec<MenuItem> = self.alternate_links_row(event).into_iter().map(MenuItem::from).collect();
        if event.meeting_link.is_some() {
            items.push(Row::action("Copy meeting link", MenuAction::CopyMeetingLink { event_id: id() }).into());
        }
        items.push(
            if self.input.settings.is_dismissed(&event.id) {
                Row::action("Remove dismissal", MenuAction::UndismissEvent { event_id: id() })
            } else {
                Row::action("Dismiss meeting", MenuAction::DismissEvent { event_id: id() })
            }
            .into(),
        );
        items.push(Row::action("Email attendees", MenuAction::EmailAttendees { event_id: id() }).into());
        // Only when the provider supplies a usable URL, so a broken link is never opened.
        if let Some(url) = &event.calendar_open_url {
            items.push(Row::action("Open in Calendar App", MenuAction::OpenUrl(url.clone())).into());
        }
        if self.input.fantastical_installed {
            items.push(Row::action("Open in Fantastical", MenuAction::OpenInFantastical { event_id: id() }).into());
        }
        items
    }

    /// "Join with other link" submenu, if the event has more than one link.
    pub(super) fn alternate_links_row(&self, event: &Event) -> Option<Row> {
        if event.alternate_links.is_empty() {
            return None;
        }
        let links = event.alternate_links.iter().enumerate().map(|(index, link)| {
            let service = link.service.map_or("Other", |s| s.name());
            let title = match link.url.host_str() {
                Some(host) => format!("{service} - {host}"),
                None => service.to_string(),
            };
            let action = MenuAction::JoinWithAlternateLink { event_id: event.id.clone(), index };
            Row { tooltip: Some(link.url.to_string()), ..Row::action(title, action) }.into()
        });
        Some(Row::submenu("Join with other link", links.collect()))
    }
}

fn attendee_row(attendee: &Attendee) -> Row {
    let name = if attendee.is_current_user { format!("{} (you)", attendee.name) } else { attendee.name.clone() };
    let role = if attendee.optional { "*" } else { "" };
    let status = match attendee.status {
        AttendeeStatus::Tentative => " [tentative]",
        AttendeeStatus::Pending => " [?]",
        _ => "",
    };
    Row {
        style: Style { strikethrough: attendee.status == AttendeeStatus::Declined, ..Style::default() },
        ..Row::info(format!("- {name}{role} {status}"))
    }
}

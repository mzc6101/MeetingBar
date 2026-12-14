//! The "current / next meeting" card (`MeetingSummaryView`).

use std::collections::HashSet;
use std::fmt::Display;

use chrono::TimeZone;

use crate::links::MeetingService;
use crate::model::Event;
use crate::timefmt;

use super::{Ctx, MenuAction};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MeetingSummary {
    /// "Current meeting" / "Next meeting".
    pub section_title: String,
    /// "in 25m" until the meeting starts; `None` while running and for all-day events.
    pub countdown: Option<String>,
    pub event_title: String,
    /// Time range, meeting service, account and calendar; duplicates removed.
    pub metadata: Vec<String>,
    pub service: Option<MeetingService>,
    /// Shows a "Join" pill and runs this when the card is clicked; `None` without a meeting link.
    pub join: Option<MenuAction>,
}

impl MeetingSummary {
    /// "Next meeting • in 25m".
    pub fn section_title_text(&self) -> String {
        match &self.countdown {
            Some(countdown) => format!("{} • {countdown}", self.section_title),
            None => self.section_title.clone(),
        }
    }

    /// "10:00 – 10:30 • Zoom • Work".
    pub fn metadata_text(&self) -> String {
        self.metadata.join(" • ")
    }
}

impl<Tz: TimeZone> Ctx<'_, Tz>
where
    Tz::Offset: Display,
{
    pub(super) fn summary(&self, event: &Event) -> MeetingSummary {
        let now = self.input.now;
        let is_current = event.start <= now && event.end > now;
        let (start, end) = self.time_texts(event);
        let time_range = if event.is_all_day { start } else { format!("{start} – {end}") };

        let link_service = event.meeting_link.as_ref().and_then(|link| link.service);
        let calendar = &event.calendar;
        let account = [
            calendar.email.as_deref(),
            Some(calendar.source.as_str()).filter(|source| *source != "unknown"),
            event.organizer.as_ref().and_then(|o| o.email.as_deref()),
        ]
        .into_iter()
        .flatten()
        .map(str::trim)
        .find(|value| !value.is_empty());

        let countdown =
            (!is_current && !event.is_all_day).then(|| format!("in {}", timefmt::duration_abbrev(now, event.start)));

        MeetingSummary {
            section_title: if is_current { "Current meeting" } else { "Next meeting" }.into(),
            countdown,
            event_title: event.title.clone(),
            metadata: unique_values(
                [Some(time_range), link_service.map(|s| s.name().to_string()), account.map(String::from)]
                    .into_iter()
                    .chain([Some(calendar.title.clone())]),
            ),
            service: link_service,
            join: event.meeting_link.as_ref().map(|_| MenuAction::JoinEvent { event_id: event.id.clone() }),
        }
    }
}

/// Trims values and drops empty or case-insensitively repeated ones.
fn unique_values(values: impl IntoIterator<Item = Option<String>>) -> Vec<String> {
    let mut seen = HashSet::new();
    values
        .into_iter()
        .flatten()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty() && seen.insert(v.to_lowercase()))
        .collect()
}

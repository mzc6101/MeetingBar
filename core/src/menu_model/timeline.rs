//! The day timeline strip (`DayTimelineView` layout decisions): a window from
//! three hours before to six hours after "now", with events packed into rows.

use std::fmt::Display;

use chrono::{Duration, Offset, SubsecRound, TimeZone};

use crate::model::{Instant, Rgb};
use crate::settings::TimeFormat;

use super::{Ctx, MenuItem};

const HOURS_BEFORE: i64 = 3;
const HOURS_AFTER: i64 = 6;

#[derive(Debug, Clone, PartialEq)]
pub struct DayTimeline {
    /// Events overlapping the visible window.
    pub segments: Vec<TimelineSegment>,
    /// Number of rows the segments are packed into.
    pub rows: usize,
    pub ticks: Vec<HourTick>,
    /// Position of "now" as a fraction of the window.
    pub now: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TimelineSegment {
    pub event_id: String,
    /// Shown as the tooltip.
    pub title: String,
    pub color: Rgb,
    /// The next event is drawn heavier.
    pub highlighted: bool,
    /// Start and end as fractions (0 to 1) of the visible window, clamped to it.
    pub start: f64,
    pub end: f64,
    /// Row index, 0 at the top.
    pub row: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub struct HourTick {
    /// Fraction (0 to 1) of the visible window.
    pub position: f64,
    /// "14" or "2 PM".
    pub label: String,
}

/// An event clipped to the day, before layout.
pub(super) struct Span {
    pub event_id: String,
    pub title: String,
    pub color: Rgb,
    pub highlighted: bool,
    pub start: Instant,
    pub end: Instant,
}

impl DayTimeline {
    pub(super) fn new<Tz: TimeZone>(spans: Vec<Span>, now: Instant, tz: &Tz, format: TimeFormat) -> DayTimeline
    where
        Tz::Offset: Display,
    {
        let lower = now - Duration::hours(HOURS_BEFORE);
        let upper = now + Duration::hours(HOURS_AFTER);
        let total_ms = (upper - lower).num_milliseconds() as f64;
        let fraction = |t: Instant| (t.clamp(lower, upper) - lower).num_milliseconds() as f64 / total_ms;

        // Pack each visible segment into the first row where it overlaps nothing.
        let mut rows: Vec<Vec<(Instant, Instant)>> = Vec::new();
        let mut segments = Vec::new();
        for span in spans.into_iter().filter(|s| s.end > lower && s.start < upper) {
            let free = rows.iter().position(|row| row.iter().all(|&(s, e)| !(s < span.end && e > span.start)));
            let row = free.unwrap_or_else(|| {
                rows.push(Vec::new());
                rows.len() - 1
            });
            rows[row].push((span.start, span.end));
            segments.push(TimelineSegment {
                start: fraction(span.start),
                end: fraction(span.end),
                row,
                event_id: span.event_id,
                title: span.title,
                color: span.color,
                highlighted: span.highlighted,
            });
        }

        // Whole local hours inside the window.
        let offset = i64::from(tz.offset_from_utc_datetime(&lower.naive_utc()).fix().local_minus_utc());
        let into_hour = (lower.timestamp() + offset).rem_euclid(3600);
        let mut tick = lower.trunc_subsecs(0) - Duration::seconds(into_hour);
        if into_hour > 0 {
            tick += Duration::hours(1);
        }
        let mut ticks = Vec::new();
        while tick <= upper {
            let label = tick.with_timezone(tz).format(match format {
                TimeFormat::Military => "%H",
                TimeFormat::AmPm => "%-I %p",
            });
            ticks.push(HourTick { position: fraction(tick), label: label.to_string() });
            tick += Duration::hours(1);
        }

        DayTimeline { segments, rows: rows.len(), ticks, now: fraction(now) }
    }
}

impl<Tz: TimeZone> Ctx<'_, Tz>
where
    Tz::Offset: Display,
{
    /// The strip, if enabled and there are events today. It lists the events
    /// that get a row, clipped to today, and highlights the next one.
    pub(super) fn timeline(&self) -> Option<MenuItem> {
        let settings = self.input.settings;
        let today_events = self.events_starting_on(self.today);
        if !settings.show_timeline_in_menu || today_events.is_empty() {
            return None;
        }
        let day_start = self.start_of_day(self.today);
        let day_end = self.start_of_day(self.today + chrono::Days::new(1));
        let highlighted = self.input.next_event.map(|e| &e.id);
        let spans = today_events
            .into_iter()
            .filter(|e| self.is_shown(e))
            .map(|e| Span {
                event_id: e.id.clone(),
                title: e.title.clone(),
                color: e.calendar.color,
                highlighted: highlighted == Some(&e.id),
                start: e.start.max(day_start),
                end: e.end.min(day_end),
            })
            .collect();
        Some(MenuItem::Timeline(DayTimeline::new(spans, self.input.now, self.tz, settings.time_format)))
    }
}

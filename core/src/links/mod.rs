//! Meeting services catalog, link detection, URL cleanup and opening plans
//! (port of `MeetingLinkDetector.swift`, `MeetingProvider.swift`,
//! `MeetingServices.swift` and the pure parts of `MeetingOpener.swift`).

mod detect;
mod html;
mod opening;
mod redirects;
mod services;

use url::Url;

pub use detect::{detect_all, detect_in_text};
pub use html::clean_notes;
pub use opening::{
    open_plan, open_plan_in, opening_action, resolve_opening, AppLocator, OpenPlan, OpenStep, OpeningAction,
    ResolvedOpening,
};
pub use services::{create_meeting_link, MeetingService, OpeningMode};

/// A meeting URL and the service it belongs to (`None` for e.g. a calendar page).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct MeetingLink {
    pub service: Option<MeetingService>,
    pub url: Url,
}

/// The event fields a meeting link can come from.
#[derive(Debug, Clone, Copy, Default)]
pub struct LinkSources<'a> {
    pub conference_url: Option<&'a str>,
    pub location: Option<&'a str>,
    pub event_url: Option<&'a str>,
    pub notes: Option<&'a str>,
    pub calendar_email: Option<&'a str>,
    pub current_user_email: Option<&'a str>,
}

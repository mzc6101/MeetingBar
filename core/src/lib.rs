//! Platform-independent MeetingBar logic. Everything here is pure (explicit
//! `now`, time zone and settings) except the Google HTTP client.

pub mod actions;
pub mod activity;
pub mod filtering;
pub mod google;
pub mod links;
pub mod menu_model;
pub mod model;
pub mod notify_plan;
pub mod presentation;
pub mod selection;
pub mod settings;
pub mod timefmt;

#[cfg(test)]
mod testing;

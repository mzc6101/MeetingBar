//! Provider health as menu warnings (`StatusBarMenuState.providerWarning`).

use crate::model::ProviderHealth;
use crate::settings::Provider;

use super::{MenuAction, MenuItem, Row, Style};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Warning {
    AuthRequired,
    PermissionRequired,
    /// The last refresh failed; the events shown are from an earlier success.
    Stale,
    RefreshFailed,
}

/// The warning the active provider's health calls for, if any.
pub(super) fn warning(provider: Provider, health: &ProviderHealth) -> Option<Warning> {
    if provider == Provider::AppleCalendar && health.calendar_permission_required {
        Some(Warning::PermissionRequired)
    } else if health.auth_required {
        Some(Warning::AuthRequired)
    } else if health.is_stale {
        Some(Warning::Stale)
    } else if health.last_error.is_some() {
        Some(Warning::RefreshFailed)
    } else {
        None
    }
}

impl Warning {
    pub(super) fn title(self) -> &'static str {
        match self {
            Warning::AuthRequired => "Google Calendar needs to be reconnected",
            Warning::PermissionRequired => "Calendar permission is required",
            Warning::Stale => "Calendar refresh failed — showing last known data",
            Warning::RefreshFailed => "Calendar refresh failed",
        }
    }

    fn action_label(self) -> &'static str {
        match self {
            Warning::AuthRequired => "Reconnect Google Calendar",
            Warning::PermissionRequired => "Grant Calendar Permission",
            Warning::Stale | Warning::RefreshFailed => "Refresh sources",
        }
    }

    fn action(self) -> MenuAction {
        match self {
            Warning::AuthRequired => MenuAction::ReconnectProvider,
            Warning::PermissionRequired => MenuAction::GrantCalendarPermission,
            Warning::Stale | Warning::RefreshFailed => MenuAction::RefreshSources,
        }
    }

    /// Message plus fix-it action, shown beneath the meeting card.
    pub(super) fn items(self) -> Vec<MenuItem> {
        vec![Row::info(self.title()).into(), Row::action(self.action_label(), self.action()).into()]
    }

    /// The same, as the bold empty state when there is no meeting to show.
    pub(super) fn empty_items(self) -> Vec<MenuItem> {
        empty_items(self.title(), self.action_label(), self.action())
    }
}

/// Bold message plus action, for when there is no meeting card.
pub(super) fn empty_items(title: &str, action_label: &str, action: MenuAction) -> Vec<MenuItem> {
    let message = Row { style: Style { bold: true, ..Style::default() }, ..Row::info(title) };
    vec![message.into(), Row::action(action_label, action).into()]
}

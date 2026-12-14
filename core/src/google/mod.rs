//! Google Calendar provider: OAuth 2.0 (loopback redirect + PKCE, Desktop
//! client), token refresh/revoke, calendar list, paginated event fetch and
//! JSON -> `Event` parsing (port of `Providers/Google/*`).
//!
//! Everything here blocks; call it from a background thread. Use [`sign_in`]
//! once, persist the returned [`Tokens`], then drive a [`Session`].

mod api;
mod oauth;
mod page;
mod parse;
mod policy;
mod transport;

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::model::Instant;

pub use api::Session;
pub use oauth::{sign_in, CancelFlag};
pub use transport::{Response, Transport, UreqTransport};

/// OAuth client of the user's own GCP project (Desktop app type).
#[derive(Debug, Clone)]
pub struct ClientConfig {
    pub client_id: String,
    pub client_secret: String,
}

/// Persisted by the app (Keychain) as JSON.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tokens {
    pub access_token: String,
    pub refresh_token: String,
    pub expires_at: Instant,
    /// From the ID token's `email` claim.
    pub email: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GoogleError {
    /// Sign-in lost: refresh token revoked/expired, or 401 after refresh.
    AuthRequired(String),
    /// No connectivity / timeout. Transient.
    Network(String),
    /// 403/429 rate limiting. Transient.
    RateLimited(String),
    /// A calendar the account may not read (403 that is not a quota error).
    /// [`Session::events`] skips these unless every selected calendar fails.
    Forbidden(String),
    /// User closed / superseded the sign-in flow.
    Cancelled,
    /// Anything else (HTTP status + message, bad JSON, …).
    Other(String),
}

impl fmt::Display for GoogleError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::AuthRequired(m) | Self::Network(m) | Self::RateLimited(m) | Self::Forbidden(m) | Self::Other(m) => {
                f.write_str(m)
            }
            Self::Cancelled => f.write_str("Google Calendar authorization was cancelled"),
        }
    }
}
impl std::error::Error for GoogleError {}

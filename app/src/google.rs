//! Google sign-in state: the OAuth client, the live session and an
//! in-progress browser sign-in.

use std::sync::Arc;

use meetingbar_core::google::{sign_in, CancelFlag, ClientConfig, Session, Tokens};

use crate::app::with_app;
use crate::{store, util};

fn client_config() -> Option<ClientConfig> {
    Some(ClientConfig {
        client_id: option_env!("MB_GOOGLE_CLIENT_ID")?.to_string(),
        client_secret: option_env!("MB_GOOGLE_CLIENT_SECRET")?.to_string(),
    })
}

fn session(config: ClientConfig, tokens: Tokens) -> Arc<Session> {
    Arc::new(Session::new(config, tokens, store::save_tokens))
}

#[derive(Default)]
pub struct GoogleState {
    pub session: Option<Arc<Session>>,
    pending: Option<CancelFlag>,
}

impl GoogleState {
    pub fn restore() -> Self {
        let session = client_config().zip(store::load_tokens()).map(|(c, t)| session(c, t));
        GoogleState { session, pending: None }
    }

    pub fn email(&self) -> Option<String> {
        self.session.as_ref().and_then(|s| s.email())
    }

    pub fn is_signing_in(&self) -> bool {
        self.pending.is_some()
    }

    /// Opens Google's consent page in the browser and waits (off the main
    /// thread) for the loopback redirect. A newer attempt cancels the older.
    pub fn sign_in(&mut self, force_consent: bool) {
        let Some(config) = client_config() else {
            crate::notify::alert(
                "Google sign-in is not configured",
                "This build has no Google OAuth client. Put your client in secrets/google_oauth_client.json and rebuild.",
            );
            return;
        };
        if let Some(previous) = self.pending.take() {
            previous.cancel();
        }
        let cancel = CancelFlag::new();
        self.pending = Some(cancel.clone());
        std::thread::spawn(move || {
            let open = |url: &str| {
                let url = url.to_string();
                util::on_main(move || {
                    util::open_url(&url);
                });
            };
            let result = sign_in(&config, force_consent, &open, &cancel).map(|tokens| {
                store::save_tokens(&tokens);
                session(config, tokens)
            });
            util::on_main(move || {
                with_app(move |app| {
                    if !cancel.is_cancelled() {
                        app.google.pending = None;
                    }
                    app.google_signed_in(result);
                })
            });
        });
    }

    pub fn cancel_sign_in(&mut self) {
        if let Some(pending) = self.pending.take() {
            pending.cancel();
        }
    }

    /// Revokes the grant (best effort, in the background) and forgets the tokens.
    pub fn sign_out(&mut self) {
        self.cancel_sign_in();
        if let Some(session) = self.session.take() {
            std::thread::spawn(move || session.sign_out());
        }
        store::delete_tokens();
    }
}

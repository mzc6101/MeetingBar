//! OAuth 2.0 for an installed (Desktop) client: browser sign-in over a
//! loopback redirect with PKCE, token refresh and revocation.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use chrono::Utc;
use serde::Deserialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
use url::Url;

use super::transport::{Response, Transport, UreqTransport};
use super::{ClientConfig, GoogleError, Tokens};

const AUTH_ENDPOINT: &str = "https://accounts.google.com/o/oauth2/v2/auth";
const TOKEN_ENDPOINT: &str = "https://oauth2.googleapis.com/token";
const REVOKE_ENDPOINT: &str = "https://oauth2.googleapis.com/revoke";
const SCOPES: &str = "openid email https://www.googleapis.com/auth/calendar.calendarlist.readonly \
                      https://www.googleapis.com/auth/calendar.events.readonly";
/// How long to wait for the user to finish in the browser.
const SIGN_IN_TIMEOUT: Duration = Duration::from_secs(5 * 60);
const POLL_INTERVAL: Duration = Duration::from_millis(50);
const CLOSE_TAB_PAGE: &str = "<!doctype html><meta charset=utf-8><title>MeetingBar</title>\
    <body style=\"font:16px -apple-system,sans-serif;text-align:center;margin-top:20vh\">\
    You can close this tab and return to MeetingBar.";

/// Lets another thread abort a pending [`sign_in`] (a newer attempt, or the
/// user cancelling). Clones share the flag.
#[derive(Debug, Clone, Default)]
pub struct CancelFlag(Arc<AtomicBool>);

impl CancelFlag {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn cancel(&self) {
        self.0.store(true, Ordering::Relaxed);
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
}

/// Interactive sign-in. Blocks until the user finishes in the browser, the flow
/// is cancelled (`GoogleError::Cancelled`) or five minutes pass.
///
/// `open_browser` receives the authorization URL. With `force_consent` Google
/// always shows the consent screen. Google only issues a refresh token when
/// the user walks through consent; an account that still holds an earlier
/// grant authorizes silently and returns none, so the flow is re-run once with
/// consent in that case.
pub fn sign_in(
    config: &ClientConfig,
    force_consent: bool,
    open_browser: &dyn Fn(&str),
    cancel: &CancelFlag,
) -> Result<Tokens, GoogleError> {
    sign_in_with(&UreqTransport::new(), config, force_consent, open_browser, cancel, SIGN_IN_TIMEOUT)
}

fn sign_in_with(
    transport: &dyn Transport,
    config: &ClientConfig,
    force_consent: bool,
    open_browser: &dyn Fn(&str),
    cancel: &CancelFlag,
    timeout: Duration,
) -> Result<Tokens, GoogleError> {
    let authorize = |consent| authorize(transport, config, consent, open_browser, cancel, timeout);
    let mut grant = authorize(force_consent)?;
    if grant.refresh_token.is_none() && !force_consent {
        grant = authorize(true)?;
    }
    let refresh_token =
        grant.refresh_token.clone().ok_or_else(|| GoogleError::Other("Google returned no refresh token".into()))?;
    Ok(grant.into_tokens(refresh_token, None))
}

/// One authorization-code round trip: browser, loopback redirect, code exchange.
fn authorize(
    transport: &dyn Transport,
    config: &ClientConfig,
    consent: bool,
    open_browser: &dyn Fn(&str),
    cancel: &CancelFlag,
    timeout: Duration,
) -> Result<TokenResponse, GoogleError> {
    let listener = TcpListener::bind(("127.0.0.1", 0)).map_err(io_error)?;
    listener.set_nonblocking(true).map_err(io_error)?;
    let redirect_uri = format!("http://127.0.0.1:{}", listener.local_addr().map_err(io_error)?.port());
    let (verifier, state) = (random_token(32)?, random_token(16)?);

    open_browser(&authorization_url(config, &redirect_uri, &state, &verifier, consent));
    let code = await_code(&listener, &state, cancel, timeout)?;

    token_request(
        transport,
        &[
            ("grant_type", "authorization_code"),
            ("code", &code),
            ("code_verifier", &verifier),
            ("redirect_uri", &redirect_uri),
            ("client_id", &config.client_id),
            ("client_secret", &config.client_secret),
        ],
    )
}

fn authorization_url(config: &ClientConfig, redirect_uri: &str, state: &str, verifier: &str, consent: bool) -> String {
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier));
    let mut url = Url::parse(AUTH_ENDPOINT).expect("constant URL");
    {
        let mut query = url.query_pairs_mut();
        query
            .append_pair("client_id", &config.client_id)
            .append_pair("redirect_uri", redirect_uri)
            .append_pair("response_type", "code")
            .append_pair("scope", SCOPES)
            .append_pair("state", state)
            .append_pair("code_challenge", &challenge)
            .append_pair("code_challenge_method", "S256")
            .append_pair("access_type", "offline");
        if consent {
            query.append_pair("prompt", "consent");
        }
    }
    url.into()
}

/// `bytes` random bytes, base64url-encoded (PKCE verifier / `state`).
fn random_token(bytes: usize) -> Result<String, GoogleError> {
    let mut buf = vec![0; bytes];
    getrandom::fill(&mut buf).map_err(|e| GoogleError::Other(format!("no randomness available: {e}")))?;
    Ok(URL_SAFE_NO_PAD.encode(buf))
}

fn io_error(e: std::io::Error) -> GoogleError {
    GoogleError::Other(format!("loopback listener failed: {e}"))
}

/// Serves the loopback redirect until it delivers the authorization code.
/// Requests that are not the redirect (favicon probes) or carry the wrong
/// `state` are answered and ignored.
fn await_code(listener: &TcpListener, state: &str, cancel: &CancelFlag, timeout: Duration) -> Result<String, GoogleError> {
    let deadline = Instant::now() + timeout;
    loop {
        if cancel.is_cancelled() {
            return Err(GoogleError::Cancelled);
        }
        if Instant::now() >= deadline {
            return Err(GoogleError::Other("Google sign-in timed out".into()));
        }
        match listener.accept() {
            Ok((stream, _)) => {
                if let Some(outcome) = handle_redirect(stream, state) {
                    return outcome;
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => std::thread::sleep(POLL_INTERVAL),
            Err(e) => return Err(io_error(e)),
        }
    }
}

/// Answers one loopback request; `Some` when it settles the flow.
fn handle_redirect(mut stream: TcpStream, state: &str) -> Option<Result<String, GoogleError>> {
    stream.set_nonblocking(false).ok()?;
    stream.set_read_timeout(Some(Duration::from_secs(2))).ok()?;
    let mut request_line = String::new();
    BufReader::new((&stream).take(8192)).read_line(&mut request_line).ok()?;
    let target = request_line.split_whitespace().nth(1)?;
    let url = Url::parse("http://127.0.0.1").ok()?.join(target).ok()?;
    let param = |name: &str| url.query_pairs().find(|(k, _)| k == name).map(|(_, v)| v.into_owned());

    let outcome = match (param("code"), param("error"), param("state")) {
        (_, _, got) if got.as_deref() != Some(state) => {
            respond(&mut stream, "400 Bad Request", "Invalid sign-in request.");
            return None;
        }
        (_, Some(error), _) if error == "access_denied" => Err(GoogleError::Cancelled),
        (_, Some(error), _) => Err(GoogleError::Other(format!("Google sign-in failed: {error}"))),
        (Some(code), None, _) => Ok(code),
        (None, None, _) => {
            respond(&mut stream, "404 Not Found", "");
            return None;
        }
    };
    respond(&mut stream, "200 OK", CLOSE_TAB_PAGE);
    Some(outcome)
}

fn respond(stream: &mut TcpStream, status: &str, body: &str) {
    let head = format!(
        "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    // The browser may already have gone away; there is nothing useful to do then.
    let _ = stream.write_all(head.as_bytes()).and_then(|()| stream.write_all(body.as_bytes()));
}

#[derive(Debug, Deserialize)]
struct TokenResponse {
    access_token: String,
    expires_in: i64,
    refresh_token: Option<String>,
    id_token: Option<String>,
}

impl TokenResponse {
    /// `refresh_token` and `email` are the fallbacks when the response carries none.
    fn into_tokens(self, refresh_token: String, email: Option<String>) -> Tokens {
        Tokens {
            access_token: self.access_token,
            refresh_token: self.refresh_token.unwrap_or(refresh_token),
            expires_at: Utc::now() + chrono::Duration::seconds(self.expires_in),
            email: self.id_token.as_deref().and_then(email_from_id_token).or(email),
        }
    }
}

/// The `email` claim of an ID token. The signature is not checked: the token
/// came straight from Google's token endpoint over TLS.
fn email_from_id_token(id_token: &str) -> Option<String> {
    let payload = URL_SAFE_NO_PAD.decode(id_token.split('.').nth(1)?).ok()?;
    let claims: Value = serde_json::from_slice(&payload).ok()?;
    claims["email"].as_str().map(String::from)
}

/// Exchanges the stored refresh token for a new access token. A revoked or
/// expired grant (`invalid_grant`) is `AuthRequired`.
pub(super) fn refresh(transport: &dyn Transport, config: &ClientConfig, current: &Tokens) -> Result<Tokens, GoogleError> {
    if current.refresh_token.is_empty() {
        return Err(GoogleError::AuthRequired("Google Calendar authorization is required".into()));
    }
    let response = token_request(
        transport,
        &[
            ("grant_type", "refresh_token"),
            ("refresh_token", &current.refresh_token),
            ("client_id", &config.client_id),
            ("client_secret", &config.client_secret),
        ],
    )?;
    Ok(response.into_tokens(current.refresh_token.clone(), current.email.clone()))
}

/// Revokes an access or refresh token.
pub(super) fn revoke(transport: &dyn Transport, token: &str) -> Result<(), GoogleError> {
    match transport.post_form(REVOKE_ENDPOINT, &[("token", token)])? {
        Response { status: 200, .. } => Ok(()),
        Response { status, .. } => Err(GoogleError::Other(format!("token revocation failed with HTTP {status}"))),
    }
}

fn token_request(transport: &dyn Transport, form: &[(&str, &str)]) -> Result<TokenResponse, GoogleError> {
    let Response { status, body } = transport.post_form(TOKEN_ENDPOINT, form)?;
    if (200..300).contains(&status) {
        return serde_json::from_str(&body).map_err(|e| GoogleError::Other(format!("invalid token response: {e}")));
    }
    let error = serde_json::from_str::<Value>(&body).ok().and_then(|v| v["error"].as_str().map(String::from));
    Err(match (status, error.as_deref()) {
        (_, Some("invalid_grant")) => GoogleError::AuthRequired("Google Calendar authorization is required".into()),
        (429, _) => GoogleError::RateLimited("Google token endpoint rate limit".into()),
        _ => GoogleError::Other(format!("Google token request failed with HTTP {status}: {}", error.unwrap_or_default())),
    })
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;
    use crate::google::transport::mock::{reply, Mock, Sent};

    fn config() -> ClientConfig {
        ClientConfig { client_id: "test-client-id".into(), client_secret: "test-client-secret".into() }
    }

    fn id_token(email: &str) -> String {
        let payload = URL_SAFE_NO_PAD.encode(format!(r#"{{"email":"{email}","sub":"1"}}"#));
        format!("eyJhbGciOiJSUzI1NiJ9.{payload}.signature")
    }

    fn param(url: &str, name: &str) -> Option<String> {
        crate::google::page::query_param(url, name)
    }

    /// Plays the browser: on a thread, GETs the redirect URI built by `redirect_query`.
    fn browser(redirect_query: impl Fn(&str) -> String + Send + Sync + 'static) -> impl Fn(&str) {
        let redirect_query = Arc::new(redirect_query);
        move |auth_url| {
            let (auth_url, redirect_query) = (auth_url.to_string(), redirect_query.clone());
            std::thread::spawn(move || {
                let redirect = param(&auth_url, "redirect_uri").unwrap();
                let query = redirect_query(&auth_url);
                let mut stream = TcpStream::connect(redirect.trim_start_matches("http://")).unwrap();
                write!(stream, "GET /?{query} HTTP/1.1\r\nHost: localhost\r\n\r\n").unwrap();
                let mut reply = String::new();
                stream.read_to_string(&mut reply).unwrap();
                assert!(reply.contains("You can close this tab"));
            });
        }
    }

    fn redirect_with_code(auth_url: &str) -> String {
        format!("code=auth-code&state={}", param(auth_url, "state").unwrap())
    }

    fn token_mock(responses: Vec<&'static str>) -> Mock {
        let next = Mutex::new(responses.into_iter());
        Mock::new(move |_| reply(200, next.lock().unwrap().next().expect("unexpected token request")))
    }

    fn with_refresh() -> String {
        format!(
            r#"{{"access_token":"access-1","expires_in":3600,"refresh_token":"refresh-1","id_token":"{}"}}"#,
            id_token("me@example.com")
        )
    }

    #[test]
    fn authorization_url_has_pkce_state_and_offline_access() {
        let url = authorization_url(&config(), "http://127.0.0.1:5000", "st", "verifier", false);
        assert!(url.starts_with("https://accounts.google.com/o/oauth2/v2/auth?"));
        assert_eq!(param(&url, "client_id").as_deref(), Some("test-client-id"));
        assert_eq!(param(&url, "redirect_uri").as_deref(), Some("http://127.0.0.1:5000"));
        assert_eq!(param(&url, "response_type").as_deref(), Some("code"));
        assert_eq!(param(&url, "state").as_deref(), Some("st"));
        assert_eq!(param(&url, "access_type").as_deref(), Some("offline"));
        assert_eq!(param(&url, "code_challenge_method").as_deref(), Some("S256"));
        assert_eq!(param(&url, "code_challenge"), Some(URL_SAFE_NO_PAD.encode(Sha256::digest("verifier"))));
        assert_eq!(param(&url, "prompt"), None);
        let scope = param(&url, "scope").unwrap();
        assert!(scope.split(' ').eq([
            "openid",
            "email",
            "https://www.googleapis.com/auth/calendar.calendarlist.readonly",
            "https://www.googleapis.com/auth/calendar.events.readonly"
        ]));
        let forced = authorization_url(&config(), "http://127.0.0.1:5000", "st", "verifier", true);
        assert_eq!(param(&forced, "prompt").as_deref(), Some("consent"));
    }

    #[test]
    fn sign_in_completes_the_loopback_flow() {
        let body = with_refresh();
        let mock = Mock::new(move |_| reply(200, &body));
        let urls = Mutex::new(vec![]);
        let open = browser(redirect_with_code);
        let tokens = sign_in_with(
            &mock,
            &config(),
            false,
            &|url| {
                urls.lock().unwrap().push(url.to_string());
                open(url)
            },
            &CancelFlag::new(),
            Duration::from_secs(10),
        )
        .unwrap();

        assert_eq!(tokens.access_token, "access-1");
        assert_eq!(tokens.refresh_token, "refresh-1");
        assert_eq!(tokens.email.as_deref(), Some("me@example.com"));
        assert!(tokens.expires_at > Utc::now() + chrono::Duration::minutes(55));

        let urls = urls.lock().unwrap();
        assert_eq!(urls.len(), 1, "a refresh token came back, so no second consent run");
        let sent: Vec<Sent> = mock.requests();
        assert_eq!(sent.len(), 1);
        let form = |name: &str| sent[0].form.iter().find(|(k, _)| k == name).map(|(_, v)| v.clone());
        assert_eq!(sent[0].url, TOKEN_ENDPOINT);
        assert_eq!(form("code").as_deref(), Some("auth-code"));
        assert_eq!(form("redirect_uri"), param(&urls[0], "redirect_uri"));
        let verifier = form("code_verifier").unwrap();
        assert_eq!(param(&urls[0], "code_challenge"), Some(URL_SAFE_NO_PAD.encode(Sha256::digest(verifier))));
        assert_eq!(form("client_secret").as_deref(), Some("test-client-secret"));
    }

    #[test]
    fn silent_regrant_without_refresh_token_reruns_with_consent() {
        let mock = token_mock(vec![
            r#"{"access_token":"silent","expires_in":3600}"#,
            r#"{"access_token":"access-2","expires_in":3600,"refresh_token":"refresh-2"}"#,
        ]);
        let urls = Mutex::new(vec![]);
        let open = browser(redirect_with_code);
        let tokens = sign_in_with(
            &mock,
            &config(),
            false,
            &|url| {
                urls.lock().unwrap().push(url.to_string());
                open(url)
            },
            &CancelFlag::new(),
            Duration::from_secs(10),
        )
        .unwrap();
        assert_eq!(tokens.refresh_token, "refresh-2");
        let urls = urls.lock().unwrap();
        assert_eq!(urls.iter().map(|u| param(u, "prompt")).collect::<Vec<_>>(), [None, Some("consent".into())]);
    }

    #[test]
    fn no_refresh_token_even_with_consent_is_an_error() {
        let mock = token_mock(vec![r#"{"access_token":"a","expires_in":3600}"#]);
        let result = sign_in_with(
            &mock,
            &config(),
            true,
            &browser(redirect_with_code),
            &CancelFlag::new(),
            Duration::from_secs(10),
        );
        assert!(matches!(result, Err(GoogleError::Other(m)) if m.contains("no refresh token")));
    }

    #[test]
    fn stray_and_forged_requests_are_ignored_until_the_real_redirect() {
        let mock = token_mock(vec![r#"{"access_token":"a","expires_in":3600,"refresh_token":"r"}"#]);
        let open = browser(|auth_url| {
            // Forged state first (ignored), then the genuine redirect.
            let redirect = param(auth_url, "redirect_uri").unwrap();
            let mut stream = TcpStream::connect(redirect.trim_start_matches("http://")).unwrap();
            write!(stream, "GET /?code=evil&state=wrong HTTP/1.1\r\n\r\n").unwrap();
            let mut sink = String::new();
            stream.read_to_string(&mut sink).unwrap();
            assert!(sink.starts_with("HTTP/1.1 400"));
            redirect_with_code(auth_url)
        });
        let tokens =
            sign_in_with(&mock, &config(), false, &open, &CancelFlag::new(), Duration::from_secs(10)).unwrap();
        assert_eq!(tokens.refresh_token, "r");
        assert!(mock.requests()[0].form.contains(&("code".into(), "auth-code".into())));
    }

    #[test]
    fn denied_consent_is_cancelled() {
        let mock = token_mock(vec![]);
        let open = browser(|auth_url| format!("error=access_denied&state={}", param(auth_url, "state").unwrap()));
        let result = sign_in_with(&mock, &config(), false, &open, &CancelFlag::new(), Duration::from_secs(10));
        assert_eq!(result.unwrap_err(), GoogleError::Cancelled);
        assert!(mock.requests().is_empty());
    }

    #[test]
    fn cancelling_aborts_a_pending_sign_in() {
        let cancel = CancelFlag::new();
        let canceller = cancel.clone();
        let result = sign_in_with(
            &token_mock(vec![]),
            &config(),
            false,
            &|_| {
                let canceller = canceller.clone();
                std::thread::spawn(move || {
                    std::thread::sleep(Duration::from_millis(100));
                    canceller.cancel();
                });
            },
            &cancel,
            Duration::from_secs(10),
        );
        assert_eq!(result.unwrap_err(), GoogleError::Cancelled);
    }

    #[test]
    fn sign_in_times_out() {
        let result =
            sign_in_with(&token_mock(vec![]), &config(), false, &|_| {}, &CancelFlag::new(), Duration::from_millis(200));
        assert!(matches!(result, Err(GoogleError::Other(m)) if m.contains("timed out")));
    }

    #[test]
    fn email_comes_from_the_id_token_payload() {
        assert_eq!(email_from_id_token(&id_token("a@b.com")).as_deref(), Some("a@b.com"));
        assert_eq!(email_from_id_token("garbage"), None);
        assert_eq!(email_from_id_token("a.!!!.c"), None);
    }

    fn current() -> Tokens {
        Tokens {
            access_token: "old".into(),
            refresh_token: "refresh-old".into(),
            expires_at: Utc::now(),
            email: Some("kept@example.com".into()),
        }
    }

    #[test]
    fn refresh_keeps_refresh_token_and_email_when_omitted() {
        let mock = token_mock(vec![r#"{"access_token":"new","expires_in":1800}"#]);
        let tokens = refresh(&mock, &config(), &current()).unwrap();
        assert_eq!(tokens.access_token, "new");
        assert_eq!(tokens.refresh_token, "refresh-old");
        assert_eq!(tokens.email.as_deref(), Some("kept@example.com"));
    }

    #[test]
    fn refresh_adopts_a_rotated_refresh_token() {
        let mock = token_mock(vec![r#"{"access_token":"new","expires_in":1800,"refresh_token":"refresh-new"}"#]);
        assert_eq!(refresh(&mock, &config(), &current()).unwrap().refresh_token, "refresh-new");
    }

    #[test]
    fn refresh_rejection_requires_reauthorization() {
        let mock = Mock::new(|_| reply(400, r#"{"error":"invalid_grant"}"#));
        assert!(matches!(refresh(&mock, &config(), &current()), Err(GoogleError::AuthRequired(_))));
    }

    #[test]
    fn refresh_network_error_is_not_an_auth_error() {
        let mock = Mock::new(|_| Err(GoogleError::Network("offline".into())));
        assert_eq!(refresh(&mock, &config(), &current()).unwrap_err(), GoogleError::Network("offline".into()));
    }

    #[test]
    fn refresh_server_error_is_not_an_auth_error() {
        let mock = Mock::new(|_| reply(503, "unavailable"));
        assert!(matches!(refresh(&mock, &config(), &current()), Err(GoogleError::Other(m)) if m.contains("503")));
    }

    #[test]
    fn missing_refresh_token_requires_authorization_without_a_request() {
        let mock = token_mock(vec![]);
        let tokens = Tokens { refresh_token: String::new(), ..current() };
        assert!(matches!(refresh(&mock, &config(), &tokens), Err(GoogleError::AuthRequired(_))));
        assert!(mock.requests().is_empty());
    }

    #[test]
    fn revoke_posts_the_token() {
        let mock = Mock::new(|_| reply(200, ""));
        revoke(&mock, "tok").unwrap();
        let sent = mock.requests();
        assert_eq!(sent[0].url, REVOKE_ENDPOINT);
        assert_eq!(sent[0].form, [("token".to_string(), "tok".to_string())]);
        assert!(revoke(&Mock::new(|_| reply(400, "")), "tok").is_err());
    }
}

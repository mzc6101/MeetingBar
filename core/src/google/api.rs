//! Authenticated Calendar API access: the token-holding [`Session`], calendar
//! list and event fetch (port of `GoogleCalendarDataReader` / `HTTPClient`).

use std::sync::{Mutex, PoisonError};

use chrono::{Duration, SecondsFormat, TimeZone, Utc};
use serde_json::Value;

use super::page::{self, encode_component, Page};
use super::policy::{self, Decision};
use super::transport::{Transport, UreqTransport};
use super::{oauth, parse, ClientConfig, GoogleError, Tokens};
use crate::model::{Calendar, Event, Instant, Rgb};

const API: &str = "https://www.googleapis.com/calendar/v3";
/// An access token expiring sooner than this is refreshed before use.
const FRESHNESS_MARGIN: Duration = Duration::seconds(300);

/// A signed-in account. Share it between threads (`Arc<Session>`): requests run
/// concurrently, token refreshes are serialized and made at most once per
/// stale token. Refreshed tokens are passed to the `on_tokens` callback (while
/// the refresh lock is held, so keep it quick) for the app to persist.
pub struct Session<T = UreqTransport> {
    config: ClientConfig,
    transport: T,
    tokens: Mutex<Tokens>,
    on_tokens: Box<dyn Fn(&Tokens) + Send + Sync>,
}

impl Session {
    pub fn new(config: ClientConfig, tokens: Tokens, on_tokens: impl Fn(&Tokens) + Send + Sync + 'static) -> Self {
        Self::with_transport(UreqTransport::new(), config, tokens, on_tokens)
    }
}

impl<T: Transport> Session<T> {
    pub fn with_transport(
        transport: T,
        config: ClientConfig,
        tokens: Tokens,
        on_tokens: impl Fn(&Tokens) + Send + Sync + 'static,
    ) -> Self {
        Self { config, transport, tokens: Mutex::new(tokens), on_tokens: Box::new(on_tokens) }
    }

    /// The account's email address, if known.
    pub fn email(&self) -> Option<String> {
        self.lock().email.clone()
    }

    /// All calendars of the account, hidden ones included.
    pub fn calendars(&self) -> Result<Vec<Calendar>, GoogleError> {
        let email = self.email();
        let url = format!("{API}/users/me/calendarList?maxResults=250&showHidden=true");
        let items = self.fetch_all(&url, None)?;
        Ok(items.iter().filter_map(|item| calendar(item, email.as_deref())).collect())
    }

    /// Events overlapping `from..to` from the given calendars. A calendar the
    /// account may not read is skipped unless none is readable; any other
    /// failure discards everything fetched so far. Events are parsed with
    /// `tz` (all-day boundaries) and `custom_regexes` (link detection).
    pub fn events<Tz: TimeZone>(
        &self,
        calendars: &[Calendar],
        from: Instant,
        to: Instant,
        custom_regexes: &[String],
        tz: &Tz,
    ) -> Result<Vec<Event>, GoogleError> {
        let rfc3339 = |t: Instant| t.to_rfc3339_opts(SecondsFormat::Secs, true);
        let (time_min, time_max) = (rfc3339(from), rfc3339(to));
        let mut events = Vec::new();
        let mut successful = 0;
        let mut forbidden = Vec::new();
        for calendar in calendars {
            let url = events_url(&calendar.id, &time_min, &time_max);
            match self.fetch_all(&url, Some(&calendar.id)) {
                Ok(items) => {
                    events.extend(items.iter().filter_map(|item| parse::event(item, calendar, custom_regexes, tz)));
                    successful += 1;
                }
                Err(error @ GoogleError::Forbidden(_)) => forbidden.push(error),
                Err(error) => return Err(error),
            }
        }
        policy::finish_batch(events, successful, forbidden)
    }

    /// Revokes both tokens at Google. Best effort: failures are ignored, since
    /// the caller discards the grant either way. Drop the session afterwards.
    pub fn sign_out(&self) {
        let tokens = self.lock().clone();
        for token in [&tokens.refresh_token, &tokens.access_token] {
            let _ = oauth::revoke(&self.transport, token);
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Tokens> {
        self.tokens.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// A usable access token. With `rejected`, the API refused that token, so
    /// refresh unless another thread already replaced it; otherwise refresh
    /// only when it expires within the freshness margin.
    fn access_token(&self, rejected: Option<&str>) -> Result<String, GoogleError> {
        let mut tokens = self.lock();
        let stale = match rejected {
            Some(rejected) => tokens.access_token == rejected,
            None => tokens.expires_at <= Utc::now() + FRESHNESS_MARGIN,
        };
        if stale {
            *tokens = oauth::refresh(&self.transport, &self.config, &tokens)?;
            (self.on_tokens)(&tokens);
        }
        Ok(tokens.access_token.clone())
    }

    fn fetch_all(&self, url: &str, calendar_id: Option<&str>) -> Result<Vec<Value>, GoogleError> {
        page::fetch_all(url, |page_url| self.fetch_page(page_url, calendar_id))
    }

    /// One authenticated GET; a 401/403 refreshes the token and retries once.
    fn fetch_page(&self, url: &str, calendar_id: Option<&str>) -> Result<Page, GoogleError> {
        let mut token = self.access_token(None)?;
        let mut retrying = false;
        loop {
            let response = self.transport.get(url, &token)?;
            match policy::classify(response.status, retrying, calendar_id, &response.body) {
                Decision::Proceed => return Page::parse(&response.body, url),
                Decision::RefreshAndRetry => {
                    token = self.access_token(Some(&token))?;
                    retrying = true;
                }
                Decision::Fail(error) => return Err(error),
            }
        }
    }
}

/// Maps a calendarList entry; entries missing id, summary or colour are skipped.
fn calendar(item: &Value, email: Option<&str>) -> Option<Calendar> {
    Some(Calendar {
        id: item["id"].as_str()?.to_string(),
        title: item["summary"].as_str()?.to_string(),
        source: email.unwrap_or("Google").to_string(),
        email: email.map(String::from),
        color: Rgb::from_hex(item["backgroundColor"].as_str()?),
    })
}

/// Events list URL. The calendar id may contain `#`, `@`, `+` and similar, so it
/// is percent-encoded as a path segment.
fn events_url(calendar_id: &str, time_min: &str, time_max: &str) -> String {
    format!(
        "{API}/calendars/{}/events?singleEvents=true&orderBy=startTime&eventTypes=default&timeMax={}&timeMin={}",
        encode_component(calendar_id),
        encode_component(time_max),
        encode_component(time_min),
    )
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use super::*;
    use crate::google::page::query_param;
    use crate::google::transport::mock::{reply, Mock, Sent};

    fn config() -> ClientConfig {
        ClientConfig { client_id: "test-client-id".into(), client_secret: "test-client-secret".into() }
    }

    fn tokens(access: &str, expires_in: Duration) -> Tokens {
        Tokens {
            access_token: access.into(),
            refresh_token: "test-refresh".into(),
            expires_at: Utc::now() + expires_in,
            email: Some("owner@example.com".into()),
        }
    }

    fn session(mock: Mock) -> Session<Mock> {
        Session::with_transport(mock, config(), tokens("fixture-token", Duration::hours(1)), |_| {})
    }

    fn day() -> (Instant, Instant) {
        (Utc.with_ymd_and_hms(2026, 10, 18, 0, 0, 0).unwrap(), Utc.with_ymd_and_hms(2026, 10, 19, 0, 0, 0).unwrap())
    }

    fn cal(id: &str) -> Calendar {
        Calendar { id: id.into(), title: id.into(), source: "Google".into(), email: None, color: Rgb::default() }
    }

    fn fetch_events(s: &Session<Mock>, calendars: &[Calendar]) -> Result<Vec<Event>, GoogleError> {
        let (from, to) = day();
        s.events(calendars, from, to, &[], &Utc)
    }

    fn bearers(s: &Session<Mock>) -> Vec<String> {
        s.transport.requests().into_iter().filter_map(|r| r.bearer).collect()
    }

    /// Answers token-endpoint posts with a fresh access token.
    fn refreshing(get: impl Fn(&Sent) -> Result<crate::google::Response, GoogleError> + Send + Sync + 'static) -> Mock {
        Mock::new(move |r| {
            if r.url.ends_with("/token") {
                reply(200, r#"{"access_token":"fresh-token","expires_in":3600}"#)
            } else {
                get(r)
            }
        })
    }

    #[test]
    fn calendar_list_and_paginated_events_produce_a_meeting() {
        let s = session(Mock::new(|r| {
            if r.url.contains("calendarList") {
                return reply(
                    200,
                    r##"{"items":[
                        {"id":"work@example.com","summary":"Engineering","backgroundColor":"#ff0000"},
                        {"id":"personal@example.com","summary":"Personal","backgroundColor":"#00ff00"},
                        {"id":"no-color","summary":"Skipped"}]}"##,
                );
            }
            if r.url.contains("work%40example.com") {
                return match query_param(&r.url, "pageToken") {
                    None => reply(
                        200,
                        r#"{"items":[{"id":"standup","summary":"Team standup","status":"confirmed",
                            "start":{"dateTime":"2026-10-18T09:00:00Z"},"end":{"dateTime":"2026-10-18T09:30:00Z"},
                            "conferenceData":{"entryPoints":[{"entryPointType":"video","uri":"https://meet.google.com/abc-defg-hij"}]}}],
                          "nextPageToken":"last"}"#,
                    ),
                    Some(_) => reply(200, r#"{"items":[]}"#),
                };
            }
            reply(200, r#"{"kind":"calendar#events"}"#)
        }));

        let calendars = s.calendars().unwrap();
        let ids: Vec<_> = calendars.iter().map(|c| c.id.as_str()).collect();
        assert_eq!(ids, ["work@example.com", "personal@example.com"]);
        assert_eq!(calendars[0].color, Rgb(255, 0, 0));
        assert_eq!(calendars[0].email.as_deref(), Some("owner@example.com"));

        let events = fetch_events(&s, &calendars).unwrap();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].id, "standup");
        assert_eq!(events[0].calendar.id, "work@example.com");
        assert_eq!(events[0].conference_url.as_deref(), Some("https://meet.google.com/abc-defg-hij"));

        let requests = s.transport.requests();
        assert_eq!(requests.len(), 4);
        let event_requests: Vec<_> = requests.iter().filter(|r| r.url.contains("/events")).collect();
        assert_eq!(event_requests.len(), 3);
        for r in &event_requests {
            let param = |name| query_param(&r.url, name).unwrap();
            assert_eq!(param("timeMin"), "2026-10-18T00:00:00Z");
            assert_eq!(param("timeMax"), "2026-10-19T00:00:00Z");
            assert_eq!(param("singleEvents"), "true");
            assert_eq!(param("orderBy"), "startTime");
            assert_eq!(param("eventTypes"), "default");
        }
        let page_tokens: Vec<_> = event_requests.iter().filter_map(|r| query_param(&r.url, "pageToken")).collect();
        assert_eq!(page_tokens, ["last"]);
        assert!(bearers(&s).iter().all(|b| b == "fixture-token"));
    }

    #[test]
    fn events_url_encodes_special_calendar_ids() {
        let url = events_url("group.v.calendar.google.com#contacts+team@example.com", "2026-01-01T00:00:00Z", "2026-01-02T00:00:00Z");
        assert!(url.contains("/calendars/group.v.calendar.google.com%23contacts%2Bteam%40example.com/events?"));
        assert!(!url.contains('#'));
        assert_eq!(query_param(&url, "timeMin").as_deref(), Some("2026-01-01T00:00:00Z"));
        assert_eq!(query_param(&url, "timeMax").as_deref(), Some("2026-01-02T00:00:00Z"));
    }

    #[test]
    fn a_401_refreshes_the_token_then_retries_with_the_new_one() {
        let persisted = Arc::new(Mutex::new(vec![]));
        let sink = persisted.clone();
        let mock = refreshing(|r| match r.bearer.as_deref() {
            Some("expired-token") => reply(401, r#"{"error":{"code":401}}"#),
            _ => reply(200, r##"{"items":[{"id":"recovered","summary":"x","backgroundColor":"#000000"}]}"##),
        });
        let s = Session::with_transport(mock, config(), tokens("expired-token", Duration::hours(1)), move |t| {
            sink.lock().unwrap().push(t.clone())
        });

        assert_eq!(s.calendars().unwrap()[0].id, "recovered");
        assert_eq!(bearers(&s), ["expired-token", "fresh-token"]);
        let refreshes: Vec<_> = s.transport.requests().into_iter().filter(|r| r.url.ends_with("/token")).collect();
        assert_eq!(refreshes.len(), 1);
        assert!(refreshes[0].form.contains(&("grant_type".into(), "refresh_token".into())));
        assert!(refreshes[0].form.contains(&("refresh_token".into(), "test-refresh".into())));
        let saved = persisted.lock().unwrap();
        assert_eq!(saved.len(), 1);
        assert_eq!(saved[0].access_token, "fresh-token");
        assert_eq!(saved[0].refresh_token, "test-refresh");
        assert_eq!(saved[0].email.as_deref(), Some("owner@example.com"));
    }

    #[test]
    fn a_second_401_requires_auth_without_retrying_forever() {
        let s = session(refreshing(|_| reply(401, "{}")));
        assert!(matches!(s.calendars(), Err(GoogleError::AuthRequired(_))));
        assert_eq!(s.transport.requests().iter().filter(|r| r.bearer.is_some()).count(), 2);
        assert_eq!(s.transport.requests().iter().filter(|r| r.url.ends_with("/token")).count(), 1);
    }

    #[test]
    fn quota_403_is_rate_limited_without_refreshing() {
        let s = session(refreshing(|_| reply(403, r#"{"error":{"code":403,"errors":[{"reason":"rateLimitExceeded"}]}}"#)));
        assert!(matches!(fetch_events(&s, &[cal("team@example.com")]), Err(GoogleError::RateLimited(_))));
        assert_eq!(s.transport.requests().len(), 1);
    }

    #[test]
    fn failed_refresh_propagates_without_another_request() {
        let s = session(Mock::new(|r| {
            if r.url.ends_with("/token") {
                Err(GoogleError::Network("offline".into()))
            } else {
                reply(401, "{}")
            }
        }));
        assert_eq!(s.calendars().unwrap_err(), GoogleError::Network("offline".into()));
        assert_eq!(s.transport.requests().len(), 2);
    }

    #[test]
    fn transport_failure_is_not_an_empty_result() {
        let s = session(Mock::new(|_| Err(GoogleError::Network("offline".into()))));
        assert_eq!(s.calendars().unwrap_err(), GoogleError::Network("offline".into()));
        assert_eq!(s.transport.requests().len(), 1);
    }

    #[test]
    fn later_page_server_failure_discards_earlier_events() {
        let s = session(Mock::new(|r| match query_param(&r.url, "pageToken") {
            None => reply(200, r#"{"items":[{"id":"partial"}],"nextPageToken":"next"}"#),
            Some(_) => reply(503, "{}"),
        }));
        let error = s.calendars().unwrap_err();
        assert!(matches!(error, GoogleError::Other(m) if m.contains("503")));
        assert_eq!(s.transport.requests().len(), 2);
    }

    #[test]
    fn malformed_calendar_page_is_an_error_not_an_empty_list() {
        let s = session(Mock::new(|_| reply(200, r#"{"items":{}}"#)));
        assert!(matches!(s.calendars(), Err(GoogleError::Other(m)) if m.contains("items array")));
    }

    #[test]
    fn a_forbidden_calendar_does_not_hide_other_events() {
        let s = session(refreshing(|r| {
            if r.url.contains("restricted") {
                reply(403, r#"{"error":{"code":403,"errors":[{"reason":"forbidden"}]}}"#)
            } else {
                reply(
                    200,
                    r#"{"items":[{"id":"valid","start":{"dateTime":"2026-10-18T09:00:00Z"},"end":{"dateTime":"2026-10-18T09:30:00Z"}}]}"#,
                )
            }
        }));
        let events = fetch_events(&s, &[cal("allowed"), cal("restricted")]).unwrap();
        assert_eq!(events.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(), ["valid"]);
        // The restricted calendar is retried once after a forced refresh.
        let restricted = s.transport.requests().iter().filter(|r| r.url.contains("restricted")).count();
        assert_eq!(restricted, 2);
    }

    #[test]
    fn all_calendars_forbidden_fails_with_the_first() {
        let s = session(refreshing(|_| reply(403, "{}")));
        let error = fetch_events(&s, &[cal("restricted-one"), cal("restricted-two")]).unwrap_err();
        assert_eq!(error, GoogleError::Forbidden("Google Calendar is not accessible: restricted-one".into()));
        let paths: Vec<_> = s.transport.requests().into_iter().filter(|r| r.bearer.is_some()).collect();
        let order: Vec<_> = paths.iter().map(|r| r.url.contains("restricted-one")).collect();
        assert_eq!(order, [true, true, false, false]);
    }

    #[test]
    fn quota_failure_discards_events_from_earlier_calendars() {
        let s = session(Mock::new(|r| {
            if r.url.contains("rate-limited") {
                reply(403, r#"{"error":{"code":403,"errors":[{"reason":"rateLimitExceeded"}]}}"#)
            } else {
                reply(200, r#"{"items":[{"id":"p","start":{"dateTime":"2026-10-18T09:00:00Z"},"end":{"dateTime":"2026-10-18T09:30:00Z"}}]}"#)
            }
        }));
        let result = fetch_events(&s, &[cal("allowed"), cal("rate-limited")]);
        assert!(matches!(result, Err(GoogleError::RateLimited(_))));
    }

    #[test]
    fn nearly_expired_token_is_refreshed_before_the_request() {
        let mock = refreshing(|_| reply(200, r#"{"items":[]}"#));
        let s = Session::with_transport(mock, config(), tokens("old", Duration::seconds(200)), |_| {});
        s.calendars().unwrap();
        assert_eq!(bearers(&s), ["fresh-token"]);
        assert!(s.tokens.lock().unwrap().expires_at > Utc::now() + Duration::minutes(50));
    }

    #[test]
    fn fresh_token_is_not_refreshed() {
        let s = session(Mock::new(|_| reply(200, r#"{"items":[]}"#)));
        s.calendars().unwrap();
        assert_eq!(s.transport.requests().len(), 1);
    }

    #[test]
    fn concurrent_requests_with_a_stale_token_refresh_once() {
        let mock = refreshing(|_| reply(200, r#"{"items":[]}"#));
        let s = Session::with_transport(mock, config(), tokens("old", Duration::seconds(-5)), |_| {});
        std::thread::scope(|scope| {
            for _ in 0..8 {
                scope.spawn(|| s.calendars().unwrap());
            }
        });
        assert_eq!(s.transport.requests().iter().filter(|r| r.url.ends_with("/token")).count(), 1);
    }

    #[test]
    fn revoked_refresh_token_requires_reauthorization() {
        let mock = Mock::new(|_| reply(400, r#"{"error":"invalid_grant","error_description":"Token has been revoked"}"#));
        let s = Session::with_transport(mock, config(), tokens("old", Duration::seconds(-5)), |_| {});
        assert!(matches!(s.calendars(), Err(GoogleError::AuthRequired(_))));
    }

    #[test]
    fn sign_out_revokes_both_tokens_and_tolerates_failure() {
        let s = session(Mock::new(|_| reply(400, "{}")));
        s.sign_out();
        let revoked: Vec<_> = s.transport.requests().into_iter().map(|r| (r.url, r.form)).collect();
        let revoke = "https://oauth2.googleapis.com/revoke".to_string();
        assert_eq!(
            revoked,
            [
                (revoke.clone(), vec![("token".into(), "test-refresh".into())]),
                (revoke, vec![("token".into(), "fixture-token".into())]),
            ]
        );
    }
}

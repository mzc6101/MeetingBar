//! List-page decoding and pagination (port of `GoogleCalendarPagination.swift`).

use std::collections::HashSet;

use serde_json::Value;
use url::Url;

use super::GoogleError;

/// One page of a Calendar API list response.
#[derive(Debug, Default)]
pub(super) struct Page {
    pub items: Vec<Value>,
    pub next_page_token: Option<String>,
}

impl Page {
    /// Decodes a list response. A body without an `items` array is an error,
    /// except that Google may omit it on a valid empty list page.
    pub fn parse(body: &str, url: &str) -> Result<Page, GoogleError> {
        let missing_items = || GoogleError::Other(format!("Google Calendar response did not contain an items array: {url}"));
        let Ok(Value::Object(root)) = serde_json::from_str(body) else { return Err(missing_items()) };
        let items = match root.get("items") {
            Some(Value::Array(items)) => items.clone(),
            None if matches!(root.get("kind").and_then(Value::as_str), Some("calendar#calendarList" | "calendar#events")) => {
                vec![]
            }
            _ => return Err(missing_items()),
        };
        let next_page_token = match root.get("nextPageToken") {
            None => None,
            Some(Value::String(token)) => Some(token.clone()).filter(|t| !t.is_empty()),
            Some(_) => return Err(invalid_pagination(url)),
        };
        Ok(Page { items, next_page_token })
    }
}

fn invalid_pagination(url: &str) -> GoogleError {
    GoogleError::Other(format!("Google Calendar returned an invalid or repeated page token: {url}"))
}

/// Fetches every page starting at `url`. Any failure discards the items so far;
/// a repeated page token (a cycle) is an error rather than an endless loop.
pub(super) fn fetch_all(
    url: &str,
    mut fetch_page: impl FnMut(&str) -> Result<Page, GoogleError>,
) -> Result<Vec<Value>, GoogleError> {
    let mut items = Vec::new();
    let mut page_url = url.to_string();
    let mut seen: HashSet<String> = query_param(url, "pageToken").into_iter().collect();
    loop {
        let page = fetch_page(&page_url)?;
        items.extend(page.items);
        let Some(token) = page.next_page_token else { return Ok(items) };
        if !seen.insert(token.clone()) {
            return Err(invalid_pagination(url));
        }
        page_url = with_page_token(url, &token);
    }
}

/// `url` with its `pageToken` replaced. The rest of the encoded query (notably
/// the event time range) is kept verbatim; `+` in the opaque token becomes `%2B`.
fn with_page_token(url: &str, token: &str) -> String {
    let (base, query) = url.split_once('?').unwrap_or((url, ""));
    let mut params: Vec<String> =
        query.split('&').filter(|p| !p.is_empty() && !p.starts_with("pageToken=")).map(String::from).collect();
    params.push(format!("pageToken={}", encode_component(token)));
    format!("{base}?{}", params.join("&"))
}

/// Decoded value of query parameter `name`.
pub(super) fn query_param(url: &str, name: &str) -> Option<String> {
    Url::parse(url).ok()?.query_pairs().find(|(k, _)| k == name).map(|(_, v)| v.into_owned())
}

/// Percent-encodes everything but RFC 3986 unreserved characters, which is safe
/// in both a path segment and a query value.
pub(super) fn encode_component(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    const CALENDARS: &str = "https://www.googleapis.com/calendar/v3/users/me/calendarList?maxResults=250&showHidden=true";
    const EVENTS: &str = "https://www.googleapis.com/calendar/v3/calendars/work%40example.com/events\
        ?singleEvents=true&orderBy=startTime&eventTypes=default\
        &timeMin=2026-10-10T00%3A00%3A00Z&timeMax=2026-10-11T00%3A00%3A00Z";

    fn page(ids: &[&str], next: Option<&str>) -> Page {
        Page { items: ids.iter().map(|id| json!({ "id": id })).collect(), next_page_token: next.map(String::from) }
    }

    fn ids(items: &[Value]) -> Vec<&str> {
        items.iter().filter_map(|i| i["id"].as_str()).collect()
    }

    fn message(error: GoogleError) -> String {
        match error {
            GoogleError::Other(m) => m,
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn reads_all_pages_including_an_empty_middle_page() {
        for url in [CALENDARS, EVENTS] {
            let mut requested = vec![];
            let items = fetch_all(url, |u| {
                let token = query_param(u, "pageToken");
                requested.push(token.clone());
                match token.as_deref() {
                    None => Ok(page(&["first"], Some("second"))),
                    Some("second") => Ok(page(&[], Some("last"))),
                    Some("last") => Ok(page(&["third"], None)),
                    other => panic!("unexpected token {other:?}"),
                }
            })
            .unwrap();
            assert_eq!(ids(&items), ["first", "third"]);
            assert_eq!(requested, [None, Some("second".into()), Some("last".into())]);
        }
    }

    #[test]
    fn missing_or_empty_token_stops() {
        for next in [None, Some("")] {
            let mut requests = 0;
            let body = match next {
                None => r#"{"items":[]}"#,
                Some(_) => r#"{"items":[],"nextPageToken":""}"#,
            };
            let items = fetch_all(CALENDARS, |u| {
                requests += 1;
                Page::parse(body, u)
            })
            .unwrap();
            assert!(items.is_empty());
            assert_eq!(requests, 1);
        }
    }

    #[test]
    fn page_url_preserves_encoded_query_and_opaque_token() {
        let token = "next+/=&?%# Привіт";
        let url = with_page_token(EVENTS, token);
        let (_, query) = url.split_once('?').unwrap();
        let (_, original_query) = EVENTS.split_once('?').unwrap();
        assert!(query.starts_with(original_query));
        assert!(query.contains("pageToken=next%2B%2F"));
        assert_eq!(query_param(&url, "pageToken").as_deref(), Some(token));
        assert_eq!(query_param(&url, "timeMin").as_deref(), Some("2026-10-10T00:00:00Z"));
    }

    #[test]
    fn page_url_replaces_an_existing_token() {
        let url = with_page_token(&with_page_token(CALENDARS, "old"), "new");
        assert_eq!(url.matches("pageToken=").count(), 1);
        assert_eq!(query_param(&url, "pageToken").as_deref(), Some("new"));
    }

    #[test]
    fn repeated_token_fails_instead_of_looping() {
        let mut requests = 0;
        let result = fetch_all(CALENDARS, |_| {
            requests += 1;
            Ok(page(&["partial"], Some("repeat")))
        });
        assert!(message(result.unwrap_err()).contains("repeated page token"));
        assert_eq!(requests, 2);
    }

    #[test]
    fn longer_token_cycle_fails_at_the_first_repeat() {
        let mut requests = 0;
        let result = fetch_all(CALENDARS, |_| {
            requests += 1;
            Ok(page(&[], Some(if requests == 2 { "two" } else { "one" })))
        });
        assert!(result.is_err());
        assert_eq!(requests, 3);
    }

    #[test]
    fn later_page_failure_propagates_without_partial_items() {
        let mut requests = 0;
        let failure = GoogleError::Other("HTTP 503".into());
        let result = fetch_all(EVENTS, |_| {
            requests += 1;
            if requests == 2 { Err(failure.clone()) } else { Ok(page(&["partial"], Some("next"))) }
        });
        assert_eq!(result.unwrap_err(), failure);
        assert_eq!(requests, 2);
    }

    #[test]
    fn later_page_auth_failure_stays_auth_required() {
        let result = fetch_all(EVENTS, |u| {
            if query_param(u, "pageToken").is_some() {
                Err(GoogleError::AuthRequired("x".into()))
            } else {
                Ok(page(&["partial"], Some("next")))
            }
        });
        assert!(matches!(result, Err(GoogleError::AuthRequired(_))));
    }

    #[test]
    fn parses_items_and_next_token() {
        let page = Page::parse(r#"{"items":[{"id":"first"}],"nextPageToken":"next"}"#, CALENDARS).unwrap();
        assert_eq!(ids(&page.items), ["first"]);
        assert_eq!(page.next_page_token.as_deref(), Some("next"));
    }

    #[test]
    fn valid_empty_page_may_omit_items_and_still_continue() {
        for kind in ["calendar#calendarList", "calendar#events"] {
            let body = json!({ "kind": kind, "nextPageToken": "next" }).to_string();
            let page = Page::parse(&body, CALENDARS).unwrap();
            assert!(page.items.is_empty());
            assert_eq!(page.next_page_token.as_deref(), Some("next"));
        }
    }

    #[test]
    fn malformed_items_are_not_an_empty_success() {
        for body in ["{}", "[]", r#"{"kind":"calendar#events","items":null}"#, r#"{"items":"invalid"}"#, "nope"] {
            let error = Page::parse(body, EVENTS).unwrap_err();
            assert!(message(error).contains("did not contain an items array"), "{body}");
        }
    }

    #[test]
    fn non_string_page_token_is_rejected() {
        let error = Page::parse(r#"{"items":[],"nextPageToken":42}"#, CALENDARS).unwrap_err();
        assert!(message(error).contains("invalid or repeated page token"));
    }

    #[test]
    fn encodes_reserved_characters() {
        assert_eq!(encode_component("a#b+c@d.com/x y~_-"), "a%23b%2Bc%40d.com%2Fx%20y~_-");
    }
}

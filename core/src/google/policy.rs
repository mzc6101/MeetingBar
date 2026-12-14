//! HTTP status classification and the batch rule for forbidden calendars
//! (port of `GoogleCalendarPolicy.swift`).

use serde_json::Value;

use super::GoogleError;

/// What to do with a Calendar API response.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Decision {
    Proceed,
    /// The access token may be stale: refresh it and repeat the request once.
    RefreshAndRetry,
    Fail(GoogleError),
}

/// Classifies a response status. `retrying` is true after a forced token refresh.
/// A 401 after the refresh only proves this access token was rejected, so it
/// yields `AuthRequired` without discarding the stored grant.
pub(super) fn classify(status: u16, retrying: bool, calendar_id: Option<&str>, body: &str) -> Decision {
    // Quota failures arrive as 403 or 429 and are not permission errors.
    if status == 429 || (status == 403 && is_quota_error(body)) {
        return Decision::Fail(GoogleError::RateLimited(format!("Google Calendar rate limit: HTTP {status}")));
    }
    match status {
        200..=299 => Decision::Proceed,
        401 | 403 if !retrying => Decision::RefreshAndRetry,
        401 => Decision::Fail(GoogleError::AuthRequired("Google Calendar authorization failed".into())),
        403 => Decision::Fail(GoogleError::Forbidden(match calendar_id {
            Some(id) => format!("Google Calendar is not accessible: {id}"),
            None => "Google Calendar access is forbidden".into(),
        })),
        _ => Decision::Fail(GoogleError::Other(format!("Google Calendar request failed with HTTP {status}"))),
    }
}

fn is_quota_error(body: &str) -> bool {
    const QUOTA_REASONS: [&str; 3] = ["rateLimitExceeded", "userRateLimitExceeded", "quotaExceeded"];
    let Ok(root) = serde_json::from_str::<Value>(body) else { return false };
    root["error"]["errors"]
        .as_array()
        .is_some_and(|details| details.iter().any(|d| d["reason"].as_str().is_some_and(|r| QUOTA_REASONS.contains(&r))))
}

/// Events from the readable calendars. Forbidden calendars are skipped, unless
/// none was readable, which must not look like an empty calendar.
pub(super) fn finish_batch<T>(
    events: Vec<T>,
    successful_calendars: usize,
    forbidden: Vec<GoogleError>,
) -> Result<Vec<T>, GoogleError> {
    match forbidden.into_iter().next() {
        Some(error) if successful_calendars == 0 => Err(error),
        _ => Ok(events),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn quota_body(reason: &str) -> String {
        format!(r#"{{"error":{{"code":403,"errors":[{{"domain":"usageLimits","reason":"{reason}"}}]}}}}"#)
    }

    fn forbidden(id: &str) -> GoogleError {
        GoogleError::Forbidden(format!("Google Calendar is not accessible: {id}"))
    }

    #[test]
    fn success_proceeds() {
        assert_eq!(classify(204, false, None, ""), Decision::Proceed);
    }

    #[test]
    fn first_401_and_403_refresh_the_token() {
        assert_eq!(classify(401, false, None, ""), Decision::RefreshAndRetry);
        assert_eq!(classify(403, false, Some("work"), ""), Decision::RefreshAndRetry);
    }

    #[test]
    fn repeated_401_requires_auth() {
        assert!(matches!(classify(401, true, None, ""), Decision::Fail(GoogleError::AuthRequired(_))));
    }

    #[test]
    fn repeated_403_is_a_forbidden_calendar() {
        assert_eq!(classify(403, true, Some("work"), ""), Decision::Fail(forbidden("work")));
        let anonymous = classify(403, true, None, r#"{"error":{"errors":[{"reason":"forbidden"}]}}"#);
        assert_eq!(anonymous, Decision::Fail(GoogleError::Forbidden("Google Calendar access is forbidden".into())));
    }

    #[test]
    fn quota_403_is_rate_limited_before_and_after_retry() {
        for reason in ["rateLimitExceeded", "userRateLimitExceeded", "quotaExceeded"] {
            for retrying in [false, true] {
                let decision = classify(403, retrying, Some("work"), &quota_body(reason));
                assert!(matches!(decision, Decision::Fail(GoogleError::RateLimited(_))), "{reason}");
            }
        }
    }

    #[test]
    fn http_429_never_refreshes() {
        assert!(matches!(classify(429, false, Some("work"), ""), Decision::Fail(GoogleError::RateLimited(_))));
    }

    #[test]
    fn other_statuses_are_errors() {
        assert!(matches!(classify(500, false, None, ""), Decision::Fail(GoogleError::Other(m)) if m.contains("500")));
    }

    #[test]
    fn batch_without_selected_calendars_is_empty_success() {
        assert_eq!(finish_batch::<u8>(vec![], 0, vec![]), Ok(vec![]));
    }

    #[test]
    fn batch_ignores_forbidden_calendars_when_another_succeeded() {
        assert_eq!(finish_batch(vec![], 1, vec![forbidden("work")]), Ok(Vec::<u8>::new()));
        assert_eq!(finish_batch(vec!["ok"], 1, vec![forbidden("work")]), Ok(vec!["ok"]));
    }

    #[test]
    fn batch_fails_with_the_first_error_when_all_calendars_are_forbidden() {
        let result = finish_batch::<u8>(vec![], 0, vec![forbidden("one"), forbidden("two")]);
        assert_eq!(result, Err(forbidden("one")));
    }
}

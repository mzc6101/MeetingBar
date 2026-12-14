//! Unwrapping of redirect wrappers around meeting links: Outlook SafeLinks,
//! Google Calendar `google.<tld>/url?q=` redirects and Clari Copilot's Meet wrapper.

use std::borrow::Cow;
use std::sync::LazyLock;

use regex::{Captures, Regex};

/// Hard bound on redirect nesting (a redirect whose target is itself a redirect).
const MAX_NESTING_DEPTH: usize = 32;

/// Outlook SafeLink. Only the encoded `url` value belongs to the target;
/// parameters after it (including HTML-escaped separators) belong to SafeLinks.
static OUTLOOK_SAFELINK: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r##"https://[^\s/?#"'<>]+\.safelinks\.protection\.outlook\.com/[^\s"'<>]*?[?&](?:amp;)?url=([^\s&"'<>]+)(?:&(?:amp;)?[A-Za-z][A-Za-z0-9_]*=[^\s&"'<>]*)*"##,
    )
    .unwrap()
});

/// Google's `google.<tld>/url?q=<percent-encoded target>` redirect together
/// with the tracking parameters appended after it (as `&` or `&amp;`). The
/// target is fully percent-encoded, so every `&` after `q=` belongs to Google
/// and any trailing `name=value` pair is consumed. `https` only, and `q` must
/// be the first parameter, which is what Calendar emits.
static GOOGLE_REDIRECT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r##"https://(?:www\.)?google\.[a-z]{2,}(?:\.[a-z]{2,})?/url\?q=([^\s&"'<>]+)(?:&(?:amp;)?[A-Za-z][A-Za-z0-9_]*=[^\s&"'<>]*)*"##,
    )
    .unwrap()
});

/// Clari Copilot's Meet wrapper `go.copilot.clari.com/hangout/<meet code>`. Only
/// the exact `xxx-xxxx-xxx` shape matches and it must end there (bar an optional
/// slash) at the end of text or before a query, fragment or text delimiter, so a
/// longer slug or deeper path is never rewritten into the wrong meeting. The
/// terminator is captured (Rust regex has no lookahead) and put back.
static CLARI_COPILOT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r##"https?://go\.copilot\.clari\.com/hangout/([a-z]{3}-[a-z]{4}-[a-z]{3})/?($|[?#\s"'<>])"##).unwrap()
});

/// Rewrites every redirect wrapper in `text` back to its real target, to a
/// fixed point across alternating Google/SafeLink layers, then Clari wrappers.
pub(super) fn unwrap_redirects(text: &str) -> Cow<'_, str> {
    unwrap_clari(unwrap_with(text, &[&OUTLOOK_SAFELINK, &GOOGLE_REDIRECT]))
}

/// Bounds nesting work, not link count: each regex rewrites every decodable
/// match per pass, and a malformed match is left as-is without blocking the
/// others. Stops when a pass changes nothing.
fn unwrap_with<'a>(text: &'a str, regexes: &[&Regex]) -> Cow<'a, str> {
    let mut text = Cow::Borrowed(text);
    for _ in 0..MAX_NESTING_DEPTH {
        let mut changed = false;
        for re in regexes {
            if let Some(rewritten) = rewrite_once(&text, re) {
                text = Cow::Owned(rewritten);
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    text
}

/// One pass: splices every decodable redirect with its decoded target, `None`
/// when nothing changed.
fn rewrite_once(text: &str, re: &Regex) -> Option<String> {
    let mut out = String::new();
    let mut copied = 0;
    for caps in re.captures_iter(text) {
        let (Some(whole), Some(target)) = (caps.get(0), caps.get(1)) else { continue };
        // An undecodable escape skips this match rather than aborting the pass.
        let Some(decoded) = percent_decode(target.as_str()) else { continue };
        out.push_str(&text[copied..whole.start()]);
        out.push_str(&decoded);
        copied = whole.end();
    }
    if copied == 0 {
        return None;
    }
    out.push_str(&text[copied..]);
    (out != text).then_some(out)
}

/// Rewrites Clari Copilot notetaker wrappers to the `meet.google.com` link they
/// stand for. One pass suffices: the target is built from the code, not decoded.
fn unwrap_clari(text: Cow<'_, str>) -> Cow<'_, str> {
    if !text.contains("go.copilot.clari.com") {
        return text;
    }
    let rewritten = CLARI_COPILOT
        .replace_all(&text, |c: &Captures| format!("https://meet.google.com/{}{}", &c[1], &c[2]))
        .into_owned();
    Cow::Owned(rewritten)
}

/// Strict percent-decoding (Swift `removingPercentEncoding`): `None` for a
/// malformed escape or a result that is not UTF-8.
pub(super) fn percent_decode(s: &str) -> Option<String> {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = s.get(i + 1..i + 3).filter(|h| h.bytes().all(|b| b.is_ascii_hexdigit()))?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn google(text: &str) -> String {
        unwrap_with(text, &[&GOOGLE_REDIRECT]).into_owned()
    }

    fn outlook(text: &str) -> String {
        unwrap_with(text, &[&OUTLOOK_SAFELINK]).into_owned()
    }

    fn clari(text: &str) -> String {
        unwrap_clari(Cow::Borrowed(text)).into_owned()
    }

    fn encode(s: &str) -> String {
        s.bytes()
            .map(|b| if b.is_ascii_alphanumeric() { (b as char).to_string() } else { format!("%{b:02X}") })
            .collect()
    }

    fn safe_link(encoded_target: &str) -> String {
        format!("https://acme.safelinks.protection.outlook.com/?url={encoded_target}")
    }

    fn wrap_safe_link(target: &str) -> String {
        safe_link(&encode(target))
    }

    fn wrap_google(target: &str) -> String {
        format!("https://www.google.com/url?q={}&sa=D", encode(target))
    }

    #[test]
    fn percent_decoding_is_strict() {
        assert_eq!(percent_decode("a%2Fb%20c").as_deref(), Some("a/b c"));
        assert_eq!(percent_decode("%ZZ"), None);
        assert_eq!(percent_decode("%2"), None);
        assert_eq!(percent_decode("%+1"), None);
        assert_eq!(percent_decode("%FF"), None);
        assert_eq!(percent_decode("caf%C3%A9").as_deref(), Some("café"));
    }

    // Google redirects

    #[test]
    fn google_unwraps_and_decodes_query_separators() {
        let wrapped = "Join Zoom Meeting https://www.google.com/url\
            ?q=https://acme.zoom.us/j/123456789?pwd%3DAbCdEf.1%26jst%3D2\
            &amp;sa=D&amp;source=calendar&amp;usg=AOvVaw123";
        assert_eq!(google(wrapped), "Join Zoom Meeting https://acme.zoom.us/j/123456789?pwd=AbCdEf.1&jst=2");
    }

    #[test]
    fn google_handles_literal_ampersand_separators() {
        let wrapped = "https://www.google.com/url?q=https://acme.zoom.us/j/9?pwd%3DX&sa=D&source=calendar&usg=AOvVaw9";
        assert_eq!(google(wrapped), "https://acme.zoom.us/j/9?pwd=X");
    }

    #[test]
    fn google_unwraps_every_redirect() {
        let wrapped = "a https://www.google.com/url?q=https://acme.zoom.us/j/1?pwd%3DA&amp;sa=D \
            b https://www.google.com/url?q=https://acme.zoom.us/j/2?pwd%3DB&amp;sa=D c";
        assert_eq!(google(wrapped), "a https://acme.zoom.us/j/1?pwd=A b https://acme.zoom.us/j/2?pwd=B c");
    }

    #[test]
    fn google_consumes_unknown_trailing_parameters() {
        let wrapped = "https://www.google.com/url?q=https://acme.zoom.us/j/9?pwd%3DX%26jst%3D2\
            &amp;sa=D&amp;opi=89978449&amp;ved=2ahUKEwi&amp;usg=AOvVaw0";
        assert_eq!(google(wrapped), "https://acme.zoom.us/j/9?pwd=X&jst=2");
    }

    #[test]
    fn google_unwraps_country_domains() {
        for host in ["www.google.de", "google.co.uk", "www.google.com.au"] {
            let wrapped = format!("https://{host}/url?q=https://acme.zoom.us/j/9?pwd%3DX&amp;sa=D");
            assert_eq!(google(&wrapped), "https://acme.zoom.us/j/9?pwd=X", "{host}");
        }
    }

    #[test]
    fn google_malformed_redirect_does_not_strand_later_ones() {
        let wrapped = "instructions https://www.google.com/url?q=https://example.com/x%ZZbroken&amp;sa=D\n\
            join https://www.google.com/url?q=https://acme.zoom.us/j/9?pwd%3DX%26jst%3D2&amp;sa=D";
        let out = google(wrapped);
        assert!(out.contains("https://acme.zoom.us/j/9?pwd=X&jst=2"), "{out}");
        assert!(out.contains("%ZZbroken"), "{out}");
    }

    #[test]
    fn google_unwraps_more_links_than_the_nesting_budget() {
        let mut wrapped: String = (1..=40)
            .map(|i| format!("https://www.google.com/url?q=https://example.com/doc/{i:03}&amp;sa=D\n"))
            .collect();
        wrapped.push_str("https://www.google.com/url?q=https://acme.zoom.us/j/9?pwd%3DX%26jst%3D2&amp;sa=D");
        let out = google(&wrapped);
        assert!(out.contains("https://acme.zoom.us/j/9?pwd=X&jst=2"));
        assert!(!out.contains("google.com/url"));
    }

    #[test]
    fn google_wrapper_that_is_a_prefix_of_another_is_not_rewritten_inside() {
        let wrapped = "a https://www.google.com/url?q=https://acme.zoom.us/j/1?pwd%3DA \
            b https://www.google.com/url?q=https://acme.zoom.us/j/1?pwd%3DA&amp;sa=D&amp;usg=Y";
        assert_eq!(google(wrapped), "a https://acme.zoom.us/j/1?pwd=A b https://acme.zoom.us/j/1?pwd=A");
    }

    #[test]
    fn google_leaves_other_text_untouched() {
        for text in [
            "https://acme.zoom.us/j/123456789?pwd=AbCdEf.1&jst=2",
            "https://www.google.com/url?q=https://acme.zoom.us/j/1?pwd%ZZbroken&amp;sa=D",
            "Agenda https://docs.google.com/document/d/abc123/edit",
            "https://WWW.GOOGLE.COM/url?q=https://acme.zoom.us/j/1?pwd%3DX&amp;sa=D",
            "http://www.google.com/url?q=https://acme.zoom.us/j/1?pwd%3DX&amp;sa=D",
            "https://www.google.com/url?rct=j&amp;q=https://acme.zoom.us/j/1?pwd%3DX&amp;sa=D",
            "https://notgoogle.com/url?q=https://acme.zoom.us/j/1?pwd%3DX&amp;sa=D",
            "",
            "no links here",
        ] {
            assert_eq!(google(text), text);
        }
    }

    #[test]
    fn google_decodes_exactly_once() {
        let wrapped = "https://www.google.com/url?q=https://acme.zoom.us/j/1?pwd%3DaB%252FcD%253D&amp;sa=D&amp;usg=AOvVaw0";
        assert_eq!(google(wrapped), "https://acme.zoom.us/j/1?pwd=aB%2FcD%3D");
    }

    // Outlook SafeLinks

    #[test]
    fn safelink_unwraps() {
        let wrapped = safe_link("https%3A%2F%2Facme.zoom.us%2Fj%2F9%3Fpwd%3Dexample.1");
        assert_eq!(outlook(&wrapped), "https://acme.zoom.us/j/9?pwd=example.1");
        assert_eq!(outlook(&format!("Join {} today", wrap_safe_link("https://zoom.us/j/123456789"))), "Join https://zoom.us/j/123456789 today");
    }

    #[test]
    fn safelink_malformed_does_not_strand_later_ones() {
        let wrapped = safe_link("https%3A%2F%2Fbad%ZZbroken")
            + "\n"
            + &safe_link("https%3A%2F%2Facme.zoom.us%2Fj%2F9%3Fpwd%3Dexample.1");
        let out = outlook(&wrapped);
        assert!(out.contains("https://acme.zoom.us/j/9?pwd=example.1"), "{out}");
        assert!(out.contains("%ZZbroken"), "{out}");
    }

    #[test]
    fn safelink_unwraps_more_links_than_the_nesting_budget() {
        let mut wrapped: String =
            (1..=40).map(|i| safe_link(&format!("https%3A%2F%2Fexample.com%2Fdoc%2F{i:03}")) + "\n").collect();
        wrapped.push_str(&safe_link("https%3A%2F%2Facme.zoom.us%2Fj%2F9%3Fpwd%3Dexample.1"));
        let out = outlook(&wrapped);
        assert!(out.contains("https://acme.zoom.us/j/9?pwd=example.1"));
        assert!(!out.contains("safelinks.protection.outlook.com"));
    }

    #[test]
    fn safelink_target_that_is_a_prefix_of_another_is_not_rewritten_inside() {
        let wrapped = safe_link("https%3A%2F%2Facme.zoom.us%2Fj%2F1") + " " + &safe_link("https%3A%2F%2Facme.zoom.us%2Fj%2F1%3Fpwd%3DX");
        assert_eq!(outlook(&wrapped), "https://acme.zoom.us/j/1 https://acme.zoom.us/j/1?pwd=X");
    }

    #[test]
    fn safelink_tracking_parameters_are_removed_without_decoding_twice() {
        let target = format!("https://acme.zoom.us/j/9?pwd={}&jst=2", encode("example/passcode="));
        for sep in ["&", "&amp;"] {
            let wrapped = format!("{}{sep}data=tracking%ZZ{sep}sdata=signature%3D{sep}reserved=0", wrap_safe_link(&target));
            assert_eq!(outlook(&wrapped), target);
        }
    }

    #[test]
    fn safelink_target_after_tracking_parameters_is_recognized() {
        let encoded = "https%3A%2F%2Facme.zoom.us%2Fj%2F9%3Fpwd%3DX";
        for sep in ["&", "&amp;"] {
            let wrapped = format!("https://acme.safelinks.protection.outlook.com/?data=tracking{sep}url={encoded}{sep}reserved=0");
            assert_eq!(outlook(&wrapped), "https://acme.zoom.us/j/9?pwd=X");
        }
    }

    #[test]
    fn safelink_keeps_html_attribute_boundaries() {
        let wrapped = format!("<a href=\"{}&amp;reserved=0\">Join</a>", wrap_safe_link("https://acme.zoom.us/j/9?pwd=X"));
        assert_eq!(outlook(&wrapped), "<a href=\"https://acme.zoom.us/j/9?pwd=X\">Join</a>");
    }

    #[test]
    fn safelink_nesting_stops_at_the_depth_budget() {
        let target = "https://acme.zoom.us/j/9?pwd=X";
        let at_budget = (0..32).fold(target.to_string(), |w, _| wrap_safe_link(&w));
        assert_eq!(outlook(&at_budget), target);
        let over_budget = wrap_safe_link(&at_budget);
        assert_eq!(outlook(&over_budget), wrap_safe_link(target));
    }

    #[test]
    fn safelink_terminates_on_undecodable_and_self_referential_targets() {
        let malformed = "Join https://nam11.safelinks.protection.outlook.com/?data=x&url=https%3A%2F%2Fzoom.us%2Fj%2F1%xx end";
        assert_eq!(outlook(malformed), malformed);
        let self_ref = "https://nam11.safelinks.protection.outlook.com/?url=https://nam11.safelinks.protection.outlook.com/?url=x";
        assert_eq!(outlook(self_ref), "x");
    }

    #[test]
    fn safelink_leaves_other_text_untouched() {
        let encoded = "https%3A%2F%2Facme.zoom.us%2Fj%2F9%3Fpwd%3DX";
        let unrelated = [
            "https://acme.zoom.us/j/9?pwd=example.1".to_string(),
            safe_link("https%3A%2F%2Fbad%ZZbroken"),
            "https://outlook.office.com/calendar/item/abc123".to_string(),
            format!("https://acme.safelinks.protection.outlook.com.evil.example/?url={encoded}"),
            format!("https://acme.safelinks.protection.outlook.com/?noturl={encoded}"),
            format!("https://acme.safelinks.protection.outlook.com/?data=url={encoded}"),
            format!("http://acme.safelinks.protection.outlook.com/?url={encoded}"),
            "https://acme.safelinks.protection.outlook.com/?url=".to_string(),
            String::new(),
            "no links here".to_string(),
        ];
        for text in unrelated {
            assert_eq!(outlook(&text), text);
        }
    }

    #[test]
    fn mixed_nesting_unwraps_in_both_orders() {
        let target = format!("https://acme.zoom.us/j/9?pwd={}&jst=2", encode("example/passcode="));
        let inputs = [
            wrap_google(&wrap_safe_link(&target)),
            wrap_safe_link(&wrap_google(&target)),
            wrap_google(&wrap_safe_link(&wrap_google(&wrap_safe_link(&target)))),
        ];
        for input in inputs {
            assert_eq!(unwrap_redirects(&input), target);
        }
    }

    // Clari Copilot

    #[test]
    fn clari_rewrites_wrapper_to_direct_meet_link() {
        assert_eq!(clari("Join: https://go.copilot.clari.com/hangout/abc-defg-hij/"), "Join: https://meet.google.com/abc-defg-hij");
    }

    #[test]
    fn clari_leaves_non_meet_code_slugs_alone() {
        for slug in [
            "abc-defg-hijk", "abc-defg-hij1", "abc-defg-hij_x", "abc-defg-hijX", "abc-defg-hij/notes",
            "abc-defg-hij+suffix", "abc-defg-hij;extra", "abc-defg-hij=value", "abc-defg-hij:extra",
            "abc-defg-hij@extra", "abc-defg-hij!extra", "abc-defg-hij$extra", "abc-defg-hij&extra",
            "abc-defg-hijé", "abc-defg-hij/+suffix", "abc-defg-hij/;extra",
        ] {
            let text = format!("https://go.copilot.clari.com/hangout/{slug}");
            assert_eq!(clari(&text), text);
            assert!(super::super::detect_in_text(&text, &[]).is_none(), "{slug}");
        }
    }

    #[test]
    fn clari_accepts_only_complete_paths_before_delimiters() {
        for slash in ["", "/"] {
            for suffix in ["?source=calendar", "#details", " next", "\nnext", "\"", "'", ">", ""] {
                let wrapper = format!("https://go.copilot.clari.com/hangout/abc-defg-hij{slash}{suffix}");
                assert_eq!(clari(&wrapper), format!("https://meet.google.com/abc-defg-hij{suffix}"));
            }
        }
    }

    #[test]
    fn clari_leaves_other_text_alone() {
        for text in [
            "https://go.copilot.clari.com/zoom/12345",
            "https://example.com/hangout/abc-defg-hij",
            "https://go.copilot.clari.com.example.com/hangout/abc-defg-hij",
            "https://meet.google.com/abc-defg-hij",
            "https://zoom.us/j/123456789?pwd=secret",
        ] {
            assert_eq!(clari(text), text);
        }
    }

    #[test]
    fn clari_wrapper_inside_safelink_is_unwrapped_first() {
        let wrapped = "https://eur04.safelinks.protection.outlook.com/?url=https%3A%2F%2Fgo.copilot.clari.com%2Fhangout%2Fabc-defg-hij%2F";
        assert_eq!(unwrap_redirects(wrapped), "https://meet.google.com/abc-defg-hij");
    }
}

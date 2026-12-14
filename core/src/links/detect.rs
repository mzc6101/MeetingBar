//! Meeting link detection: candidates per source field, their ranking and the
//! Google Meet `authuser` post-processing (port of `MeetingLinkDetector.swift`).

use std::cmp::Reverse;
use std::collections::HashMap;
use std::sync::LazyLock;

use regex::{Regex, RegexSet};
use url::Url;

use super::html::strip_html;
use super::redirects::unwrap_redirects;
use super::services::MeetingService;
use super::{LinkSources, MeetingLink};

/// Built-in detection regexes in catalogue order, plus a set to find which of
/// them match a text in one pass.
struct Catalogue {
    entries: Vec<(MeetingService, Regex)>,
    set: RegexSet,
}

static CATALOGUE: LazyLock<Catalogue> = LazyLock::new(|| {
    let entries: Vec<_> = MeetingService::ALL
        .iter()
        .filter_map(|&s| Some((s, Regex::new(s.pattern()?).expect("built-in pattern"))))
        .collect();
    let set = RegexSet::new(entries.iter().map(|(_, re)| re.as_str())).expect("built-in patterns");
    Catalogue { entries, set }
});

impl Catalogue {
    /// Regexes of the services that match `text` somewhere, in catalogue order.
    fn matching<'a>(&'a self, text: &str) -> impl Iterator<Item = &'a (MeetingService, Regex)> {
        self.set.matches(text).into_iter().map(|i| &self.entries[i])
    }
}

/// Where a candidate came from, best source first: the derived order is the
/// ranking order. Custom regexes come last so they can never override a real
/// provider conference URL.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
enum Source {
    /// Structured conference data set by the provider (e.g. Google `conferenceData`).
    ProviderConferenceData,
    /// The event's explicit URL field.
    EventUrl,
    Location,
    Notes,
    /// Notes after HTML stripping (which can normalise links less canonically).
    StrippedHtmlNotes,
    CustomRegex,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Candidate {
    url: Url,
    service: Option<MeetingService>,
    source: Source,
    /// Byte offset of the match within its source field; breaks same-tier ties
    /// in appearance order. Zero for non-scan sources.
    position: usize,
}

type RankKey<'a> = (Source, u8, usize, Reverse<usize>, &'a str);

/// Earliest match position per (source, service); positions from different
/// fields are never compared, so the ordering stays total.
fn earliest_positions(candidates: &[Candidate]) -> HashMap<(Source, Option<MeetingService>), usize> {
    let mut positions = HashMap::new();
    for c in candidates {
        let p = positions.entry((c.source, c.service)).or_insert(c.position);
        *p = (*p).min(c.position);
    }
    positions
}

/// Total ordering key, smaller is better: source priority, service tier
/// (conferencing < content < catch-all < untagged), earliest appearance of the
/// candidate's service in its field, longer URL (so a Zoom link with its
/// password beats a truncated form), then URL text.
fn rank_key<'a>(c: &'a Candidate, positions: &HashMap<(Source, Option<MeetingService>), usize>) -> RankKey<'a> {
    let tier = c.service.map_or(3, MeetingService::rank_tier);
    let position = positions.get(&(c.source, c.service)).copied().unwrap_or(c.position);
    (c.source, tier, position, Reverse(c.url.as_str().len()), c.url.as_str())
}

fn best(candidates: &[Candidate]) -> Option<&Candidate> {
    let positions = earliest_positions(candidates);
    candidates.iter().min_by_key(|c| rank_key(c, &positions))
}

/// Candidates best-to-worst, deduplicated by URL (keeping the best of each).
fn ranked(candidates: Vec<Candidate>) -> Vec<Candidate> {
    let mut by_url: HashMap<&str, Vec<&Candidate>> = HashMap::new();
    for c in &candidates {
        by_url.entry(c.url.as_str()).or_default().push(c);
    }
    let mut deduped: Vec<Candidate> = by_url
        .into_values()
        .filter_map(|group| {
            let owned: Vec<Candidate> = group.into_iter().cloned().collect();
            best(&owned).cloned()
        })
        .collect();
    let positions = earliest_positions(&deduped);
    deduped.sort_by(|a, b| rank_key(a, &positions).cmp(&rank_key(b, &positions)));
    deduped
}

/// Compiles user regexes, silently skipping invalid ones.
fn compile_custom(patterns: &[String]) -> Vec<Regex> {
    patterns.iter().filter_map(|p| Regex::new(p).ok()).collect()
}

/// First custom-regex match in `text` that parses as a URL.
fn custom_match(text: &str, regexes: &[Regex]) -> Option<MeetingLink> {
    regexes.iter().find_map(|re| {
        let url = Url::parse(re.find(text)?.as_str()).ok()?;
        Some(MeetingLink { service: Some(MeetingService::Other), url })
    })
}

/// Detect a meeting link in free text ("Open meeting from clipboard"): custom
/// regexes first, then the first matching built-in service in catalogue order.
pub fn detect_in_text(text: &str, custom_regexes: &[String]) -> Option<MeetingLink> {
    let text = unwrap_redirects(text);
    if let Some(link) = custom_match(&text, &compile_custom(custom_regexes)) {
        return Some(link);
    }
    if !text.contains("://") {
        return None;
    }
    CATALOGUE.matching(&text).find_map(|(service, re)| {
        let url = Url::parse(re.find(&text)?.as_str()).ok()?;
        Some(MeetingLink { service: Some(*service), url })
    })
}

/// Every built-in service match in `raw_text`, tagged with `source`.
fn built_in_candidates(raw_text: &str, source: Source) -> Vec<Candidate> {
    let text = unwrap_redirects(raw_text);
    if !text.contains("://") {
        return Vec::new();
    }
    CATALOGUE
        .matching(&text)
        .flat_map(|(service, re)| {
            re.find_iter(&text).filter_map(|m| {
                Some(Candidate { url: Url::parse(m.as_str()).ok()?, service: Some(*service), source, position: m.start() })
            })
        })
        .collect()
}

fn collect_candidates(sources: &LinkSources, custom_regexes: &[String]) -> Vec<Candidate> {
    let mut candidates = Vec::new();

    if let Some(raw) = sources.conference_url {
        let cleaned = Url::parse(&unwrap_redirects(raw)).ok();
        if let Some(url) = cleaned.or_else(|| Url::parse(raw).ok()) {
            // Anything the catalogue does not know still ranks as conference data.
            let service = detect_in_text(url.as_str(), &[]).and_then(|l| l.service).or(Some(MeetingService::Other));
            candidates.push(Candidate { url, service, source: Source::ProviderConferenceData, position: 0 });
        }
    }
    if let Some(url) = sources.event_url {
        candidates.extend(built_in_candidates(url, Source::EventUrl));
    }
    if let Some(location) = sources.location {
        candidates.extend(built_in_candidates(location, Source::Location));
    }
    if let Some(notes) = sources.notes {
        candidates.extend(built_in_candidates(notes, Source::Notes));
        // Only contributes when stripping changes the text, else it would duplicate the above.
        let stripped = strip_html(notes);
        if stripped != notes {
            candidates.extend(built_in_candidates(&stripped, Source::StrippedHtmlNotes));
        }
    }
    if !custom_regexes.is_empty() {
        let combined: Vec<&str> = [sources.location, sources.event_url, sources.notes].into_iter().flatten().collect();
        let combined = unwrap_redirects(&combined.join("\n")).into_owned();
        if let Some(link) = custom_match(&combined, &compile_custom(custom_regexes)) {
            candidates.push(Candidate { url: link.url, service: link.service, source: Source::CustomRegex, position: 0 });
        }
    }
    candidates
}

/// All meeting links for an event, best first (deduplicated). Google Meet links
/// carry an `authuser` query so they open in the right Google account.
pub fn detect_all(sources: &LinkSources, custom_regexes: &[String]) -> Vec<MeetingLink> {
    let account = sources.current_user_email.or(sources.calendar_email).map(canonical_authuser);
    ranked(collect_candidates(sources, custom_regexes))
        .into_iter()
        .map(|c| {
            let url = match (&account, c.service) {
                (Some(account), Some(MeetingService::Meet)) => with_authuser(c.url, account),
                _ => c.url,
            };
            MeetingLink { service: c.service, url }
        })
        .collect()
}

/// Personal Gmail plus-addresses are delivery aliases, not separate sign-in
/// accounts, so `user+tag@gmail.com` becomes `user@gmail.com`. Other domains
/// are kept: an address alone cannot tell whether they support such aliases.
fn canonical_authuser(email: &str) -> String {
    let Some(at) = email.find('@') else { return email.into() };
    let domain = email[at + 1..].to_lowercase();
    if domain != "gmail.com" && domain != "googlemail.com" {
        return email.into();
    }
    match email[..at].find('+') {
        Some(plus) if plus > 0 && plus + 1 < at => format!("{}{}", &email[..plus], &email[at..]),
        _ => email.into(),
    }
}

/// `url` with its query's `authuser` replaced by (or set to) `account`; the
/// rest of the query and the fragment are kept. The value is not escaped, so
/// `@` stays readable like in the Swift app.
fn with_authuser(mut url: Url, account: &str) -> Url {
    let mut query: Vec<&str> = url
        .query()
        .unwrap_or_default()
        .split('&')
        .filter(|item| !item.is_empty() && item.split('=').next() != Some("authuser"))
        .collect();
    let authuser = format!("authuser={account}");
    query.push(&authuser);
    let query = query.join("&");
    url.set_query(Some(&query));
    url
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::links::MeetingService as S;

    fn url(s: &str) -> Url {
        Url::parse(s).unwrap()
    }

    fn cand(u: &str, service: Option<S>, source: Source, position: usize) -> Candidate {
        Candidate { url: url(u), service, source, position }
    }

    fn other(u: &str, source: Source) -> Candidate {
        cand(u, Some(S::Other), source, 0)
    }

    fn notes(text: &str) -> LinkSources<'_> {
        LinkSources { notes: Some(text), ..Default::default() }
    }

    fn location(text: &str) -> LinkSources<'_> {
        LinkSources { location: Some(text), ..Default::default() }
    }

    fn first(sources: &LinkSources) -> Option<MeetingLink> {
        detect_all(sources, &[]).into_iter().next()
    }

    fn urls(links: &[MeetingLink]) -> Vec<&str> {
        links.iter().map(|l| l.url.as_str()).collect()
    }

    /// Raw (unescaped) value of the first query parameter `name`.
    fn query_value<'a>(u: &'a Url, name: &str) -> Option<&'a str> {
        u.query()?.split('&').find_map(|item| item.strip_prefix(name)?.strip_prefix('='))
    }

    fn encode(s: &str) -> String {
        s.bytes()
            .map(|b| if b.is_ascii_alphanumeric() { (b as char).to_string() } else { format!("%{b:02X}") })
            .collect()
    }

    fn safelink_for(target: &str) -> String {
        format!("https://nam11.safelinks.protection.outlook.com/?url={}", encode(target))
    }

    // Candidate ranking

    #[test]
    fn best_of_nothing_and_of_one() {
        assert!(best(&[]).is_none());
        let only = other("https://example.com", Source::Notes);
        assert_eq!(best(std::slice::from_ref(&only)), Some(&only));
    }

    #[test]
    fn sources_rank_by_priority() {
        let order = [
            Source::ProviderConferenceData,
            Source::EventUrl,
            Source::Location,
            Source::Notes,
            Source::StrippedHtmlNotes,
            Source::CustomRegex,
        ];
        assert!(order.windows(2).all(|w| w[0] < w[1]));
        let cands: Vec<_> = order.iter().rev().enumerate().map(|(i, &s)| other(&format!("https://e.test/{i}"), s)).collect();
        assert_eq!(best(&cands).unwrap().source, Source::ProviderConferenceData);
        assert_eq!(ranked(cands).iter().map(|c| c.source).collect::<Vec<_>>(), order);
    }

    #[test]
    fn longer_url_wins_within_same_service_and_source() {
        let truncated = cand("https://us02web.zoom.us/j/123", Some(S::Zoom), Source::Notes, 0);
        let with_password = cand("https://us02web.zoom.us/j/123?pwd=abcdef", Some(S::Zoom), Source::Notes, 0);
        assert_eq!(best(&[truncated, with_password.clone()]), Some(&with_password));
    }

    #[test]
    fn source_priority_beats_url_length_and_service_tier() {
        let short_conf = cand("https://meet.google.com/abc", Some(S::Meet), Source::ProviderConferenceData, 0);
        let long_notes = cand("https://us02web.zoom.us/j/12345?pwd=very-long-password-token", Some(S::Zoom), Source::Notes, 0);
        assert_eq!(best(&[long_notes, short_conf.clone()]), Some(&short_conf));

        let youtube_conf = cand("https://www.youtube.com/watch?v=abc123", Some(S::YouTube), Source::ProviderConferenceData, 0);
        let meet_notes = cand("https://meet.google.com/abc-defg-hij", Some(S::Meet), Source::Notes, 0);
        assert_eq!(best(&[meet_notes, youtube_conf.clone()]), Some(&youtube_conf));
    }

    #[test]
    fn conferencing_beats_longer_content_link_in_same_source() {
        let youtube = cand(
            "https://www.youtube.com/watch?v=dQw4w9WgXcQ&list=PL2026-team-agenda-recordings",
            Some(S::YouTube),
            Source::Notes,
            0,
        );
        let meet = cand("https://meet.google.com/abc-defg-hij", Some(S::Meet), Source::Notes, 0);
        assert_eq!(best(&[youtube.clone(), meet.clone()]), Some(&meet));

        let slack = cand("https://app.slack.com/huddle/T1/C1", Some(S::Slack), Source::Notes, 90);
        assert_eq!(best(&[youtube.clone(), slack.clone()]), Some(&slack));
        assert_eq!(ranked(vec![youtube, meet]).iter().map(|c| c.service).collect::<Vec<_>>(), [Some(S::Meet), Some(S::YouTube)]);
    }

    #[test]
    fn same_tier_orders_by_field_position() {
        let teams = cand("https://teams.microsoft.com/l/meetup-join/xyz", Some(S::Teams), Source::Notes, 0);
        let zoom = cand("https://us02web.zoom.us/j/123456", Some(S::Zoom), Source::Notes, 60);
        assert_eq!(best(&[zoom, teams.clone()]), Some(&teams));
    }

    #[test]
    fn catalogued_service_beats_untagged() {
        let untagged = cand("https://example.com/some/very/long/incidental/link/found/in/notes", None, Source::Notes, 0);
        let catalogued = other("https://example.com/x", Source::Notes);
        assert_eq!(best(&[untagged, catalogued.clone()]), Some(&catalogued));
    }

    #[test]
    fn ranked_deduplicates_identical_urls_keeping_the_best_source() {
        let u = "https://meet.google.com/abc-defg-hij";
        let notes = cand(u, Some(S::Meet), Source::Notes, 0);
        let conf = cand(u, Some(S::Meet), Source::ProviderConferenceData, 0);
        let out = ranked(vec![notes, conf]);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].source, Source::ProviderConferenceData);
        assert!(ranked(Vec::new()).is_empty());
    }

    #[test]
    fn ranking_is_transitive_across_same_service_duplicates() {
        // A "position only between different services" comparator is intransitive here.
        let meet_late = cand("https://meet.google.com/zzz-zzz-zzz", Some(S::Meet), Source::Notes, 10);
        let meet_early = cand("https://meet.google.com/aaa-aaa-aaa", Some(S::Meet), Source::Notes, 30);
        let teams = cand("https://teams.microsoft.com/l/x0000", Some(S::Teams), Source::Notes, 20);

        assert_eq!(best(&[meet_late.clone(), meet_early.clone(), teams.clone()]), Some(&meet_early));
        let expected = vec![meet_early.clone(), meet_late.clone(), teams.clone()];
        let (a, b, c) = (meet_late, meet_early, teams);
        for permutation in [vec![a.clone(), b.clone(), c.clone()], vec![c.clone(), a.clone(), b.clone()], vec![b, c, a]] {
            assert_eq!(ranked(permutation), expected);
        }
    }

    // Detection per source

    #[test]
    fn detects_from_each_source() {
        let meet = first(&location("https://meet.google.com/abc-defg-hij")).unwrap();
        assert_eq!((meet.service, meet.url.as_str()), (Some(S::Meet), "https://meet.google.com/abc-defg-hij"));
        let zoom = first(&LinkSources { event_url: Some("https://us02web.zoom.us/j/12345"), ..Default::default() }).unwrap();
        assert_eq!(zoom.service, Some(S::Zoom));
        let teams = first(&notes("Join: https://teams.microsoft.com/l/meetup-join/abc")).unwrap();
        assert_eq!(teams.service, Some(S::Teams));
    }

    #[test]
    fn nothing_found() {
        assert!(first(&LinkSources { location: Some("Conference Room 5"), notes: Some("Standup meeting"), ..Default::default() }).is_none());
        assert!(first(&location("meet.google.com/abc-defg-hij")).is_none());
        assert!(first(&LinkSources::default()).is_none());
    }

    #[test]
    fn source_order_event_url_location_notes() {
        let sources = LinkSources {
            location: Some("https://meet.google.com/abc-defg-hij"),
            event_url: Some("https://us02web.zoom.us/j/12345"),
            notes: Some("https://teams.microsoft.com/l/meetup-join/abc"),
            ..Default::default()
        };
        assert_eq!(first(&sources).unwrap().service, Some(S::Zoom));
        let sources = LinkSources { event_url: None, ..sources };
        assert_eq!(first(&sources).unwrap().service, Some(S::Meet));
    }

    #[test]
    fn provider_conference_url_beats_all_other_sources() {
        let link = first(&LinkSources {
            conference_url: Some("https://meet.google.com/abc-defg-hij"),
            event_url: Some("https://us02web.zoom.us/j/12345"),
            notes: Some("Old reminder: https://us02web.zoom.us/j/99999"),
            ..Default::default()
        })
        .unwrap();
        assert_eq!(link.service, Some(S::Meet));
    }

    #[test]
    fn unknown_conference_url_is_other() {
        let link = first(&LinkSources { conference_url: Some("https://conf.example.test/room/1"), ..Default::default() }).unwrap();
        assert_eq!(link.service, Some(S::Other));
        assert_eq!(link.url.as_str(), "https://conf.example.test/room/1");
    }

    #[test]
    fn all_candidates_are_ranked_alternates() {
        let links = detect_all(
            &LinkSources {
                conference_url: Some("https://meet.google.com/abc-defg-hij"),
                location: Some("https://teams.microsoft.com/l/meetup-join/location-link"),
                event_url: Some("https://us02web.zoom.us/j/12345?pwd=abcdef"),
                notes: Some("Old reminder: https://us02web.zoom.us/j/99999"),
                ..Default::default()
            },
            &[],
        );
        let services: Vec<_> = links.iter().map(|l| l.service).collect();
        assert_eq!(services, [Some(S::Meet), Some(S::Zoom), Some(S::Teams), Some(S::Zoom)]);
    }

    #[test]
    fn prefers_meet_over_longer_youtube_in_notes() {
        let text = "Agenda recording: https://www.youtube.com/watch?v=dQw4w9WgXcQ&list=PL2026-team-agenda-recordings\n\
                    Join: https://meet.google.com/abc-defg-hij";
        let link = first(&notes(text)).unwrap();
        assert_eq!((link.service, link.url.as_str()), (Some(S::Meet), "https://meet.google.com/abc-defg-hij"));
    }

    #[test]
    fn keeps_field_order_between_same_tier_services() {
        let link = first(&notes("First https://teams.microsoft.com/l/meetup-join/abc then https://us02web.zoom.us/j/9999")).unwrap();
        assert_eq!(link.service, Some(S::Teams));
    }

    #[test]
    fn longer_url_wins_within_notes() {
        let link = first(&notes(
            "Short form: https://us02web.zoom.us/j/12345\nFull form: https://us02web.zoom.us/j/12345?pwd=abcdef",
        ))
        .unwrap();
        assert_eq!(link.url.as_str(), "https://us02web.zoom.us/j/12345?pwd=abcdef");
    }

    #[test]
    fn detects_link_inside_html_attribute_without_stripping() {
        let link = first(&notes("<p>Join us</p><a href=\"https://meet.google.com/abc-defg-hij\">Open</a>")).unwrap();
        assert_eq!(link.service, Some(S::Meet));
    }

    #[test]
    fn detects_link_only_after_html_stripping() {
        let raw = "<p>&#x68;&#x74;&#x74;&#x70;&#x73;://meet.google.com/abc-defg-hij</p>";
        assert!(detect_in_text(raw, &[]).is_none());
        let link = first(&notes(raw)).unwrap();
        assert_eq!((link.service, link.url.as_str()), (Some(S::Meet), "https://meet.google.com/abc-defg-hij"));
    }

    #[test]
    fn detects_inside_outlook_safelink() {
        let link = first(&notes(&format!("Join: {}", safelink_for("https://meet.google.com/abc-defg-hij")))).unwrap();
        assert_eq!((link.service, link.url.as_str()), (Some(S::Meet), "https://meet.google.com/abc-defg-hij"));
    }

    #[test]
    fn detection_survives_undecodable_safelink() {
        let text = "Backup https://nam11.safelinks.protection.outlook.com/?data=x&url=https%3A%2F%2Fbad%xx\nReal: https://zoom.us/j/9999";
        assert_eq!(first(&notes(text)).unwrap().service, Some(S::Zoom));
    }

    #[test]
    fn mixed_redirect_nesting_yields_only_the_target() {
        let target = format!("https://acme.zoom.us/j/9?pwd={}&jst=2", encode("example/passcode="));
        let google = |t: &str| format!("https://www.google.com/url?q={}&sa=D", encode(t));
        let inputs = [
            google(&safelink_for(&target)),
            safelink_for(&google(&target)),
            google(&safelink_for(&google(&safelink_for(&target)))),
        ];
        for input in inputs {
            assert_eq!(detect_in_text(&input, &[]).unwrap().url.as_str(), target);
            let links = detect_all(&notes(&input), &[]);
            assert!(!links.is_empty() && links.iter().all(|l| l.url.as_str() == target));
        }
    }

    // Custom regexes

    #[test]
    fn custom_regex_matches_notes_as_other() {
        let custom = [r"https://example\.test/meeting/[^\s]+".to_string()];
        let link = detect_all(&notes("Join: https://example.test/meeting/abc"), &custom).remove(0);
        assert_eq!((link.service, link.url.as_str()), (Some(S::Other), "https://example.test/meeting/abc"));
        let with_invalid = ["[".to_string(), custom[0].clone()];
        assert_eq!(detect_all(&notes("Join: https://example.test/meeting/abc"), &with_invalid)[0].service, Some(S::Other));
    }

    #[test]
    fn custom_regex_is_the_last_fallback() {
        let sources = LinkSources {
            event_url: Some("https://meet.google.com/abc-defg-hij"),
            notes: Some("Use this internal room: https://internal.corp/room/42"),
            ..Default::default()
        };
        let links = detect_all(&sources, &[r"https://internal\.corp/room/\d+".to_string()]);
        assert_eq!(links[0].service, Some(S::Meet));
        let only = detect_all(&notes("Use internal room: https://internal.corp/room/42"), &[r"https://internal\.corp/room/\d+".to_string()]);
        assert_eq!(urls(&only), ["https://internal.corp/room/42"]);
    }

    #[test]
    fn custom_regex_candidate_is_unwrapped_too() {
        let target = "https://meet.acmecorp.internal/room/42?pwd=X";
        let wrapped = format!("https://www.google.com/url?q={}&sa=D", encode(&safelink_for(target)));
        let link = detect_all(&notes(&wrapped), &[r"https://meet\.acmecorp\.internal/[^\s]*".to_string()]).remove(0);
        assert_eq!(link.url.as_str(), target);
    }

    #[test]
    fn detect_in_text_prefers_custom_regexes_and_skips_invalid_ones() {
        let link = detect_in_text("Join https://example.test/rooms/weekly", &[r"https://example\.test/rooms/[^\s]+".into()]).unwrap();
        assert_eq!((link.service, link.url.as_str()), (Some(S::Other), "https://example.test/rooms/weekly"));
        let link = detect_in_text("Join https://meet.google.com/abc-defg-hij", &["[".into()]).unwrap();
        assert_eq!(link.service, Some(S::Meet));
    }

    // Google Meet authuser

    fn meet_with(calendar: Option<&str>, current: Option<&str>) -> Url {
        let sources = LinkSources {
            location: Some("https://meet.google.com/abc-defg-hij"),
            calendar_email: calendar,
            current_user_email: current,
            ..Default::default()
        };
        first(&sources).unwrap().url
    }

    #[test]
    fn authuser_comes_from_current_user_then_calendar() {
        assert_eq!(meet_with(Some("user@example.com"), None).as_str(), "https://meet.google.com/abc-defg-hij?authuser=user@example.com");
        assert_eq!(meet_with(None, Some("me@example.com")).as_str(), "https://meet.google.com/abc-defg-hij?authuser=me@example.com");
        assert_eq!(
            meet_with(Some("calendar@example.com"), Some("me@example.com")).as_str(),
            "https://meet.google.com/abc-defg-hij?authuser=me@example.com"
        );
        assert_eq!(meet_with(None, None).as_str(), "https://meet.google.com/abc-defg-hij");
    }

    #[test]
    fn non_meet_links_get_no_authuser() {
        let link = first(&LinkSources { location: Some("https://us02web.zoom.us/j/12345"), calendar_email: Some("user@example.com"), ..Default::default() }).unwrap();
        assert_eq!(link.url.as_str(), "https://us02web.zoom.us/j/12345");
    }

    #[test]
    fn gmail_plus_aliases_are_normalised() {
        for (email, expected) in [
            ("user+work@gmail.com", "user@gmail.com"),
            ("User.Name+work@GMAIL.COM", "User.Name@GMAIL.COM"),
            ("user.name+work@googlemail.com", "user.name@googlemail.com"),
            ("user+work+calendar@GoogleMail.Com", "user@GoogleMail.Com"),
            ("user@gmail.com", "user@gmail.com"),
            ("User.Name@GOOGLEMAIL.COM", "User.Name@GOOGLEMAIL.COM"),
        ] {
            for as_current in [false, true] {
                let u = if as_current { meet_with(None, Some(email)) } else { meet_with(Some(email), None) };
                assert_eq!(query_value(&u, "authuser"), Some(expected), "{email}");
            }
        }
    }

    #[test]
    fn other_domains_and_odd_shapes_keep_the_address() {
        for email in [
            "user+work@example.com", "user+work@corp.example", "user+work@sub.gmail.com", "user+work@gmail.com.example",
            "user+work@notgmail.com", "user+work@googlemail.com.example", "user@gmail.com+work", "user+work@@gmail.com",
            "user+work", "+work@gmail.com", "user+@gmail.com",
        ] {
            assert_eq!(query_value(&meet_with(Some(email), None), "authuser"), Some(email), "{email}");
            assert_eq!(query_value(&meet_with(None, Some(email)), "authuser"), Some(email), "{email}");
        }
    }

    #[test]
    fn current_user_priority_is_kept_while_normalising() {
        assert_eq!(query_value(&meet_with(Some("calendar+tag@example.com"), Some("person+work@gmail.com")), "authuser"), Some("person@gmail.com"));
        assert_eq!(
            query_value(&meet_with(Some("calendar+tag@gmail.com"), Some("person+work@corp.example")), "authuser"),
            Some("person+work@corp.example")
        );
    }

    #[test]
    fn authuser_replaces_existing_values_and_keeps_query_and_fragment() {
        let sources = LinkSources {
            conference_url: Some("https://meet.google.com/abc-defg-hij?pli=1&authuser=old&authuser=older#details"),
            calendar_email: Some("user+work@gmail.com"),
            ..Default::default()
        };
        let u = first(&sources).unwrap().url;
        assert_eq!(u.query(), Some("pli=1&authuser=user@gmail.com"));
        assert_eq!(u.fragment(), Some("details"));
    }

    #[test]
    fn authuser_applies_to_every_meet_candidate_and_only_those() {
        let links = detect_all(
            &LinkSources {
                conference_url: Some("https://meet.google.com/provider"),
                location: Some("https://meet.google.com/location"),
                event_url: Some("https://meet.google.com/event-url"),
                notes: Some("https://meet.google.com/notes https://us02web.zoom.us/j/12345?pwd=example"),
                calendar_email: Some("user+work@gmail.com"),
                ..Default::default()
            },
            &[],
        );
        let meets: Vec<_> = links.iter().filter(|l| l.service == Some(S::Meet)).collect();
        assert_eq!(meets.len(), 4);
        assert!(meets.iter().all(|l| query_value(&l.url, "authuser") == Some("user@gmail.com")));
        let zooms: Vec<_> = links.iter().filter(|l| l.service == Some(S::Zoom)).map(|l| l.url.as_str()).collect();
        assert_eq!(zooms, ["https://us02web.zoom.us/j/12345?pwd=example"]);
    }

    #[test]
    fn authuser_goes_after_alternates_are_ranked() {
        let links = detect_all(
            &LinkSources {
                location: Some("https://us02web.zoom.us/j/12345"),
                event_url: Some("https://meet.google.com/event-url"),
                notes: Some("Backup: https://meet.google.com/notes-link"),
                calendar_email: Some("owner@example.com"),
                ..Default::default()
            },
            &[],
        );
        assert_eq!(
            urls(&links),
            [
                "https://meet.google.com/event-url?authuser=owner@example.com",
                "https://us02web.zoom.us/j/12345",
                "https://meet.google.com/notes-link?authuser=owner@example.com",
            ]
        );
    }

    #[test]
    fn wrapped_meet_alias_is_normalised_after_redirect_cleanup() {
        let link = first(&LinkSources {
            notes: Some(&safelink_for("https://meet.google.com/abc-defg-hij")),
            calendar_email: Some("user+work@gmail.com"),
            ..Default::default()
        })
        .unwrap();
        assert_eq!(link.url.as_str(), "https://meet.google.com/abc-defg-hij?authuser=user@gmail.com");
    }

    #[test]
    fn match_position_is_the_offset_in_the_field() {
        let found = built_in_candidates("Prefix text before https://meet.google.com/abc-defg-hij", Source::Notes);
        let meet = found.iter().find(|c| c.service == Some(S::Meet)).unwrap();
        assert_eq!(meet.position, 19);
    }

    // Clari Copilot through detection

    #[test]
    fn clari_wrapper_is_detected_as_meet() {
        let link = detect_in_text("https://go.copilot.clari.com/hangout/abc-defg-hij/", &[]).unwrap();
        assert_eq!((link.service, link.url.as_str()), (Some(S::Meet), "https://meet.google.com/abc-defg-hij"));
        for delimiter in ["?source=calendar", "#details", " next", "\"", ">"] {
            let wrapper = format!("https://go.copilot.clari.com/hangout/abc-defg-hij{delimiter}");
            assert_eq!(detect_in_text(&wrapper, &[]).unwrap().service, Some(S::Meet));
        }
    }

    #[test]
    fn clari_conference_data_yields_direct_meet_url_with_authuser() {
        for wrapper in [
            "https://go.copilot.clari.com/hangout/abc-defg-hij/".to_string(),
            "https://eur04.safelinks.protection.outlook.com/?url=https%3A%2F%2Fgo.copilot.clari.com%2Fhangout%2Fabc-defg-hij%2F".to_string(),
        ] {
            let link = first(&LinkSources { conference_url: Some(&wrapper), calendar_email: Some("user@example.com"), ..Default::default() }).unwrap();
            assert_eq!(link.service, Some(S::Meet));
            assert_eq!(link.url.as_str(), "https://meet.google.com/abc-defg-hij?authuser=user@example.com");
        }
    }

    #[test]
    fn clari_wrapper_from_event_fields_uses_the_base_gmail_account() {
        let wrapper = "https://go.copilot.clari.com/hangout/abc-defg-hij/";
        let email = Some("user+work@gmail.com");
        for sources in [
            LinkSources { event_url: Some(wrapper), calendar_email: email, ..Default::default() },
            LinkSources { location: Some(wrapper), calendar_email: email, ..Default::default() },
            LinkSources { notes: Some(wrapper), calendar_email: email, ..Default::default() },
        ] {
            let link = first(&sources).unwrap();
            assert_eq!(link.service, Some(S::Meet));
            assert_eq!(link.url.as_str(), "https://meet.google.com/abc-defg-hij?authuser=user@gmail.com");
        }
    }

    // Google redirect regression: the plain link must win over its wrapped twin

    const ZOOM_INVITE: &str = r##"-::~:~::~:~:~:~:~:~:~:~:~:~:~:~:~:~:~:~:~:~:~:~:~:~:~:~:~:~:~:~:~:~:~:~:~:~:~:~::~:~::-
Join Zoom Meeting
https://acme.zoom.us/j/81234567890?pwd=AbCdEfGhIjKlMnOpQrStUvWxYz1234.1&jst=2 (ID: 81234567890, passcode: 123456)

Join by phone
(US) +1 555-555-5555 (passcode: 123456)

Join using SIP
81234567890@zoomcrc.com (passcode: 123456)

Joining instructions: https://www.google.com/url?q=https://applications.zoom.us/addon/invitation/detail?meetingUuid%3D0000000000000000%253D%253D&sa=D&source=calendar&usg=AOvVaw0000000000000000000

Meeting host: host@example.com<br /><br />Join Zoom Meeting: <br /><a href="https://www.google.com/url?q=https://acme.zoom.us/j/81234567890?pwd%3DAbCdEfGhIjKlMnOpQrStUvWxYz1234.1%26jst%3D2&amp;sa=D&amp;source=calendar&amp;usg=AOvVaw0000000000000000000" target="_blank">https://acme.zoom.us/j/81234567890?pwd=AbCdEfGhIjKlMnOpQrStUvWxYz1234.1&amp;jst=2</a><br /><br />Meeting agenda: <br /><a href="https://www.google.com/url?q=https://docs.zoom.us/agenda/doc/cfe521f4-98ee-4856-b181-f26ca7cd6214?from%3Dgsuite&amp;sa=D&amp;source=calendar&amp;usg=AOvVaw0000000000000000000" target="_blank">https://docs.zoom.us/agenda/doc/cfe521f4-98ee-4856-b181-f26ca7cd6214?from=gsuite</a><br /><br />Chat with Everyone: <br /><a href="https://www.google.com/url?q=https://acme.zoom.us/launch/jc/81234567890&amp;sa=D&amp;source=calendar&amp;usg=AOvVaw0000000000000000000" target="_blank">https://acme.zoom.us/launch/jc/81234567890</a>

Please do not edit this section.
-::~:~::~:~:~:~:~:~:~:~:~:~:~:~:~:~:~:~:~:~:~:~:~:~:~:~:~:~:~:~:~:~:~:~:~:~:~:~::~:~::-"##;

    #[test]
    fn google_invite_prefers_the_link_whose_passcode_parses() {
        let link = first(&notes(ZOOM_INVITE)).unwrap();
        assert_eq!(link.url.as_str(), "https://acme.zoom.us/j/81234567890?pwd=AbCdEfGhIjKlMnOpQrStUvWxYz1234.1&jst=2");
        assert_eq!(query_value(&link.url, "pwd"), Some("AbCdEfGhIjKlMnOpQrStUvWxYz1234.1"));
    }

    #[test]
    fn clean_link_wins_over_wrapped_variant_and_no_wrapper_survives() {
        let text = "Join Zoom Meeting\nhttps://acme.zoom.us/j/123456789?pwd=AbCdEf.1&jst=2\n\
            Joining instructions: https://www.google.com/url?q=https://acme.zoom.us/j/123456789?pwd%3DAbCdEf.1%26jst%3D2&amp;sa=D&amp;usg=AOvVaw1\n";
        let links = detect_all(&notes(text), &[]);
        assert_eq!(links[0].url.as_str(), "https://acme.zoom.us/j/123456789?pwd=AbCdEf.1&jst=2");
        assert!(links.iter().all(|l| !l.url.as_str().contains("google.com/url")));
    }

    #[test]
    fn standalone_detection_unwraps_google_redirect() {
        let text = "https://www.google.com/url?q=https://acme.zoom.us/j/555000111?pwd%3DZzTop.1%26jst%3D2&amp;sa=D&amp;usg=AOvVaw2";
        assert_eq!(detect_in_text(text, &[]).unwrap().url.as_str(), "https://acme.zoom.us/j/555000111?pwd=ZzTop.1&jst=2");
    }

    // detect_in_text over the whole catalogue

    #[test]
    fn detects_each_catalogued_service() {
        let cases: &[(S, &str)] = &[
            (S::Zoom, "https://zoom.us/j/5551112222"),
            (S::Zoom, "https://any-client.zoom-x.de/j/65194487075"),
            (S::ZoomNative, "zoommtg://zoom.us/join?confno=123456789&pwd=xxxx&zc=0&browser=chrome&uname=Betty"),
            (S::ZoomNative, "zoommtg://zoom-x.de/join?confno=123456789&pwd=xxxx&zc=0&browser=chrome&uname=Betty"),
            (S::Around, "https://meet.around.co/r/kyafvk1b"),
            (S::Around, "https://around.co/r/kyafvk1b"),
            (S::BlackboardCollab, "https://us.bbcollab.com/guest/C2419D0F68382D351B97376D6B47ABA2"),
            (S::BlackboardCollab, "https://us.bbcollab.com/invite/EFC53F2790E6E50FFCC2AFBC16CC69EE"),
            (S::CoScreen, "https://join.coscreen.co/Eng-Leads/95RyHqtzn7EoQjQ19ju3"),
            (S::Ovice, "https://universeph-armynight.ovice.in/lobby/enter"),
            (S::Ovice, "https://app.ovice.com/universeph-armynight/@102,105"),
            (S::Facetime, "https://facetime.apple.com/join#v=1&p=AeVKu1rGEeyppwJC8kftBg&k=FrCNneouFgL26VdnDit78WHNoGjzZyteymBi1U5I23E"),
            (S::Pop, "https://pop.com/j/810-218-630"),
            (S::Gong, "https://join.gong.io/mycompany/ryker.morgan"),
            (S::Chorus, "https://go.chorus.ai/1234567890"),
            (S::Livestorm, "https://app.livestorm.com/p/cc113fd5-5de1-406-ba74-85c4892530/live?s=0231a8fb-fce9-48b0-9263-525f4234234234"),
            (S::Preply, "https://preply.com/ua/chat/t-room/3262947?source=email_calendar"),
            (S::MeetStream, "https://stream.meet.google.com/stream/abc12ab1-abc1-1234-123a-a1234a1abc12"),
            (S::UserZoom, "https://go.userzoom.com/participate/12345xxx-1000-1234-1234-1234-12345xxx"),
            (S::Venue, "https://app.venue.live/app/sdoakdsakdas?token=kndsfglksnd21"),
            (S::Teemyco, "https://app.teemyco.com/room/7HAQH0keHU0uppUKmL7Z/goOvj4BlHSH1IkgOtaA0"),
            (S::Demodesk, "https://demodesk.com/NGYLHDWO"),
            (S::ZohoCliq, "https://cliq.zoho.eu/meetings/alsfsma213"),
            (S::Slack, "https://app.slack.com/huddle/T01ABCDEFGH/C02ABCDEFGH"),
            (S::Gather, "https://app.gather.town/app/1a2S3d4F5G/1a2S-3d%204F_5G6h?spawnToken=1a2S3d4F5G"),
            (S::Gather, "https://app.gather.town/app/1a2S3d4F5G/1a2S-3d%204F_5G6h?meeting=1a2S3d4F5G"),
            (S::Vimeo, "https://venues.vimeo.com/12345678/abcdef123"),
            (S::Reclaim, "https://reclaim.ai/z/T01ABCDEFGH/C02ABCDEFGH"),
            (S::Tuple, "https://tuple.app/c/V1StGXR8_Z5jdHi6B"),
            (S::Pumble, "https://meet.pumble.com/vly-hggs-xsn"),
            (S::SuitConference, "https://turkcell.conference.istesuit.com/username"),
            (S::DoxyMe, "https://bbc.doxy.me/dr.who"),
            (S::CalCom, "https://app.cal.com/video/1de4BmdXEb983kIUHomUnA"),
            (S::ZmPage, "https://meetingbar.zm.page"),
            (S::LiveKit, "https://meet.livekit.io/rooms/et5r-y80t#r56ryirofs8jjfi3rnxu8ab3qhjsRn6die6mvjhwux82opmkao8bfjb9wggnr2L6"),
            (S::LiveKit, "https://meet.staging.livekit.io/rooms/of4q-y10s"),
            (S::Meetecho, "https://meetings.conf.meetecho.com/ietf122/?session=34071"),
            (S::Webex, "https://yourmeetingsite.webex.com/meet/username"),
            (S::Webex, "https://yourmeetingsite.webex.com/yourbusinessID/j.php?MTID=aO5678eFGH"),
            (S::StreamYard, "https://streamyard.com/jexample29t"),
            (S::StreamYard, "https://streamyard.com/guest/u6qes7i8cj?utm_source=test"),
            (S::Teams, "https://teams.live.com/meet/9425716001426?p=0SystrMw2goKHi8LK6"),
            (S::Teams, "https://teams.microsoft.com/l/meetup-join/abc?context=xyz&anon=true"),
            (S::Teams, "https://teams.microsoft.com/meet/1234567890123?p=Aa1Bb2Cc3Dd4Ee5&anon=true"),
            (S::Teams, "https://teams.microsoft.us/meet/1234567890123?p=Aa1Bb2Cc3Dd4Ee5"),
            (S::Teams, "https://gov.teams.microsoft.com/meet/1234567890123?p=Aa1Bb2Cc3Dd4Ee5"),
            (S::Teams, "https://gov.teams.microsoft.us/l/meetup-join/abc?context=xyz"),
            (S::ProtonMeet, "https://meet.proton.me/join/id-FRMQ717ZMW#pwd-GoslDQl8D7mu"),
            (S::ProtonMeet, "https://meet.proton.me/join/id-FRMQ717ZMW?ref=calendar"),
            (S::FacebookWorkspace, "https://workplace.com/groupcall/123456?token=abc"),
            (S::Zhumu, "https://welink.zhumu.com/j/154051242?pwd=abc123"),
            (S::Zhumu, "https://welink.zhumu.com/j/150525986"),
            (S::Zhumu, "https://welink.zhumu.com/wc/join/150525986?wpk=wcpk5b53"),
            (S::ZoomGov, "https://www.zoomgov.com/j/16111111111?pwd=abc-DEF123-GHI"),
            (S::ZoomGov, "https://www.zoomgov.com/j/16111111111?pwd=abc_DEF.123"),
            (S::ZoomGov, "https://www.zoomgov.com/j/16111111111?pwd=abc+DEF/123"),
            (S::ZoomGov, "https://www.zoomgov.com/j/1234567890"),
        ];
        for &(service, text) in cases {
            let link = detect_in_text(text, &[]).unwrap_or_else(|| panic!("no link in {text}"));
            assert_eq!(link.service, Some(service), "{text}");
            assert_eq!(link.url, url(text), "{text}");
        }
    }

    #[test]
    fn does_not_match_unrelated_pages() {
        for text in [
            "https://teams.microsoft.com/",
            "https://teams.microsoft.com/l/meeting/new",
            "https://teams.microsoft.com/meet/1234567890123",
            "https://teams.live.com/meet/9425716001426",
            "https://teams.microsoft.com/meet/channel?p=Aa1Bb2Cc3Dd4Ee5",
            "https://welink.zhumu.com/download",
            "https://welink.zhumu.com/j/",
            "https://welink.zhumu.com/wc/join/150525986",
            "https://www.zoomgov.com/j/",
        ] {
            assert!(detect_in_text(text, &[]).is_none(), "{text}");
        }
    }
}

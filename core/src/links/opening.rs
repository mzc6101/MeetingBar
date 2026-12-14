//! What to do when the user joins a meeting: which action, and an ordered plan
//! of URLs/apps to try (pure decisions of `MeetingOpener.swift`; the app
//! performs the steps).

use std::iter::once;

use url::Url;

use super::services::{MeetingService, OpeningMode};
use super::MeetingLink;
use crate::settings::{Browser, Settings};

/// Bundle id of the Chrome Google Meet PWA.
const MEET_PWA_BUNDLE_ID: &str = "com.google.Chrome.app.kjgfgldnnfoeklkmfkjfagphfepbbdan";

/// One way to open a URL. The app tries the steps of an [`OpenPlan`] in order
/// and stops at the first that succeeds. When a step with an `app` name fails,
/// the app tells the user that app is unavailable (before trying the next step).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OpenStep {
    /// Open `url` in `browser` (system default when `browser.is_system_default()`).
    Browser { url: Url, browser: Browser },
    /// Open a native-app URL (e.g. `zoommtg://…`) with whatever app handles its scheme.
    NativeScheme { url: Url, app: Option<&'static str> },
    /// Launch the app at `app_path` asking it to open `url` (PWAs).
    App { app_path: String, url: Url, app: Option<&'static str> },
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct OpenPlan {
    pub steps: Vec<OpenStep>,
}

/// Facts about the machine an opening plan depends on.
pub trait AppLocator {
    /// Absolute path of an installed app with this bundle id, if any.
    fn app_path_for_bundle_id(&self, bundle_id: &str) -> Option<String>;
}

/// The mode and browser a link is opened with, after applying preferences.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedOpening {
    pub mode: Option<OpeningMode>,
    /// Browser for plain opening, and the fallback when `mode` fails.
    pub browser: Browser,
}

/// The mode an old-style pseudo-browser (e.g. one named "Zoom" without a path)
/// stands for.
fn legacy_opening_mode(service: MeetingService, browser: &Browser) -> Option<OpeningMode> {
    if !browser.path.is_empty() {
        return None;
    }
    service.opening_modes().iter().copied().find(|m| m.legacy_browser_name() == Some(browser.name.as_str()))
}

/// Resolves how to open a service's links: an explicit browser wins, then the
/// per-provider opening mode, then a per-provider browser, then the default.
pub fn resolve_opening(service: Option<MeetingService>, explicit: Option<&Browser>, settings: &Settings) -> ResolvedOpening {
    let default = || settings.default_browser.clone();
    if let Some(browser) = explicit {
        return match service.and_then(|s| legacy_opening_mode(s, browser)) {
            Some(mode) => ResolvedOpening { mode: Some(mode), browser: default() },
            None => ResolvedOpening { mode: None, browser: browser.clone() },
        };
    }
    let Some(service) = service else { return ResolvedOpening { mode: None, browser: default() } };

    let provider_browser = settings.provider_browsers.get(service.id());
    let fallback = provider_browser
        .filter(|b| legacy_opening_mode(service, b).is_none())
        .map_or_else(default, Browser::clone);
    let stored_mode = settings
        .provider_opening_modes
        .get(service.id())
        .and_then(|id| OpeningMode::from_id(id))
        .filter(|m| service.opening_modes().contains(m));
    if let Some(mode) = stored_mode {
        return ResolvedOpening { mode: Some(mode), browser: fallback };
    }
    match provider_browser.and_then(|b| legacy_opening_mode(service, b)) {
        Some(mode) => ResolvedOpening { mode: Some(mode), browser: default() },
        None => ResolvedOpening { mode: None, browser: fallback },
    }
}

/// What to do when the user joins an event.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OpeningAction<'a> {
    OpenMeetingLink { link: &'a MeetingLink, run_join_script: bool },
    OpenEventUrl(&'a str),
    NotifyMissingLink { title: &'a str },
}

/// The meeting link wins, then the event's own URL; otherwise tell the user.
pub fn opening_action<'a>(
    link: Option<&'a MeetingLink>,
    event_url: Option<&'a str>,
    title: &'a str,
    run_join_script: bool,
) -> OpeningAction<'a> {
    match (link, event_url) {
        (Some(link), _) => OpeningAction::OpenMeetingLink { link, run_join_script },
        (None, Some(url)) => OpeningAction::OpenEventUrl(url),
        (None, None) => OpeningAction::NotifyMissingLink { title },
    }
}

/// Ordered attempts to open a meeting link, honouring per-provider browser
/// and opening-mode preferences.
pub fn open_plan(link: &MeetingLink, settings: &Settings, apps: &dyn AppLocator) -> OpenPlan {
    plan(link, None, settings, apps)
}

/// Like [`open_plan`] with an explicitly chosen browser (e.g. the browser for
/// "create meeting"), which overrides the per-provider preferences.
pub fn open_plan_in(link: &MeetingLink, browser: &Browser, settings: &Settings, apps: &dyn AppLocator) -> OpenPlan {
    plan(link, Some(browser), settings, apps)
}

fn plan(link: &MeetingLink, explicit: Option<&Browser>, settings: &Settings, apps: &dyn AppLocator) -> OpenPlan {
    let opening = resolve_opening(link.service, explicit, settings);
    let url = &link.url;
    let steps = match link.service {
        Some(MeetingService::Meet | MeetingService::MeetStream) => google_meet(url, &opening, apps),
        Some(MeetingService::Zoom | MeetingService::ZoomGov) => zoom_web(url, &opening),
        Some(MeetingService::ZoomNative) => zoom_native(url),
        Some(MeetingService::Teams) => app_scheme(url, &opening, OpeningMode::TeamsApp, "msteams", "Microsoft Teams"),
        Some(MeetingService::Jitsi) => app_scheme(url, &opening, OpeningMode::JitsiApp, "jitsi-meet", "Jitsi"),
        Some(MeetingService::FacebookWorkspace) => workplace(url, &opening),
        Some(MeetingService::Slack) => slack_huddle(url, &opening, &settings.default_browser),
        Some(MeetingService::Riverside) => riverside(url, &opening, &settings.default_browser),
        Some(MeetingService::Tuple) => tuple(url, &opening),
        Some(MeetingService::Facetime) => prefixed_scheme(url, "facetime://"),
        Some(MeetingService::FacetimeAudio) => prefixed_scheme(url, "facetime-audio://"),
        Some(MeetingService::Phone) => prefixed_scheme(url, "tel://"),
        _ => vec![in_browser(url, &opening.browser)],
    };
    OpenPlan { steps }
}

fn in_browser(url: &Url, browser: &Browser) -> OpenStep {
    OpenStep::Browser { url: url.clone(), browser: browser.clone() }
}

fn in_system_browser(url: &Url) -> OpenStep {
    in_browser(url, &Browser::system_default())
}

fn native(url: Url, app: &'static str) -> OpenStep {
    OpenStep::NativeScheme { url, app: Some(app) }
}

/// `url` with its scheme replaced (not possible with `Url::set_scheme` between
/// special and non-special schemes).
fn with_scheme(url: &Url, scheme: &str) -> Option<Url> {
    let s = url.as_str();
    Url::parse(&format!("{scheme}{}", &s[s.find(':')?..])).ok()
}

/// Path components like Foundation's `pathComponents`: the root `/` first, then
/// the non-empty segments.
fn path_components(url: &Url) -> Vec<&str> {
    once("/").chain(url.path_segments().into_iter().flatten().filter(|s| !s.is_empty())).collect()
}

/// `query`/`fragment` of `url` as they would be appended to a rebuilt URL.
fn query_and_fragment(url: &Url) -> String {
    let query = url.query().map(|q| format!("?{q}")).unwrap_or_default();
    let fragment = url.fragment().map(|f| format!("#{f}")).unwrap_or_default();
    query + &fragment
}

/// Percent-encodes everything except ASCII alphanumerics and `-._~`.
fn percent_encode(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b if b.is_ascii_alphanumeric() || b"-._~".contains(&b) => (b as char).to_string(),
            b => format!("%{b:02X}"),
        })
        .collect()
}

/// Opens in the app when `mode` is chosen (falling back to the system browser),
/// else in the selected browser.
fn app_scheme(url: &Url, opening: &ResolvedOpening, mode: OpeningMode, scheme: &str, app: &'static str) -> Vec<OpenStep> {
    if opening.mode != Some(mode) {
        return vec![in_browser(url, &opening.browser)];
    }
    match with_scheme(url, scheme) {
        Some(app_url) => vec![native(app_url, app), in_system_browser(url)],
        None => vec![in_system_browser(url)],
    }
}

/// `facetime://`, `tel://` etc. in front of the link's text.
fn prefixed_scheme(url: &Url, prefix: &str) -> Vec<OpenStep> {
    Url::parse(&format!("{prefix}{url}"))
        .map(|url| vec![OpenStep::NativeScheme { url, app: None }])
        .unwrap_or_default()
}

fn google_meet(url: &Url, opening: &ResolvedOpening, apps: &dyn AppLocator) -> Vec<OpenStep> {
    let in_browser = in_browser(url, &opening.browser);
    match opening.mode {
        Some(OpeningMode::MeetInOne) => match Url::parse(&format!("meetinone://url={url}")) {
            Ok(url) => vec![OpenStep::NativeScheme { url, app: None }],
            Err(_) => vec![in_browser],
        },
        Some(OpeningMode::GoogleMeetPwa) => {
            let is_meeting = url.scheme() == "https"
                && url.host_str().is_some_and(|h| h.eq_ignore_ascii_case("meet.google.com"))
                && path_components(url).len() >= 2;
            match apps.app_path_for_bundle_id(MEET_PWA_BUNDLE_ID).filter(|_| is_meeting) {
                Some(app_path) => vec![OpenStep::App { app_path, url: url.clone(), app: Some("Google Meet") }, in_browser],
                None => vec![in_browser],
            }
        }
        _ => vec![in_browser],
    }
}

/// Zoom personal-room links (`/my/<name>`) cannot be launched through `zoommtg://`.
fn is_zoom_personal_room(url: &Url) -> bool {
    url.host_str().is_some_and(|h| h.contains("zoom")) && url.path().contains("/my/")
}

/// The browser preference that older versions used to mean "Zoom app".
fn is_zoom_app_sentinel(browser: &Browser) -> bool {
    browser.path.is_empty() && browser.name == "Zoom"
}

/// `zoom.us/j/123?pwd=x` as the `zoommtg://zoom.us/join?confno=123&pwd=x` app link.
fn zoom_app_url(url: &Url) -> Option<Url> {
    let rewritten = url.as_str().replace('?', "&").replace("/j/", "/join?confno=");
    with_scheme(&Url::parse(&rewritten).ok()?, "zoommtg")
}

fn is_supported_zoom_host(host: &str) -> bool {
    let labels: Vec<&str> = host.split('.').collect();
    (0..labels.len()).any(|i| {
        let suffix = labels[i + 1..].join(".");
        match labels[i] {
            "zoom" | "zoom-x" => ["us", "com", "com.cn", "de"].contains(&suffix.as_str()),
            "zoomgov" => suffix == "com",
            _ => false,
        }
    })
}

/// `…/j/<id>?query` as `https://app.zoom.us/wc/<id>/start?query`, for numeric
/// meeting ids on Zoom hosts only.
fn zoom_web_app_url(url: &Url) -> Option<Url> {
    let components = path_components(url);
    let host = url.host_str()?.to_lowercase();
    let id = components.get(2).filter(|id| components.len() == 3 && components[1] == "j" && id.len() >= 6)?;
    if is_zoom_personal_room(url) || !is_supported_zoom_host(&host) || !id.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let query = url.query().map(|q| format!("?{q}")).unwrap_or_default();
    Url::parse(&format!("https://app.zoom.us/wc/{id}/start{query}")).ok()
}

fn zoom_web(url: &Url, opening: &ResolvedOpening) -> Vec<OpenStep> {
    if opening.mode == Some(OpeningMode::ZoomWebApp) {
        let target = zoom_web_app_url(url).unwrap_or_else(|| url.clone());
        return vec![in_browser(&target, &opening.browser)];
    }
    if opening.mode != Some(OpeningMode::ZoomApp) && !is_zoom_app_sentinel(&opening.browser) {
        return vec![in_browser(url, &opening.browser)];
    }
    match zoom_app_url(url).filter(|_| !is_zoom_personal_room(url)) {
        Some(app_url) => vec![native(app_url, "Zoom"), in_system_browser(url)],
        None => vec![in_system_browser(url)],
    }
}

/// A `zoommtg://` link: the app, else the equivalent https link.
fn zoom_native(url: &Url) -> Vec<OpenStep> {
    let mut steps = vec![native(url.clone(), "Zoom")];
    let web = url.as_str().replacen('&', "?", 1).replace("/join?confno=", "/j/");
    steps.extend(Url::parse(&web).ok().and_then(|u| with_scheme(&u, "https")).map(|u| in_system_browser(&u)));
    steps
}

fn slack_huddle(url: &Url, opening: &ResolvedOpening, default_browser: &Browser) -> Vec<OpenStep> {
    if opening.mode != Some(OpeningMode::SlackApp) {
        return vec![in_browser(url, &opening.browser)];
    }
    let components = path_components(url);
    let app_url = match components[..] {
        [_, _, team, huddle, ..] => Url::parse(&format!("slack://join-huddle?team={team}&id={huddle}")).ok(),
        _ => None,
    };
    match app_url {
        Some(app_url) => vec![native(app_url, "Slack"), in_browser(url, default_browser)],
        None => vec![in_browser(url, default_browser)],
    }
}

/// Tries `riversidefm://` then `riverside.fm://` before the browser.
fn riverside(url: &Url, opening: &ResolvedOpening, default_browser: &Browser) -> Vec<OpenStep> {
    if opening.mode != Some(OpeningMode::RiversideApp) {
        return vec![in_browser(url, &opening.browser)];
    }
    let app_urls: Vec<Url> = ["riversidefm", "riverside.fm"].iter().filter_map(|s| with_scheme(url, s)).collect();
    let last = app_urls.len().saturating_sub(1);
    // The user is only told the app is unavailable once every scheme failed.
    app_urls
        .into_iter()
        .enumerate()
        .map(|(i, url)| OpenStep::NativeScheme { url, app: (i == last).then_some("Riverside") })
        .chain(once(in_browser(url, default_browser)))
        .collect()
}

/// `workchat://room/?joinurl=<encoded link>` for Workplace group calls.
fn workplace_native_url(url: &Url) -> Option<Url> {
    let host = url.host_str()?.to_lowercase();
    if (host != "workplace.com" && !host.ends_with(".workplace.com"))
        || !url.path().starts_with("/groupcall/")
        || path_components(url).len() < 3
    {
        return None;
    }
    Url::parse(&format!("workchat://room/?joinurl={}", percent_encode(url.as_str()))).ok()
}

fn workplace(url: &Url, opening: &ResolvedOpening) -> Vec<OpenStep> {
    match workplace_native_url(url).filter(|_| opening.mode == Some(OpeningMode::WorkplaceApp)) {
        Some(app_url) => vec![native(app_url, "Workplace"), in_browser(url, &opening.browser)],
        None => vec![in_browser(url, &opening.browser)],
    }
}

/// `https://tuple.app/c/<room>` as `tuple://c/<room>`, keeping query and fragment.
fn tuple_native_url(url: &Url) -> Option<Url> {
    let components = path_components(url);
    if url.scheme() != "https"
        || !url.host_str().is_some_and(|h| h.eq_ignore_ascii_case("tuple.app"))
        || components.len() < 3
        || components[1] != "c"
    {
        return None;
    }
    Url::parse(&format!("tuple://c{}{}", &url.path()[2..], query_and_fragment(url))).ok()
}

fn tuple(url: &Url, opening: &ResolvedOpening) -> Vec<OpenStep> {
    match tuple_native_url(url).filter(|_| opening.mode == Some(OpeningMode::TupleApp)) {
        Some(app_url) => vec![native(app_url, "Tuple"), in_browser(url, &opening.browser)],
        None => vec![in_browser(url, &opening.browser)],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use MeetingService as S;

    fn url(s: &str) -> Url {
        Url::parse(s).unwrap()
    }

    fn link(service: S, u: &str) -> MeetingLink {
        MeetingLink { service: Some(service), url: url(u) }
    }

    fn browser(name: &str, path: &str) -> Browser {
        Browser { name: name.into(), path: path.into(), ..Browser::default() }
    }

    fn safari() -> Browser {
        browser("Safari", "/Applications/Safari.app")
    }

    fn chrome() -> Browser {
        browser("Google Chrome", "/Applications/Google Chrome.app")
    }

    /// An `AppLocator` with the Meet PWA installed or not.
    struct Apps(bool);

    impl AppLocator for Apps {
        fn app_path_for_bundle_id(&self, bundle_id: &str) -> Option<String> {
            (self.0 && bundle_id == MEET_PWA_BUNDLE_ID).then(|| "/Applications/Google Meet.app".to_string())
        }
    }

    fn settings(default: Browser) -> Settings {
        Settings { default_browser: default, ..Settings::default() }
    }

    fn plan_for(link: &MeetingLink, settings: &Settings) -> Vec<OpenStep> {
        open_plan(link, settings, &Apps(true)).steps
    }

    fn with_mode(service: S, mode: OpeningMode, browser: Option<Browser>, default: Browser) -> Settings {
        let mut s = settings(default);
        s.provider_opening_modes.insert(service.id().into(), mode.id().into());
        if let Some(b) = browser {
            s.provider_browsers.insert(service.id().into(), b);
        }
        s
    }

    fn step_browser(u: &str, b: &Browser) -> OpenStep {
        OpenStep::Browser { url: url(u), browser: b.clone() }
    }

    fn step_native(u: &str, app: Option<&'static str>) -> OpenStep {
        OpenStep::NativeScheme { url: url(u), app }
    }

    // Preference resolution

    #[test]
    fn legacy_native_app_sentinel_restores_the_mode() {
        let mut s = settings(safari());
        s.provider_browsers.insert("Zoom".into(), browser("Zoom", ""));
        assert_eq!(resolve_opening(Some(S::Zoom), None, &s), ResolvedOpening { mode: Some(OpeningMode::ZoomApp), browser: safari() });
    }

    #[test]
    fn legacy_meetinone_sentinel_keeps_working() {
        let mut s = settings(safari());
        s.provider_browsers.insert("Google Meet".into(), browser("MeetInOne", ""));
        assert_eq!(resolve_opening(Some(S::Meet), None, &s), ResolvedOpening { mode: Some(OpeningMode::MeetInOne), browser: safari() });
    }

    #[test]
    fn stored_mode_keeps_the_configured_browser_as_fallback() {
        let s = with_mode(S::Zoom, OpeningMode::ZoomWebApp, Some(chrome()), safari());
        assert_eq!(resolve_opening(Some(S::Zoom), None, &s), ResolvedOpening { mode: Some(OpeningMode::ZoomWebApp), browser: chrome() });
        let s = with_mode(S::Meet, OpeningMode::GoogleMeetPwa, Some(chrome()), safari());
        assert_eq!(resolve_opening(Some(S::Meet), None, &s).browser, chrome());
    }

    #[test]
    fn unknown_or_unsupported_stored_mode_is_ignored() {
        let mut unknown = settings(safari());
        unknown.provider_browsers.insert("Zoom".into(), chrome());
        unknown.provider_opening_modes.insert("Zoom".into(), "removed-mode".into());
        let unsupported = with_mode(S::Zoom, OpeningMode::GoogleMeetPwa, Some(chrome()), safari());
        for s in [unknown, unsupported] {
            assert_eq!(resolve_opening(Some(S::Zoom), None, &s), ResolvedOpening { mode: None, browser: chrome() });
        }
    }

    #[test]
    fn explicit_browser_overrides_stored_mode() {
        let s = with_mode(S::Meet, OpeningMode::GoogleMeetPwa, None, safari());
        assert_eq!(resolve_opening(Some(S::Meet), Some(&chrome()), &s), ResolvedOpening { mode: None, browser: chrome() });
    }

    #[test]
    fn explicit_legacy_sentinel_keeps_native_app_behaviour() {
        let s = settings(safari());
        assert_eq!(
            resolve_opening(Some(S::Teams), Some(&browser("Teams", "")), &s),
            ResolvedOpening { mode: Some(OpeningMode::TeamsApp), browser: safari() }
        );
    }

    #[test]
    fn services_without_preferences_use_the_default_browser() {
        let s = settings(safari());
        assert_eq!(resolve_opening(None, None, &s), ResolvedOpening { mode: None, browser: safari() });
        assert_eq!(resolve_opening(Some(S::ProtonMeet), None, &s), ResolvedOpening { mode: None, browser: safari() });
        let mut s = s;
        s.provider_browsers.insert("Whereby".into(), chrome());
        assert_eq!(resolve_opening(Some(S::Whereby), None, &s).browser, chrome());
    }

    // Opening action

    #[test]
    fn meeting_link_wins_over_event_url() {
        let l = link(S::Meet, "https://meet.google.com/abc-defg-hij");
        let event_url = Some("https://calendar.example.test/event");
        assert_eq!(opening_action(Some(&l), event_url, "Standup", true), OpeningAction::OpenMeetingLink { link: &l, run_join_script: true });
        assert_eq!(opening_action(Some(&l), None, "Standup", false), OpeningAction::OpenMeetingLink { link: &l, run_join_script: false });
    }

    #[test]
    fn event_url_is_the_fallback_then_a_notification() {
        assert_eq!(opening_action(None, Some("https://calendar.example.test/event"), "Standup", true), OpeningAction::OpenEventUrl("https://calendar.example.test/event"));
        assert_eq!(opening_action(None, None, "Standup", true), OpeningAction::NotifyMissingLink { title: "Standup" });
    }

    // Plans

    #[test]
    fn default_strategy_opens_in_the_resolved_browser() {
        let l = link(S::Whereby, "https://whereby.com/room");
        let mut s = settings(safari());
        assert_eq!(plan_for(&l, &s), [step_browser("https://whereby.com/room", &safari())]);
        s.provider_browsers.insert("Whereby".into(), chrome());
        assert_eq!(plan_for(&l, &s), [step_browser("https://whereby.com/room", &chrome())]);
        let untagged = MeetingLink { service: None, url: url("https://example.test/") };
        assert_eq!(plan_for(&untagged, &s), [step_browser("https://example.test/", &safari())]);
    }

    #[test]
    fn meet_pwa_falls_back_to_the_configured_browser() {
        let m = "https://meet.google.com/abc-defg-hij?authuser=work";
        let s = with_mode(S::Meet, OpeningMode::GoogleMeetPwa, Some(chrome()), Browser::default());
        assert_eq!(
            plan_for(&link(S::Meet, m), &s),
            [
                OpenStep::App { app_path: "/Applications/Google Meet.app".into(), url: url(m), app: Some("Google Meet") },
                step_browser(m, &chrome()),
            ]
        );
    }

    #[test]
    fn meet_pwa_without_installed_app_or_meeting_path_just_opens_the_browser() {
        let s = with_mode(S::Meet, OpeningMode::GoogleMeetPwa, Some(chrome()), Browser::default());
        let m = "https://meet.google.com/abc-defg-hij";
        assert_eq!(open_plan(&link(S::Meet, m), &s, &Apps(false)).steps, [step_browser(m, &chrome())]);
        for other in ["https://example.com/abc-defg-hij", "https://meet.google.com/", "http://meet.google.com/abc"] {
            assert_eq!(plan_for(&link(S::Meet, other), &s), [step_browser(other, &chrome())], "{other}");
        }
    }

    #[test]
    fn meetinone_and_plain_meet() {
        let m = "https://meet.google.com/abc-defg-hij";
        let s = with_mode(S::Meet, OpeningMode::MeetInOne, None, safari());
        assert_eq!(plan_for(&link(S::Meet, m), &s), [step_native(&format!("meetinone://url={m}"), None)]);
        assert_eq!(plan_for(&link(S::Meet, m), &settings(safari())), [step_browser(m, &safari())]);
    }

    #[test]
    fn tuple_native_then_browser_fallback() {
        let t = "https://tuple.app/c/room-123";
        let s = with_mode(S::Tuple, OpeningMode::TupleApp, Some(chrome()), safari());
        assert_eq!(plan_for(&link(S::Tuple, t), &s), [step_native("tuple://c/room-123", Some("Tuple")), step_browser(t, &chrome())]);
        let browser_mode = settings(safari());
        assert_eq!(plan_for(&link(S::Tuple, t), &browser_mode), [step_browser(t, &safari())]);
    }

    #[test]
    fn tuple_native_url_keeps_path_query_and_fragment_and_rejects_others() {
        assert_eq!(tuple_native_url(&url("https://tuple.app/c/abc123?source=calendar#room")).unwrap().as_str(), "tuple://c/abc123?source=calendar#room");
        for u in ["https://tuple.app/", "https://tuple.app/c/", "https://example.com/c/abc"] {
            assert!(tuple_native_url(&url(u)).is_none(), "{u}");
        }
    }

    #[test]
    fn workplace_native_url_encodes_the_original_link() {
        let original = url("https://workplace.com/groupcall/123?foo=bar&token=a+b#room");
        let native = workplace_native_url(&original).unwrap();
        assert_eq!((native.scheme(), native.host_str()), ("workchat", Some("room")));
        let joinurl = native.query().unwrap().strip_prefix("joinurl=").unwrap();
        assert_eq!(super::super::redirects::percent_decode(joinurl).unwrap(), original.as_str());
        assert!(joinurl.contains("%3A%2F%2F") && joinurl.contains("%26") && joinurl.contains("%23"));
        assert!(workplace_native_url(&url("https://workplace.com/home")).is_none());
        assert!(workplace_native_url(&url("https://example.com/groupcall/123")).is_none());
        assert!(workplace_native_url(&url("https://acme.workplace.com/groupcall/123")).is_some());
    }

    #[test]
    fn workplace_plan() {
        let w = "https://workplace.com/groupcall/123?token=abc";
        let s = with_mode(S::FacebookWorkspace, OpeningMode::WorkplaceApp, Some(safari()), Browser::default());
        let steps = plan_for(&link(S::FacebookWorkspace, w), &s);
        assert_eq!(steps.len(), 2);
        assert!(matches!(&steps[0], OpenStep::NativeScheme { url, app: Some("Workplace") } if url.scheme() == "workchat"));
        assert_eq!(steps[1], step_browser(w, &safari()));
        assert_eq!(plan_for(&link(S::FacebookWorkspace, w), &settings(safari())), [step_browser(w, &safari())]);
    }

    #[test]
    fn zoom_app_converts_to_zoommtg_with_system_browser_fallback() {
        let z = "https://zoom.us/j/5551112222?pwd=abc";
        let mut s = settings(safari());
        s.provider_browsers.insert("Zoom".into(), browser("Zoom", ""));
        assert_eq!(
            plan_for(&link(S::Zoom, z), &s),
            [step_native("zoommtg://zoom.us/join?confno=5551112222&pwd=abc", Some("Zoom")), step_browser(z, &Browser::system_default())]
        );
        let s = with_mode(S::Zoom, OpeningMode::ZoomApp, None, safari());
        assert_eq!(plan_for(&link(S::Zoom, z), &s).len(), 2);
    }

    #[test]
    fn zoom_personal_rooms_never_use_the_app() {
        let room = "https://company.zoom.us/my/username";
        let s = with_mode(S::Zoom, OpeningMode::ZoomApp, None, safari());
        assert_eq!(plan_for(&link(S::Zoom, room), &s), [step_browser(room, &Browser::system_default())]);
        for (u, expected) in [
            ("https://zoom.us/my/username", true),
            ("https://company.zoom.us/my/username", true),
            ("https://zoomgov.com/my/person", true),
            ("https://zoom.us/j/5551112222", false),
            ("https://company.zoom.us/j/123?pwd=abc", false),
            ("https://meet.google.com/abc-defg-hij", false),
            ("https://example.com/my/room", false),
        ] {
            assert_eq!(is_zoom_personal_room(&url(u)), expected, "{u}");
        }
    }

    #[test]
    fn zoom_web_app_mode() {
        let z = "https://company.zoom.us/j/123456789?pwd=abc&uname=Sam";
        let s = with_mode(S::Zoom, OpeningMode::ZoomWebApp, Some(chrome()), safari());
        assert_eq!(
            plan_for(&link(S::Zoom, z), &s),
            [step_browser("https://app.zoom.us/wc/123456789/start?pwd=abc&uname=Sam", &chrome())]
        );
        let personal = "https://zoom.us/my/someone";
        assert_eq!(plan_for(&link(S::Zoom, personal), &s), [step_browser(personal, &chrome())]);
    }

    #[test]
    fn zoom_web_app_url_rejects_unsupported_links() {
        for u in ["https://zoom.us/my/someone", "https://zoom.us/webinar/123456789", "https://example.com/j/123456789", "https://zoom.us/j/12345", "https://zoom.us/j/12345a"] {
            assert!(zoom_web_app_url(&url(u)).is_none(), "{u}");
        }
        assert!(zoom_web_app_url(&url("https://us02web.zoom-x.com.cn/j/123456")).is_some());
        assert!(zoom_web_app_url(&url("https://www.zoomgov.com/j/123456")).is_some());
    }

    #[test]
    fn zoom_native_link_falls_back_to_https() {
        let z = "zoommtg://zoom.us/join?confno=123456789&pwd=xxxx&zc=0";
        assert_eq!(
            plan_for(&link(S::ZoomNative, z), &settings(safari())),
            [step_native(z, Some("Zoom")), step_browser("https://zoom.us/j/123456789?pwd=xxxx&zc=0", &Browser::system_default())]
        );
    }

    #[test]
    fn teams_and_jitsi_app_modes() {
        let t = "https://teams.microsoft.com/l/meetup-join/abc";
        let s = with_mode(S::Teams, OpeningMode::TeamsApp, None, safari());
        assert_eq!(
            plan_for(&link(S::Teams, t), &s),
            [step_native("msteams://teams.microsoft.com/l/meetup-join/abc", Some("Microsoft Teams")), step_browser(t, &Browser::system_default())]
        );
        assert_eq!(plan_for(&link(S::Teams, t), &settings(chrome())), [step_browser(t, &chrome())]);
        let j = "https://meet.jit.si/Room";
        let s = with_mode(S::Jitsi, OpeningMode::JitsiApp, None, safari());
        assert_eq!(plan_for(&link(S::Jitsi, j), &s)[0], step_native("jitsi-meet://meet.jit.si/Room", Some("Jitsi")));
    }

    #[test]
    fn slack_huddle_uses_the_deep_link_and_default_browser() {
        let h = "https://app.slack.com/huddle/T01ABCDEFGH/C02ABCDEFGH";
        let s = with_mode(S::Slack, OpeningMode::SlackApp, Some(chrome()), safari());
        assert_eq!(
            plan_for(&link(S::Slack, h), &s),
            [step_native("slack://join-huddle?team=T01ABCDEFGH&id=C02ABCDEFGH", Some("Slack")), step_browser(h, &safari())]
        );
        let short = "https://app.slack.com/huddle/T01";
        assert_eq!(plan_for(&link(S::Slack, short), &s), [step_browser(short, &safari())]);
        let mut browser_mode = settings(safari());
        browser_mode.provider_browsers.insert("Slack".into(), chrome());
        assert_eq!(plan_for(&link(S::Slack, h), &browser_mode), [step_browser(h, &chrome())]);
    }

    #[test]
    fn riverside_tries_both_schemes_before_the_browser() {
        let r = "https://riverside.fm/studio/room";
        let s = with_mode(S::Riverside, OpeningMode::RiversideApp, Some(chrome()), safari());
        assert_eq!(
            plan_for(&link(S::Riverside, r), &s),
            [
                step_native("riversidefm://riverside.fm/studio/room", None),
                step_native("riverside.fm://riverside.fm/studio/room", Some("Riverside")),
                step_browser(r, &safari()),
            ]
        );
    }

    #[test]
    fn native_only_schemes() {
        let s = settings(safari());
        let f = "https://facetime.apple.com/join#v=1";
        assert_eq!(plan_for(&link(S::Facetime, f), &s), [step_native(&format!("facetime://{f}"), None)]);
        assert_eq!(plan_for(&link(S::FacetimeAudio, "https://x.test/1"), &s), [step_native("facetime-audio://https://x.test/1", None)]);
    }
}

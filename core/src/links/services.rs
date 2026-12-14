//! Catalogue of meeting services: ids, names, icons, detection patterns and
//! opening modes (port of `MeetingProvider.swift` and `MeetingServices.swift`).

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use url::Url;

use super::MeetingLink;
use crate::settings::CreateMeetingService;

/// An explicit way to open a provider's links besides a plain browser
/// (Swift `MeetingOpeningMode`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum OpeningMode {
    MeetInOne,
    GoogleMeetPwa,
    ZoomApp,
    ZoomWebApp,
    TeamsApp,
    WorkplaceApp,
    JitsiApp,
    SlackApp,
    RiversideApp,
    TupleApp,
}

impl OpeningMode {
    pub const ALL: [OpeningMode; 10] = [
        Self::MeetInOne,
        Self::GoogleMeetPwa,
        Self::ZoomApp,
        Self::ZoomWebApp,
        Self::TeamsApp,
        Self::WorkplaceApp,
        Self::JitsiApp,
        Self::SlackApp,
        Self::RiversideApp,
        Self::TupleApp,
    ];

    /// Stable id stored in `Settings::provider_opening_modes` (the Swift raw value).
    pub fn id(self) -> &'static str {
        match self {
            Self::MeetInOne => "meetInOne",
            Self::GoogleMeetPwa => "googleMeetPWA",
            Self::ZoomApp => "zoomApp",
            Self::ZoomWebApp => "zoomWebApp",
            Self::TeamsApp => "teamsApp",
            Self::WorkplaceApp => "workplaceApp",
            Self::JitsiApp => "jitsiApp",
            Self::SlackApp => "slackApp",
            Self::RiversideApp => "riversideApp",
            Self::TupleApp => "tupleApp",
        }
    }

    pub fn from_id(id: &str) -> Option<OpeningMode> {
        Self::ALL.into_iter().find(|m| m.id() == id)
    }

    /// Preferences label.
    pub fn label(self) -> &'static str {
        match self {
            Self::MeetInOne => "MeetInOne",
            Self::GoogleMeetPwa => "Google Meet PWA (Chrome)",
            Self::ZoomApp => "Zoom App",
            Self::ZoomWebApp => "Zoom Web App",
            Self::TeamsApp => "Teams App",
            Self::WorkplaceApp => "Workplace App",
            Self::JitsiApp => "Jitsi App",
            Self::SlackApp => "Slack App",
            Self::RiversideApp => "Riverside App",
            Self::TupleApp => "Tuple App",
        }
    }

    /// Preferences help text, for the modes that need one.
    pub fn help(self) -> Option<&'static str> {
        match self {
            Self::GoogleMeetPwa => Some(
                "Opens Google Meet through the installed Chrome PWA when available. Falls back to your browser.",
            ),
            Self::ZoomWebApp => Some("Opens supported Zoom meeting links in Zoom’s web client."),
            Self::WorkplaceApp => {
                Some("Opens supported Workplace calls in the native Workchat app when available.")
            }
            _ => None,
        }
    }

    /// Name of the pseudo-browser that older versions stored in the per-provider
    /// browser preference to select this mode.
    pub fn legacy_browser_name(self) -> Option<&'static str> {
        match self {
            Self::MeetInOne => Some("MeetInOne"),
            Self::ZoomApp => Some("Zoom"),
            Self::TeamsApp => Some("Teams"),
            Self::JitsiApp => Some("Jitsi"),
            Self::SlackApp => Some("Slack"),
            Self::RiversideApp => Some("Riverside"),
            Self::GoogleMeetPwa | Self::ZoomWebApp | Self::WorkplaceApp | Self::TupleApp => None,
        }
    }
}

struct Spec {
    id: &'static str,
    name: &'static str,
    icon: &'static str,
    /// Detection regex; `None` for services that are never matched in text.
    pattern: Option<&'static str>,
    modes: &'static [OpeningMode],
}

/// Declares the `MeetingService` enum and its metadata table from one list,
/// in catalogue order (the order links are probed in `detect_in_text`).
macro_rules! services {
    ($($variant:ident = $id:literal, $name:literal, $icon:literal, $pattern:expr, [$($mode:expr),*];)*) => {
        /// Every supported meeting service (Swift `MeetingServices`).
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum MeetingService {
            $($variant),*
        }

        impl MeetingService {
            /// All services, in catalogue order.
            pub const ALL: &'static [MeetingService] = &[$(Self::$variant),*];

            fn spec(self) -> &'static Spec {
                match self {
                    $(Self::$variant => &Spec {
                        id: $id,
                        name: $name,
                        icon: $icon,
                        pattern: $pattern,
                        modes: &[$($mode),*],
                    }),*
                }
            }
        }
    };
}

services! {
    Phone = "Phone", "Phone number", "no_online_session", None, [];
    Meet = "Google Meet", "Google Meet", "google_meet_icon", Some(r#"https?://meet.google.com/(_meet/)?[a-z-]+"#), [OpeningMode::MeetInOne, OpeningMode::GoogleMeetPwa];
    ProtonMeet = "Proton Meet", "Proton Meet", "no_online_session", Some(r#"https?://meet\.proton\.me/join/[A-Za-z0-9-]+(?:[?#][^\s]*)?"#), [];
    MeetStream = "Google Meet Stream", "Google Meet Stream", "google_meet_icon", Some(r#"https?://stream\.meet\.google\.com/stream/[a-z0-9-]+"#), [];
    Hangouts = "Google Hangouts", "Google Hangouts", "google_hangouts_icon", Some(r#"https?://hangouts\.google\.com/[^\s]*"#), [];
    Duo = "Google Duo", "Google Duo", "google_duo_icon", Some(r#"https?://duo\.app\.goo\.gl/[^\s]*"#), [];
    Zoom = "Zoom", "Zoom", "zoom_icon", Some(r#"https:\/\/(?:[a-zA-Z0-9-.]+)?zoom(-x)?\.(?:us|com|com\.cn|de)\/(?:my|[a-z]{1,2}|webinar)\/[-a-zA-Z0-9()@:%_\+.~#?&=\/]*"#), [OpeningMode::ZoomApp, OpeningMode::ZoomWebApp];
    ZoomNative = "Zoom native", "Zoom native", "zoom_icon", Some(r#"zoommtg://([a-z0-9-.]+)?zoom(-x)?\.(?:us|com|com\.cn|de)/join[-a-zA-Z0-9()@:%_\+.~#?&=\/]*"#), [];
    ZoomGov = "ZoomGov", "ZoomGov", "zoom_icon", Some(r#"https?://([a-z0-9.]+)?zoomgov\.com/j/[-a-zA-Z0-9()@:%_\+.~#?&=/]+"#), [];
    Reclaim = "Reclaim.ai", "Reclaim.ai", "zoom_icon", Some(r#"https?://reclaim\.ai/z/[A-Za-z0-9./]+"#), [];
    Teams = "Microsoft Teams", "Microsoft Teams", "ms_teams_icon", Some(r#"https?://((gov\.)?teams\.microsoft\.(com|us)|teams\.live\.com)/(l/meetup-join/[a-zA-Z0-9_%\/=\-\+\.?]+(?:&[^\s]+)?|meet/\d+\?p=[A-Za-z0-9_\-]+(?:&[^\s]+)?)"#), [OpeningMode::TeamsApp];
    Webex = "Cisco Webex", "Cisco Webex", "webex_icon", Some(r#"https?://(?:[A-Za-z0-9-]+\.)?webex\.com(?:(?:/[-A-Za-z0-9]+/j\.php\?MTID=[A-Za-z0-9]+(?:&\S*)?)|(?:/(?:meet|join)/[A-Za-z0-9\-._@]+(?:\?\S*)?))"#), [];
    Jitsi = "Jitsi", "Jitsi", "jitsi_icon", Some(r#"https?://meet\.jit\.si/[^\s]*"#), [OpeningMode::JitsiApp];
    Chime = "Amazon Chime", "Amazon Chime", "amazon_chime_icon", Some(r#"https?://([a-z0-9-.]+)?chime\.aws/[0-9]*"#), [];
    RingCentral = "Ring Central", "Ring Central", "ringcentral_icon", Some(r#"https?://([a-z0-9.]+)?ringcentral\.com/[^\s]*"#), [];
    GoToMeeting = "GoToMeeting", "GoToMeeting", "gotomeeting_icon", Some(r#"https?://([a-z0-9.]+)?gotomeeting\.com/[^\s]*"#), [];
    GoToWebinar = "GoToWebinar", "GoToWebinar", "gotowebinar_icon", Some(r#"https?://([a-z0-9.]+)?gotowebinar\.com/[^\s]*"#), [];
    BlueJeans = "BlueJeans", "BlueJeans", "bluejeans_icon", Some(r#"https?://([a-z0-9.]+)?bluejeans\.com/[^\s]*"#), [];
    EightByEight = "8x8", "8x8", "8x8_icon", Some(r#"https?://8x8\.vc/[^\s]*"#), [];
    Demio = "Demio", "Demio", "demio_icon", Some(r#"https?://event\.demio\.com/[^\s]*"#), [];
    JoinMe = "Join.me", "Join.me", "joinme_icon", Some(r#"https?://join\.me/[^\s]*"#), [];
    Whereby = "Whereby", "Whereby", "whereby_icon", Some(r#"https?://whereby\.com/[^\s]*"#), [];
    UberConference = "Uber Conference", "Uber Conference", "uberconference_icon", Some(r#"https?://uberconference\.com/[^\s]*"#), [];
    Blizz = "Blizz", "Blizz", "teamviewer_meeting_icon", Some(r#"https?://go\.blizz\.com/[^\s]*"#), [];
    TeamViewerMeeting = "Teamviewer Meeting", "Teamviewer Meeting", "teamviewer_meeting_icon", Some(r#"https?://go\.teamviewer\.com/[^\s]*"#), [];
    VSee = "VSee", "VSee", "vsee_icon", Some(r#"https?://vsee\.com/[^\s]*"#), [];
    StarLeaf = "StarLeaf", "StarLeaf", "starleaf_icon", Some(r#"https?://meet\.starleaf\.com/[^\s]*"#), [];
    Voov = "Tencent VooV", "Tencent VooV", "voov_icon", Some(r#"https?://voovmeeting\.com/[^\s]*"#), [];
    FacebookWorkspace = "Facebook Workspace", "Workplace", "facebook_workplace_icon", Some(r#"https?://([a-z0-9-.]+)?workplace\.com/groupcall/[^\s]+"#), [OpeningMode::WorkplaceApp];
    Lifesize = "Lifesize", "Lifesize", "lifesize_icon", Some(r#"https?://call\.lifesizecloud\.com/[^\s]*"#), [];
    Skype = "Skype", "Skype", "skype_icon", Some(r#"https?://join\.skype\.com/[^\s]*"#), [];
    Skype4Biz = "Skype For Business", "Skype For Business", "skype_business_icon", Some(r#"https?://meet\.lync\.com/[^\s]*"#), [];
    Skype4BizSelfHosted = "Skype For Business (SH)", "Skype For Business (SH)", "skype_business_icon", Some(r#"https?:\/\/(meet|join)\.[^\s]*\/[a-z0-9.]+/meet\/[A-Za-z0-9./]+"#), [];
    Facetime = "Facetime", "Facetime", "facetime_icon", Some(r#"https://facetime\.apple\.com/join[^\s]*"#), [];
    FacetimeAudio = "Facetime Audio", "Facetime Audio", "facetime_icon", None, [];
    YouTube = "YouTube", "YouTube", "youtube_icon", Some(r#"https?://((www|m)\.)?(youtube\.com|youtu\.be)/[^\s]*"#), [];
    VonageMeetings = "Vonage Meetings", "Vonage Meetings", "vonage_icon", Some(r#"https?://meetings\.vonage\.com/[0-9]{9}"#), [];
    Around = "Around", "Around", "no_online_session", Some(r#"https?://(meet\.)?around\.co/[^\s]*"#), [];
    Jam = "Jam", "Jam", "no_online_session", Some(r#"https?://jam\.systems/[^\s]*"#), [];
    Discord = "Discord", "Discord", "discord_icon", Some(r#"(http|https|discord)://(www\.)?(canary\.)?discord(app)?\.([a-zA-Z]{2,})(.+)?"#), [];
    BlackboardCollab = "Blackboard Collaborate", "Blackboard Collaborate", "no_online_session", Some(r#"https?://us\.bbcollab\.com/[^\s]*"#), [];
    Url = "Any Link", "URL", "no_online_session", None, [];
    CoScreen = "CoScreen", "CoScreen", "coscreen_icon", Some(r#"https?://join\.coscreen\.co/[^\s]*"#), [];
    Vowel = "Vowel", "Vowel", "vowel_icon", Some(r#"https?://([a-z0-9.]+)?vowel\.com/#/g/[^\s]*"#), [];
    Zhumu = "Zhumu", "Zhumu", "zhumu_icon", Some(r#"https://welink\.zhumu\.com/(?:j/[0-9]+(?:\?pwd=[A-Za-z0-9]+)?|wc/join/[0-9]+\?wpk=[A-Za-z0-9]+)"#), [];
    Lark = "Lark", "Lark", "lark_icon", Some(r#"https://vc\.larksuite\.com/j/[0-9]+"#), [];
    Feishu = "Feishu", "Feishu", "feishu_icon", Some(r#"https://vc\.feishu\.cn/j/[0-9]+"#), [];
    Vimeo = "Vimeo", "Vimeo", "vimeo_icon", Some(r#"https://vimeo\.com/(showcase|event)/[0-9]+|https://venues\.vimeo\.com/[^\s]+"#), [];
    Ovice = "oVice", "oVice", "ovice_icon", Some(r#"https://([a-z0-9-.]+)?ovice\.(in|com)/[^\s]*"#), [];
    Luma = "Luma", "Luma", "no_online_session", Some(r#"https://lu\.ma/join/[^\s]*"#), [];
    Preply = "Preply", "Preply", "preply_icon", Some(r#"https://preply\.com/[^\s]*"#), [];
    UserZoom = "UserZoom", "UserZoom", "userzoom_icon", Some(r#"https://go\.userzoom\.com/participate/[a-z0-9-]+"#), [];
    Venue = "Venue", "Venue", "venue_icon", Some(r#"https://app\.venue\.live/app/[^\s]*"#), [];
    Teemyco = "Teemyco", "Teemyco", "teemyco_icon", Some(r#"https://app\.teemyco\.com/room/[^\s]*"#), [];
    Demodesk = "Demodesk", "Demodesk", "demodesk_icon", Some(r#"https://demodesk\.com/[^\s]*"#), [];
    ZohoCliq = "Zoho Cliq", "Zoho Cliq", "zoho_cliq_icon", Some(r#"https://cliq\.zoho\.eu/meetings/[^\s]*"#), [];
    Slack = "Slack", "Slack", "slack_icon", Some(r#"https?://app\.slack\.com/huddle/[A-Za-z0-9./]+"#), [OpeningMode::SlackApp];
    Gather = "Gather", "Gather", "gather_icon", Some(r#"https?://app.gather.town/app/[A-Za-z0-9]+/[A-Za-z0-9_%\-]+\?(spawnToken|meeting)=[^\s]*"#), [];
    Pop = "Pop", "Pop", "pop_icon", Some(r#"https?://pop\.com/j/[0-9-]+"#), [];
    Chorus = "Chorus", "Chorus", "chorus_icon", Some(r#"https?://go\.chorus\.ai/[^\s]+"#), [];
    Gong = "Gong", "Gong", "gong_icon", Some(r#"https?://([a-z0-9-.]+)?join\.gong\.io/[^\s]+"#), [];
    Livestorm = "Livestorm", "Livestorm", "livestorm_icon", Some(r#"https?://app\.livestorm\.com/p/[^\s]+"#), [];
    Tuple = "Tuple", "Tuple", "tuple_icon", Some(r#"https://tuple\.app/c/[^\s]*"#), [OpeningMode::TupleApp];
    Pumble = "Pumble", "Pumble", "pumble_icon", Some(r#"https?://meet\.pumble\.com/[a-z-]+"#), [];
    SuitConference = "Suit Conference", "Suit Conference", "suit_conference_icon", Some(r#"https?://([a-z0-9.]+)?conference\.istesuit\.com/[^\s]*"#), [];
    DoxyMe = "Doxy.me", "Doxy.me", "doxy_me_icon", Some(r#"https://([a-z0-9.]+)?doxy\.me/[^\s]*"#), [];
    CalCom = "Cal Video", "Cal Video", "calcom_icon", Some(r#"https?://app.cal\.com/video/[A-Za-z0-9./]+"#), [];
    ZmPage = "zm.page", "zm.page", "zm_page_icon", Some(r#"https?://([a-zA-Z0-9.]+)\.zm\.page"#), [];
    LiveKit = "LiveKit Meet", "LiveKit Meet", "livekit_icon", Some(r#"https?://meet[a-zA-Z0-9.]*\.livekit\.io/rooms/[a-zA-Z0-9-#]+"#), [];
    Meetecho = "Meetecho", "Meetecho", "meetecho_icon", Some(r#"https?://meetings\.conf\.meetecho\.com/.+"#), [];
    StreamYard = "StreamYard", "StreamYard", "streamyard_icon", Some(r#"https://(?:www\.)?streamyard\.com/(?:guest/)?([a-z0-9]{8,13})(?:/|\?[^ \n]*)?"#), [];
    Riverside = "Riverside", "Riverside", "riverside_icon", Some(r#"https?://riverside\.(com|fm)/studio/[^\s]*"#), [OpeningMode::RiversideApp];
    Other = "Other", "Other", "no_online_session", None, [];}

impl MeetingService {
    /// Stable id, equal to the Swift `MeetingServices.rawValue`
    /// (used as key in `Settings::provider_browsers` and bookmarks).
    pub fn id(self) -> &'static str {
        self.spec().id
    }

    /// Human-readable name for menus.
    pub fn name(self) -> &'static str {
        self.spec().name
    }

    /// Base name of the icon asset in `vendor-icons` (e.g. "zoom_icon"). Services
    /// without an icon of their own share `no_online_session`.
    pub fn icon_asset(self) -> &'static str {
        self.spec().icon
    }

    pub fn from_id(id: &str) -> Option<MeetingService> {
        Self::ALL.iter().copied().find(|s| s.id() == id)
    }

    /// Opening modes this service offers besides a browser.
    pub fn opening_modes(self) -> &'static [OpeningMode] {
        self.spec().modes
    }

    pub(super) fn pattern(self) -> Option<&'static str> {
        self.spec().pattern
    }

    /// Ranking tier used to break same-source ties between different services:
    /// conferencing (0) beats content links (1) beats catch-alls (2).
    pub(super) fn rank_tier(self) -> u8 {
        match self {
            Self::YouTube | Self::Vimeo => 1,
            Self::Url | Self::Other => 2,
            _ => 0,
        }
    }
}

impl Serialize for MeetingService {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(self.id())
    }
}

impl<'de> Deserialize<'de> for MeetingService {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let id = String::deserialize(d)?;
        MeetingService::from_id(&id).ok_or_else(|| serde::de::Error::custom(format!("unknown meeting service {id:?}")))
    }
}

/// The link that starts a new meeting for the chosen service. `None` when the
/// custom URL is empty or invalid (the app then tells the user).
pub fn create_meeting_link(service: CreateMeetingService, custom_url: &str) -> Option<MeetingLink> {
    let (url, service) = match service {
        CreateMeetingService::Meet => ("https://meet.google.com/new", Some(MeetingService::Meet)),
        CreateMeetingService::Zoom => ("https://zoom.us/start?confno=123456789&zc=0", Some(MeetingService::Zoom)),
        CreateMeetingService::Teams => ("https://teams.microsoft.com/l/meeting/new?subject=", Some(MeetingService::Teams)),
        CreateMeetingService::Jam => ("https://jam.systems/new", Some(MeetingService::Jam)),
        CreateMeetingService::CoScreen => ("https://cs.new", Some(MeetingService::CoScreen)),
        CreateMeetingService::GoogleCalendar => ("https://calendar.google.com/calendar/u/0/r/eventedit", None),
        CreateMeetingService::OutlookLive => ("https://outlook.live.com/calendar/0/action/compose", None),
        CreateMeetingService::OutlookOffice365 => ("https://outlook.office365.com/calendar/0/action/compose", None),
        CreateMeetingService::Url => (custom_url, None),
    };
    Some(MeetingLink { service, url: Url::parse(url).ok()? })
}

#[cfg(test)]
mod tests {
    use super::*;
    use regex::Regex;
    use std::collections::HashSet;

    #[test]
    fn ids_are_unique_and_round_trip() {
        let ids: HashSet<_> = MeetingService::ALL.iter().map(|s| s.id()).collect();
        assert_eq!(ids.len(), MeetingService::ALL.len());
        for &s in MeetingService::ALL {
            assert!(!s.id().is_empty() && !s.icon_asset().is_empty());
            assert_eq!(MeetingService::from_id(s.id()), Some(s));
        }
        assert_eq!(MeetingService::from_id("__unknown_service__"), None);
        assert_eq!(MeetingService::ALL.len(), 73);
    }

    #[test]
    fn serde_uses_the_swift_raw_value() {
        let json = serde_json::to_string(&MeetingService::Meet).unwrap();
        assert_eq!(json, "\"Google Meet\"");
        assert_eq!(serde_json::from_str::<MeetingService>(&json).unwrap(), MeetingService::Meet);
    }

    #[test]
    fn known_descriptor_values() {
        assert_eq!(MeetingService::Zoom.id(), "Zoom");
        assert_eq!(MeetingService::Zoom.icon_asset(), "zoom_icon");
        assert!(MeetingService::Zoom.pattern().is_some());
        assert_eq!(MeetingService::Meet.icon_asset(), "google_meet_icon");
        assert_eq!(MeetingService::Meet.opening_modes(), [OpeningMode::MeetInOne, OpeningMode::GoogleMeetPwa]);
        assert_eq!(MeetingService::Zoom.opening_modes(), [OpeningMode::ZoomApp, OpeningMode::ZoomWebApp]);
        assert_eq!(MeetingService::Teams.opening_modes(), [OpeningMode::TeamsApp]);
        assert_eq!(MeetingService::FacebookWorkspace.opening_modes(), [OpeningMode::WorkplaceApp]);
        assert_eq!(MeetingService::FacebookWorkspace.name(), "Workplace");
        assert_eq!(MeetingService::Tuple.opening_modes(), [OpeningMode::TupleApp]);
        assert_eq!(MeetingService::ProtonMeet.icon_asset(), "no_online_session");
        assert!(MeetingService::ProtonMeet.opening_modes().is_empty());
        assert!(MeetingService::ProtonMeet.pattern().is_some());
    }

    #[test]
    fn services_without_patterns() {
        for s in [MeetingService::Phone, MeetingService::FacetimeAudio, MeetingService::Url, MeetingService::Other] {
            assert!(s.pattern().is_none(), "{s:?}");
        }
    }

    #[test]
    fn all_patterns_compile() {
        for &s in MeetingService::ALL {
            if let Some(p) = s.pattern() {
                Regex::new(p).unwrap_or_else(|e| panic!("{}: {e}", s.id()));
            }
        }
    }

    #[test]
    fn opening_mode_metadata_is_stable() {
        let expected = [
            ("meetInOne", "MeetInOne", None, Some("MeetInOne")),
            ("googleMeetPWA", "Google Meet PWA (Chrome)", Some(()), None),
            ("zoomApp", "Zoom App", None, Some("Zoom")),
            ("zoomWebApp", "Zoom Web App", Some(()), None),
            ("teamsApp", "Teams App", None, Some("Teams")),
            ("workplaceApp", "Workplace App", Some(()), None),
            ("jitsiApp", "Jitsi App", None, Some("Jitsi")),
            ("slackApp", "Slack App", None, Some("Slack")),
            ("riversideApp", "Riverside App", None, Some("Riverside")),
            ("tupleApp", "Tuple App", None, None),
        ];
        for (mode, (id, label, help, legacy)) in OpeningMode::ALL.into_iter().zip(expected) {
            assert_eq!(mode.id(), id);
            assert_eq!(OpeningMode::from_id(id), Some(mode));
            assert_eq!(mode.label(), label);
            assert_eq!(mode.help().is_some(), help.is_some());
            assert_eq!(mode.legacy_browser_name(), legacy);
        }
    }

    #[test]
    fn create_meeting_links() {
        let zoom = create_meeting_link(CreateMeetingService::Zoom, "").unwrap();
        assert_eq!(zoom.service, Some(MeetingService::Zoom));
        assert_eq!(zoom.url.as_str(), "https://zoom.us/start?confno=123456789&zc=0");
        let calendar = create_meeting_link(CreateMeetingService::GoogleCalendar, "").unwrap();
        assert_eq!(calendar.service, None);
        let custom = create_meeting_link(CreateMeetingService::Url, "https://example.test/new").unwrap();
        assert_eq!(custom.url.as_str(), "https://example.test/new");
        assert!(create_meeting_link(CreateMeetingService::Url, "").is_none());
        assert!(create_meeting_link(CreateMeetingService::Url, "not a url").is_none());
        for s in CreateMeetingService::ALL {
            assert!(create_meeting_link(s, "https://x.test").is_some());
        }
    }
}

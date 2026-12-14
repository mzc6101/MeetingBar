//! HTML-to-text conversion for event notes (port of `HTMLPlainText`,
//! `String.htmlTagsStripped` and `cleanUpNotes`).

use std::borrow::Cow;
use std::sync::LazyLock;

use regex::Regex;

fn regex(pattern: &str) -> Regex {
    Regex::new(pattern).unwrap()
}

static HTML_TAG: LazyLock<Regex> = LazyLock::new(|| regex(r"</?[A-z][ \t\S]*>"));
/// `<script>`/`<style>` elements, tag and body.
static SCRIPT_OR_STYLE: LazyLock<Regex> =
    LazyLock::new(|| regex(r"(?is)<script\b[^>]*>.*?</script>|<style\b[^>]*>.*?</style>"));
static BLOCK_TAG: LazyLock<Regex> = LazyLock::new(|| regex(r"(?i)<br\s*/?>|</p>|</div>|</li>|</tr>|</h[1-6]>|</blockquote>"));
static ANY_TAG: LazyLock<Regex> = LazyLock::new(|| regex("<[^>]+>"));
static TRAILING_SPACE: LazyLock<Regex> = LazyLock::new(|| regex(r"[ \t]+\n"));
static BLANK_LINES: LazyLock<Regex> = LazyLock::new(|| regex(r"\n{3,}"));

const ZOOM_SEPARATOR: &str = "\n──────────";
const MEET_SEPARATOR: &str = "-::~:~::~:~:~:~:~:~:~:~:~:~:~:~:~:~:~:~:~:~:~:~:~:~:~:~:~:~:~:~:~:~:~:~:~:~:~:~::~:~::-";

/// Event notes for display: provider boilerplate (Zoom and Meet footers) cut
/// off and HTML converted to plain text.
pub fn clean_notes(notes: &str) -> String {
    let head = notes.split(ZOOM_SEPARATOR).next().unwrap_or_default();
    let head = head.split(MEET_SEPARATOR).next().unwrap_or_default();
    strip_html(head).into_owned()
}

/// Plain text of `text` if it contains HTML tags, else `text` unchanged.
pub(super) fn strip_html(text: &str) -> Cow<'_, str> {
    if HTML_TAG.is_match(text) {
        Cow::Owned(html_to_text(text))
    } else {
        Cow::Borrowed(text)
    }
}

/// Block-level tags become newlines, other tags vanish, entities are decoded.
/// Pure string processing, so it is cheap enough to run per event on refresh.
fn html_to_text(html: &str) -> String {
    let text = SCRIPT_OR_STYLE.replace_all(html, "");
    let text = BLOCK_TAG.replace_all(&text, "\n");
    let text = ANY_TAG.replace_all(&text, "");
    let text = decode_entities(&text);
    let text = TRAILING_SPACE.replace_all(&text, "\n");
    let text = BLANK_LINES.replace_all(&text, "\n\n");
    text.trim().to_string()
}

/// Decodes numeric entities and the named ones in [`NAMED_ENTITIES`]; anything
/// else is left as written.
fn decode_entities(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let after = &rest[amp + 1..];
        // Search for `;` in a short window only, so many stray `&` stay linear.
        let window = after.char_indices().nth(12).map_or(after.len(), |(i, _)| i);
        let decoded = after[..window]
            .find(';')
            .and_then(|semi| decode_entity(&after[..semi]).map(|c| (c, semi)));
        match decoded {
            Some((c, semi)) => {
                out.push(c);
                rest = &after[semi + 1..];
            }
            None => {
                out.push('&');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

fn decode_entity(entity: &str) -> Option<char> {
    let Some(digits) = entity.strip_prefix('#') else {
        return NAMED_ENTITIES.iter().find(|(name, _)| *name == entity).map(|&(_, c)| c);
    };
    let value = match digits.strip_prefix(['x', 'X']) {
        Some(hex) => u32::from_str_radix(hex, 16),
        None => digits.parse(),
    };
    char::from_u32(value.ok()?)
}

const NAMED_ENTITIES: &[(&str, char)] = &[
    ("amp", '&'),
    ("lt", '<'),
    ("gt", '>'),
    ("quot", '"'),
    ("apos", '\''),
    ("nbsp", ' '),
    ("copy", '\u{00A9}'),
    ("reg", '\u{00AE}'),
    ("trade", '\u{2122}'),
    ("mdash", '\u{2014}'),
    ("ndash", '\u{2013}'),
    ("hellip", '\u{2026}'),
    ("lsquo", '\u{2018}'),
    ("rsquo", '\u{2019}'),
    ("ldquo", '\u{201C}'),
    ("rdquo", '\u{201D}'),
    ("middot", '\u{00B7}'),
    ("bull", '\u{2022}'),
    ("euro", '\u{20AC}'),
    ("pound", '\u{00A3}'),
    ("cent", '\u{00A2}'),
    ("yen", '\u{00A5}'),
    ("sect", '\u{00A7}'),
    ("para", '\u{00B6}'),
    ("deg", '\u{00B0}'),
    ("plusmn", '\u{00B1}'),
    ("times", '\u{00D7}'),
    ("divide", '\u{00F7}'),
    ("micro", '\u{00B5}'),
    ("laquo", '\u{00AB}'),
    ("raquo", '\u{00BB}'),
    ("iexcl", '\u{00A1}'),
    ("iquest", '\u{00BF}'),
    ("frac12", '\u{00BD}'),
    ("frac14", '\u{00BC}'),
    ("frac34", '\u{00BE}'),
    ("ordm", '\u{00BA}'),
    ("ordf", '\u{00AA}'),
    ("sup1", '\u{00B9}'),
    ("sup2", '\u{00B2}'),
    ("sup3", '\u{00B3}'),
    ("Agrave", '\u{00C0}'),
    ("Aacute", '\u{00C1}'),
    ("Acirc", '\u{00C2}'),
    ("Atilde", '\u{00C3}'),
    ("Auml", '\u{00C4}'),
    ("Aring", '\u{00C5}'),
    ("AElig", '\u{00C6}'),
    ("Ccedil", '\u{00C7}'),
    ("Egrave", '\u{00C8}'),
    ("Eacute", '\u{00C9}'),
    ("Ecirc", '\u{00CA}'),
    ("Euml", '\u{00CB}'),
    ("Igrave", '\u{00CC}'),
    ("Iacute", '\u{00CD}'),
    ("Icirc", '\u{00CE}'),
    ("Iuml", '\u{00CF}'),
    ("ETH", '\u{00D0}'),
    ("Ntilde", '\u{00D1}'),
    ("Ograve", '\u{00D2}'),
    ("Oacute", '\u{00D3}'),
    ("Ocirc", '\u{00D4}'),
    ("Otilde", '\u{00D5}'),
    ("Ouml", '\u{00D6}'),
    ("Oslash", '\u{00D8}'),
    ("Ugrave", '\u{00D9}'),
    ("Uacute", '\u{00DA}'),
    ("Ucirc", '\u{00DB}'),
    ("Uuml", '\u{00DC}'),
    ("Yacute", '\u{00DD}'),
    ("THORN", '\u{00DE}'),
    ("szlig", '\u{00DF}'),
    ("agrave", '\u{00E0}'),
    ("aacute", '\u{00E1}'),
    ("acirc", '\u{00E2}'),
    ("atilde", '\u{00E3}'),
    ("auml", '\u{00E4}'),
    ("aring", '\u{00E5}'),
    ("aelig", '\u{00E6}'),
    ("ccedil", '\u{00E7}'),
    ("egrave", '\u{00E8}'),
    ("eacute", '\u{00E9}'),
    ("ecirc", '\u{00EA}'),
    ("euml", '\u{00EB}'),
    ("igrave", '\u{00EC}'),
    ("iacute", '\u{00ED}'),
    ("icirc", '\u{00EE}'),
    ("iuml", '\u{00EF}'),
    ("eth", '\u{00F0}'),
    ("ntilde", '\u{00F1}'),
    ("ograve", '\u{00F2}'),
    ("oacute", '\u{00F3}'),
    ("ocirc", '\u{00F4}'),
    ("otilde", '\u{00F5}'),
    ("ouml", '\u{00F6}'),
    ("oslash", '\u{00F8}'),
    ("ugrave", '\u{00F9}'),
    ("uacute", '\u{00FA}'),
    ("ucirc", '\u{00FB}'),
    ("uuml", '\u{00FC}'),
    ("yacute", '\u{00FD}'),
    ("thorn", '\u{00FE}'),
    ("yuml", '\u{00FF}'),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_text_is_unchanged() {
        let text = "Join https://meet.google.com/abc-defg-hij";
        assert_eq!(strip_html(text), text);
    }

    #[test]
    fn decodes_hex_entities_inside_html() {
        let stripped = strip_html("<p>&#x68;&#x74;&#x74;&#x70;&#x73;://meet.google.com/abc-defg-hij</p>");
        assert!(stripped.contains("https://meet.google.com/abc-defg-hij"));
        assert!(!stripped.contains("<p>"));
    }

    #[test]
    fn reconnects_amp_encoded_urls() {
        let stripped = strip_html("<p>Join https://us02web.zoom.us/j/123?pwd=abc&amp;uname=sam</p>");
        assert!(stripped.contains("https://us02web.zoom.us/j/123?pwd=abc&uname=sam"));
        assert!(!stripped.contains("&amp;"));
    }

    #[test]
    fn decodes_named_and_numeric_entities() {
        assert_eq!(strip_html("<div>A&nbsp;&amp;&nbsp;B &#64; &#x43;o&mdash;end</div>"), "A & B @ Co—end");
    }

    #[test]
    fn decodes_latin1_named_entities() {
        assert_eq!(strip_html("<p>Caf&eacute; sync in M&uuml;nchen &mdash; 5&nbsp;&euro;</p>"), "Café sync in München — 5 €");
    }

    #[test]
    fn block_tags_become_newlines() {
        assert_eq!(strip_html("<p>First line</p><p>Second line</p>"), "First line\nSecond line");
    }

    #[test]
    fn script_and_style_bodies_are_dropped() {
        assert_eq!(strip_html("<style>body{color:red}</style><p>Meeting</p><script>alert(1)</script>"), "Meeting");
    }

    #[test]
    fn decodes_entity_near_the_end() {
        assert_eq!(strip_html("<p>5&euro;</p>"), "5€");
    }

    #[test]
    fn leaves_unknown_and_unterminated_entities() {
        assert_eq!(strip_html("<p>a &bogus; b & c &amp</p>"), "a &bogus; b & c &amp");
    }

    #[test]
    fn clean_notes_strips_html() {
        assert_eq!(clean_notes("<p>description</p>"), "description");
    }

    #[test]
    fn clean_notes_cuts_at_the_zoom_divider() {
        assert_eq!(clean_notes("description\n──────────\nunder divider"), "description");
    }

    #[test]
    fn clean_notes_cuts_at_the_meet_divider() {
        let notes = format!("description\n{MEET_SEPARATOR}\nunder divider");
        assert_eq!(clean_notes(&notes), "description\n");
    }
}

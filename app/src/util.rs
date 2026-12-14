//! Small AppKit/Foundation helpers shared by the UI modules.

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::AnyThread;
use objc2_app_kit::{NSColor, NSImage, NSWorkspace};
use objc2_foundation::{NSAttributedString, NSDictionary, NSMutableAttributedString, NSRange, NSString, NSURL};

use meetingbar_core::model::Rgb;

pub fn ns(s: &str) -> Retained<NSString> {
    NSString::from_str(s)
}

/// Runs `f` on the main thread (from any thread).
pub fn on_main(f: impl FnOnce() + Send + 'static) {
    dispatch2::DispatchQueue::main().exec_async(f);
}

pub fn color(rgb: Rgb) -> Retained<NSColor> {
    NSColor::colorWithSRGBRed_green_blue_alpha(rgb.0 as f64 / 255.0, rgb.1 as f64 / 255.0, rgb.2 as f64 / 255.0, 1.0)
}

/// Attribute keys as `NSString`s (stable AppKit constants).
pub mod keys {
    pub const FONT: &str = "NSFont";
    pub const COLOR: &str = "NSColor";
    pub const STRIKE: &str = "NSStrikethrough";
    pub const UNDERLINE: &str = "NSUnderline";
    pub const PARAGRAPH: &str = "NSParagraphStyle";
}

/// Builds an attributed string piece by piece.
pub struct Attr(Retained<NSMutableAttributedString>);

impl Attr {
    pub fn new() -> Self {
        Attr(NSMutableAttributedString::new())
    }

    pub fn push(&mut self, text: &str, attrs: &[(&str, &AnyObject)]) -> &mut Self {
        let keys: Vec<Retained<NSString>> = attrs.iter().map(|(k, _)| ns(k)).collect();
        let key_refs: Vec<&NSString> = keys.iter().map(|k| &**k).collect();
        let values: Vec<&AnyObject> = attrs.iter().map(|(_, v)| *v).collect();
        let dict = NSDictionary::from_slices(&key_refs, &values);
        let piece = unsafe {
            NSAttributedString::initWithString_attributes(NSAttributedString::alloc(), &ns(text), Some(&dict))
        };
        self.0.appendAttributedString(&piece);
        self
    }

    pub fn append(&mut self, piece: &NSAttributedString) -> &mut Self {
        self.0.appendAttributedString(piece);
        self
    }

    /// Applies an attribute to the whole string built so far.
    pub fn apply_all(&mut self, key: &str, value: &AnyObject) {
        let range = NSRange::new(0, self.0.length());
        unsafe { self.0.addAttribute_value_range(&ns(key), value, range) };
    }

    pub fn build(self) -> Retained<NSAttributedString> {
        Retained::into_super(self.0)
    }
}

/// An attributes dictionary for string drawing.
pub fn attrs(pairs: &[(&str, &AnyObject)]) -> Retained<objc2_foundation::NSDictionary<NSString, AnyObject>> {
    let keys: Vec<Retained<NSString>> = pairs.iter().map(|(k, _)| ns(k)).collect();
    let key_refs: Vec<&NSString> = keys.iter().map(|k| &**k).collect();
    let values: Vec<&AnyObject> = pairs.iter().map(|(_, v)| *v).collect();
    objc2_foundation::NSDictionary::from_slices(&key_refs, &values)
}

pub fn number(v: i64) -> Retained<objc2_foundation::NSNumber> {
    objc2_foundation::NSNumber::new_i64(v)
}

/// Path of a bundled resource (`MeetingBar.app/Contents/Resources/<name>`),
/// falling back to the source tree when running unbundled via `cargo run`.
pub fn resource_path(name: &str) -> Option<std::path::PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let bundled = exe.parent()?.parent()?.join("Resources").join(name);
    if bundled.exists() {
        return Some(bundled);
    }
    let dev = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("assets").join(name);
    dev.exists().then_some(dev)
}

/// A bundled icon by base name (`icons/<name>.svg|png`), sized to `size` points.
pub fn icon(name: &str, size: f64) -> Option<Retained<NSImage>> {
    let path = resource_path(&format!("icons/{name}.svg")).or_else(|| resource_path(&format!("icons/{name}.png")))?;
    let image = NSImage::initWithContentsOfFile(NSImage::alloc(), &ns(path.to_str()?))?;
    image.setSize(objc2_foundation::NSSize::new(size, size));
    Some(image)
}

pub fn symbol(name: &str, size: f64) -> Option<Retained<NSImage>> {
    let image = NSImage::imageWithSystemSymbolName_accessibilityDescription(&ns(name), None)?;
    image.setSize(objc2_foundation::NSSize::new(size, size));
    Some(image)
}

pub fn url(s: &str) -> Option<Retained<NSURL>> {
    NSURL::URLWithString(&ns(s))
}

/// Opens a URL with the default handler; `false` if nothing could open it.
pub fn open_url(s: &str) -> bool {
    url(s).is_some_and(|u| NSWorkspace::sharedWorkspace().openURL(&u))
}

pub fn copy_to_clipboard(text: &str) {
    let pb = objc2_app_kit::NSPasteboard::generalPasteboard();
    pb.clearContents();
    unsafe { pb.setString_forType(&ns(text), objc2_app_kit::NSPasteboardTypeString) };
}

pub fn clipboard_text() -> Option<String> {
    let pb = objc2_app_kit::NSPasteboard::generalPasteboard();
    unsafe { pb.stringForType(objc2_app_kit::NSPasteboardTypeString) }.map(|s| s.to_string())
}

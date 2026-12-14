//! Renders a [`StatusBarPresentation`] into the `NSStatusItem` button.
//!
//! The menu is attached to the status item permanently (not swapped in on
//! click) so an accessibility "press" — which Raycast's script commands use —
//! opens it like a mouse click does.

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Bool, ProtocolObject};
use objc2::{MainThreadMarker, Message};
use objc2_app_kit::{
    NSAccessibility, NSBezierPath, NSCellImagePosition, NSColor, NSCompositingOperation, NSEvent, NSFont,
    NSFontWeightBold, NSFontWeightMedium, NSFontWeightSemibold, NSGraphicsContext, NSImage, NSMenu, NSMenuDelegate,
    NSRectFillUsingOperation, NSStatusBar, NSStatusItem, NSStringDrawing, NSVariableStatusItemLength,
};
use objc2_foundation::{NSDictionary, NSPoint, NSRect, NSSize, NSString};

use meetingbar_core::activity::{Activity, CallKind};
use meetingbar_core::menu_model::RECORDING_RED;
use meetingbar_core::presentation::{StatusBarIcon, StatusBarPresentation, TitleLayout, TitleMode, TitleStyle};

use crate::util::{self, keys, ns, Attr};

const ICON_SIZE: f64 = 16.0;

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGEventSourceSecondsSinceLastEventType(state: i32, event_type: u32) -> f64;
}
/// `kCGEventSourceStateHIDSystemState`, `kCGEventLeftMouseDown`.
const HID_SYSTEM_STATE: i32 = 1;
const LEFT_MOUSE_DOWN: u32 = 1;

pub struct StatusBar {
    item: Retained<NSStatusItem>,
    pub menu: Retained<NSMenu>,
    last: Option<(StatusBarPresentation, bool)>,
    /// Width of the "↳" click area at the button's right edge (0 = none).
    arrow_width: f64,
}

impl StatusBar {
    pub fn new(mtm: MainThreadMarker, delegate: &ProtocolObject<dyn NSMenuDelegate>) -> Self {
        let item = NSStatusBar::systemStatusBar().statusItemWithLength(NSVariableStatusItemLength);
        item.setAutosaveName(Some(&ns("MeetingBar")));
        let menu = NSMenu::new(mtm);
        menu.setAutoenablesItems(false);
        menu.setDelegate(Some(delegate));
        item.setMenu(Some(&menu));
        StatusBar { item, menu, last: None, arrow_width: 0.0 }
    }

    pub fn button(&self) -> Option<Retained<objc2_app_kit::NSStatusBarButton>> {
        self.item.button(MainThreadMarker::new()?)
    }

    /// Whether the click that is opening the menu landed on the "↳": the
    /// pointer is over it and the mouse was pressed within the last 1.5 s.
    /// (Status-item clicks do not reach the app as events on current macOS,
    /// so the system's own "time since last mouse-down" stands in.) An
    /// accessibility press (Raycast) has no such click: the full menu.
    pub fn clicked_then_arrow(&self, mtm: MainThreadMarker) -> bool {
        if self.arrow_width <= 0.0 {
            return false;
        }
        let Some(button) = self.item.button(mtm) else { return false };
        let Some(window) = button.window() else { return false };
        let pointer = button.convertPoint_fromView(window.convertPointFromScreen(NSEvent::mouseLocation()), None);
        let bounds = button.bounds();
        let over_arrow = pointer.x >= bounds.size.width - self.arrow_width
            && pointer.x <= bounds.size.width
            && pointer.y >= 0.0
            && pointer.y <= bounds.size.height;
        let just_clicked = unsafe { CGEventSourceSecondsSinceLastEventType(HID_SYSTEM_STATE, LEFT_MOUSE_DOWN) } < 1.5;
        over_arrow && just_clicked
    }

    /// Redraws the button; a no-op when nothing changed. `meeting_on`: the
    /// shown event is on now (Granola recording then shows a calendar).
    pub fn render(&mut self, p: &StatusBarPresentation, meeting_on: bool, mtm: MainThreadMarker) {
        let key = (p.clone(), meeting_on);
        if self.last.as_ref() == Some(&key) {
            return;
        }
        self.last = Some(key);
        let Some(button) = self.item.button(mtm) else { return };

        let icon = activity_glyph(&p.activity, meeting_on).or_else(|| icon_image(&p.icon));
        let showing_event = p.mode == TitleMode::NextEvent;
        button.setAttributedTitle(&Attr::new().build());
        button.setToolTip(p.tooltip.as_deref().map(ns).as_deref());
        self.arrow_width = 0.0;

        if showing_event && p.layout == TitleLayout::Stacked && !(p.title.is_empty() && p.time.is_empty()) {
            let lines = [
                (p.title.clone(), NSFont::systemFontOfSize_weight(10.0, unsafe { NSFontWeightMedium })),
                (p.time.clone(), NSFont::systemFontOfSize_weight(9.0, unsafe { NSFontWeightMedium })),
            ];
            let (image, arrow_width) = title_image(icon.as_deref(), &lines, p.title_style, p.then_arrow.then_some(11.0));
            self.arrow_width = arrow_width;
            button.setImage(Some(&image));
            button.setImagePosition(NSCellImagePosition::ImageOnly);
        } else if showing_event && p.then_arrow && matches!(p.layout, TitleLayout::Inline { .. }) {
            // Inline with the arrow: one image too, so the arrow is the
            // bold symbol and is tinted like the rest of the menu bar.
            let text = match p.layout {
                TitleLayout::Inline { show_time: true } => format!("{} {}", p.title, p.time),
                _ => p.title.clone(),
            };
            let lines = [(text, NSFont::systemFontOfSize(13.0))];
            let (image, arrow_width) = title_image(icon.as_deref(), &lines, p.title_style, Some(12.5));
            self.arrow_width = arrow_width;
            button.setImage(Some(&image));
            button.setImagePosition(NSCellImagePosition::ImageOnly);
        } else {
            // Never leave the item blank: fall back to the app icon.
            let has_title = showing_event && p.layout != TitleLayout::None;
            let icon = icon.or_else(|| (!has_title).then(|| icon_image(&StatusBarIcon::AppIcon)).flatten());
            button.setImage(icon.as_deref());
            button.setImagePosition(if icon.is_some() { NSCellImagePosition::ImageLeft } else { NSCellImagePosition::NoImage });
            if has_title {
                let text = match p.layout {
                    TitleLayout::Inline { show_time: true } => format!("{} {}", p.title, p.time),
                    _ => p.title.clone(),
                };
                let font = NSFont::systemFontOfSize(13.0);
                let mut attr = Attr::new();
                let mut attrs: Vec<(&str, &AnyObject)> = vec![(keys::FONT, &font)];
                let underline = util::number(1);
                let grey = NSColor::disabledControlTextColor();
                match p.title_style {
                    TitleStyle::Underlined => attrs.push((keys::UNDERLINE, &underline)),
                    TitleStyle::Inactive => attrs.push((keys::COLOR, &grey)),
                    TitleStyle::Normal => {}
                }
                let text = if icon.is_some() { format!(" {text}") } else { text };
                attr.push(&text, &attrs);
                button.setAttributedTitle(&attr.build());
            }
        }

        let mut label = match p.mode {
            TitleMode::NextEvent => format!("{} {}", p.tooltip.as_deref().unwrap_or(&p.title), p.time),
            TitleMode::NoUpcoming => "No upcoming meetings".into(),
            TitleMode::Attention => "MeetingBar needs attention".into(),
            TitleMode::Idle => "MeetingBar".into(),
            TitleMode::AfterThreshold => "No meetings soon".into(),
        };
        label = label.trim().to_string();
        if let Some(call) = p.activity.call {
            label.push_str(match call.kind {
                CallKind::Audio => ", on a call",
                CallKind::Video { camera_on: true } => ", on a video call",
                CallKind::Video { camera_on: false } => ", on a video call, camera off",
            });
            if call.muted == Some(true) {
                label.push_str(", muted");
            }
        }
        if p.activity.recording {
            label.push_str(", Granola recording");
        }
        if p.then_arrow {
            label.push_str(", another meeting right after");
        }
        button.setAccessibilityLabel(Some(&ns(&label)));
    }
}

fn icon_image(icon: &StatusBarIcon) -> Option<Retained<NSImage>> {
    let template = |image: Retained<NSImage>| {
        image.setTemplate(true);
        image
    };
    match icon {
        StatusBarIcon::AppIcon => util::icon("AppIcon", ICON_SIZE),
        StatusBarIcon::Calendar => util::icon("iconCalendar", ICON_SIZE).map(template),
        StatusBarIcon::AllClear => symbol("checkmark.circle.fill", 13.5, unsafe { NSFontWeightMedium }).map(template),
        StatusBarIcon::Warning => util::symbol("calendar.badge.exclamationmark", ICON_SIZE).map(template),
        StatusBarIcon::MeetingService(service) => {
            util::icon(service.map_or("no_online_session", |s| s.icon_asset()), ICON_SIZE)
        }
        StatusBarIcon::None => None,
    }
}

/// An SF Symbol at a point size and weight.
fn symbol(name: &str, point_size: f64, weight: f64) -> Option<Retained<NSImage>> {
    let image = NSImage::imageWithSystemSymbolName_accessibilityDescription(&ns(name), None)?;
    let config = objc2_app_kit::NSImageSymbolConfiguration::configurationWithPointSize_weight(point_size, weight);
    image.imageWithSymbolConfiguration(&config)
}

fn set_operation(operation: NSCompositingOperation) {
    if let Some(context) = NSGraphicsContext::currentContext() {
        context.setCompositingOperation(operation);
    }
}

fn draw(image: &NSImage, at: NSPoint, operation: NSCompositingOperation) {
    image.drawAtPoint_fromRect_operation_fraction(at, NSRect::ZERO, operation, 1.0);
}

/// Recolours everything drawn so far in the label colour (for images that
/// cannot be templates because they also hold the red dot).
fn tint_label(rect: NSRect) {
    NSColor::labelColor().set();
    NSRectFillUsingOperation(rect, NSCompositingOperation::SourceAtop);
}

/// The red "Granola is recording" dot, centred at `center`, with a halo.
fn recording_dot(center: NSPoint) {
    const R: f64 = 3.0 * GLYPH_SCALE;
    let oval = |r: f64| NSBezierPath::bezierPathWithOvalInRect(NSRect::new(NSPoint::new(center.x - r, center.y - r), NSSize::new(2.0 * r, 2.0 * r)));
    set_operation(NSCompositingOperation::DestinationOut);
    NSColor::blackColor().setFill();
    oval(R + 1.3 * GLYPH_SCALE).fill();
    set_operation(NSCompositingOperation::SourceOver);
    util::color(RECORDING_RED).setFill();
    oval(R).fill();
}

/// How much larger than the approved mockup the call glyph is drawn: the
/// mockup's sizes read too small in the real menu bar.
const GLYPH_SCALE: f64 = 1.25;

/// The call capsule (camera or phone, and the mic, cut out of a filled pill), with the calendar behind it for a scheduled
/// meeting and the red dot while Granola records; or, recording without a
/// call, a calendar (meeting on now) or waveform with the dot.
fn activity_glyph(activity: &Activity, meeting_on: bool) -> Option<Retained<NSImage>> {
    let recording = activity.recording;
    let (bold, semibold, medium) = unsafe { (NSFontWeightBold, NSFontWeightSemibold, NSFontWeightMedium) };
    const K: f64 = GLYPH_SCALE;
    let height = (18.0 * K).min(NSStatusBar::systemStatusBar().thickness()).floor();

    let Some(call) = activity.call else {
        if !recording {
            return None;
        }
        let base = symbol(if meeting_on { "calendar" } else { "waveform" }, 14.0, medium)?;
        let size = NSSize::new(base.size().width + 4.0 * K, height);
        let handler = RcBlock::new(move |rect: NSRect| -> Bool {
            draw(&base, NSPoint::new(0.0, (height - base.size().height) / 2.0 - 1.0), NSCompositingOperation::SourceOver);
            tint_label(rect);
            recording_dot(NSPoint::new(rect.size.width - 3.0 * K, height - 3.5 * K));
            Bool::YES
        });
        return Some(NSImage::imageWithSize_flipped_drawingHandler(size, false, &handler));
    };

    let call_symbol = match call.kind {
        CallKind::Audio => "phone.fill",
        CallKind::Video { camera_on: true } => "video.fill",
        CallKind::Video { camera_on: false } => "video.slash.fill",
    };
    let front = symbol(call_symbol, 8.0 * K, bold)?;
    // As in the approved design, the mic is always there; it is struck
    // through when the call reports you muted (only Meet does).
    let mic = symbol(if call.muted == Some(true) { "mic.slash.fill" } else { "mic.fill" }, 7.5 * K, bold);
    let calendar = if call.scheduled { symbol("calendar", 11.5 * K, semibold) } else { None };

    const CAP_HEIGHT: f64 = 11.5 * K;
    const PAD: f64 = 3.0 * K;
    const HALO: f64 = 1.4 * K;
    let cap_width = PAD + front.size().width + mic.as_ref().map_or(0.0, |m| 2.0 * K + m.size().width) + PAD;
    let dot_room = if recording { 3.0 * K } else { 0.0 };
    let width = if calendar.is_some() { cap_width + 9.0 * K } else { cap_width + 2.0 } + dot_room;

    let handler = RcBlock::new(move |rect: NSRect| -> Bool {
        if let Some(calendar) = &calendar {
            draw(calendar, NSPoint::new(0.0, height - calendar.size().height), NSCompositingOperation::SourceOver);
        }
        let y = if calendar.is_some() { 0.0 } else { (height - CAP_HEIGHT) / 2.0 };
        let cap = NSRect::new(NSPoint::new(rect.size.width - dot_room - cap_width - 1.0, y), NSSize::new(cap_width, CAP_HEIGHT));
        let radius = CAP_HEIGHT / 2.0;
        let halo = NSRect::new(
            NSPoint::new(cap.origin.x - HALO, cap.origin.y - HALO),
            NSSize::new(cap.size.width + 2.0 * HALO, cap.size.height + 2.0 * HALO),
        );
        set_operation(NSCompositingOperation::DestinationOut);
        NSColor::blackColor().setFill();
        NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(halo, radius + HALO, radius + HALO).fill();
        set_operation(NSCompositingOperation::SourceOver);
        NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(cap, radius, radius).fill();
        let mid_y = cap.origin.y + CAP_HEIGHT / 2.0;
        draw(&front, NSPoint::new(cap.origin.x + PAD, mid_y - front.size().height / 2.0), NSCompositingOperation::DestinationOut);
        if let Some(mic) = &mic {
            let x = cap.origin.x + cap.size.width - PAD - mic.size().width;
            draw(mic, NSPoint::new(x, mid_y - mic.size().height / 2.0), NSCompositingOperation::DestinationOut);
        }
        if recording {
            tint_label(rect);
            recording_dot(NSPoint::new(cap.origin.x + cap.size.width - 1.0, cap.origin.y + CAP_HEIGHT));
        }
        Bool::YES
    });
    let image = NSImage::imageWithSize_flipped_drawingHandler(NSSize::new(width, height), false, &handler);
    image.setTemplate(!recording);
    Some(image)
}

fn text_attrs(font: &NSFont, underlined: bool, color: Option<&NSColor>) -> Retained<NSDictionary<NSString, AnyObject>> {
    let underline = util::number(1);
    let mut pairs: Vec<(&str, &AnyObject)> = vec![(keys::FONT, font)];
    if underlined {
        pairs.push((keys::UNDERLINE, &underline));
    }
    if let Some(color) = color {
        pairs.push((keys::COLOR, color));
    }
    util::attrs(&pairs)
}

/// The "then" arrow (↳) after the title, as the bold SF Symbol.
const THEN_ARROW_SYMBOL: &str = "arrow.turn.down.right";

/// Icon, centred lines of text (stacked: title over time) and the optional
/// "then" arrow at `arrow_points`, drawn into one image; also returns the
/// arrow's click width. Template (tinted by the system) unless the icon has
/// colour (a service icon, the red recording dot).
fn title_image(
    icon: Option<&NSImage>,
    lines: &[(String, Retained<NSFont>)],
    style: TitleStyle,
    arrow_points: Option<f64>,
) -> (Retained<NSImage>, f64) {
    let underlined = style == TitleStyle::Underlined;
    let texts: Vec<(Retained<NSString>, Retained<NSFont>, NSSize, bool)> = lines
        .iter()
        .enumerate()
        .filter(|(_, (text, _))| !text.is_empty())
        .map(|(i, (text, font))| {
            let underline = underlined && i == 0;
            let text = ns(text);
            let size = unsafe { text.sizeWithAttributes(Some(&text_attrs(font, underline, None))) };
            (text, font.clone(), size, underline)
        })
        .collect();

    let icon_size = icon.map(|i| i.size());
    let icon_width = icon_size.map_or(0.0, |s| s.width + 4.0);
    let text_width = texts.iter().map(|t| t.2.width).fold(0.0, f64::max).ceil();
    let arrow = arrow_points.and_then(|points| symbol(THEN_ARROW_SYMBOL, points, unsafe { NSFontWeightBold }));
    let arrow_size = arrow.as_ref().map(|a| a.size());
    const ARROW_GAP: f64 = 6.0;
    let arrow_width = arrow_size.map_or(0.0, |s| ARROW_GAP + s.width.ceil() + 1.0);
    let height = NSStatusBar::systemStatusBar().thickness();
    let size = NSSize::new(icon_width + text_width + arrow_width, height);
    let colored_icon = icon.is_some_and(|i| !i.isTemplate());
    let icon = icon.map(|i| i.retain());
    let alpha = if style == TitleStyle::Inactive { 0.5 } else { 1.0 };

    let handler = RcBlock::new(move |rect: NSRect| -> Bool {
        if let (Some(icon), Some(icon_size)) = (&icon, icon_size) {
            let y = (rect.size.height - icon_size.height) / 2.0;
            icon.drawInRect(NSRect::new(NSPoint::new(0.0, y), icon_size));
        }
        let text_color = if colored_icon { NSColor::labelColor() } else { NSColor::blackColor() };
        let text_color = text_color.colorWithAlphaComponent(alpha);
        // Flipped = false: y grows upwards, so draw from the top line down.
        let gap = -2.0;
        let lines_height: f64 = texts.iter().map(|t| t.2.height).sum();
        let block_height = lines_height + gap * texts.len().saturating_sub(1) as f64;
        let mut top = (rect.size.height + block_height) / 2.0;
        for (text, font, size, underline) in &texts {
            let x = icon_width + (text_width - size.width) / 2.0;
            top -= size.height;
            unsafe { text.drawAtPoint_withAttributes(NSPoint::new(x, top), Some(&text_attrs(font, *underline, Some(&text_color)))) };
            top -= gap;
        }
        if let (Some(arrow), Some(arrow_size)) = (&arrow, arrow_size) {
            let origin = NSPoint::new(icon_width + text_width + ARROW_GAP, ((rect.size.height - arrow_size.height) / 2.0).round());
            let at = NSRect::new(origin, arrow_size);
            arrow.drawInRect_fromRect_operation_fraction(at, NSRect::ZERO, NSCompositingOperation::SourceOver, alpha);
            if colored_icon {
                tint_label(at);
            }
        }
        Bool::YES
    });
    let image = NSImage::imageWithSize_flipped_drawingHandler(size, false, &handler);
    image.setTemplate(!colored_icon);
    // The click area reaches a little left of the arrow, into the gap.
    (image, if arrow_size.is_some() { arrow_width + 4.0 } else { 0.0 })
}

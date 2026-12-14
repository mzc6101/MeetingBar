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
    NSAccessibility, NSBezierPath, NSCellImagePosition, NSColor, NSFont, NSFontWeightMedium, NSImage,
    NSMenu, NSMenuDelegate, NSStatusBar, NSStatusItem, NSStringDrawing, NSVariableStatusItemLength,
};
use objc2_foundation::{NSDictionary, NSPoint, NSRect, NSSize, NSString};

use meetingbar_core::presentation::{StatusBarIcon, StatusBarPresentation, TitleLayout, TitleMode, TitleStyle};

use crate::util::{self, keys, ns, Attr};

const ICON_SIZE: f64 = 16.0;

pub struct StatusBar {
    item: Retained<NSStatusItem>,
    pub menu: Retained<NSMenu>,
    last: Option<StatusBarPresentation>,
}

impl StatusBar {
    pub fn new(mtm: MainThreadMarker, delegate: &ProtocolObject<dyn NSMenuDelegate>) -> Self {
        let item = NSStatusBar::systemStatusBar().statusItemWithLength(NSVariableStatusItemLength);
        item.setAutosaveName(Some(&ns("MeetingBar")));
        let menu = NSMenu::new(mtm);
        menu.setAutoenablesItems(false);
        menu.setDelegate(Some(delegate));
        item.setMenu(Some(&menu));
        StatusBar { item, menu, last: None }
    }

    pub fn button(&self) -> Option<Retained<objc2_app_kit::NSStatusBarButton>> {
        self.item.button(MainThreadMarker::new()?)
    }

    /// Redraws the button; a no-op when nothing changed.
    pub fn render(&mut self, p: &StatusBarPresentation, mtm: MainThreadMarker) {
        if self.last.as_ref() == Some(p) {
            return;
        }
        self.last = Some(p.clone());
        let Some(button) = self.item.button(mtm) else { return };

        let icon = icon_image(&p.icon);
        let showing_event = p.mode == TitleMode::NextEvent;
        button.setAttributedTitle(&Attr::new().build());
        button.setToolTip(p.tooltip.as_deref().map(ns).as_deref());

        if showing_event && p.layout == TitleLayout::Stacked && !(p.title.is_empty() && p.time.is_empty()) {
            let image = stacked_image(icon.as_deref(), &p.title, &p.time, p.title_style);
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

        let label = match p.mode {
            TitleMode::NextEvent => format!("{} {}", p.tooltip.as_deref().unwrap_or(&p.title), p.time),
            TitleMode::NoUpcoming => "No upcoming meetings".into(),
            TitleMode::Attention => "MeetingBar needs attention".into(),
            TitleMode::Idle => "MeetingBar".into(),
            TitleMode::AfterThreshold => "No meetings soon".into(),
        };
        button.setAccessibilityLabel(Some(&ns(label.trim())));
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
        StatusBarIcon::Dot => Some(dot_image()),
        StatusBarIcon::Warning => util::symbol("calendar.badge.exclamationmark", ICON_SIZE).map(template),
        StatusBarIcon::MeetingService(service) => {
            util::icon(service.map_or("no_online_session", |s| s.icon_asset()), ICON_SIZE)
        }
        StatusBarIcon::None => None,
    }
}

/// The "no upcoming events" marker: a small filled circle, tinted by the
/// menu bar like any template image.
fn dot_image() -> Retained<NSImage> {
    const DIAMETER: f64 = 6.0;
    let handler = RcBlock::new(|rect: NSRect| -> Bool {
        let origin = NSPoint::new(
            rect.origin.x + (rect.size.width - DIAMETER) / 2.0,
            rect.origin.y + (rect.size.height - DIAMETER) / 2.0,
        );
        NSColor::blackColor().setFill();
        NSBezierPath::bezierPathWithOvalInRect(NSRect::new(origin, NSSize::new(DIAMETER, DIAMETER))).fill();
        Bool::YES
    });
    let image = NSImage::imageWithSize_flipped_drawingHandler(NSSize::new(DIAMETER + 4.0, ICON_SIZE), false, &handler);
    image.setTemplate(true);
    image.setAccessibilityDescription(Some(&ns("No upcoming meetings")));
    image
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

/// Icon plus two centred lines (title over time), drawn into one image.
/// Template (tinted by the system) unless a colour service icon is shown.
fn stacked_image(icon: Option<&NSImage>, title: &str, time: &str, style: TitleStyle) -> Retained<NSImage> {
    let title_font = NSFont::systemFontOfSize_weight(10.0, unsafe { NSFontWeightMedium });
    let time_font = NSFont::systemFontOfSize_weight(9.0, unsafe { NSFontWeightMedium });
    let underlined = style == TitleStyle::Underlined;
    let title_attrs = text_attrs(&title_font, underlined, None);
    let time_attrs = text_attrs(&time_font, false, None);
    let (title_ns, time_ns) = (ns(title), ns(time));
    let title_size = unsafe { title_ns.sizeWithAttributes(Some(&title_attrs)) };
    let time_size = unsafe { time_ns.sizeWithAttributes(Some(&time_attrs)) };

    let icon_width = if icon.is_some() { ICON_SIZE + 4.0 } else { 0.0 };
    let text_width = title_size.width.max(time_size.width).ceil();
    let height = NSStatusBar::systemStatusBar().thickness();
    let size = NSSize::new(icon_width + text_width, height);
    let colored_icon = icon.is_some_and(|i| !i.isTemplate());
    let icon = icon.map(|i| i.retain());
    let alpha = if style == TitleStyle::Inactive { 0.5 } else { 1.0 };

    let handler = RcBlock::new(move |rect: NSRect| -> Bool {
        if let Some(icon) = &icon {
            let y = (rect.size.height - ICON_SIZE) / 2.0;
            icon.drawInRect(NSRect::new(NSPoint::new(0.0, y), NSSize::new(ICON_SIZE, ICON_SIZE)));
        }
        let text_color = if colored_icon { NSColor::labelColor() } else { NSColor::blackColor() };
        let text_color = text_color.colorWithAlphaComponent(alpha);
        let title_attrs = text_attrs(&title_font, underlined, Some(&text_color));
        let time_attrs = text_attrs(&time_font, false, Some(&text_color));
        // Flipped = false: y grows upwards, so the title goes on top.
        let gap = -2.0;
        let block_height = title_size.height + time_size.height + gap;
        let bottom = (rect.size.height - block_height) / 2.0;
        let center = |w: f64| icon_width + (text_width - w) / 2.0;
        unsafe {
            time_ns.drawAtPoint_withAttributes(NSPoint::new(center(time_size.width), bottom), Some(&time_attrs));
            title_ns.drawAtPoint_withAttributes(
                NSPoint::new(center(title_size.width), bottom + time_size.height + gap),
                Some(&title_attrs),
            );
        }
        Bool::YES
    });
    let image = NSImage::imageWithSize_flipped_drawingHandler(size, false, &handler);
    image.setTemplate(!colored_icon);
    image
}

//! Renders [`menu_model`] items into an `NSMenu`, 1:1.

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Bool};
use objc2::runtime::NSObjectProtocol;
use objc2::{msg_send, sel, AnyThread, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSBezierPath, NSColor, NSEventModifierFlags, NSFont, NSImage, NSImageView, NSMenu, NSMenuItem,
    NSAttributedStringAttachmentConveniences, NSMutableParagraphStyle, NSStringDrawing, NSTextAlignment, NSTextAttachment, NSTextField, NSTextTab, NSView,
};
use objc2_foundation::{NSArray, NSAttributedString, NSDictionary, NSPoint, NSRect, NSSize};

use meetingbar_core::menu_model::{DayTimeline, Icon, Key, MeetingSummary, MenuAction, MenuItem, Row, Style};

use crate::delegate::Delegate;
use crate::hotkeys;
use crate::util::{self, keys, ns, Attr};

const CONTENT_WIDTH: f64 = 320.0;
const ICON: f64 = 16.0;

/// Replaces the menu's items; returns the actions indexed by item tag.
pub fn render(menu: &NSMenu, items: &[MenuItem], target: &Delegate, mtm: MainThreadMarker) -> Vec<MenuAction> {
    let mut actions = Vec::new();
    menu.removeAllItems();
    fill(menu, items, target, &mut actions, mtm);
    actions
}

fn fill(menu: &NSMenu, items: &[MenuItem], target: &Delegate, actions: &mut Vec<MenuAction>, mtm: MainThreadMarker) {
    menu.setAutoenablesItems(false);
    for item in items {
        let ns_item = match item {
            MenuItem::Separator => NSMenuItem::separatorItem(mtm),
            MenuItem::Row(row) => row_item(row, target, actions, mtm),
            MenuItem::Text { text, heading } => text_item(text, *heading, mtm),
            MenuItem::Summary(summary) => summary_item(summary, target, actions, mtm),
            MenuItem::Timeline(timeline) => timeline_item(timeline, mtm),
        };
        menu.addItem(&ns_item);
    }
}

fn base_item(title: &str, mtm: MainThreadMarker) -> Retained<NSMenuItem> {
    unsafe { NSMenuItem::initWithTitle_action_keyEquivalent(NSMenuItem::alloc(mtm), &ns(title), None, &ns("")) }
}

fn attach_action(item: &NSMenuItem, action: &MenuAction, target: &Delegate, actions: &mut Vec<MenuAction>) {
    item.setTag(actions.len() as isize);
    actions.push(action.clone());
    unsafe {
        item.setTarget(Some(target as &AnyObject));
        item.setAction(Some(sel!(menuAction:)));
    }
}

fn row_item(row: &Row, target: &Delegate, actions: &mut Vec<MenuAction>, mtm: MainThreadMarker) -> Retained<NSMenuItem> {
    if row.style.section_header {
        return NSMenuItem::sectionHeaderWithTitle(&ns(&row.title), mtm);
    }
    let item = base_item(&row.plain_title(), mtm);
    if row.style != Style::default() || row.time.is_some() || row.running_marker {
        item.setAttributedTitle(Some(&row_title(row)));
    }
    if let Some(icon) = &row.icon {
        set_image(&item, &icon_image(icon, row.icon_dimmed));
    }
    item.setEnabled(row.enabled);
    if let Some(tooltip) = &row.tooltip {
        item.setToolTip(Some(&ns(tooltip)));
    }
    match row.key {
        Some(Key::Command(c)) => {
            item.setKeyEquivalent(&ns(&c.to_string()));
            item.setKeyEquivalentModifierMask(NSEventModifierFlags::Command);
        }
        Some(Key::Shortcut(shortcut)) => {
            if let Some((key, flags)) = hotkeys::menu_equivalent(shortcut) {
                item.setKeyEquivalent(&ns(&key));
                item.setKeyEquivalentModifierMask(flags);
            }
        }
        None => {}
    }
    if let Some(sub) = &row.submenu {
        let submenu = NSMenu::initWithTitle(NSMenu::alloc(mtm), &ns(&row.title));
        fill(&submenu, sub, target, actions, mtm);
        item.setSubmenu(Some(&submenu));
    }
    if let Some(action) = &row.action {
        attach_action(&item, action, target, actions);
    }
    item
}

/// Sets an item's image and keeps it visible: macOS 27 hides menu item images
/// unless asked (`preferredImageVisibility = .visible`), and these carry
/// meaning (calendar colour, meeting service).
fn set_image(item: &NSMenuItem, image: &NSImage) {
    item.setImage(Some(image));
    let visibility = sel!(setPreferredImageVisibility:);
    if item.respondsToSelector(visibility) {
        let visible: isize = 1; // NSMenuItemImageVisibilityVisible
        unsafe {
            let _: () = msg_send![item, setPreferredImageVisibility: visible];
        }
    }
}

fn menu_font() -> Retained<NSFont> {
    NSFont::menuFontOfSize(0.0)
}

fn row_title(row: &Row) -> Retained<NSAttributedString> {
    let s = row.style;
    let base = menu_font();
    let size = base.pointSize();
    let font = if s.secondary {
        NSFont::systemFontOfSize(size - 2.0)
    } else if s.bold {
        NSFont::boldSystemFontOfSize(size)
    } else {
        base
    };
    let color = if s.inactive {
        Some(NSColor::disabledControlTextColor())
    } else if s.secondary {
        Some(NSColor::secondaryLabelColor())
    } else {
        None
    };
    let strike = util::number(1);
    let underline = util::number(0x0100 | 0x01); // dotted single
    let mut attrs: Vec<(&str, &AnyObject)> = vec![(keys::FONT, &font)];
    if let Some(color) = &color {
        attrs.push((keys::COLOR, color));
    }
    if s.strikethrough {
        attrs.push((keys::STRIKE, &strike));
    }
    if s.underline {
        attrs.push((keys::UNDERLINE, &underline));
    }

    let mut out = Attr::new();
    if let Some(time) = &row.time {
        let secondary = NSColor::secondaryLabelColor();
        let mut time_attrs: Vec<(&str, &AnyObject)> = vec![(keys::FONT, &font)];
        if let Some(color) = &color {
            time_attrs.push((keys::COLOR, color));
        }
        out.push(&time.start, &time_attrs);
        if let Some(end) = &time.end {
            let mut end_attrs = time_attrs.clone();
            if color.is_none() {
                end_attrs.push((keys::COLOR, &secondary));
            }
            out.push(&format!("–{end}"), &end_attrs);
        }
        out.push("\t", &time_attrs);
    }
    out.push(&row.title, &attrs);
    if row.running_marker {
        if let Some(running) = util::icon("running_icon", 12.0) {
            let attachment = NSTextAttachment::new();
            attachment.setImage(Some(&running));
            out.push("  ", &attrs);
            let piece = NSAttributedString::attributedStringWithAttachment(&attachment);
            out.append(&piece);
        }
    }
    if row.time.is_some() {
        let style = NSMutableParagraphStyle::new();
        let tab = unsafe {
            NSTextTab::initWithTextAlignment_location_options(
                NSTextTab::alloc(),
                NSTextAlignment::Left,
                time_column_width(&font),
                &NSDictionary::new(),
            )
        };
        style.setTabStops(Some(&NSArray::from_retained_slice(&[tab])));
        out.apply_all(keys::PARAGRAPH, &style);
    }
    out.build()
}

/// Width of the widest possible time column ("12:59 PM–12:59 PM") plus a gap.
fn time_column_width(font: &NSFont) -> f64 {
    let font_obj: &AnyObject = font;
    let attrs = NSDictionary::from_slices(&[&*ns(keys::FONT)], &[font_obj]);
    let size = unsafe { ns("12:59 PM–12:59 PM").sizeWithAttributes(Some(&attrs)) };
    (size.width + 12.0).ceil()
}

/// Draws an image lazily (re-evaluated per appearance), optionally template.
fn drawn_image(size: NSSize, template: bool, draw: impl Fn(NSRect) + 'static) -> Retained<NSImage> {
    let handler = RcBlock::new(move |rect: NSRect| -> Bool {
        draw(rect);
        Bool::YES
    });
    let image = NSImage::imageWithSize_flipped_drawingHandler(size, false, &handler);
    image.setTemplate(template);
    image
}

fn circle(center: NSPoint, diameter: f64, color: &NSColor) {
    color.setFill();
    let rect = NSRect::new(NSPoint::new(center.x - diameter / 2.0, center.y - diameter / 2.0), NSSize::new(diameter, diameter));
    NSBezierPath::bezierPathWithOvalInRect(rect).fill();
}

fn icon_image(icon: &Icon, dimmed: bool) -> Retained<NSImage> {
    let alpha = if dimmed { 0.4 } else { 1.0 };
    match *icon {
        Icon::Dot(rgb) => drawn_image(NSSize::new(ICON, ICON), false, move |rect| {
            let c = util::color(rgb).colorWithAlphaComponent(alpha);
            circle(NSPoint::new(rect.size.width / 2.0, rect.size.height / 2.0), 9.0, &c);
        }),
        Icon::Service { service, badge } => {
            let base = util::icon(service.map_or("no_online_session", |s| s.icon_asset()), ICON);
            drawn_image(NSSize::new(ICON, ICON), false, move |rect| {
                if let Some(base) = &base {
                    base.drawInRect_fromRect_operation_fraction(
                        rect,
                        NSRect::ZERO,
                        objc2_app_kit::NSCompositingOperation::SourceOver,
                        alpha,
                    );
                }
                if let Some(rgb) = badge {
                    let c = util::color(rgb).colorWithAlphaComponent(alpha);
                    circle(NSPoint::new(rect.size.width - 3.0, 3.0), 6.0, &c);
                }
            })
        }
    }
}

/// A non-interactive item hosting a wrapping label.
fn text_item(text: &str, heading: bool, mtm: MainThreadMarker) -> Retained<NSMenuItem> {
    let label = NSTextField::wrappingLabelWithString(&ns(text), mtm);
    let font = if heading { NSFont::boldSystemFontOfSize(13.0) } else { NSFont::systemFontOfSize(12.0) };
    label.setFont(Some(&font));
    label.setSelectable(true);
    label.setPreferredMaxLayoutWidth(CONTENT_WIDTH);
    let size = label.fittingSize();
    let height = size.height.min(400.0);
    label.setFrame(NSRect::new(NSPoint::new(14.0, 3.0), NSSize::new(CONTENT_WIDTH, height)));
    let container = NSView::initWithFrame(NSView::alloc(mtm), NSRect::new(NSPoint::ZERO, NSSize::new(CONTENT_WIDTH + 28.0, height + 6.0)));
    container.addSubview(&label);
    let item = base_item(text, mtm);
    item.setView(Some(&container));
    item
}

/// The current/next meeting card: a three-line item that joins when chosen.
fn summary_item(s: &MeetingSummary, target: &Delegate, actions: &mut Vec<MenuAction>, mtm: MainThreadMarker) -> Retained<NSMenuItem> {
    let size = menu_font().pointSize();
    let small = NSFont::systemFontOfSize(size - 2.0);
    let bold = NSFont::boldSystemFontOfSize(size);
    let secondary = NSColor::secondaryLabelColor();
    let mut title = Attr::new();
    title.push(&s.section_title_text(), &[(keys::FONT, &small), (keys::COLOR, &secondary)]);
    title.push(&format!("\n{}", s.event_title), &[(keys::FONT, &bold)]);
    let metadata = s.metadata_text();
    if !metadata.is_empty() {
        title.push(&format!("\n{metadata}"), &[(keys::FONT, &small), (keys::COLOR, &secondary)]);
    }
    if s.join.is_some() {
        let accent = NSColor::controlAccentColor();
        title.push("\nJoin", &[(keys::FONT, &NSFont::boldSystemFontOfSize(size - 1.0)), (keys::COLOR, &accent)]);
    }
    let item = base_item(&format!("{}: {}", s.section_title, s.event_title), mtm);
    item.setAttributedTitle(Some(&title.build()));
    set_image(&item, &icon_image(&Icon::Service { service: s.service, badge: None }, false));
    match &s.join {
        Some(action) => attach_action(&item, action, target, actions),
        None => item.setEnabled(false),
    }
    item
}

/// The day strip: event bars per row, hour ticks and a "now" line.
fn timeline_item(t: &DayTimeline, mtm: MainThreadMarker) -> Retained<NSMenuItem> {
    const ROW_H: f64 = 12.0;
    const GAP: f64 = 3.0;
    const LABELS_H: f64 = 13.0;
    let rows = t.rows.max(1) as f64;
    let width = CONTENT_WIDTH;
    let height = rows * (ROW_H + GAP) + LABELS_H + 4.0;
    let t = t.clone();
    let image = drawn_image(NSSize::new(width, height), false, move |rect| {
        let w = rect.size.width;
        let top = rect.size.height - 2.0;
        let label_font = NSFont::monospacedDigitSystemFontOfSize_weight(9.0, 0.0);
        let label_color = NSColor::secondaryLabelColor();
        let tick_color = NSColor::separatorColor();
        let font_obj: &AnyObject = &label_font;
        let color_obj: &AnyObject = &label_color;
        let label_attrs = NSDictionary::from_slices(&[&*ns(keys::FONT), &*ns(keys::COLOR)], &[font_obj, color_obj]);
        for tick in &t.ticks {
            let x = (tick.position * w).round() + 0.5;
            tick_color.setFill();
            NSBezierPath::fillRect(NSRect::new(NSPoint::new(x, LABELS_H), NSSize::new(1.0, top - LABELS_H)));
            let label = ns(&tick.label);
            let size = unsafe { label.sizeWithAttributes(Some(&label_attrs)) };
            let lx = (x - size.width / 2.0).clamp(0.0, w - size.width);
            unsafe { label.drawAtPoint_withAttributes(NSPoint::new(lx, 0.0), Some(&label_attrs)) };
        }
        for seg in &t.segments {
            let x = seg.start * w;
            let sw = ((seg.end - seg.start) * w).max(3.0);
            let y = top - (seg.row as f64 + 1.0) * (ROW_H + GAP) + GAP;
            let color = util::color(seg.color).colorWithAlphaComponent(if seg.highlighted { 0.95 } else { 0.45 });
            color.setFill();
            NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(
                NSRect::new(NSPoint::new(x, y), NSSize::new(sw, ROW_H)),
                3.0,
                3.0,
            )
            .fill();
        }
        let x = t.now * w;
        NSColor::systemRedColor().setFill();
        NSBezierPath::fillRect(NSRect::new(NSPoint::new(x - 0.75, LABELS_H - 2.0), NSSize::new(1.5, top - LABELS_H + 2.0)));
        circle(NSPoint::new(x, top - 1.0), 5.0, &NSColor::systemRedColor());
    });
    let view = NSImageView::imageViewWithImage(&image, mtm);
    view.setFrame(NSRect::new(NSPoint::new(14.0, 2.0), NSSize::new(width, height)));
    let container = NSView::initWithFrame(NSView::alloc(mtm), NSRect::new(NSPoint::ZERO, NSSize::new(width + 28.0, height + 4.0)));
    container.addSubview(&view);
    let item = base_item("Timeline", mtm);
    item.setView(Some(&container));
    item
}

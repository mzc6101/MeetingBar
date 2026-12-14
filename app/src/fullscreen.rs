//! The fullscreen notification: a window over every space and app with the
//! event's title and time, and Join / Close buttons.

use chrono::Local;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{sel, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSApplication, NSBackingStoreType, NSBezelStyle, NSButton, NSColor, NSFont, NSScreen, NSStackView,
    NSStackViewDistribution, NSTextAlignment, NSTextField, NSUserInterfaceLayoutOrientation, NSVisualEffectBlendingMode,
    NSVisualEffectMaterial, NSVisualEffectState, NSVisualEffectView, NSWindow, NSWindowCollectionBehavior,
    NSWindowStyleMask,
};
use objc2_foundation::{NSPoint, NSRect, NSSize};

use meetingbar_core::model::Event;
use meetingbar_core::notify_plan::notification_title;
use meetingbar_core::settings::Settings;
use meetingbar_core::timefmt;

use crate::delegate::Delegate;
use crate::util::ns;

/// Button tags routed through `Delegate::buttonAction:`.
pub const TAG_JOIN: isize = 1000;
pub const TAG_CLOSE: isize = 1001;

pub struct Fullscreen {
    window: Retained<NSWindow>,
    pub event_id: String,
}

impl Fullscreen {
    pub fn show(event: &Event, settings: &Settings, target: &Delegate, mtm: MainThreadMarker) -> Fullscreen {
        let frame = NSScreen::mainScreen(mtm).map_or(NSRect::new(NSPoint::ZERO, NSSize::new(1440.0, 900.0)), |s| s.frame());
        let window = unsafe {
            NSWindow::initWithContentRect_styleMask_backing_defer(
                NSWindow::alloc(mtm),
                frame,
                NSWindowStyleMask::Borderless,
                NSBackingStoreType::Buffered,
                false,
            )
        };
        unsafe { window.setReleasedWhenClosed(false) };
        window.setLevel(1000); // above the menu bar and full-screen apps
        window.setCollectionBehavior(
            NSWindowCollectionBehavior::CanJoinAllSpaces | NSWindowCollectionBehavior::FullScreenAuxiliary,
        );
        window.setOpaque(false);
        window.setBackgroundColor(Some(&NSColor::clearColor()));

        let effect = NSVisualEffectView::initWithFrame(NSVisualEffectView::alloc(mtm), frame);
        effect.setMaterial(NSVisualEffectMaterial::FullScreenUI);
        effect.setBlendingMode(NSVisualEffectBlendingMode::BehindWindow);
        effect.setState(NSVisualEffectState::Active);

        let label = |text: &str, font: Retained<NSFont>, color: Retained<NSColor>| {
            let field = NSTextField::labelWithString(&ns(text), mtm);
            field.setFont(Some(&font));
            field.setTextColor(Some(&color));
            field.setAlignment(NSTextAlignment::Center);
            field
        };
        let title = label(notification_title(event, settings), NSFont::boldSystemFontOfSize(36.0), NSColor::labelColor());
        title.setMaximumNumberOfLines(3);
        title.setPreferredMaxLayoutWidth(frame.size.width * 0.7);
        let time = if event.is_all_day {
            "All day".to_string()
        } else {
            format!(
                "{} – {}",
                timefmt::clock(event.start, &Local, settings.time_format),
                timefmt::clock(event.end, &Local, settings.time_format)
            )
        };
        let subtitle = label(&time, NSFont::systemFontOfSize(20.0), NSColor::secondaryLabelColor());

        let button = |title: &str, tag: isize, key: &str| {
            let b = unsafe { NSButton::buttonWithTitle_target_action(&ns(title), Some(target as &AnyObject), Some(sel!(buttonAction:)), mtm) };
            b.setTag(tag);
            b.setBezelStyle(NSBezelStyle::Push);
            b.setKeyEquivalent(&ns(key));
            b.setFont(Some(&NSFont::systemFontOfSize(16.0)));
            b
        };
        let has_link = event.meeting_link.is_some() || event.url.is_some();
        let mut buttons = vec![button("Close", TAG_CLOSE, "\u{1b}")];
        if has_link {
            buttons.push(button("Join", TAG_JOIN, "\r"));
        }
        let button_views: Vec<Retained<objc2_app_kit::NSView>> = buttons.iter().map(|b| Retained::into_super(Retained::into_super(b.clone()))).collect();
        let row = NSStackView::stackViewWithViews(&objc2_foundation::NSArray::from_retained_slice(&button_views), mtm);
        row.setSpacing(16.0);
        row.setDistribution(NSStackViewDistribution::FillEqually);

        let views: Vec<Retained<objc2_app_kit::NSView>> = vec![
            Retained::into_super(Retained::into_super(title)),
            Retained::into_super(Retained::into_super(subtitle)),
            Retained::into_super(row),
        ];
        let stack = NSStackView::stackViewWithViews(&objc2_foundation::NSArray::from_retained_slice(&views), mtm);
        stack.setOrientation(NSUserInterfaceLayoutOrientation::Vertical);
        stack.setSpacing(24.0);
        let size = stack.fittingSize();
        stack.setFrame(NSRect::new(
            NSPoint::new((frame.size.width - size.width) / 2.0, (frame.size.height - size.height) / 2.0),
            size,
        ));
        effect.addSubview(&stack);
        window.setContentView(Some(&effect));
        NSApplication::sharedApplication(mtm).activate();
        window.makeKeyAndOrderFront(None);
        Fullscreen { window, event_id: event.id.clone() }
    }

    pub fn is_visible(&self) -> bool {
        self.window.isVisible()
    }

    pub fn close(&self) {
        self.window.close();
    }
}

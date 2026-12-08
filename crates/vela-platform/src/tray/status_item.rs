//! AppKit rendering for the native menu bar button.
use block2::RcBlock;
use objc2::{
    AnyThread as _, MainThreadMarker,
    rc::Retained,
    runtime::{AnyObject, Bool},
};
use objc2_app_kit::{
    NSAttributedStringNSStringDrawing, NSBezierPath, NSColor, NSCompositingOperation, NSFont,
    NSFontAttributeName, NSGraphicsContext, NSImage, NSStatusBarButton,
};
use objc2_foundation::{NSAttributedString, NSDictionary, NSPoint, NSRect, NSSize, NSString};
use tray_icon::TrayIcon;
use vela_domain::OutboundMode;

fn button(tray: &TrayIcon) -> Option<Retained<NSStatusBarButton>> {
    let main = MainThreadMarker::new()?;
    tray.ns_status_item()?.button(main)
}

fn rate_title(rates: Option<(&str, &str)>) -> String {
    rates.map_or_else(String::new, |(upload, download)| {
        format!("{upload}\n{download}")
    })
}

pub(super) fn set_rates(tray: &TrayIcon, rates: Option<(&str, &str)>) {
    let Some(button) = button(tray) else { return };
    let title = rate_title(rates);
    if *button.attributedTitle().string() == *NSString::from_str(&title) {
        return;
    }
    tray.set_title(Some(&title));
    if rates.is_some() {
        let font = NSFont::monospacedDigitSystemFontOfSize_weight(9.5, 0.);
        button.setAttributedTitle(&with_font(&title, &font));
    }
}

pub(super) fn shows_rates(tray: &TrayIcon, rates: Option<(&str, &str)>) -> bool {
    let expected = NSString::from_str(&rate_title(rates));
    button(tray).is_some_and(|button| *button.attributedTitle().string() == *expected)
}

pub(super) struct ModeBadge {
    base: Retained<NSImage>,
    displayed: Option<(OutboundMode, Retained<NSImage>)>,
}

impl ModeBadge {
    pub(super) fn new(tray: &TrayIcon) -> Option<Self> {
        Some(Self {
            base: button(tray)?.image()?,
            displayed: None,
        })
    }

    pub(super) fn update(&mut self, tray: &TrayIcon, mode: OutboundMode) {
        if self.shows(tray, mode) {
            return;
        }
        if let Some(button) = button(tray) {
            let image = badge_image(self.base.clone(), mode);
            button.setImage(Some(&image));
            self.displayed = Some((mode, image));
        }
    }

    pub(super) fn shows(&self, tray: &TrayIcon, mode: OutboundMode) -> bool {
        self.displayed.as_ref().is_some_and(|(shown, image)| {
            *shown == mode
                && button(tray)
                    .and_then(|button| button.image())
                    .is_some_and(|current| std::ptr::eq(&*current, &**image))
        })
    }
}

fn badge_image(base: Retained<NSImage>, mode: OutboundMode) -> Retained<NSImage> {
    let size = base.size();
    let tile = NSRect::new(NSPoint::new(size.width - 6., 0.), NSSize::new(9., 9.));
    let glyph = with_font(
        match mode {
            OutboundMode::Direct => "D",
            OutboundMode::Rule => "R",
            OutboundMode::Global => "G",
        },
        &NSFont::systemFontOfSize_weight(7., 0.23),
    );
    let handler = RcBlock::new(move |_: NSRect| {
        let Some(context) = NSGraphicsContext::currentContext() else {
            return Bool::NO;
        };
        base.drawInRect_fromRect_operation_fraction(
            NSRect::new(NSPoint::ZERO, size),
            NSRect::ZERO,
            NSCompositingOperation::SourceOver,
            1.,
        );
        context.saveGraphicsState();
        NSColor::blackColor().setFill();
        context.setCompositingOperation(NSCompositingOperation::DestinationOut);
        let margin = NSRect::new(NSPoint::new(tile.origin.x - 1., -1.), NSSize::new(11., 11.));
        NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(margin, 3., 3.).fill();
        context.setCompositingOperation(NSCompositingOperation::SourceOver);
        NSColor::colorWithWhite_alpha(0., 0.82).setFill();
        NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(tile, 2., 2.).fill();
        context.setCompositingOperation(NSCompositingOperation::DestinationOut);
        let text = glyph.size();
        glyph.drawAtPoint(NSPoint::new(
            tile.origin.x + (tile.size.width - text.width) * 0.5,
            tile.origin.y + (tile.size.height - text.height) * 0.5,
        ));
        context.restoreGraphicsState();
        Bool::YES
    });
    let image = NSImage::imageWithSize_flipped_drawingHandler(
        NSSize::new(size.width + 3., size.height),
        false,
        &handler,
    );
    image.setTemplate(true);
    image
}

fn with_font(text: &str, font: &NSFont) -> Retained<NSAttributedString> {
    let font: &AnyObject = font;
    // SAFETY: NSFontAttributeName accepts an NSFont and the dictionary retains it.
    unsafe {
        let attributes = NSDictionary::from_slices(&[NSFontAttributeName], &[font]);
        NSAttributedString::initWithString_attributes(
            NSAttributedString::alloc(),
            &NSString::from_str(text),
            Some(&attributes),
        )
    }
}

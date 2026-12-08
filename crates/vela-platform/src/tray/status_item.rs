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

fn opacity(proxy_active: bool) -> f64 {
    if proxy_active { 1. } else { 0.5 }
}

pub(super) fn set_proxy_active(tray: &TrayIcon, active: bool) {
    if let Some(button) = button(tray) {
        button.setAlphaValue(opacity(active));
    }
}

pub(super) fn shows_proxy_activity(tray: &TrayIcon, active: bool) -> bool {
    button(tray).is_some_and(|button| button.alphaValue() == opacity(active))
}

pub(super) struct Appearance {
    base: Retained<NSImage>,
    displayed: Option<RenderedStatus>,
}

struct RenderedStatus {
    mode: OutboundMode,
    rates: Option<(String, String)>,
    width: f64,
    image: Retained<NSImage>,
}

impl Appearance {
    pub(super) fn new(tray: &TrayIcon) -> Option<Self> {
        set_proxy_active(tray, false);
        Some(Self {
            base: button(tray)?.image()?,
            displayed: None,
        })
    }

    pub(super) fn update(
        &mut self,
        tray: &TrayIcon,
        mode: OutboundMode,
        rates: Option<(&str, &str)>,
    ) {
        if self.shows(tray, mode, rates) {
            return;
        }
        if let Some(button) = button(tray) {
            let (image, width) = status_image(self.base.clone(), mode, rates);
            let width_changed = self
                .displayed
                .as_ref()
                .is_none_or(|shown| (shown.width - width).abs() > f64::EPSILON);
            button.setImage(Some(&image));
            if width_changed {
                // Refresh the native hit area only when switching between icon-only and rates.
                tray.set_title(Some(""));
            }
            self.displayed = Some(RenderedStatus {
                mode,
                rates: rates.map(|(upload, download)| (upload.to_owned(), download.to_owned())),
                width,
                image,
            });
        }
    }

    pub(super) fn shows(
        &self,
        tray: &TrayIcon,
        mode: OutboundMode,
        rates: Option<(&str, &str)>,
    ) -> bool {
        self.displayed.as_ref().is_some_and(|shown| {
            shown.mode == mode
                && shown
                    .rates
                    .as_ref()
                    .map(|(upload, download)| (upload.as_str(), download.as_str()))
                    == rates
                && button(tray)
                    .and_then(|button| button.image())
                    .is_some_and(|current| std::ptr::eq(&*current, &*shown.image))
        })
    }
}

fn status_image(
    base: Retained<NSImage>,
    mode: OutboundMode,
    rates: Option<(&str, &str)>,
) -> (Retained<NSImage>, f64) {
    let base_size = base.size();
    let height = base_size.height + 4.;
    let logo_size = NSSize::new(base_size.width * 1.25, base_size.height * 1.25);
    let tile = NSRect::new(NSPoint::new(logo_size.width - 4.5, 1.), NSSize::new(9., 9.));
    let badge_end = tile.origin.x + tile.size.width;
    let rate_x = badge_end + 7.5;
    let lines = rates.map(|(upload, download)| {
        let font = NSFont::monospacedDigitSystemFontOfSize_weight(9., 0.15);
        // Reserve a fixed slot matching the widest rate string so menu bar width never jitters.
        let fixed_slot = with_font("888.8 MiB/s", &font).size().width.ceil();
        let rendered = [with_font(upload, &font), with_font(download, &font)];
        let slot = fixed_slot
            .max(rendered[0].size().width)
            .max(rendered[1].size().width)
            .ceil();
        (rendered, slot)
    });
    let rate_end = lines.as_ref().map_or(badge_end, |(_, slot)| rate_x + *slot);
    let width = rate_end + 1.;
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
            NSRect::new(NSPoint::new(0., 2.4), logo_size),
            NSRect::ZERO,
            NSCompositingOperation::SourceOver,
            1.,
        );
        context.saveGraphicsState();
        NSColor::blackColor().setFill();
        context.setCompositingOperation(NSCompositingOperation::DestinationOut);
        let margin = NSRect::new(NSPoint::new(tile.origin.x - 1., 0.), NSSize::new(11., 11.));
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
        if let Some((lines, _)) = &lines {
            for (line, y) in lines.iter().zip([height * 0.76, height * 0.24]) {
                let size = line.size();
                line.drawAtPoint(NSPoint::new(rate_end - size.width, y - size.height * 0.5));
            }
        }
        Bool::YES
    });
    let image =
        NSImage::imageWithSize_flipped_drawingHandler(NSSize::new(width, height), false, &handler);
    image.setTemplate(true);
    (image, width)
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

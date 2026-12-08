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
        button(tray)?;
        set_proxy_active(tray, false);
        Some(Self { displayed: None })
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
            let (image, width) = status_image(mode, rates);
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

fn fill_polygon(origin: NSPoint, size: NSSize, points: &[(f64, f64)]) {
    let path = NSBezierPath::bezierPath();
    if let Some(&(first_x, first_y)) = points.first() {
        path.moveToPoint(NSPoint::new(
            origin.x + first_x * size.width,
            origin.y + first_y * size.height,
        ));
        for &(x, y) in &points[1..] {
            path.lineToPoint(NSPoint::new(
                origin.x + x * size.width,
                origin.y + y * size.height,
            ));
        }
        path.closePath();
        path.fill();
    }
}

fn status_image(mode: OutboundMode, rates: Option<(&str, &str)>) -> (Retained<NSImage>, f64) {
    // Follow Apple macOS Menu Bar HIG: 22pt bar height with a ~16pt optical glyph
    // vertically centered on the same y≈3..19pt baseline as standard system/app icons.
    let height = 22.0;
    let logo_origin = NSPoint::new(0.5, 4.0);
    let logo_size = NSSize::new(19.0, 14.0);
    // Overlay a compact mode badge on the bottom-right corner aligned with the 3pt baseline.
    let tile = NSRect::new(
        NSPoint::new(logo_origin.x + logo_size.width - 7.5, 2.75),
        NSSize::new(8.5, 8.5),
    );
    let badge_end = (logo_origin.x + logo_size.width).max(tile.origin.x + tile.size.width);
    let rate_x = badge_end + 5.5;
    let lines = rates.map(|(upload, download)| {
        let font = NSFont::monospacedDigitSystemFontOfSize_weight(9.0, 0.15);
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
    let width = rate_end + 1.0;
    let glyph = with_font(
        match mode {
            OutboundMode::Direct => "D",
            OutboundMode::Rule => "R",
            OutboundMode::Global => "G",
        },
        &NSFont::systemFontOfSize_weight(6.75, 0.25),
    );
    let handler = RcBlock::new(move |_: NSRect| {
        let Some(context) = NSGraphicsContext::currentContext() else {
            return Bool::NO;
        };
        NSColor::blackColor().setFill();
        // Twin Vela sails rendered as crisp vector polygons for all Retina scale factors.
        fill_polygon(
            logo_origin,
            logo_size,
            &[(0.00, 1.00), (0.57, 0.62), (0.39, 0.00), (0.28, 0.00)],
        );
        fill_polygon(
            logo_origin,
            logo_size,
            &[(1.00, 1.00), (0.71, 0.00), (0.45, 0.00), (0.62, 0.60)],
        );
        context.saveGraphicsState();
        NSColor::blackColor().setFill();
        context.setCompositingOperation(NSCompositingOperation::DestinationOut);
        let halo = NSRect::new(
            NSPoint::new(tile.origin.x - 1.0, (tile.origin.y - 1.0).max(0.0)),
            NSSize::new(tile.size.width + 2.0, tile.size.height + 2.0),
        );
        NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(halo, 2.8, 2.8).fill();
        context.setCompositingOperation(NSCompositingOperation::SourceOver);
        NSColor::colorWithWhite_alpha(0., 0.86).setFill();
        NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(tile, 2.0, 2.0).fill();
        context.setCompositingOperation(NSCompositingOperation::DestinationOut);
        let text = glyph.size();
        glyph.drawAtPoint(NSPoint::new(
            tile.origin.x + (tile.size.width - text.width) * 0.5,
            tile.origin.y + (tile.size.height - text.height) * 0.5,
        ));
        context.restoreGraphicsState();
        if let Some((lines, _)) = &lines {
            for (line, y) in lines.iter().zip([height * 0.75, height * 0.25]) {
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

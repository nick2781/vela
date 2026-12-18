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
    update_ready: bool,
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
        update_ready: bool,
    ) {
        if self.shows(tray, mode, rates, update_ready) {
            return;
        }
        if let Some(button) = button(tray) {
            let (image, width) = status_image(mode, rates, update_ready);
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
                update_ready,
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
        update_ready: bool,
    ) -> bool {
        self.displayed.as_ref().is_some_and(|shown| {
            shown.mode == mode
                && shown.update_ready == update_ready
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

fn draw_signal_foil(origin: NSPoint, size: NSSize) {
    let pt = |x: f64, y: f64| NSPoint::new(origin.x + x * size.width, origin.y + y * size.height);

    // 1. Sleek outer sweeping hydrofoil keel (matches Vela Signal Foil app icon).
    let outer = NSBezierPath::bezierPath();
    outer.moveToPoint(pt(0.84, 0.96));
    outer.curveToPoint_controlPoint1_controlPoint2(pt(0.11, 0.30), pt(0.46, 0.86), pt(0.16, 0.58));
    outer.curveToPoint_controlPoint1_controlPoint2(pt(0.76, 0.05), pt(0.08, 0.12), pt(0.32, 0.05));
    outer.lineToPoint(pt(0.77, 0.11));
    outer.curveToPoint_controlPoint1_controlPoint2(pt(0.28, 0.31), pt(0.44, 0.13), pt(0.26, 0.19));
    outer.curveToPoint_controlPoint1_controlPoint2(pt(0.84, 0.96), pt(0.31, 0.52), pt(0.56, 0.78));
    outer.closePath();
    outer.fill();

    // 2. Crisp inner hydrofoil sail blade with optical separation gap.
    let inner = NSBezierPath::bezierPath();
    inner.moveToPoint(pt(0.82, 0.86));
    inner.curveToPoint_controlPoint1_controlPoint2(pt(0.38, 0.33), pt(0.58, 0.68), pt(0.39, 0.49));
    inner.curveToPoint_controlPoint1_controlPoint2(pt(0.66, 0.25), pt(0.46, 0.25), pt(0.58, 0.27));
    inner.curveToPoint_controlPoint1_controlPoint2(pt(0.82, 0.86), pt(0.64, 0.44), pt(0.71, 0.67));
    inner.closePath();
    inner.fill();
}

fn status_image(
    mode: OutboundMode,
    rates: Option<(&str, &str)>,
    update_ready: bool,
) -> (Retained<NSImage>, f64) {
    // Follow Apple macOS Menu Bar HIG: 22pt bar height with a ~16pt optical glyph
    // vertically centered on the same y≈3..19pt baseline as standard system/app icons.
    let height = 22.0;
    let logo_origin = NSPoint::new(0.5, 2.5);
    let logo_size = NSSize::new(16.5, 17.5);
    // Overlay a compact mode badge tucked under the lower-right keel curve.
    let tile = NSRect::new(
        NSPoint::new(logo_origin.x + logo_size.width - 4.2, 2.2),
        NSSize::new(8.2, 8.2),
    );
    let badge_end = (logo_origin.x + logo_size.width).max(tile.origin.x + tile.size.width);
    let rate_x = badge_end + 3.0;
    let lines = rates.map(|(upload, download)| {
        let font = NSFont::monospacedDigitSystemFontOfSize_weight(9.0, 0.15);
        // Reserve a fixed slot matching normal 3-digit rates ("999 MB/s" / "99.9 MB/s")
        // so menu bar width stays compact and jitter-free while rare 4-digit spikes still fit.
        let fixed_slot = with_font("999 MB/s", &font)
            .size()
            .width
            .max(with_font("99.9 MB/s", &font).size().width)
            .ceil();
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
        &NSFont::systemFontOfSize_weight(6.5, 0.25),
    );
    let handler = RcBlock::new(move |_: NSRect| {
        let Some(context) = NSGraphicsContext::currentContext() else {
            return Bool::NO;
        };
        NSColor::blackColor().setFill();
        // Sweeping hydrofoil sail rendered as crisp Retina Bézier paths.
        draw_signal_foil(logo_origin, logo_size);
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
        if update_ready {
            // Subtle upper-right update reminder dot on the menu bar icon.
            let dot_r = 2.3;
            let dot_cx = tile.origin.x + tile.size.width - 1.5;
            let dot_cy = height - 4.2;
            context.saveGraphicsState();
            NSColor::blackColor().setFill();
            context.setCompositingOperation(NSCompositingOperation::DestinationOut);
            let cutout = NSRect::new(
                NSPoint::new(dot_cx - dot_r - 1.0, dot_cy - dot_r - 1.0),
                NSSize::new((dot_r + 1.0) * 2.0, (dot_r + 1.0) * 2.0),
            );
            NSBezierPath::bezierPathWithOvalInRect(cutout).fill();
            context.setCompositingOperation(NSCompositingOperation::SourceOver);
            NSColor::blackColor().setFill();
            let dot = NSRect::new(
                NSPoint::new(dot_cx - dot_r, dot_cy - dot_r),
                NSSize::new(dot_r * 2.0, dot_r * 2.0),
            );
            NSBezierPath::bezierPathWithOvalInRect(dot).fill();
            context.restoreGraphicsState();
        }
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

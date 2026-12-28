//! The Updraft mark, traced from the supplied artwork.
use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::Bool;
use objc2::AnyThread;
use objc2_app_kit::*;
use objc2_foundation::*;

fn path(r: NSRect) -> Retained<NSBezierPath> {
    let k = r.size.width / 470.0;
    let p = |x: f64, y: f64| NSPoint::new(r.origin.x + (x - 533.0) * k, r.origin.y + (598.0 - y) * k);
    let b = NSBezierPath::bezierPath();
    b.moveToPoint(p(759.0, 348.0));
    b.curveToPoint_controlPoint1_controlPoint2(p(777.0, 348.0), p(764.0, 342.5), p(772.0, 342.5));
    b.lineToPoint(p(999.0, 583.0));
    b.curveToPoint_controlPoint1_controlPoint2(p(992.0, 593.5), p(1005.0, 591.0), p(999.0, 598.0));
    b.lineToPoint(p(856.0, 507.0));
    b.curveToPoint_controlPoint1_controlPoint2(p(768.0, 477.5), p(822.0, 485.0), p(797.0, 477.5));
    b.curveToPoint_controlPoint1_controlPoint2(p(680.0, 507.0), p(739.0, 477.5), p(714.0, 485.0));
    b.lineToPoint(p(544.0, 593.5));
    b.curveToPoint_controlPoint1_controlPoint2(p(537.0, 583.0), p(537.0, 598.0), p(531.0, 591.0));
    b.closePath();
    b
}

/// A one-colour image that takes the colour of wherever it is shown.
pub fn image(w: f64) -> Retained<NSImage> {
    let h = w * 0.62;
    let draw = RcBlock::new(move |_r: NSRect| {
        NSColor::blackColor().setFill();
        path(NSRect::new(NSPoint::new(0.0, (h - w * 255.0 / 470.0) / 2.0), NSSize::new(w, h))).fill();
        Bool::YES
    });
    let i = NSImage::imageWithSize_flipped_drawingHandler(NSSize::new(w, h), false, &draw);
    i.setTemplate(true);
    i
}

/// Writes the 1024-pixel app icon: `updraft --icon file.png`.
pub fn write_icon(file: &str) -> bool {
    let draw = RcBlock::new(|_r: NSRect| {
        let c = |r, g, b, a| NSColor::colorWithSRGBRed_green_blue_alpha(r, g, b, a);
        let tile = NSRect::new(NSPoint::new(100.0, 100.0), NSSize::new(824.0, 824.0));
        let t = NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(tile, 186.0, 186.0);
        let g = NSGradient::initWithStartingColor_endingColor(NSGradient::alloc(), &c(0.16, 0.10, 0.08, 1.0), &c(0.03, 0.03, 0.05, 1.0));
        if let Some(g) = g { g.drawInBezierPath_angle(&t, 90.0) }
        let s = NSShadow::new();
        s.setShadowColor(Some(&c(1.0, 0.42, 0.06, 0.95)));
        s.setShadowBlurRadius(90.0);
        s.set();
        c(1.0, 0.96, 0.92, 1.0).setFill();
        path(NSRect::new(NSPoint::new(262.0, 385.0), NSSize::new(500.0, 270.0))).fill();
        Bool::YES
    });
    let img = NSImage::imageWithSize_flipped_drawingHandler(NSSize::new(1024.0, 1024.0), false, &draw);
    img.TIFFRepresentation().and_then(|t| NSBitmapImageRep::imageRepWithData(&t))
        .and_then(|r| unsafe { r.representationUsingType_properties(NSBitmapImageFileType::PNG, &NSDictionary::new()) })
        .is_some_and(|d| std::fs::write(file, d.to_vec()).is_ok())
}

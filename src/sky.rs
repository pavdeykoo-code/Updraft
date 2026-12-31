//! What lives on the screen itself: the glowing shape with its pill, the answers as captions, Updraft's own pointer, and the
//! circles, arrows and notes it draws to show you something.
use crate::{agents, claude, mac, markdown, rect, reduce_motion, test, App, Convo, W};
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{define_class, msg_send, sel, DefinedClass, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::*;
use objc2_core_graphics::{CGMutablePath, CGPath};
use objc2_foundation::*;
use objc2_quartz_core::{CALayer, CAGradientLayer, CAShapeLayer, CATextLayer, CATransaction};
use serde_json::Value;
use std::cell::{Cell, RefCell};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::sync::Mutex;
use std::time::Instant;

/// What the Mac tools, on their own threads, want shown. The box takes these in many times a second while there is work.
pub enum Cmd { Go { x: f64, y: f64, secs: f64 }, Press, Show(Vec<Mark>, bool), Look(Option<String>, Option<String>) }
static QUEUE: Mutex<Vec<Cmd>> = Mutex::new(Vec::new());
pub fn tell(c: Cmd) { QUEUE.lock().unwrap().push(c) }

/// How fast it moves and clicks: name, seconds to reach a spot, milliseconds to rest after an action, and between letters.
pub const PACES: [(&str, f64, u64, u64); 3] = [("Deliberate", 0.6, 260, 14), ("Balanced", 0.18, 60, 1), ("Fast", 0.05, 15, 0)];
pub static PACE: AtomicUsize = AtomicUsize::new(1);
pub fn pace() -> (&'static str, f64, u64, u64) { PACES[PACE.load(Relaxed).min(2)] }

/// Inner and outer colour of the glowing shape.
type Rgb = (f64, f64, f64);
pub const COLORS: [(&str, Rgb, Rgb); 3] = [("Clay", (1.0, 0.80, 0.66), (0.85, 0.42, 0.27)), ("White", (1.0, 1.0, 1.0), (0.66, 0.66, 0.68)), ("Blue", (0.62, 0.90, 1.0), (0.16, 0.45, 0.95))];

#[derive(Clone, Debug, PartialEq)]
pub enum Shape { Circle, Box, Arrow, Pointer, Underline, Note }
/// Something drawn to show the user a spot, in top-left screen points.
#[derive(Clone, Debug, PartialEq)]
pub struct Mark { pub shape: Shape, pub x: f64, pub y: f64, pub x2: f64, pub y2: f64, pub text: String, pub color: String }

const LINGER: f64 = 45.0; // a drawing goes by itself after this
const NEWS: f64 = 5.0; // so does a line in the pill
/// Longer answers open in the chat instead of as a caption.
const SHORT: usize = 320;
const BLOB: f64 = 58.0;
const ROOM: f64 = 26.0; // around the shape and the pill, for their glow

/// Fits on the screen as a caption.
pub fn brief(s: &str) -> bool { s.chars().count() <= SHORT && !s.contains("```") && !s.contains("](") && s.lines().count() <= 8 }

/// How long a caption stays, in seconds.
fn stay(s: &str) -> f64 { (3.5 + s.split_whitespace().count() as f64 * 0.33).min(25.0) }

/// "green" or "#22cc66".
pub fn color(s: &str) -> Option<Rgb> {
    let s = s.trim().to_lowercase();
    let hex = match s.as_str() {
        "black" => "000000", "white" => "ffffff", "red" => "ff4d42", "orange" => "ff9a3c", "yellow" => "ffd84a", "green" => "3ddc6e", "blue" => "3b8cff",
        "purple" => "a56bff", "pink" => "ff7ab8", "clay" => "d9774f", "grey" | "gray" => "8e8e93", "teal" => "35c7c0", "brown" => "9a6b4b",
        h => h.strip_prefix('#')?,
    };
    if hex.len() != 6 || !hex.is_ascii() { return None }
    let n = |i: usize| u8::from_str_radix(&hex[i..i + 2], 16).ok().map(|v| v as f64 / 255.0);
    Some((n(0)?, n(2)?, n(4)?))
}

/// The marks Claude asked for; positions are pixels in its screenshot.
pub fn marks(a: &Value) -> Result<Vec<Mark>, String> {
    a["marks"].as_array().into_iter().flatten().take(12).map(|m| {
        let shape = match m["shape"].as_str().unwrap_or("circle") {
            "circle" => Shape::Circle, "box" => Shape::Box, "arrow" => Shape::Arrow, "pointer" => Shape::Pointer, "underline" => Shape::Underline, "note" => Shape::Note,
            o => return Err(format!("There is no shape called {o}.")),
        };
        let (x, y) = mac::target(m, "x", "y").ok_or("a mark needs x and y")?;
        let end = mac::target(m, "x2", "y2");
        if end.is_none() && matches!(shape, Shape::Box | Shape::Arrow | Shape::Underline) { return Err("box, arrow and underline need x2 and y2 too".into()) }
        let (x2, y2) = end.unwrap_or((x, y));
        Ok(Mark { shape, x, y, x2, y2, text: m["text"].as_str().unwrap_or("").chars().take(160).collect(), color: m["color"].as_str().unwrap_or("").into() })
    }).collect()
}

fn paint(c: Rgb, a: f64) -> Retained<NSColor> { NSColor::colorWithSRGBRed_green_blue_alpha(c.0, c.1, c.2, a) }

/// A soft round shape with ten shallow petals.
fn blob(size: f64, swell: f64) -> objc2_core_foundation::CFRetained<CGMutablePath> {
    let p = CGMutablePath::new();
    let (c, r) = (size / 2.0, size / 2.0 * 0.9);
    for i in 0..=180 {
        let t = i as f64 / 180.0 * std::f64::consts::TAU;
        let k = r * (0.94 + (0.06 + swell) * (t * 10.0).cos());
        let (x, y) = (c + k * t.cos(), c + k * t.sin());
        unsafe { if i == 0 { CGMutablePath::move_to_point(Some(&p), std::ptr::null(), x, y) } else { CGMutablePath::add_line_to_point(Some(&p), std::ptr::null(), x, y) } }
    }
    CGMutablePath::close_subpath(Some(&p));
    p
}

fn line(points: &[(f64, f64)], close: bool) -> objc2_core_foundation::CFRetained<CGMutablePath> {
    let p = CGMutablePath::new();
    for (i, &(x, y)) in points.iter().enumerate() {
        unsafe { if i == 0 { CGMutablePath::move_to_point(Some(&p), std::ptr::null(), x, y) } else { CGMutablePath::add_line_to_point(Some(&p), std::ptr::null(), x, y) } }
    }
    if close { CGMutablePath::close_subpath(Some(&p)) }
    p
}

const SHAPE: u8 = 0;
const CAPTION: u8 = 1;

define_class!(
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "UpdraftSkyView"]
    #[ivars = Cell<u8>]
    pub struct SkyView;

    impl SkyView {
        #[unsafe(method(acceptsFirstMouse:))]
        fn first_mouse(&self, _e: Option<&NSEvent>) -> bool { true }
        // The labels inside never take the click.
        #[unsafe(method_id(hitTest:))]
        fn hit(&self, p: NSPoint) -> Option<Retained<NSView>> {
            let f = self.frame();
            let inside = p.x >= f.origin.x && p.y >= f.origin.y && p.x <= f.origin.x + f.size.width && p.y <= f.origin.y + f.size.height;
            inside.then(|| unsafe { Retained::cast_unchecked(self.retain_me()) })
        }
        #[unsafe(method(mouseDown:))]
        fn down(&self, _e: &NSEvent) { if self.ivars().get() == SHAPE { crate::app().orb_down(NSEvent::mouseLocation()) } }
        #[unsafe(method(mouseDragged:))]
        fn dragged(&self, _e: &NSEvent) { if self.ivars().get() == SHAPE { crate::app().orb_drag(NSEvent::mouseLocation()) } }
        #[unsafe(method(mouseUp:))]
        fn up(&self, e: &NSEvent) { if self.ivars().get() == SHAPE { crate::app().orb_up(e.locationInWindow()) } else { crate::app().cap_click(e.locationInWindow()) } }
        #[unsafe(method(mouseEntered:))]
        fn entered(&self, _e: &NSEvent) { crate::app().orb_near(self.ivars().get(), true) }
        #[unsafe(method(mouseExited:))]
        fn exited(&self, _e: &NSEvent) { crate::app().orb_near(self.ivars().get(), false) }
    }
);

impl SkyView {
    fn new(role: u8, mtm: MainThreadMarker) -> Retained<SkyView> {
        let v = SkyView::alloc(mtm).set_ivars(Cell::new(role));
        let v: Retained<SkyView> = unsafe { msg_send![super(v), initWithFrame: rect(0.0, 0.0, 10.0, 10.0)] };
        v.setWantsLayer(true);
        let near = unsafe { NSTrackingArea::initWithRect_options_owner_userInfo(<NSTrackingArea as objc2::AnyThread>::alloc(), rect(0.0, 0.0, 0.0, 0.0),
            NSTrackingAreaOptions::MouseEnteredAndExited | NSTrackingAreaOptions::ActiveAlways | NSTrackingAreaOptions::InVisibleRect, Some(&v), None) };
        v.addTrackingArea(&near);
        v
    }
    fn retain_me(&self) -> Retained<SkyView> { unsafe { Retained::retain(self as *const SkyView as *mut SkyView).unwrap() } }
}

pub struct Sky {
    pub orb: Retained<NSPanel>,
    shape: Retained<CALayer>,
    petals: Retained<CAShapeLayer>,
    fill: Retained<CAGradientLayer>,
    mark: Retained<NSImageView>,
    pill: Retained<NSView>,
    words: Retained<NSTextField>,
    end: Retained<NSImageView>,
    pub cap: Retained<NSPanel>,
    cap_view: Retained<SkyView>,
    cap_text: Retained<NSTextField>,
    cap_x: Retained<NSImageView>,
    pub canvas: Retained<NSPanel>,
    drawn: Retained<CALayer>,
    pointer: Retained<CAShapeLayer>,
    pub veiled: Cell<bool>, // the shape stands in for the box
    said_at: Cell<Option<Instant>>,
    near: Cell<bool>,
    cap_near: Cell<bool>,
    pub caption: RefCell<String>,
    pub shown: Cell<usize>, // how many marks
    gone: Cell<Option<Instant>>, // when the caption or drawings are due to go
    marks_gone: Cell<Option<Instant>>,
    grab: Cell<Option<(NSPoint, NSPoint, bool)>>,
    pub dodge: Cell<Option<NSPoint>>, // out of the way of a click, for now
    color: Cell<usize>,
    pub at: Cell<Option<(f64, f64)>>, // the pointer, if it is out
    used: Cell<Option<Instant>>,
    pub look: RefCell<(String, String)>, // caption background and text
}

fn window(w: NSRect, mtm: MainThreadMarker, level: isize) -> Retained<NSPanel> {
    let p: Retained<NSPanel> = unsafe {
        msg_send![NSPanel::alloc(mtm), initWithContentRect: w, styleMask: NSWindowStyleMask::Borderless | NSWindowStyleMask::NonactivatingPanel,
            backing: NSBackingStoreType::Buffered, defer: false]
    };
    unsafe { p.setReleasedWhenClosed(false) };
    p.setFloatingPanel(true);
    p.setHidesOnDeactivate(false);
    p.setBecomesKeyOnlyIfNeeded(true);
    p.setLevel(level);
    p.setCollectionBehavior(NSWindowCollectionBehavior::CanJoinAllSpaces | NSWindowCollectionBehavior::FullScreenAuxiliary);
    p.setOpaque(false);
    p.setBackgroundColor(Some(&NSColor::clearColor()));
    p.setHasShadow(false);
    p.setAnimationBehavior(NSWindowAnimationBehavior::None);
    p
}

/// Changes layers at once, without Core Animation easing them.
fn at_once(f: impl FnOnce()) { CATransaction::begin(); CATransaction::setDisableActions(true); f(); CATransaction::commit(); }

impl Sky {
    pub fn new(mtm: MainThreadMarker) -> Sky {
        let level = crate::floor();
        let orb = window(rect(0.0, 0.0, 100.0, 100.0), mtm, level);
        let view = SkyView::new(SHAPE, mtm);
        orb.setContentView(Some(&view));
        let root = view.layer().unwrap();
        let shape = CALayer::new();
        shape.setFrame(rect(0.0, 0.0, BLOB, BLOB));
        shape.setShadowOffset(NSSize::new(0.0, 0.0));
        shape.setShadowRadius(12.0);
        shape.setShadowOpacity(0.55);
        shape.setShadowPath(Some(&blob(BLOB, 0.0)));
        let petals = CAShapeLayer::new();
        petals.setPath(Some(&blob(BLOB, 0.0)));
        let fill = CAGradientLayer::new();
        fill.setFrame(rect(0.0, 0.0, BLOB, BLOB));
        unsafe { let _: () = msg_send![&*fill, setType: ns_string!("radial")]; }
        fill.setStartPoint(NSPoint::new(0.42, 0.62));
        fill.setEndPoint(NSPoint::new(1.05, -0.05));
        unsafe { fill.setMask(Some(&petals)) };
        shape.addSublayer(&fill);
        root.addSublayer(&shape);
        let mark = NSImageView::imageViewWithImage(&crate::logo::image(24.0), mtm);
        mark.setFrame(rect(0.0, 0.0, 24.0, 16.0));
        view.addSubview(&mark);

        let pill = NSView::initWithFrame(NSView::alloc(mtm), rect(0.0, 0.0, 100.0, 26.0));
        pill.setWantsLayer(true);
        let l = pill.layer().unwrap();
        l.setBackgroundColor(Some(&paint((0.97, 0.97, 0.97), 0.96).CGColor()));
        l.setCornerRadius(13.0);
        l.setShadowOpacity(0.28);
        l.setShadowRadius(6.0);
        l.setShadowOffset(NSSize::new(0.0, -1.0));
        l.setMasksToBounds(false);
        let words = NSTextField::labelWithString(ns_string!(""), mtm);
        words.setFont(Some(&*unsafe { NSFont::systemFontOfSize_weight(12.5, NSFontWeightMedium) }));
        words.setTextColor(Some(&paint((0.07, 0.07, 0.07), 1.0)));
        words.setLineBreakMode(NSLineBreakMode::ByTruncatingHead); // the newest words of what you say
        pill.addSubview(&words);
        let end = NSImageView::initWithFrame(NSImageView::alloc(mtm), rect(0.0, 4.0, 18.0, 18.0));
        end.setContentTintColor(Some(&paint((0.05, 0.05, 0.05), 1.0)));
        pill.addSubview(&end);
        view.addSubview(&pill);

        let cap = window(rect(0.0, 0.0, 200.0, 60.0), mtm, level);
        let cap_view = SkyView::new(CAPTION, mtm);
        cap.setContentView(Some(&cap_view));
        let l = cap_view.layer().unwrap();
        l.setCornerRadius(20.0);
        cap.setHasShadow(true);
        let cap_text = NSTextField::wrappingLabelWithString(ns_string!(""), mtm);
        cap_text.setSelectable(false);
        cap_text.setFont(Some(&*unsafe { NSFont::systemFontOfSize_weight(17.0, NSFontWeightMedium) }));
        cap_view.addSubview(&cap_text);
        let cap_x = NSImageView::initWithFrame(NSImageView::alloc(mtm), rect(3.0, 0.0, 16.0, 16.0));
        cap_x.setImage(NSImage::imageWithSystemSymbolName_accessibilityDescription(ns_string!("xmark.circle.fill"), Some(ns_string!("Close"))).as_deref());
        cap_x.setHidden(true);
        cap_view.addSubview(&cap_x);

        let f = NSScreen::screens(mtm).firstObject().map(|s| s.frame()).unwrap_or(rect(0.0, 0.0, 1280.0, 800.0));
        let canvas = window(f, mtm, if crate::hands_off() { level } else { NSStatusWindowLevel });
        canvas.setIgnoresMouseEvents(true);
        let v = canvas.contentView().unwrap();
        v.setWantsLayer(true);
        let drawn = CALayer::new();
        let pointer = CAShapeLayer::new();
        // The tip is at 0,0 of the layer.
        pointer.setPath(Some(&line(&[(2.0, -2.0), (29.0, -12.0), (17.0, -17.0), (12.0, -29.0)], true)));
        pointer.setFillColor(Some(&paint((0.04, 0.04, 0.04), 1.0).CGColor()));
        pointer.setStrokeColor(Some(&paint((1.0, 1.0, 1.0), 1.0).CGColor()));
        pointer.setLineWidth(3.2);
        unsafe { let _: () = msg_send![&*pointer, setLineJoin: ns_string!("round")]; }
        pointer.setShadowOpacity(0.45);
        pointer.setShadowRadius(3.0);
        pointer.setShadowOffset(NSSize::new(0.0, -1.5));
        pointer.setOpacity(0.0);
        let root = v.layer().unwrap();
        root.addSublayer(&drawn);
        root.addSublayer(&pointer);

        let s = Sky { orb, shape, petals, fill, mark, pill, words, end, cap, cap_view, cap_text, cap_x, canvas, drawn, pointer, veiled: Cell::new(false), said_at: Cell::new(None), near: Cell::new(false),
            cap_near: Cell::new(false), caption: RefCell::default(), shown: Cell::new(0), gone: Cell::new(None), marks_gone: Cell::new(None), grab: Cell::new(None), dodge: Cell::new(None), color: Cell::new(0),
            at: Cell::new(None), used: Cell::new(None), look: RefCell::new(("white".into(), "black".into())) };
        s.set_color(0);
        s
    }

    pub fn set_color(&self, n: usize) {
        let n = n.min(COLORS.len() - 1);
        self.color.set(n);
        let (_, a, b) = COLORS[n];
        at_once(|| {
            let c = [paint(a, 1.0).CGColor(), paint(b, 1.0).CGColor()];
            let v: Vec<&AnyObject> = c.iter().map(|c| unsafe { &*(&**c as *const _ as *const AnyObject) }).collect();
            unsafe { self.fill.setColors(Some(&NSArray::from_slice(&v))) };
            self.shape.setShadowColor(Some(&paint(b, 1.0).CGColor()));
        });
        self.mark.setContentTintColor(Some(&paint((0.12, 0.06, 0.04), 0.82)));
    }
    pub fn color_now(&self) -> usize { self.color.get() }
    pub fn pill_words(&self) -> Option<String> { (!self.pill.isHidden()).then(|| self.words.stringValue().to_string()) }
}

impl App {
    pub fn sky(&self) -> &Sky { self.ivars().sky.get().unwrap() }

    /// Answers show as captions on the screen, not in the chat.
    pub fn airy(&self) -> bool { self.ivars().airy.get() }

    /// The user is elsewhere, or the Mac tools have the screen: only the glowing shape is left. A question for them brings the box back.
    pub fn orbed(&self) -> bool { let i = self.ivars(); self.ui().panel.isVisible() && (!i.inside.get() || (i.aside.get() && self.front().is_none())) }

    pub fn set_pace(&self, n: usize) {
        PACE.store(n.min(PACES.len() - 1), Relaxed);
        NSUserDefaults::standardUserDefaults().setInteger_forKey(n as isize, ns_string!("pace"));
    }
    pub fn set_shape(&self, n: usize) {
        self.sky().set_color(n);
        NSUserDefaults::standardUserDefaults().setInteger_forKey(n as isize, ns_string!("orb"));
    }

    fn screen_of(&self) -> NSRect {
        let f = self.ui().panel.frame();
        let mid = f.origin.x + f.size.width / 2.0;
        NSScreen::screens(self.mtm()).iter().map(|s| s.visibleFrame()).find(|s| mid >= s.origin.x && mid <= s.origin.x + s.size.width && f.origin.y + f.size.height > s.origin.y && f.origin.y <= s.origin.y + s.size.height)
            .or_else(|| NSScreen::mainScreen(self.mtm()).map(|s| s.visibleFrame())).unwrap_or(rect(0.0, 0.0, 1280.0, 800.0))
    }

    /// Swaps the box for the shape and back.
    pub fn veil(&self) {
        let (ui, s) = (self.ui(), self.sky());
        let on = self.orbed();
        if on != s.veiled.replace(on) {
            ui.panel.setIgnoresMouseEvents(on);
            let a = if on { 0.0 } else if reduce_motion() { 1.0 } else { self.ivars().rise.set(0.3); 0.35 };
            ui.panel.setAlphaValue(a);
            ui.glow.setAlphaValue(a);
            if !on { s.near.set(false); s.dodge.set(None); self.run_fx() }
        }
        if on { self.orb_show(); if !s.orb.isVisible() { s.orb.orderFrontRegardless() } } else { s.orb.orderOut(None) }
        if s.cap.isVisible() { self.cap_place() }
    }

    /// A new line for the pill.
    pub fn pill_news(&self) {
        let Some(s) = self.ivars().sky.get() else { return };
        s.said_at.set(Some(Instant::now()));
        if s.veiled.get() { self.orb_show(); self.later(NEWS + 0.1) }
    }

    fn later(&self, secs: f64) { unsafe { let _: () = msg_send![self, performSelector: sel!(skyDue), withObject: None::<&AnyObject>, afterDelay: secs]; } }

    fn pill_line(&self) -> Option<String> {
        let (i, s) = (self.ivars(), self.sky());
        let heard = self.ui().input.stringValue().to_string();
        if i.convo.get() == Convo::Hearing && !i.muted.get() && !heard.trim().is_empty() { return Some(heard) }
        let now = self.ui().status.stringValue().to_string();
        let plain = now == agents::get(&self.chat().agent.clone()).name;
        let fresh = s.said_at.get().is_some_and(|t| t.elapsed().as_secs_f64() < NEWS);
        if self.live() || self.front().is_some() || (fresh && !plain) { return Some(now) }
        s.near.get().then(|| "Ask anything".into())
    }

    /// Lays out the shape and its pill, and puts them where the box is.
    pub fn orb_show(&self) {
        let s = self.sky();
        let line = self.pill_line();
        let live = self.live();
        s.pill.setHidden(line.is_none());
        let mut pw = 0.0;
        if let Some(t) = &line {
            s.words.setStringValue(&NSString::from_str(t));
            let w = s.words.cell().map_or(60.0, |c| c.cellSize().width).min(300.0).ceil();
            pw = w + 40.0;
            s.words.setFrame(rect(11.0, 4.5, w, 17.0));
            s.end.setFrameOrigin(NSPoint::new(w + 16.0, 4.0));
            let (name, tip) = if live { ("stop.circle.fill", "Stop") } else { ("xmark.circle.fill", "Hide Updraft") };
            s.end.setImage(NSImage::imageWithSystemSymbolName_accessibilityDescription(&NSString::from_str(name), Some(&NSString::from_str(tip))).as_deref());
        }
        let w = pw.max(BLOB) + 2.0 * ROOM;
        let h = BLOB + 22.0 + 2.0 * 10.0;
        let mid = w / 2.0;
        at_once(|| s.shape.setPosition(NSPoint::new(mid, h - 6.0 - BLOB / 2.0)));
        s.mark.setFrame(rect(mid - 12.0, h - 6.0 - BLOB / 2.0 - 8.0, 24.0, 16.0));
        s.pill.setFrame(rect(mid - pw / 2.0, 10.0, pw, 26.0));
        if s.grab.get().is_some_and(|g| g.2) { return }
        let at = s.dodge.get().unwrap_or_else(|| self.orb_home());
        s.orb.setFrame_display(rect(at.x - mid, at.y - h, w, h), true);
        if s.veiled.get() { *mac::BOX.lock().unwrap() = Some(self.footprint()) }
    }

    /// Top middle of the shape's window. The box can't go as far to the side as the shape can, so its range is stretched.
    fn orb_home(&self) -> NSPoint {
        let (f, s) = (self.ui().panel.frame(), self.screen_of());
        let t = ((f.origin.x - s.origin.x) / (s.size.width - W).max(1.0)).clamp(0.0, 1.0);
        let edge = BLOB / 2.0 + 14.0;
        NSPoint::new(s.origin.x + edge + t * (s.size.width - 2.0 * edge), f.origin.y + f.size.height)
    }

    /// Where the Mac tools can't click: the shape, or the open box. Top-left points.
    pub fn footprint(&self) -> [f64; 4] {
        let top = NSScreen::screens(self.mtm()).firstObject().map(|s| s.frame().size.height).unwrap_or(0.0);
        let s = self.sky();
        let mut f = if s.veiled.get() { s.orb.frame() } else { self.ui().panel.frame() };
        if s.veiled.get() { f = rect(f.origin.x + ROOM - 4.0, f.origin.y + 8.0, f.size.width - 2.0 * ROOM + 8.0, f.size.height - 12.0) }
        [f.origin.x, top - f.origin.y - f.size.height, f.size.width, f.size.height]
    }

    /// Moves the shape off spots about to be clicked, and takes the caption away.
    pub fn orb_dodge(&self, spots: &[(f64, f64)]) {
        let s = self.sky();
        self.uncaption();
        let [x, y, w, h] = self.footprint();
        let hit = |x: f64, y: f64| spots.iter().any(|p| p.0 >= x - 6.0 && p.0 <= x + w + 6.0 && p.1 >= y - 6.0 && p.1 <= y + h + 6.0);
        if !hit(x, y) { return }
        let Some(all) = NSScreen::screens(self.mtm()).firstObject() else { return };
        let (full, v) = (all.frame(), all.visibleFrame());
        let (l, r) = (v.origin.x + w / 2.0 + 20.0, v.origin.x + v.size.width - w / 2.0 - 20.0);
        let (t, b) = (v.origin.y + v.size.height - 8.0, v.origin.y + 130.0);
        let free = [(r, t), (l, t), ((l + r) / 2.0, t), (r, b), (l, b)].into_iter().find(|&(cx, cy)| !hit(cx - w / 2.0, full.size.height - cy));
        if let Some((cx, cy)) = free { s.dodge.set(Some(NSPoint::new(cx, cy))); self.sync() }
    }

    pub fn orb_down(&self, m: NSPoint) { let s = self.sky(); s.grab.set(Some((m, s.orb.frame().origin, false))) }
    pub fn orb_drag(&self, m: NSPoint) {
        let s = self.sky();
        let Some((from, o, moved)) = s.grab.get() else { return };
        let (dx, dy) = (m.x - from.x, m.y - from.y);
        if !moved && dx.hypot(dy) < 4.0 { return }
        s.grab.set(Some((from, o, true)));
        s.orb.setFrameOrigin(NSPoint::new(o.x + dx, o.y + dy));
        if s.cap.isVisible() { self.cap_place() }
    }
    pub fn orb_up(&self, p: NSPoint) {
        let s = self.sky();
        let Some((.., moved)) = s.grab.take() else { return };
        if moved {
            let (f, scr) = (s.orb.frame(), self.screen_under(s.orb.frame()));
            let edge = BLOB / 2.0 + 14.0;
            let t = ((f.origin.x + f.size.width / 2.0 - scr.origin.x - edge) / (scr.size.width - 2.0 * edge)).clamp(0.0, 1.0);
            let top = (f.origin.y + f.size.height).min(scr.origin.y + scr.size.height).max(scr.origin.y + 120.0);
            s.dodge.set(None);
            self.remember(scr.origin.x + t * (scr.size.width - W), top);
            return self.place();
        }
        let e = s.end.frame();
        let q = s.pill.frame().origin;
        let on_end = !s.pill.isHidden() && p.x >= q.x + e.origin.x - 6.0 && p.y <= q.y + 28.0;
        if !on_end { return self.show() }
        if self.live() { self.halt() } else { self.hide() }
    }
    fn screen_under(&self, f: NSRect) -> NSRect {
        let (x, y) = (f.origin.x + f.size.width / 2.0, f.origin.y + f.size.height / 2.0);
        NSScreen::screens(self.mtm()).iter().map(|s| (s.frame(), s.visibleFrame())).find(|(s, _)| x >= s.origin.x && x <= s.origin.x + s.size.width && y >= s.origin.y && y <= s.origin.y + s.size.height).map_or_else(|| self.screen_of(), |s| s.1)
    }
    pub fn orb_near(&self, role: u8, on: bool) {
        let s = self.sky();
        if role == CAPTION {
            s.cap_near.set(on);
            s.cap_x.setHidden(!on);
            if !on && s.gone.get().is_some() { self.cap_until(2.0) }
        } else { s.near.set(on); if s.veiled.get() { self.orb_show() } }
    }

    /// One step of the shape's movement: it breathes while working and swells with a voice.
    pub fn orb_frame(&self, t: f64, live: bool, voiced: bool) {
        let s = self.sky();
        if !s.veiled.get() { return }
        if live { self.orb_show() }
        if reduce_motion() { return }
        let level = if voiced { self.ivars().level.get() } else { 0.0 };
        at_once(|| {
            let swell = if live { 0.02 * (t * 2.6).sin() + 0.05 * level } else { 0.0 };
            let p = blob(BLOB, swell);
            s.petals.setPath(Some(&p));
            s.shape.setShadowPath(Some(&p));
            s.shape.setShadowRadius(if live { 13.0 + 4.0 * (t * 2.6).sin() + 8.0 * level } else { 12.0 });
            let k = NSNumber::new_f64(if live { 1.0 + 0.10 * level + 0.02 * (t * 3.1).sin() } else { 1.0 });
            let turn = NSNumber::new_f64(if live { t * 0.5 } else { 0.0 });
            unsafe {
                let _: () = msg_send![&*s.shape, setValue: &*k, forKeyPath: ns_string!("transform.scale")];
                let _: () = msg_send![&*s.shape, setValue: &*turn, forKeyPath: ns_string!("transform.rotation.z")];
            }
        });
    }

    // ---- captions ----
    /// Shows the answer on the screen while it is being written; `done` when it is all there.
    pub fn caption_along(&self, done: bool) {
        if !self.airy() || !(self.slim() || self.orbed()) || !self.ui().panel.isVisible() { return }
        let r = self.chat().reply_now();
        if r.trim().is_empty() { return }
        if brief(&r) { return self.caption(&r, done) }
        if self.orbed() {
            // Too much for the screen: its beginning, and the rest a click away.
            if done { let start: String = plain(&r).split_whitespace().take(28).collect::<Vec<_>>().join(" "); self.caption(&format!("{start}…\nClick to read it all"), true) }
        } else {
            self.uncaption();
            self.unfold();
        }
    }

    pub fn caption(&self, text: &str, done: bool) {
        let s = self.sky();
        let t = plain(text);
        *s.caption.borrow_mut() = t.clone();
        s.cap_text.setStringValue(&NSString::from_str(&if done { t.clone() } else { format!("{t} ●") }));
        let (back, ink) = s.look.borrow().clone();
        s.cap_x.setContentTintColor(color(&ink).map(|c| paint(c, 0.6)).as_deref());
        s.cap_text.setTextColor(Some(&paint(color(&ink).unwrap_or((0.0, 0.0, 0.0)), 1.0)));
        s.cap_view.layer().unwrap().setBackgroundColor(Some(&paint(color(&back).unwrap_or((1.0, 1.0, 1.0)), 0.97).CGColor()));
        self.cap_place();
        s.cap.setAlphaValue(1.0);
        if !s.cap.isVisible() { s.cap.orderFrontRegardless() }
        if done { self.cap_until(stay(&t)) } else { s.gone.set(None) }
    }

    fn cap_until(&self, secs: f64) { self.sky().gone.set(Some(Instant::now() + std::time::Duration::from_secs_f64(secs))); self.later(secs + 0.05) }

    fn cap_place(&self) {
        let (s, ui) = (self.sky(), self.ui());
        let most = 480.0;
        let z = s.cap_text.cell().map_or(NSSize::new(200.0, 22.0), |c| c.cellSizeForBounds(rect(0.0, 0.0, most, 2000.0)));
        let (w, h) = (z.width.ceil().min(most) + 40.0, z.height.ceil() + 26.0);
        let v = self.screen_of();
        let (mid, under) = if s.veiled.get() { let f = s.orb.frame(); (f.origin.x + f.size.width / 2.0, f.origin.y + if s.pill.isHidden() { 34.0 } else { 2.0 }) }
            else { let f = ui.panel.frame(); (f.origin.x + W / 2.0, f.origin.y - 10.0) };
        let x = (mid - w / 2.0).max(v.origin.x + 10.0).min(v.origin.x + v.size.width - w - 10.0);
        let y = if under - h < v.origin.y { under + 130.0 } else { under - h };
        s.cap_text.setFrame(rect(20.0, 13.0, w - 40.0 + 2.0, h - 26.0));
        s.cap_x.setFrameOrigin(NSPoint::new(3.0, h - 19.0));
        s.cap.setFrame_display(rect(x, y, w, h), true);
        s.cap.invalidateShadow();
    }

    pub fn uncaption(&self) { let s = self.sky(); s.gone.set(None); s.cap_near.set(false); s.caption.borrow_mut().clear(); s.cap.orderOut(None) }

    pub fn cap_click(&self, p: NSPoint) {
        let h = self.sky().cap.frame().size.height;
        if p.x < 24.0 && p.y > h - 24.0 { self.uncaption(); self.wipe() } else { self.open_answer() }
    }

    /// A click on the caption opens the whole chat.
    pub fn open_answer(&self) { self.uncaption(); self.show(); self.unfold() }

    // ---- pointer and drawings ----
    /// Takes in what the Mac tools want shown.
    pub fn sky_pump(&self) {
        let all = std::mem::take(&mut *QUEUE.lock().unwrap());
        for c in all {
            match c {
                Cmd::Go { x, y, secs } => self.point_at(x, y, secs),
                Cmd::Press => self.pointer_press(),
                Cmd::Show(m, clear) => { if clear { self.wipe() } self.draw(&m) }
                Cmd::Look(back, ink) => {
                    let s = self.sky();
                    let d = NSUserDefaults::standardUserDefaults();
                    let mut l = s.look.borrow_mut();
                    for (v, key, to) in [(back, "capBack", 0), (ink, "capInk", 1)] {
                        if let Some(v) = v { unsafe { d.setObject_forKey(Some(&NSString::from_str(&v)), &NSString::from_str(key)) }; if to == 0 { l.0 = v } else { l.1 = v } }
                    }
                }
            }
        }
        let s = self.sky();
        if s.at.get().is_some() && s.used.get().is_none_or(|t| t.elapsed().as_secs_f64() > 4.0) { self.pointer_away() }
    }

    fn height(&self) -> f64 { self.sky().canvas.frame().size.height }

    fn point_at(&self, x: f64, y: f64, secs: f64) {
        let s = self.sky();
        self.canvas_up();
        if s.veiled.get() { self.orb_dodge(&[(x, y)]) }
        let to = NSPoint::new(x, self.height() - y);
        s.used.set(Some(Instant::now()));
        if s.at.replace(Some((x, y))).is_none() {
            // It sets out from the glowing shape.
            let f = if s.veiled.get() { s.orb.frame() } else { self.ui().panel.frame() };
            at_once(|| s.pointer.setPosition(NSPoint::new(f.origin.x + f.size.width / 2.0, f.origin.y + f.size.height / 2.0)));
            CATransaction::flush();
        }
        CATransaction::begin();
        CATransaction::setAnimationDuration(if reduce_motion() { 0.0 } else { secs });
        s.pointer.setOpacity(1.0);
        s.pointer.setPosition(to);
        CATransaction::commit();
    }

    fn pointer_press(&self) {
        let (s, h) = (self.sky(), self.height());
        s.used.set(Some(Instant::now()));
        let Some((x, y)) = s.at.get() else { return };
        // A ring spreads from the tip.
        let ring = CAShapeLayer::new();
        ring.setFrame(rect(x - 20.0, h - y - 20.0, 40.0, 40.0));
        let c = unsafe { CGPath::with_ellipse_in_rect(rect(4.0, 4.0, 32.0, 32.0), std::ptr::null()) };
        ring.setPath(Some(&c));
        ring.setFillColor(None);
        ring.setStrokeColor(Some(&paint(COLORS[s.color.get()].2, 0.95).CGColor()));
        ring.setLineWidth(3.0);
        ring.setOpacity(0.0);
        at_once(|| s.canvas.contentView().unwrap().layer().unwrap().insertSublayer_below(&ring, Some(&s.pointer)));
        for (key, from, to) in [("opacity", 1.0, 0.0), ("transform.scale", 0.35, 1.25)] {
            unsafe {
                let a: Retained<AnyObject> = msg_send![objc2::class!(CABasicAnimation), animationWithKeyPath: &*NSString::from_str(key)];
                let _: () = msg_send![&*a, setFromValue: &*NSNumber::new_f64(from)];
                let _: () = msg_send![&*a, setToValue: &*NSNumber::new_f64(to)];
                let _: () = msg_send![&*a, setDuration: 0.35f64];
                let _: () = msg_send![&*ring, addAnimation: &*a, forKey: &*NSString::from_str(key)];
            }
        }
        unsafe { let _: () = msg_send![&*ring, performSelector: sel!(removeFromSuperlayer), withObject: None::<&AnyObject>, afterDelay: 0.4f64]; }
    }

    pub fn pointer_away(&self) {
        let s = self.sky();
        if s.at.take().is_none() { return }
        s.pointer.setOpacity(0.0);
        if s.shown.get() == 0 { self.later(0.5) }
    }

    fn canvas_up(&self) {
        let s = self.sky();
        if let Some(f) = NSScreen::screens(self.mtm()).firstObject().map(|s| s.frame()) { if f != s.canvas.frame() { s.canvas.setFrame_display(f, true) } }
        if !s.canvas.isVisible() { s.canvas.orderFrontRegardless() }
    }

    pub fn draw(&self, marks: &[Mark]) {
        if marks.is_empty() { return }
        let (s, h) = (self.sky(), self.height());
        self.canvas_up();
        let scale = s.canvas.backingScaleFactor();
        at_once(|| for m in marks {
            let c = color(&m.color).unwrap_or(COLORS[0].2);
            let (x, y, x2, y2) = (m.x, h - m.y, m.x2, h - m.y2);
            let path = match m.shape {
                Shape::Circle => {
                    let r = if (x2 - x).hypot(y2 - y) > 4.0 { rect(x.min(x2), y.min(y2), (x2 - x).abs(), (y2 - y).abs()) } else { rect(x - 28.0, y - 28.0, 56.0, 56.0) };
                    let p = CGMutablePath::new();
                    unsafe { CGMutablePath::add_ellipse_in_rect(Some(&p), std::ptr::null(), r) };
                    Some(p)
                }
                Shape::Box => {
                    let r = rect(x.min(x2), y.min(y2), (x2 - x).abs().max(2.0), (y2 - y).abs().max(2.0));
                    let k = 8f64.min(r.size.width / 2.0).min(r.size.height / 2.0);
                    let p = CGMutablePath::new();
                    unsafe { CGMutablePath::add_rounded_rect(Some(&p), std::ptr::null(), r, k, k) };
                    Some(p)
                }
                Shape::Underline => Some(line(&[(x, y), (x2, y2)], false)),
                Shape::Arrow => {
                    let a = (y2 - y).atan2(x2 - x);
                    let wing = |d: f64| (x2 - 16.0 * (a + d).cos(), y2 - 16.0 * (a + d).sin());
                    Some(line(&[(x, y), (x2, y2), wing(0.5), (x2, y2), wing(-0.5)], false))
                }
                Shape::Pointer => Some(line(&[(x + 2.0, y - 2.0), (x + 27.0, y - 11.0), (x + 16.0, y - 16.0), (x + 11.0, y - 27.0)], true)),
                Shape::Note => None,
            };
            if let Some(p) = path {
                let l = CAShapeLayer::new();
                l.setPath(Some(&p));
                l.setFillColor((m.shape == Shape::Pointer).then(|| paint(c, 1.0).CGColor()).as_deref());
                l.setStrokeColor(Some(&paint(if m.shape == Shape::Pointer { (1.0, 1.0, 1.0) } else { c }, 1.0).CGColor()));
                l.setLineWidth(if m.shape == Shape::Pointer { 2.5 } else { 4.0 });
                unsafe { let _: () = msg_send![&*l, setLineJoin: ns_string!("round")]; let _: () = msg_send![&*l, setLineCap: ns_string!("round")]; }
                l.setShadowOpacity(0.35);
                l.setShadowRadius(3.0);
                l.setShadowOffset(NSSize::new(0.0, -1.0));
                s.drawn.addSublayer(&l);
            }
            if !m.text.is_empty() {
                let f = NSFont::boldSystemFontOfSize(15.0);
                let probe = NSTextField::wrappingLabelWithString(&NSString::from_str(&m.text), self.mtm());
                probe.setFont(Some(&f));
                let z = probe.cell().map_or(NSSize::new(80.0, 18.0), |c| c.cellSizeForBounds(rect(0.0, 0.0, 280.0, 1000.0)));
                let (w, t) = (z.width.ceil() + 22.0, z.height.ceil() + 12.0);
                let full = s.canvas.frame().size;
                // Beside the mark, and always on the screen.
                let (px, py) = match m.shape { Shape::Note => (x, y - t), Shape::Arrow => (x - w / 2.0, if y2 > y { y - t - 6.0 } else { y + 6.0 }), Shape::Circle if x2 == x => (x + 36.0, y - t / 2.0), Shape::Pointer => (x + 30.0, y - 24.0 - t / 2.0), _ => (x.min(x2), y.min(y2) - t - 8.0) };
                let (px, py) = (px.clamp(8.0, (full.width - w - 8.0).max(8.0)), py.clamp(8.0, (full.height - t - 32.0).max(8.0)));
                let b = CALayer::new();
                b.setFrame(rect(px, py, w, t));
                b.setCornerRadius(10.0);
                b.setBackgroundColor(Some(&paint(c, 1.0).CGColor()));
                b.setShadowOpacity(0.3);
                b.setShadowRadius(4.0);
                b.setShadowOffset(NSSize::new(0.0, -1.0));
                let words = CATextLayer::new();
                words.setFrame(rect(11.0, 5.0, w - 20.0, t - 11.0));
                unsafe {
                    let a = NSMutableAttributedString::initWithString(<NSMutableAttributedString as objc2::AnyThread>::alloc(), &NSString::from_str(&m.text));
                    let r = NSRange::new(0, a.length());
                    a.addAttribute_value_range(NSFontAttributeName, &f, r);
                    let light = c.0 * 0.3 + c.1 * 0.59 + c.2 * 0.11 > 0.5;
                    a.addAttribute_value_range(NSForegroundColorAttributeName, &paint(if light { (0.0, 0.0, 0.0) } else { (1.0, 1.0, 1.0) }, 1.0), r);
                    let _: () = msg_send![&*words, setString: &*a];
                }
                words.setWrapped(true);
                words.setContentsScale(scale);
                b.addSublayer(&words);
                s.drawn.addSublayer(&b);
            }
            s.shown.set(s.shown.get() + 1);
        });
        s.marks_gone.set(Some(Instant::now() + std::time::Duration::from_secs_f64(LINGER)));
        self.later(LINGER + 0.1);
    }

    pub fn wipe(&self) {
        let s = self.sky();
        s.marks_gone.set(None);
        s.shown.set(0);
        unsafe { s.drawn.setSublayers(None) };
        if s.at.get().is_none() { s.canvas.orderOut(None) }
    }

    /// Something on the screen may have had its time.
    pub fn sky_due(&self) {
        let s = self.sky();
        let past = |t: &Cell<Option<Instant>>| t.get().is_some_and(|t| Instant::now() >= t);
        if past(&s.gone) && !s.cap_near.get() { self.uncaption() }
        if past(&s.marks_gone) { self.wipe() }
        if s.at.get().is_none() && s.shown.get() == 0 { s.canvas.orderOut(None) }
        if s.veiled.get() { self.orb_show(); if test().is_none() && !self.live() { self.run_fx() } }
    }

    // ---- stopping ----
    /// Ends whatever is going on and clears the screen, without closing Updraft.
    pub fn halt(&self) {
        self.stop();
        self.end_convo();
        self.end_voice();
        self.wipe();
        self.uncaption();
        self.pointer_away();
        self.status("Stopped");
    }

    /// Esc twice within a second stops it, from any app.
    pub fn esc(&self) {
        let i = self.ivars();
        let twice = i.last_esc.replace(Some(Instant::now())).is_some_and(|t| t.elapsed().as_secs_f64() < 1.0);
        if twice && (self.live() || self.sky().shown.get() > 0 || self.sky().cap.isVisible()) { i.last_esc.set(None); self.halt() }
    }

    // ---- changing course ----
    /// It is in the middle of doing something that a new instruction can redirect.
    pub fn can_steer(&self) -> bool {
        let c = self.chat();
        c.busy && c.hands && c.task.is_none() && c.proc_.is_some() && !self.ivars().batches.borrow().iter().any(|b| b.chat == c.id)
    }

    /// Stops the step it is on; what was just said goes as soon as claude confirms.
    pub fn steer(&self, id: u64, q: String) {
        self.edit(id, |c| {
            for p in std::mem::take(&mut c.pending) { c.turns[p.turn].1.clear() } // its question is off the table
            c.steer = Some(q);
            if let Some(p) = &c.proc_ { p.interrupt() }
        });
        if let Some(w) = self.ivars().webs.borrow_mut().iter_mut().find(|w| w.0 == id) { w.1.halt() }
        self.next_question();
        self.say(id, "Changing course…");
    }

    pub fn sky_load(&self) {
        let d = NSUserDefaults::standardUserDefaults();
        let (i, s) = (self.ivars(), self.sky());
        i.airy.set(test().is_none() && !d.boolForKey(ns_string!("inChat")));
        s.set_color(d.integerForKey(ns_string!("orb")).max(0) as usize);
        if d.objectForKey(ns_string!("pace")).is_some() { PACE.store((d.integerForKey(ns_string!("pace")).max(0) as usize).min(2), Relaxed) }
        let mut l = s.look.borrow_mut();
        if let Some(v) = d.stringForKey(ns_string!("capBack")) { l.0 = v.to_string() }
        if let Some(v) = d.stringForKey(ns_string!("capInk")) { l.1 = v.to_string() }
    }

}

/// Without the markdown, for a caption.
fn plain(s: &str) -> String { markdown::parse(s.trim()).into_iter().map(|p| p.0).collect::<String>().trim().to_string() }

/// How the user wants it to work, in their own words.
pub fn wishes() -> String { std::fs::read_to_string(claude::data_dir().join("instructions.txt")).unwrap_or_default().trim().to_string() }
pub fn set_wishes(s: &str) { let _ = std::fs::write(claude::data_dir().join("instructions.txt"), s.trim()); }

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn colors() {
        assert_eq!(color("white"), Some((1.0, 1.0, 1.0)));
        assert_eq!(color(" #FF0000 "), Some((1.0, 0.0, 0.0)));
        for bad in ["#ff", "#gggggg", "nonsense", "#éééa"] { assert_eq!(color(bad), None, "{bad}") }
    }
    #[test]
    fn reads_marks() {
        let m = marks(&json!({"marks":[{"shape":"circle","x":10,"y":20,"text":"here"},{"shape":"arrow","x":1,"y":2,"x2":3,"y2":4,"color":"red"}]})).unwrap();
        assert!(m.len() == 2 && m[0].shape == Shape::Circle && m[0].text == "here" && m[1].x2 > m[1].x);
        assert!(marks(&json!({"marks":[{"shape":"arrow","x":1,"y":2}]})).is_err());
        assert!(marks(&json!({"marks":[{"shape":"star","x":1,"y":2}]})).is_err());
        assert!(marks(&json!({"clear":true})).unwrap().is_empty());
    }
    #[test]
    fn short_answers_are_captions() {
        assert!(brief("Done. The door opens now."));
        assert!(!brief("```\ncode\n```") && !brief(&"word ".repeat(100)) && !brief("[a](http://b)"));
        assert!(stay("ok") < 5.0 && stay(&"word ".repeat(300)) == 25.0);
    }
}

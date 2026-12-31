//! The Mac tools Claude can ask for: look at the screen, click, type, press keys, open apps.
//! Nothing here decides whether an action is allowed; the box asks the user first.
use crate::sky;
use serde_json::{json, Value};
use std::ffi::c_void;
use std::io::{Read, Write};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Marks events made here, so the box can ignore them: Claude can't press its own Allow button.
pub const MARK: i64 = 0x504F_5042;
/// Where the box is, in top-left screen points, while it is visible.
pub static BOX: Mutex<Option<[f64; 4]>> = Mutex::new(None);

// ---- the user goes first ----
/// When the user last pressed a key. Only the moment: never which key.
static TYPED: Mutex<Option<Instant>> = Mutex::new(None);
/// The user has a message half written in the box.
pub static DRAFT: AtomicBool = AtomicBool::new(false);
/// How many actions are waiting for the user to finish typing.
pub static HELD: AtomicUsize = AtomicUsize::new(0);
/// It is the mouse they have, not the keyboard.
pub static MOUSED: AtomicBool = AtomicBool::new(false);
const STILL: f64 = 0.6; // this long without moving means the mouse is free
const REST: f64 = 2.0; // this long without a key means done typing
const THINK: f64 = 15.0; // the same with a half-written message

pub fn key_pressed() { *TYPED.lock().unwrap() = Some(Instant::now()) }
fn typed_since(t: Instant) -> bool { TYPED.lock().unwrap().is_some_and(|k| k > t) }
pub fn typing() -> bool {
    let limit = if DRAFT.load(Relaxed) { THINK } else { REST };
    TYPED.lock().unwrap().is_some_and(|k| k.elapsed().as_secs_f64() < limit)
}
/// Waits until the user stops typing. Says whether it had to.
pub fn hold(stop: &AtomicBool) -> bool {
    if !typing() { return false }
    HELD.fetch_add(1, Relaxed);
    while typing() && !stop.load(Relaxed) { pause(50) }
    HELD.fetch_sub(1, Relaxed);
    true
}
/// When the user last clicked somewhere.
static CLICKED: Mutex<Option<Instant>> = Mutex::new(None);
pub fn clicked() { *CLICKED.lock().unwrap() = Some(Instant::now()) }
fn mouse_at() -> (f64, f64) { unsafe { let e = CGEventCreate(std::ptr::null_mut()); if e.is_null() { return (0.0, 0.0) } let p = CGEventGetLocation(e); CFRelease(e); (p.x, p.y) } }
const TAKEN: &str = "The user took the mouse and clicked somewhere, so this wasn't done yet. The screen may have changed: take a new screenshot, then carry on.";

/// Moves Updraft's own pointer to a spot, and waits as long as the user is moving the mouse.
fn approach(p: (f64, f64), stop: &AtomicBool) -> Result<(), String> {
    let secs = sky::pace().1;
    let (began, mut from) = (Instant::now(), mouse_at());
    let (mut go, mut held) = (Instant::now(), None::<Instant>);
    sky::tell(sky::Cmd::Go { x: p.0, y: p.1, secs });
    let r = loop {
        pause(8);
        if stop.load(Relaxed) { break Err("Stopped.".into()) }
        let now = mouse_at();
        if (now.0 - from.0).hypot(now.1 - from.1) > 3.0 {
            from = now;
            if held.replace(Instant::now()).is_none() { MOUSED.store(true, Relaxed); HELD.fetch_add(1, Relaxed); }
        }
        match held {
            Some(t) if t.elapsed().as_secs_f64() > STILL => {
                held = None;
                MOUSED.store(false, Relaxed);
                HELD.fetch_sub(1, Relaxed);
                if CLICKED.lock().unwrap().is_some_and(|c| c > began) { break Err(TAKEN.into()) }
                go = Instant::now();
                sky::tell(sky::Cmd::Go { x: p.0, y: p.1, secs });
            }
            Some(_) => {}
            None if go.elapsed().as_secs_f64() >= secs.max(0.03) => break Ok(()),
            None => {}
        }
    };
    if held.is_some() { MOUSED.store(false, Relaxed); HELD.fetch_sub(1, Relaxed); }
    r
}

/// Typing stopped halfway because the user began to.
fn cut_off(n: Option<usize>) -> String {
    let how = n.map_or("part of the text was typed".into(), |n| format!("only the first {n} characters were typed"));
    format!("The user started typing, so {how}. Take a screenshot to see where things are, then carry on from there.")
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Pt { x: f64, y: f64 }
#[repr(C)]
#[derive(Clone, Copy)]
struct Rc { x: f64, y: f64, w: f64, h: f64 }
type Ref = *mut c_void;

#[link(name = "ApplicationServices", kind = "framework")]
extern "C" {
    fn CGMainDisplayID() -> u32;
    fn CGDisplayBounds(d: u32) -> Rc;
    fn CGPreflightScreenCaptureAccess() -> bool;
    fn CGRequestScreenCaptureAccess() -> bool;
    fn CGPreflightPostEventAccess() -> bool;
    fn CGRequestPostEventAccess() -> bool;
    fn AXIsProcessTrusted() -> bool;
    fn AXUIElementCreateSystemWide() -> Ref;
    fn AXUIElementSetMessagingTimeout(e: Ref, secs: f32) -> i32;
    fn AXUIElementCopyAttributeValue(e: Ref, name: *const c_void, out: *mut Ref) -> i32;
    fn CFGetTypeID(r: Ref) -> usize;
    fn CFStringGetTypeID() -> usize;
    fn CGEventCreate(s: Ref) -> Ref;
    fn CGEventGetLocation(e: Ref) -> Pt;
    fn CGEventCreateMouseEvent(s: Ref, kind: u32, p: Pt, button: u32) -> Ref;
    fn CGEventCreateKeyboardEvent(s: Ref, code: u16, down: bool) -> Ref;
    fn CGEventCreateScrollWheelEvent2(s: Ref, unit: u32, n: u32, a: i32, b: i32, c: i32) -> Ref;
    fn CGEventKeyboardSetUnicodeString(e: Ref, n: usize, s: *const u16);
    fn CGEventSetIntegerValueField(e: Ref, field: u32, v: i64);
    fn CGEventSetFlags(e: Ref, f: u64);
    fn CGEventPost(tap: u32, e: Ref);
    fn CFRelease(r: Ref);
}

/// These only draw on the screen, so they never need asking about.
pub const FREE: [&str; 2] = ["show", "caption_look"];
const CLICK_STATE: u32 = 1;
const USER_DATA: u32 = 42;

pub fn tools() -> Value {
    let n = json!({"type":"number"});
    let s = json!({"type":"string"});
    let t = |name: &str, d: &str, props: Value, req: &[&str]| {
        json!({"name":name,"description":d,"inputSchema":{"type":"object","properties":props,"required":req}})
    };
    let mark = json!({"type":"object","required":["shape","x","y"],"properties":{"shape":{"type":"string","enum":["circle","box","arrow","pointer","underline","note"]},"x":n,"y":n,"x2":n,"y2":n,"text":s,"color":s}});
    let step = json!({"type":"object","required":["action"],"properties":{"action":{"type":"string","enum":["click","drag","scroll","type_text","press_key","open_app","wait"]},
        "x":n,"y":n,"x2":n,"y2":n,"button":{"type":"string","enum":["left","right"]},"count":{"type":"integer"},"lines":{"type":"integer"},"text":s,"keys":s,"name":s,"seconds":n}});
    json!([
        t("do", "The fast way to use the Mac: does several steps in a row, then gives back a picture of the screen. Each step takes the same things as the tool with its name. Put in every step you are already sure of; stop where you need to see what happened. doing: two to four words for the user, such as Writing the email.",
          json!({"steps":{"type":"array","minItems":1,"maxItems":30,"items":step},"doing":s}), &["steps"]),
        t("show", "Draws on top of the user's screen to show them something: circle or pointer at x,y; box, arrow and underline from x,y to x2,y2 (an arrow points at x2,y2); note is only text. text is a short label. Positions as in the screenshot. clear removes what was drawn before. It goes by itself after a while.",
          json!({"marks":{"type":"array","maxItems":12,"items":mark},"clear":{"type":"boolean"}}), &[]),
        t("caption_look", "Changes how your answers look on the screen. Colours are names such as green, or #rrggbb.", json!({"background":s,"text":s}), &[]),
        t("screenshot", "Take a picture of the main screen. Positions for the other tools are pixels in this picture, from its top left.", json!({}), &[]),
        t("click", "Click at a position. button is left or right. count 2 is a double-click.",
          json!({"x":n,"y":n,"button":{"type":"string","enum":["left","right"]},"count":{"type":"integer","minimum":1,"maximum":3}}), &["x","y"]),
        t("drag", "Press at x,y, drag to x2,y2 and let go.", json!({"x":n,"y":n,"x2":n,"y2":n}), &["x","y","x2","y2"]),
        t("scroll", "Scroll at a position. Positive lines scroll down.", json!({"x":n,"y":n,"lines":{"type":"integer"}}), &["x","y","lines"]),
        t("type_text", "Type text into whatever has the keyboard focus. A line break presses Return.", json!({"text":s}), &["text"]),
        t("press_key", "Press a key or shortcut, such as return, escape, cmd+c or cmd+shift+t.", json!({"keys":s}), &["keys"]),
        t("open_app", "Open a Mac app by name, or bring it to the front.", json!({"name":s}), &["name"]),
        t("wait", "Wait for the screen to settle, up to 10 seconds.", json!({"seconds":n}), &["seconds"]),
    ])
}

/// Picture width: small enough to read quickly, never wider than the screen in points.
fn shot_width(screen: f64) -> f64 { screen.min(1280.0) }

fn screen() -> Rc { unsafe { CGDisplayBounds(CGMainDisplayID()) } }

/// The spot an action touches, in top-left screen points.
pub fn target(input: &Value, x: &str, y: &str) -> Option<(f64, f64)> {
    let (x, y, b) = (input[x].as_f64()?, input[y].as_f64()?, screen());
    let k = b.w / shot_width(b.w);
    Some((b.x + x * k, b.y + y * k))
}

fn covered(p: (f64, f64)) -> bool {
    BOX.lock().unwrap().is_some_and(|[x, y, w, h]| p.0 >= x && p.0 <= x + w && p.1 >= y && p.1 <= y + h)
}

fn post(e: Ref) {
    unsafe {
        if e.is_null() { return }
        CGEventSetIntegerValueField(e, USER_DATA, MARK);
        CGEventPost(0, e);
        CFRelease(e);
    }
}

fn pause(ms: u64) { std::thread::sleep(Duration::from_millis(ms)) }

fn mouse(kind: u32, p: (f64, f64), button: u32, clicks: i64) {
    unsafe {
        let e = CGEventCreateMouseEvent(std::ptr::null_mut(), kind, Pt { x: p.0, y: p.1 }, button);
        if e.is_null() { return }
        CGEventSetIntegerValueField(e, CLICK_STATE, clicks);
        post(e);
    }
}

fn key(code: u16, flags: u64) {
    for down in [true, false] {
        unsafe {
            let e = CGEventCreateKeyboardEvent(std::ptr::null_mut(), code, down);
            if e.is_null() { return }
            CGEventSetFlags(e, flags);
            post(e);
        }
        pause(8);
    }
}

/// "cmd+shift+t" -> (key code, modifier flags), for a US key layout.
pub fn parse_keys(s: &str) -> Option<(u16, u64)> {
    let mut flags = 0;
    let mut code = None;
    let s = s.to_lowercase();
    let parts: Vec<&str> = if s == "+" { vec!["="] } else { s.split('+').map(str::trim).collect() };
    for p in parts {
        match p {
            "cmd" | "command" | "meta" => flags |= 0x100000,
            "shift" => flags |= 0x20000,
            "opt" | "option" | "alt" => flags |= 0x80000,
            "ctrl" | "control" => flags |= 0x40000,
            k if code.is_none() => code = Some(key_code(k)?),
            _ => return None,
        }
    }
    Some((code?, flags))
}

fn key_code(k: &str) -> Option<u16> {
    const CHARS: &str = "asdfhgzxcv§bqweryt123465=97-80]ou[ip\0lj'k;\\,/nm.";
    let mut it = k.chars();
    if let (Some(c), None) = (it.next(), it.next()) {
        return if c == '`' { Some(50) } else { CHARS.chars().position(|x| x == c && c != '\0').map(|i| i as u16) };
    }
    Some(match k {
        "return" | "enter" => 36, "tab" => 48, "space" => 49, "delete" | "backspace" => 51,
        "escape" | "esc" => 53, "forwarddelete" | "forward_delete" => 117, "home" => 115, "end" => 119,
        "pageup" | "page_up" => 116, "pagedown" | "page_down" => 121,
        "left" => 123, "right" => 124, "down" => 125, "up" => 126,
        "f1" => 122, "f2" => 120, "f3" => 99, "f4" => 118, "f5" => 96, "f6" => 97,
        "f7" => 98, "f8" => 100, "f9" => 101, "f10" => 109, "f11" => 103, "f12" => 111,
        _ => return None,
    })
}

pub fn base64(b: &[u8]) -> String {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(b.len() * 4 / 3 + 4);
    for c in b.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..4 {
            out.push(if i <= c.len() { A[(n >> (18 - 6 * i)) as usize & 63] as char } else { '=' });
        }
    }
    out
}

/// Has a fresh copy of Updraft do one thing; None if it isn't allowed to either.
/// macOS keeps answering a running app with what it was allowed when it opened, so only a new one
/// notices a switch the user has turned on since.
fn fresh(name: &str, a: &Value, stop: &AtomicBool) -> Option<Result<Value, String>> {
    let mut c = Command::new(std::env::current_exe().ok()?).arg("--act")
        .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok()?;
    let (spot, began) = (*BOX.lock().unwrap(), Instant::now());
    let sent = c.stdin.take().is_some_and(|mut i| write!(i, "{}", json!({"name":name,"arguments":a,"box":spot,"pace":sky::PACE.load(Relaxed)})).is_ok());
    while sent && matches!(c.try_wait(), Ok(None)) {
        // Only typing takes long enough to stop halfway; a drag must let go of the mouse button.
        let cut = typed_since(began);
        if name == "type_text" && (cut || stop.load(Relaxed)) {
            let _ = c.kill();
            let _ = c.wait();
            return Some(Err(if cut { cut_off(None) } else { "Stopped.".into() }));
        }
        pause(4);
    }
    let mut s = String::new();
    c.stdout.take()?.read_to_string(&mut s).ok()?;
    let v: Value = serde_json::from_str(&s).ok()?;
    if v["allowed"] != true { return None }
    Some(v["error"].as_str().map_or(Ok(v["done"].clone()), |e| Err(e.into())))
}

/// The fresh copy's side of it: one thing, then it ends.
pub fn act_once() {
    let mut s = String::new();
    let _ = std::io::stdin().read_to_string(&mut s);
    let v: Value = serde_json::from_str(&s).unwrap_or_default();
    *BOX.lock().unwrap() = serde_json::from_value(v["box"].clone()).ok();
    if let Some(p) = v["pace"].as_u64() { sky::PACE.store(p as usize, Relaxed) }
    let name = v["name"].as_str().unwrap_or("");
    let allowed = unsafe { if name == "see" { CGPreflightScreenCaptureAccess() } else { CGPreflightPostEventAccess() || AXIsProcessTrusted() } };
    let r = if !allowed || name == "see" { Ok(Value::Null) } else { press(name, &v["arguments"], &AtomicBool::new(false)) };
    println!("{}", match r {
        Ok(d) => json!({"allowed":allowed,"done":d}),
        Err(e) => json!({"allowed":allowed,"error":e}),
    });
}

/// Test only: clicks a spot and types there for real, first from this process, then through a fresh copy.
pub fn clicktest(spot: &str) {
    let mut p = spot.split(',').filter_map(|n| n.parse::<f64>().ok());
    let (Some(x), Some(y)) = (p.next(), p.next()) else { return println!("no spot") };
    let k = shot_width(screen().w) / screen().w;
    let (post_ok, ax) = unsafe { (CGPreflightPostEventAccess(), AXIsProcessTrusted()) };
    println!("macOS says: clicking {post_ok}, accessibility {ax}, screen {}", unsafe { CGPreflightScreenCaptureAccess() });
    let was = unsafe { let e = CGEventCreate(std::ptr::null_mut()); let p = CGEventGetLocation(e); CFRelease(e); p };
    let go = AtomicBool::new(false);
    for (name, a, b) in [("click", json!({"x":x * k,"y":y * k}), json!({"x":x * k,"y":y * k})), ("type_text", json!({"text":"here"}), json!({"text":"copy"}))] {
        println!("{name} from this process: {:?}", act(name, &a, &go).is_ok());
        pause(300);
        println!("{name} from a fresh copy: {:?}", fresh(name, &b, &go));
        pause(300);
    }
    println!("fresh copy sees the screen: {}", fresh("see", &Value::Null, &go).is_some());
    mouse(5, (was.x, was.y), 0, 0);
}

/// The main screen as JPEG, without starting another program: about four times as fast. None: macOS doesn't offer it.
fn quick_picture() -> Option<Vec<u8>> {
    use objc2::AnyThread;
    use objc2_app_kit::{NSBitmapImageFileType, NSBitmapImageRep, NSImageCompressionFactor};
    use objc2_foundation::{NSDictionary, NSNumber};
    extern "C" {
        fn dlsym(h: Ref, n: *const std::ffi::c_char) -> Ref;
        fn CGColorSpaceCreateDeviceRGB() -> Ref;
        fn CGBitmapContextCreate(data: Ref, w: usize, h: usize, bits: usize, row: usize, space: Ref, info: u32) -> Ref;
        fn CGContextDrawImage(c: Ref, r: Rc, i: Ref);
        fn CGBitmapContextCreateImage(c: Ref) -> Ref;
        fn CGImageGetWidth(i: Ref) -> usize;
        fn CGImageGetHeight(i: Ref) -> usize;
    }
    objc2::rc::autoreleasepool(|_| unsafe {
        let f = dlsym(-2isize as Ref, c"CGWindowListCreateImage".as_ptr());
        if f.is_null() { return None }
        let f: extern "C" fn(Rc, u32, u32, u32) -> Ref = std::mem::transmute(f);
        let b = screen();
        let i = f(b, 1, 0, 0);
        if i.is_null() { return None }
        let w = shot_width(b.w) as usize;
        let h = (w as f64 * CGImageGetHeight(i) as f64 / CGImageGetWidth(i).max(1) as f64).round() as usize;
        let space = CGColorSpaceCreateDeviceRGB();
        let c = CGBitmapContextCreate(std::ptr::null_mut(), w, h, 8, 0, space, 5);
        CFRelease(space);
        if c.is_null() { CFRelease(i); return None }
        CGContextDrawImage(c, Rc { x: 0.0, y: 0.0, w: w as f64, h: h as f64 }, i);
        CFRelease(i);
        let small = CGBitmapContextCreateImage(c);
        CFRelease(c);
        if small.is_null() { return None }
        let rep = NSBitmapImageRep::initWithCGImage(NSBitmapImageRep::alloc(), &*(small as *const objc2_core_graphics::CGImage));
        let q = NSNumber::new_f64(0.7);
        let d = rep.representationUsingType_properties(NSBitmapImageFileType::JPEG, &NSDictionary::from_slices(&[NSImageCompressionFactor], &[&**q as &objc2::runtime::AnyObject]));
        CFRelease(small);
        d.map(|d| d.to_vec()).filter(|d| !d.is_empty())
    })
}

/// Several steps in a row, and a look at the result.
fn act_all(a: &Value, stop: &AtomicBool) -> Result<Value, String> {
    let steps = a["steps"].as_array().filter(|s| !s.is_empty()).ok_or("steps is missing")?;
    for (n, s) in steps.iter().enumerate() {
        let name = s["action"].as_str().unwrap_or("");
        if !["click", "drag", "scroll", "type_text", "press_key", "open_app", "wait"].contains(&name) { return Err(format!("Step {}: there is no action called {name}. {n} steps were done.", n + 1)) }
        if stop.load(Relaxed) { return Err("Stopped.".into()) }
        act(name, s, stop).map_err(|e| format!("Step {} ({name}): {e} The {n} steps before it were done.", n + 1))?;
        // An app needs a moment to come up before it can be typed into.
        if name == "open_app" && n + 1 < steps.len() { pause(500) }
    }
    if !matches!(steps.last().and_then(|s| s["action"].as_str()), Some("wait")) { pause(200) }
    let mut out = vec![json!({"type":"text","text":format!("Did all {} steps. This is the screen now.", steps.len())})];
    match screenshot() { Ok(p) => out.extend(p.as_array().cloned().unwrap_or_default()), Err(e) => out.push(json!({"type":"text","text":e})) }
    Ok(out.into())
}

fn screenshot() -> Result<Value, String> {
    if !unsafe { CGPreflightScreenCaptureAccess() } && fresh("see", &Value::Null, &AtomicBool::new(false)).is_none() {
        unsafe { CGRequestScreenCaptureAccess() };
        return Err("Updraft isn't allowed to see the screen yet. Ask the user to turn on Updraft in System Settings > Privacy & Security > Screen & System Audio Recording, then try again. It works as soon as the switch is on, without reopening Updraft.".into());
    }
    if let Some(d) = unsafe { CGPreflightScreenCaptureAccess() }.then(quick_picture).flatten() { return Ok(json!([{"type":"image","data":base64(&d),"mimeType":"image/jpeg"}])) }
    let f = std::env::temp_dir().join(format!("updraft-{}.jpg", std::process::id()));
    let b = screen();
    let ok = Command::new("/usr/sbin/screencapture").args(["-x", "-m", "-t", "jpg"]).arg(&f).status().is_ok_and(|s| s.success())
        && Command::new("/usr/bin/sips").args(["--resampleWidth", &format!("{}", shot_width(b.w) as i64)]).arg(&f)
            .stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status().is_ok_and(|s| s.success());
    let data = std::fs::read(&f);
    let _ = std::fs::remove_file(&f);
    match data {
        Ok(d) if ok => Ok(json!([{"type":"image","data":base64(&d),"mimeType":"image/jpeg"}])),
        _ => Err("The screenshot failed.".into()),
    }
}

/// The screen as base64 JPEG, for a question about it.
pub fn picture() -> Result<String, String> { screenshot().and_then(|v| v[0]["data"].as_str().map(String::from).ok_or("The screenshot failed.".into())) }

/// The text selected in whatever app is in front.
pub fn selected() -> Result<Option<String>, &'static str> {
    use objc2::rc::Retained;
    use objc2_app_kit::{NSPasteboard, NSPasteboardItem, NSPasteboardTypeString, NSPasteboardWriting};
    use objc2_foundation::{ns_string, NSArray, NSString};
    if !unsafe { AXIsProcessTrusted() || CGPreflightPostEventAccess() } { return Err("Needs Accessibility permission") }
    unsafe fn get(e: Ref, name: &NSString) -> Option<Ref> {
        let mut out = std::ptr::null_mut();
        (unsafe { AXUIElementCopyAttributeValue(e, name as *const NSString as *const c_void, &mut out) } == 0 && !out.is_null()).then_some(out)
    }
    let told = unsafe {
        let all = AXUIElementCreateSystemWide();
        AXUIElementSetMessagingTimeout(all, 0.4);
        let text = get(all, ns_string!("AXFocusedUIElement")).and_then(|f| {
            let t = get(f, ns_string!("AXSelectedText"));
            CFRelease(f);
            t
        }).and_then(|t| if CFGetTypeID(t) == CFStringGetTypeID() { Retained::from_raw(t as *mut NSString).map(|s| s.to_string()) } else { CFRelease(t); None });
        CFRelease(all);
        text
    };
    if let Some(t) = told.filter(|t| !t.trim().is_empty()) { return Ok(Some(t)) }
    // Many apps don't tell: copy it, read it, and put back what was on the clipboard.
    let p = NSPasteboard::generalPasteboard();
    let before: Vec<Retained<NSPasteboardItem>> = p.pasteboardItems().map(|v| v.iter().map(|i| {
        let n = NSPasteboardItem::new();
        for t in i.types().iter() { if let Some(d) = i.dataForType(&t) { n.setData_forType(&d, &t); } }
        n
    }).collect()).unwrap_or_default();
    let count = p.changeCount();
    key(8, 0x100000);
    for _ in 0..25 { if p.changeCount() != count { break } pause(20) }
    if p.changeCount() == count { return Ok(None) }
    pause(20);
    let t = p.stringForType(unsafe { NSPasteboardTypeString }).map(|s| s.to_string());
    p.clearContents();
    let back: Vec<Retained<objc2::runtime::ProtocolObject<dyn NSPasteboardWriting>>> = before.into_iter().map(objc2::runtime::ProtocolObject::from_retained).collect();
    if !back.is_empty() { p.writeObjects(&NSArray::from_retained_slice(&back)); }
    Ok(t.filter(|t| !t.trim().is_empty()))
}

fn act(name: &str, a: &Value, stop: &AtomicBool) -> Result<Value, String> {
    let done = |s: &str| Ok(json!([{"type":"text","text":s}]));
    match name {
        "screenshot" => return screenshot(),
        "do" => return act_all(a, stop),
        "show" => {
            let m = sky::marks(a)?;
            let clear = a["clear"] == true;
            if m.is_empty() && !clear { return Err("marks is missing".into()) }
            sky::tell(sky::Cmd::Show(m, clear));
            return done("It's on the screen.");
        }
        "caption_look" => {
            let pick = |k: &str| -> Result<Option<String>, String> { match a[k].as_str() { Some(c) if sky::color(c).is_none() => Err(format!("I don't know the colour {c}. Use a common name or #rrggbb.")), c => Ok(c.map(String::from)) } };
            sky::tell(sky::Cmd::Look(pick("background")?, pick("text")?));
            return done("Changed. It shows with your next answer.");
        }
        "wait" => {
            let end = std::time::Instant::now() + Duration::from_secs_f64(a["seconds"].as_f64().unwrap_or(1.0).clamp(0.0, 10.0));
            while std::time::Instant::now() < end && !stop.load(Relaxed) { pause(50) }
            return done("Waited.");
        }
        "open_app" => {
            let n = a["name"].as_str().ok_or("name is missing")?;
            hold(stop);
            if stop.load(Relaxed) { return Err("Stopped.".into()) }
            let o = Command::new("/usr/bin/open").args(["-a", n]).output().map_err(|e| e.to_string())?;
            return if o.status.success() { done("Opened.") } else { Err(String::from_utf8_lossy(&o.stderr).trim().into()) };
        }
        _ => {}
    }
    // The user may have moved on while this waited, so what it was aimed at may be gone.
    if hold(stop) { return Err(if stop.load(Relaxed) { "Stopped." } else { "The user was typing, so this wasn't done yet. The screen may have changed: take a new screenshot, then carry on." }.into()) }
    if ["click", "drag", "scroll"].contains(&name) {
        if let Some(p) = target(a, "x", "y") {
            approach(p, stop)?;
            if covered(p) { pause(250) } // the glowing shape is moving out of the way
            if name != "scroll" { sky::tell(sky::Cmd::Press) }
            if let Some(q) = target(a, "x2", "y2").filter(|_| name == "drag") { sky::tell(sky::Cmd::Go { x: q.0, y: q.1, secs: 0.25 }) }
        }
    }
    if unsafe { CGPreflightPostEventAccess() } { return press(name, a, stop) }
    fresh(name, a, stop).unwrap_or_else(|| {
        unsafe { CGRequestPostEventAccess() };
        Err("Updraft isn't allowed to click or type yet. Ask the user to turn on Updraft in System Settings > Privacy & Security > Accessibility, then try again. It works as soon as the switch is on, without reopening Updraft.".into())
    })
}

/// Clicks, drags, scrolls and typing.
fn press(name: &str, a: &Value, stop: &AtomicBool) -> Result<Value, String> {
    let at = |x, y| -> Result<(f64, f64), String> {
        let p = target(a, x, y).ok_or("the position is missing")?;
        let b = screen();
        if p.0 < b.x || p.1 < b.y || p.0 >= b.x + b.w || p.1 >= b.y + b.h { return Err("That position is off the screen.".into()) }
        if covered(p) { return Err("The Updraft window covers that spot. Ask the user to move it.".into()) }
        Ok(p)
    };
    match name {
        "click" => {
            let p = at("x", "y")?;
            let (down, up, b) = if a["button"] == "right" { (3, 4, 1) } else { (1, 2, 0) };
            mouse(5, p, 0, 0);
            pause(15);
            for n in 1..=a["count"].as_i64().unwrap_or(1).clamp(1, 3) {
                mouse(down, p, b, n);
                pause(15);
                mouse(up, p, b, n);
                pause(20);
            }
        }
        "drag" => {
            let (p, q) = (at("x", "y")?, at("x2", "y2")?);
            mouse(5, p, 0, 0);
            mouse(1, p, 0, 1);
            for i in 1..=20 {
                let k = i as f64 / 20.0;
                mouse(6, (p.0 + (q.0 - p.0) * k, p.1 + (q.1 - p.1) * k), 0, 1);
                pause(12);
            }
            mouse(2, q, 0, 1);
        }
        "scroll" => {
            mouse(5, at("x", "y")?, 0, 0);
            pause(30);
            let n = a["lines"].as_i64().unwrap_or(0).clamp(-200, 200) as i32;
            post(unsafe { CGEventCreateScrollWheelEvent2(std::ptr::null_mut(), 1, 1, -n, 0, 0) });
        }
        "type_text" => {
            let began = Instant::now();
            for (n, c) in a["text"].as_str().ok_or("text is missing")?.chars().enumerate() {
                if typed_since(began) { return Err(cut_off(Some(n))) }
                if stop.load(Relaxed) { return Err("Stopped.".into()) }
                match c {
                    '\n' => key(36, 0),
                    '\t' => key(48, 0),
                    '\r' => {}
                    _ => for down in [true, false] {
                        let mut u = [0u16; 2];
                        let u = c.encode_utf16(&mut u);
                        unsafe {
                            let e = CGEventCreateKeyboardEvent(std::ptr::null_mut(), 0, down);
                            if e.is_null() { continue }
                            CGEventSetFlags(e, 0);
                            CGEventKeyboardSetUnicodeString(e, u.len(), u.as_ptr());
                            post(e);
                        }
                        if down { pause(1) } else { pause(sky::pace().3) }
                    },
                }
            }
        }
        "press_key" => {
            let k = a["keys"].as_str().ok_or("keys is missing")?;
            let (code, flags) = parse_keys(k).ok_or(format!("I don't know the key {k}."))?;
            key(code, flags);
        }
        _ => return Err(format!("There is no tool called {name}.")),
    }
    pause(sky::pace().2);
    Ok(json!([{"type":"text","text":"Done."}]))
}

/// The opening messages of a tool server: who it is and what it offers.
pub fn hello(m: &Value, name: &str, tools: &Value) -> Value {
    let result = match m["method"].as_str().unwrap_or("") {
        "initialize" => json!({"protocolVersion": m["params"]["protocolVersion"], "capabilities": {"tools":{}}, "serverInfo": {"name":name,"version":"1.0"}}),
        "tools/list" => json!({"tools": tools}),
        _ => json!({}),
    };
    json!({"jsonrpc":"2.0","id":m.get("id").cloned().unwrap_or(json!(0)),"result":result})
}

/// Carries out one tool call.
pub fn answer(m: &Value, stop: &AtomicBool) -> Value {
    let result = match m["method"].as_str().unwrap_or("") {
        "tools/call" => {
            let r = if stop.load(Relaxed) { Err("Stopped.".into()) } else {
                act(m["params"]["name"].as_str().unwrap_or(""), &m["params"]["arguments"], stop)
            };
            match r {
                Ok(c) => json!({"content": c}),
                Err(e) => json!({"content": [{"type":"text","text":e}], "isError": true}),
            }
        }
        _ => json!({}),
    };
    json!({"jsonrpc":"2.0","id":m.get("id").cloned().unwrap_or(json!(0)),"result":result})
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn keys() {
        assert_eq!(parse_keys("cmd+c"), Some((8, 0x100000)));
        assert_eq!(parse_keys("Cmd+Shift+T"), Some((17, 0x120000)));
        for (k, c) in [("a", 0), ("v", 9), ("b", 11), ("q", 12), ("1", 18), ("0", 29), ("p", 35), ("l", 37), ("m", 46), (".", 47), ("return", 36)] {
            assert_eq!(parse_keys(k), Some((c, 0)), "{k}");
        }
        assert_eq!(parse_keys("cmd+nonsense"), None);
        assert_eq!(parse_keys("cmd"), None);
    }
    #[test]
    fn b64() {
        for (a, b) in [("", ""), ("M", "TQ=="), ("Ma", "TWE="), ("Man", "TWFu"), ("Many", "TWFueQ==")] {
            assert_eq!(base64(a.as_bytes()), b);
        }
    }
    #[test]
    fn waits_while_the_user_types() {
        let go = AtomicBool::new(false);
        assert!(!hold(&go));
        key_pressed();
        assert!(typing() && typed_since(Instant::now() - Duration::from_secs(1)));
        let t = Instant::now();
        // Held back, then handed back without clicking.
        let r = answer(&json!({"id":4,"method":"tools/call","params":{"name":"click","arguments":{"x":1,"y":1}}}), &go);
        assert!(r["result"]["isError"] == true && r["result"]["content"][0]["text"].as_str().unwrap().contains("was typing"));
        assert!(t.elapsed().as_secs_f64() > REST - 0.3 && !typing());
        DRAFT.store(true, Relaxed);
        assert!(typing()); // still thinking about the message
        assert!(hold(&AtomicBool::new(true))); // Stop gets through
        DRAFT.store(false, Relaxed);
    }
    #[test]
    fn several_steps() {
        let go = AtomicBool::new(false);
        let r = |s: Value| act_all(&json!({"steps":s}), &go);
        assert!(r(json!([])).is_err());
        assert!(r(json!([{"action":"wait","seconds":0},{"action":"do"}])).unwrap_err().starts_with("Step 2: there is no action called do. 1 steps"));
        assert!(act_all(&json!({"steps":[{"action":"wait"}]}), &AtomicBool::new(true)).is_err());
        assert!(act("caption_look", &json!({"background":"nonsense"}), &go).is_err() && act("show", &json!({}), &go).is_err());
    }
    #[test]
    fn stopped_tools_do_nothing() {
        let r = answer(&json!({"id":3,"method":"tools/call","params":{"name":"click","arguments":{"x":1,"y":1}}}), &AtomicBool::new(true));
        assert_eq!(r["result"]["isError"], true);
        assert_eq!(r["id"], 3);
    }
}

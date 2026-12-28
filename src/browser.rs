//! A browser window an agent can drive, built on the WebKit that comes with macOS.
use crate::mac::base64;
use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject};
use objc2::{msg_send, sel, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::*;
use objc2_foundation::*;
use serde_json::{json, Value};
use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;
use std::time::{Duration, Instant};

#[link(name = "WebKit", kind = "framework")]
extern "C" {}

/// Letters of page text in one answer.
const PART: usize = 9000;

pub fn tools() -> Value {
    let (s, n, b) = (json!({"type":"string"}), json!({"type":"integer"}), json!({"type":"boolean"}));
    let t = |name: &str, d: &str, props: Value, req: &[&str]| json!({"name":name,"description":d,"inputSchema":{"type":"object","properties":props,"required":req}});
    json!([
        t("open", "Open a web address in your browser window. Answers with the page: its words, with every link, button and field numbered like [12].", json!({"url":s}), &["url"]),
        t("read", "Read the page again, for example after it changed. Long pages come in parts; part starts at 1.", json!({"part":n}), &[]),
        t("click", "Click the item with this number on the page you last read. Answers with the page afterwards.", json!({"item":n}), &["item"]),
        t("type", "Replace what is in a field, or pick a menu's choice by its words. enter presses Return afterwards, which usually sends a search or form.", json!({"item":n,"text":s,"enter":b}), &["item","text"]),
        t("scroll", "Scroll the page, to load more of it. up scrolls back.", json!({"up":b}), &[]),
        t("back", "Go back one page.", json!({}), &[]),
        t("look", "Take a picture of what the window shows, for things words can't tell you, such as images and layout.", json!({}), &[]),
    ])
}

/// These only look, so they never need asking about.
pub const FREE: [&str; 4] = ["read", "scroll", "back", "look"];

const READ: &str = r##"(() => {
const U = window.__updraft = window.__updraft || {}; U.els = [];
const out = [], labels = [], skip = new Set(['SCRIPT','STYLE','NOSCRIPT','TEMPLATE','SVG','HEAD','META','LINK','OBJECT']);
const tidy = s => (s || '').replace(/\s+/g, ' ').trim();
const label = e => { const pic = e.querySelector && e.querySelector('img[alt],svg[aria-label]');
  return tidy(e.getAttribute('aria-label') || (e.labels && e.labels[0] && e.labels[0].innerText) || (/^(INPUT|TEXTAREA|SELECT)$/.test(e.tagName) ? '' : e.innerText) || e.placeholder || e.title || e.alt
    || (pic && (pic.getAttribute('alt') || pic.getAttribute('aria-label'))) || (e.tagName === 'INPUT' && /^(button|submit|reset)$/.test(e.type) ? e.value : '') || e.name || '').slice(0, 90) };
const kind = e => { const t = e.tagName, r = e.getAttribute('role') || '';
  if (t === 'INPUT') { if (e.type === 'hidden') return ''; if (/^(button|submit|reset|image)$/.test(e.type)) return 'button'; if (/^(checkbox|radio)$/.test(e.type)) return e.type + (e.checked ? ' (on)' : ' (off)'); return e.type === 'file' ? 'file picker' : 'field' }
  if (t === 'SELECT') return 'menu'; if (t === 'TEXTAREA' || /^(textbox|searchbox|combobox)$/.test(r) && t !== 'BUTTON') return 'field';
  if (e.isContentEditable && !(e.parentElement && e.parentElement.isContentEditable)) return 'field';
  if (t === 'A' && e.href) return 'link'; if (t === 'BUTTON' || t === 'SUMMARY' || r === 'button') return 'button';
  return /^(link|tab|menuitem|option|checkbox|switch|radio)$/.test(r) ? r + (e.getAttribute('aria-checked') === 'true' || e.getAttribute('aria-selected') === 'true' ? ' (on)' : '') : '' };
U.secret = e => e.type === 'password' || /cc-|one-time-code|password/.test(e.autocomplete || '') || /card.?(num|no\b)|cvv|cvc|security.?code|\bssn\b|social.?security|iban|routing.?num|passcode|\botp\b/i.test([e.name, e.id, label(e)].join(' '));
const walk = n => {
  if (n.nodeType === 3) { const s = tidy(n.data); if (s) out.push(s); return }
  if (n.nodeType !== 1 && n.nodeType !== 9 && n.nodeType !== 11) return;
  if (n.nodeType !== 1) { for (const c of n.childNodes) walk(c); return }
  if (skip.has(n.tagName.toUpperCase()) || n.getAttribute('aria-hidden') === 'true' && !n.querySelector('a,button,input')) return;
  const st = getComputedStyle(n); if (st.display === 'none' || st.visibility === 'hidden' && !n.children.length) return;
  const k = kind(n);
  if (k) {
    const r = n.getBoundingClientRect(); if (r.width < 1 || r.height < 1) { if (k !== 'link') return; }
    const i = U.els.push(n) - 1, l = label(n); let v = '';
    if (k === 'field') { const x = tidy(n.value || (n.isContentEditable ? n.innerText : '')); v = U.secret(n) ? ' (private, for the user to fill in)' : x ? ' = "' + x.slice(0, 80) + '"' : '' }
    if (k === 'menu') v = ' = "' + tidy((n.selectedOptions[0] || {}).text) + '", choices: ' + [...n.options].slice(0, 40).map(o => tidy(o.text)).join(' | ');
    labels.push(k + ' "' + l + '"'); out.push('[' + i + '] ' + k + ' "' + l + '"' + v + (n.disabled ? ' (off)' : ''), '\n'); return }
  const block = !/^(inline|contents)/.test(st.display);
  if (block) out.push('\n'); if (/^H[1-6]$/.test(n.tagName)) out.push('#');
  if (n.tagName === 'IFRAME') { try { if (n.contentDocument && n.contentDocument.body) walk(n.contentDocument.body) } catch (e) {} }
  else if (n.tagName === 'IMG') { if (n.alt) out.push('(picture: ' + tidy(n.alt).slice(0, 90) + ')') }
  else for (const c of (n.shadowRoot || n).childNodes) walk(c);
  if (block) out.push('\n') };
if (document.body) walk(document.body);
return JSON.stringify({ title: document.title, url: location.href, labels, text: out.join(' ').replace(/ *\n */g, '\n').replace(/\n{2,}/g, '\n').trim() });
})()"##;

const CLICK: &str = r##"(i => { const U = window.__updraft, e = U && U.els && U.els[i]; if (!e || !e.isConnected) return '!That item is no longer on the page. Read it again.';
if (e.type === 'file') return '!Only the user can choose files. Ask them to do that part in the browser window.';
e.scrollIntoView({ block: 'center' }); const r = e.getBoundingClientRect(), o = { bubbles: true, cancelable: true, composed: true, clientX: r.x + r.width / 2, clientY: r.y + r.height / 2 };
const go = (C, t, b) => e.dispatchEvent(new C(t, { ...o, buttons: b }));
go(PointerEvent, 'pointerover', 0); go(MouseEvent, 'mouseover', 0); go(PointerEvent, 'pointerdown', 1); go(MouseEvent, 'mousedown', 1); if (e.focus) e.focus();
go(PointerEvent, 'pointerup', 0); go(MouseEvent, 'mouseup', 0); e.click(); return 'Clicked.' })"##;

const TYPE: &str = r##"((i, text, enter) => { const U = window.__updraft, e = U && U.els && U.els[i]; if (!e || !e.isConnected) return '!That item is no longer on the page. Read it again.';
if (U.secret(e)) return '!That field is private. Ask the user to fill it in themselves, in the browser window.';
e.scrollIntoView({ block: 'center' }); if (e.focus) e.focus();
const tell = () => { e.dispatchEvent(new InputEvent('input', { bubbles: true, composed: true, data: text, inputType: 'insertText' })); e.dispatchEvent(new Event('change', { bubbles: true })) };
if (e.tagName === 'SELECT') { const t = text.trim().toLowerCase(), all = [...e.options], o = all.find(o => o.text.trim().toLowerCase() === t) || all.find(o => o.text.toLowerCase().includes(t)); if (!o) return '!There is no such choice.'; e.value = o.value; tell(); return 'Chosen.' }
if (e.tagName === 'INPUT' || e.tagName === 'TEXTAREA') { if (e.readOnly || e.disabled) return '!That field is locked.';
  Object.getOwnPropertyDescriptor((e.tagName === 'INPUT' ? HTMLInputElement : HTMLTextAreaElement).prototype, 'value').set.call(e, text); tell() }
else if (e.isContentEditable) { document.execCommand('selectAll'); document.execCommand('insertText', false, text) } else return '!That item is not a field.';
if (enter) { const k = { key: 'Enter', code: 'Enter', keyCode: 13, which: 13, bubbles: true, cancelable: true, composed: true };
  const go = e.dispatchEvent(new KeyboardEvent('keydown', k)); e.dispatchEvent(new KeyboardEvent('keypress', k)); e.dispatchEvent(new KeyboardEvent('keyup', k)); if (go && e.form && e.tagName === 'INPUT') e.form.requestSubmit() }
return 'Typed.' })"##;

enum Got { Said(Result<String, String>), Picture(Option<Vec<u8>>) }

#[derive(PartialEq)]
enum Stage { New, Acting, Settling, Reading, Shooting }

struct Call { req: String, msg: Value, stage: Stage, end: Instant, calm: Option<Instant>, note: String }

pub struct Web {
    pub view: Retained<NSView>,
    pub win: Retained<NSWindow>,
    pub failed: Option<String>,
    /// The page has a question or a file chooser open for the user, so the agent waits.
    pub paused: bool,
    /// Pop-up messages the page showed.
    pub heard: Vec<String>,
    labels: Vec<String>,
    calls: VecDeque<Call>,
    got: Rc<RefCell<Option<Got>>>,
    who: String,
}

pub struct Answer { pub req: String, pub msg: Value, pub said: Result<Value, String> }

fn class(n: &std::ffi::CStr) -> &'static AnyClass { AnyClass::get(n).expect("WebKit is part of macOS") }

impl Web {
    pub fn new(mtm: MainThreadMarker, who: &str, delegate: &AnyObject) -> Web {
        let r = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(1080.0, 760.0));
        unsafe {
            let conf: Retained<AnyObject> = msg_send![class(c"WKWebViewConfiguration"), new];
            // The usual ending for a WebKit browser; without it many sites send a cut-down page.
            let _: () = msg_send![&conf, setApplicationNameForUserAgent: ns_string!("Version/26.0 Safari/605.1.15")];
            let raw: objc2::rc::Allocated<AnyObject> = msg_send![class(c"WKWebView"), alloc];
            let view: Retained<AnyObject> = msg_send![raw, initWithFrame: r, configuration: &*conf];
            let _: () = msg_send![&view, setNavigationDelegate: delegate];
            let _: () = msg_send![&view, setUIDelegate: delegate];
            let _: () = msg_send![&view, setAllowsBackForwardNavigationGestures: true];
            // Keeps pages running while other windows cover this one. Not in every macOS, so ask first.
            let covered = sel!(_setWindowOcclusionDetectionEnabled:);
            if msg_send![&view, respondsToSelector: covered] { let _: () = msg_send![&view, _setWindowOcclusionDetectionEnabled: false]; }
            let view: Retained<NSView> = Retained::cast_unchecked(view);
            let style = NSWindowStyleMask::Titled | NSWindowStyleMask::Closable | NSWindowStyleMask::Resizable | NSWindowStyleMask::Miniaturizable;
            let win = NSWindow::initWithContentRect_styleMask_backing_defer(NSWindow::alloc(mtm), r, style, NSBackingStoreType::Buffered, false);
            win.setReleasedWhenClosed(false);
            if crate::hands_off() { win.setLevel(crate::floor()) }
            win.setTitle(&NSString::from_str(&format!("{who}'s browser")));
            win.setContentView(Some(&view));
            win.center();
            let _: () = msg_send![&win, setDelegate: delegate];
            Web { view, win, failed: None, paused: false, heard: vec![], labels: vec![], calls: VecDeque::new(), got: Rc::default(), who: who.into() }
        }
    }

    pub fn is(&self, view: &AnyObject) -> bool { std::ptr::eq(&*self.view as *const NSView as *const AnyObject, view) }
    pub fn busy(&self) -> bool { !self.calls.is_empty() }

    /// Puts the window where the user can see it, or on the screen but see-through: pages stop drawing in a window that isn't there at all.
    pub fn show(&self, in_view: bool) {
        use NSWindowCollectionBehavior as B;
        self.win.setAlphaValue(if in_view { 1.0 } else { 0.0 });
        self.win.setIgnoresMouseEvents(!in_view);
        self.win.setCollectionBehavior(if in_view { B::Default } else { B::CanJoinAllSpaces | B::Stationary | B::IgnoresCycle });
        if in_view { self.win.orderFrontRegardless() } else { self.win.orderBack(None) }
        // Nothing should play sound from a window nobody can see.
        let mute = sel!(_setPageMuted:);
        unsafe { if msg_send![&self.view, respondsToSelector: mute] { let _: () = msg_send![&self.view, _setPageMuted: !in_view as isize]; } }
    }
    /// The user closed the window.
    pub fn closed(&self) -> bool { !self.win.isVisible() && !self.win.isMiniaturized() }
    /// What the agent was still waiting for.
    pub fn unanswered(&mut self) -> Vec<(String, Value)> { self.calls.drain(..).map(|c| (c.req, c.msg)).collect() }
    pub fn in_view(&self) -> bool { self.win.isVisible() && self.win.alphaValue() > 0.0 }
    /// What an item on the page says, for showing before a click is allowed.
    pub fn label(&self, n: i64) -> Option<&str> { self.labels.get(usize::try_from(n).ok()?).map(String::as_str) }

    /// Drops what it was doing, for when the agent is stopped.
    pub fn halt(&mut self) {
        self.calls.clear();
        unsafe { let _: () = msg_send![&self.view, stopLoading]; }
    }

    pub fn call(&mut self, req: String, msg: Value) {
        self.calls.push_back(Call { req, msg, stage: Stage::New, end: Instant::now(), calm: None, note: String::new() });
    }

    fn load(&mut self, url: &str) -> Result<(), String> {
        let url = url.trim();
        let scheme = url.split_once("://").is_some_and(|(s, _)| s.chars().all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c)));
        let url = if scheme { url.to_string() } else if url.starts_with("localhost") || url.starts_with("127.0.0.1") { format!("http://{url}") } else { format!("https://{url}") };
        if !(url.starts_with("https://") || url.starts_with("http://")) { return Err("Only web addresses can be opened.".into()) }
        let u = NSURL::URLWithString(&NSString::from_str(&url)).ok_or("That isn't a web address.")?;
        self.failed = None;
        unsafe { let _: Option<Retained<AnyObject>> = msg_send![&self.view, loadRequest: &*NSURLRequest::requestWithURL(&u)]; }
        Ok(())
    }

    /// Runs in a world of its own: the page can't see or change it.
    fn run(&self, js: &str) {
        let got = self.got.clone();
        *got.borrow_mut() = None;
        let done = RcBlock::new(move |r: *mut AnyObject, e: *mut NSError| {
            let r = unsafe {
                if !e.is_null() { Err((*e).localizedDescription().to_string()) }
                else { Ok((r as *mut NSObject).as_ref().and_then(|o| o.downcast_ref::<NSString>()).map(|s| s.to_string()).unwrap_or_default()) }
            };
            *got.borrow_mut() = Some(Got::Said(r));
        });
        unsafe {
            let world: Retained<AnyObject> = msg_send![class(c"WKContentWorld"), defaultClientWorld];
            let _: () = msg_send![&self.view, evaluateJavaScript: &*NSString::from_str(js), inFrame: std::ptr::null::<AnyObject>(), inContentWorld: &*world, completionHandler: &*done];
        }
    }

    fn shoot(&self) {
        let got = self.got.clone();
        *got.borrow_mut() = None;
        let done = RcBlock::new(move |i: *mut NSImage, _e: *mut NSError| {
            let d = unsafe { i.as_ref() }.and_then(|i| i.TIFFRepresentation()).and_then(|t| NSBitmapImageRep::imageRepWithData(&t))
                .and_then(|r| unsafe { r.representationUsingType_properties(NSBitmapImageFileType::JPEG, &NSDictionary::new()) }).map(|d| d.to_vec());
            *got.borrow_mut() = Some(Got::Picture(d));
        });
        unsafe {
            let conf: Retained<AnyObject> = msg_send![class(c"WKSnapshotConfiguration"), new];
            // Counted in points, so the picture has the same number of pixels on every screen.
            let _: () = msg_send![&conf, setSnapshotWidth: &*NSNumber::new_f64(1080.0 / self.win.backingScaleFactor())];
            let _: () = msg_send![&self.view, takeSnapshotWithConfiguration: &*conf, completionHandler: &*done];
        }
    }

    /// Moves the current call along. Never blocks; call it often while busy.
    pub fn step(&mut self) -> Option<Answer> {
        let now = Instant::now();
        if self.paused {
            self.calls.front_mut()?.end = now + Duration::from_secs(15);
            return None;
        }
        let c = self.calls.front()?;
        let (name, a) = (c.msg["params"]["name"].as_str().unwrap_or("").to_string(), c.msg["params"]["arguments"].clone());
        let act = |js: String| (Some(js), Stage::Acting);
        match c.stage {
            Stage::New => {
                let item = a["item"].as_i64().unwrap_or(-1);
                let (js, next) = match name.as_str() {
                    "open" => match self.load(a["url"].as_str().unwrap_or("")) { Ok(()) => (None, Stage::Settling), Err(e) => return self.done(Err(e)) },
                    "read" | "look" => (None, Stage::Settling),
                    "back" => { unsafe { let _: Option<Retained<AnyObject>> = msg_send![&self.view, goBack]; } (None, Stage::Settling) }
                    "click" => act(format!("{CLICK}({item})")),
                    "type" => act(format!("{TYPE}({item},{},{})", json!(a["text"].as_str().unwrap_or("")), a["enter"] == true)),
                    "scroll" => act(format!("(window.scrollBy(0, innerHeight * {}), 'Scrolled.')", if a["up"] == true { -0.85 } else { 0.85 })),
                    _ => return self.done(Err(format!("There is no tool called {name}."))),
                };
                if let Some(js) = js { self.run(&js) }
                let c = self.calls.front_mut().unwrap();
                (c.stage, c.end) = (next, now + Duration::from_secs(15));
            }
            Stage::Acting => {
                let g = self.got.borrow_mut().take();
                let c = self.calls.front_mut().unwrap();
                match g {
                    Some(Got::Said(Ok(s))) => {
                        if let Some(e) = s.strip_prefix('!') { let e = e.to_string(); return self.done(Err(e)) }
                        c.note = s;
                        c.stage = Stage::Settling;
                    }
                    // The page moved on while the click was still running: that is the click working.
                    Some(_) => c.stage = Stage::Settling,
                    None if now > c.end => c.stage = Stage::Settling,
                    None => {}
                }
            }
            Stage::Settling => {
                let loading: bool = unsafe { msg_send![&self.view, isLoading] };
                if let Some(e) = self.failed.take() { return self.done(Err(format!("The page didn't open: {e}"))) }
                let quick = matches!(name.as_str(), "read" | "look");
                let c = self.calls.front_mut().unwrap();
                if loading { c.calm = None } else if c.calm.is_none() { c.calm = Some(now) }
                let need = if quick { 60 } else { 500 };
                if c.calm.is_some_and(|t| now - t > Duration::from_millis(need)) || now > c.end {
                    c.end = now + Duration::from_secs(10);
                    c.stage = if name == "look" { Stage::Shooting } else { Stage::Reading };
                    if name == "look" { self.shoot() } else { self.run(READ) }
                }
            }
            Stage::Reading | Stage::Shooting => {
                let late = now > c.end;
                let note = c.note.clone();
                let g = self.got.borrow_mut().take();
                match g {
                    Some(Got::Said(Ok(s))) => { let r = self.page(&s, &note, a["part"].as_u64().unwrap_or(1).max(1) as usize); return self.done(r) }
                    Some(Got::Said(Err(e))) => return self.done(Err(format!("The page couldn't be read: {e}"))),
                    Some(Got::Picture(Some(d))) => return self.done(Ok(json!([{"type":"image","data":base64(&d),"mimeType":"image/jpeg"}]))),
                    Some(Got::Picture(None)) => return self.done(Err("The picture didn't come out.".into())),
                    None if late => return self.done(Err("The page isn't answering.".into())),
                    None => {}
                }
            }
        }
        None
    }

    fn done(&mut self, said: Result<Value, String>) -> Option<Answer> {
        let c = self.calls.pop_front()?;
        Some(Answer { req: c.req, msg: c.msg, said })
    }

    fn page(&mut self, s: &str, note: &str, part: usize) -> Result<Value, String> {
        let v: Value = serde_json::from_str(s).map_err(|_| "The page couldn't be read.")?;
        let g = |k: &str| v[k].as_str().unwrap_or("");
        if g("url") == "about:blank" {
            let opening = self.calls.front().is_some_and(|c| c.msg["params"]["name"] == "open");
            return Err(if opening { "The page didn't open." } else { "No page is open yet. Use open first." }.into());
        }
        self.labels = v["labels"].as_array().into_iter().flatten().filter_map(|l| l.as_str().map(Into::into)).collect();
        let heard: String = std::mem::take(&mut self.heard).iter().map(|h| format!("{h}\n")).collect();
        let title = if g("title").is_empty() { g("url") } else { g("title") };
        self.win.setTitle(&NSString::from_str(&format!("{title} · {}", self.who)));
        let all: Vec<char> = g("text").chars().collect();
        let parts = all.len().div_ceil(PART).max(1);
        if part > parts { return Err(format!("This page has {parts} part{}.", if parts == 1 { "" } else { "s" })) }
        let text: String = all.chunks(PART).nth(part - 1).unwrap_or(&[]).iter().collect();
        let more = if parts > 1 { format!("\n(part {part} of {parts})") } else { String::new() };
        let text = if text.is_empty() { "(The page shows no words yet. It may still be loading; read it again, or look at it.)".into() } else { text };
        Ok(json!([{"type":"text","text":format!("{heard}{}{}{title}\n{}\n\n{text}{more}", note, if note.is_empty() { "" } else { "\n" }, g("url"))}]))
    }
}

impl Drop for Web {
    fn drop(&mut self) {
        unsafe {
            let none = std::ptr::null::<AnyObject>();
            let _: () = msg_send![&self.view, setNavigationDelegate: none];
            let _: () = msg_send![&self.view, setUIDelegate: none];
            let _: () = msg_send![&self.view, stopLoading];
            let _: () = msg_send![&self.win, setDelegate: none];
        }
        self.win.close();
    }
}

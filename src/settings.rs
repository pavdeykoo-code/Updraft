//! The settings window: shortcuts, and everything else that can be switched.
use crate::hotkey::{self, Key, JOBS};
use crate::{login, sky, App, Convo, BRAINS};
use block2::RcBlock;
use objc2::rc::Retained;
use objc2::{sel, DefinedClass, MainThreadOnly};
use objc2_app_kit::*;
use objc2_foundation::*;

const WIDE: f64 = 400.0;
const UP: f64 = 160.0; // room for what is under the brain
pub const NAMING: isize = 0;
pub const LOGIN: isize = 1;
pub const SHRINK: isize = 2;
pub const ATTITUDE: isize = 3;
pub const AIRY: isize = 4;

fn ns(s: &str) -> Retained<NSString> { NSString::from_str(s) }
fn pref(n: usize) -> Retained<NSString> { ns(&format!("hot{n}")) }

/// The parts of the open window that change while it is open.
pub struct Open { pub keys: Vec<Retained<NSButton>>, pub note: Retained<NSTextField>, pub wishes: Retained<NSTextView> }

pub fn key(n: usize) -> Option<Key> {
    let d = NSUserDefaults::standardUserDefaults();
    match d.stringForKey(&pref(n)).map(|s| s.to_string()) {
        Some(s) if s.is_empty() && n != hotkey::OPEN => None,
        Some(s) => Key::parse(&s).or_else(|| hotkey::normal(n)),
        None if n == hotkey::OPEN => hotkey::older(d.integerForKey(ns_string!("key"))).or_else(|| hotkey::normal(n)),
        None => hotkey::normal(n),
    }
}

impl App {
    /// Turns the shortcuts on. The one for muting belongs to other apps while there is no conversation.
    pub fn arm(&self) {
        for n in 0..JOBS.len() {
            let k = if n == hotkey::MUTE && self.ivars().convo.get() == Convo::Off { None } else { key(n) };
            if !hotkey::set(n, k.as_ref()) { self.status("Another app uses that shortcut") }
        }
    }

    fn keep_key(&self, n: usize, k: Option<&Key>) {
        let s = ns(&k.map(Key::save).unwrap_or_default());
        unsafe { NSUserDefaults::standardUserDefaults().setObject_forKey(Some(&s), &pref(n)) };
    }

    /// The user clicked a shortcut: the next keys they press replace it.
    pub fn record(&self, n: usize) {
        if n >= JOBS.len() { return }
        let again = self.ivars().recording.get() == Some(n);
        self.ivars().recording.set(if again { None } else { Some(n) });
        if again { self.arm() } else { for k in 0..JOBS.len() { hotkey::set(k, None); } } // so the present ones can be pressed here
        self.note(if again { "" } else { "Press the new keys. Esc keeps the old ones, Delete switches it off." });
        self.show_keys();
    }

    /// Keys pressed while the settings are open. False: not for a shortcut.
    pub fn pressed(&self, k: Key) -> bool {
        let Some(n) = self.ivars().recording.get() else { return false };
        let bare = k.mods == 0;
        let mut say = String::new();
        if bare && k.code == 53 {
        } else if bare && k.code == 51 {
            if n == hotkey::OPEN { self.note("This one can't be switched off. Press other keys, or Esc."); return true }
            self.keep_key(n, None);
        } else if let Some(t) = k.trouble() {
            self.note(t);
            return true;
        } else if let Some(o) = (0..JOBS.len()).find(|o| *o != n && key(*o).is_some_and(|x| x.code == k.code && x.mods == k.mods)) {
            self.note(&format!("Already used for “{}”", JOBS[o].0));
            return true;
        } else if !hotkey::set(n, Some(&k)) {
            self.note("Another app uses that. Try something else.");
            return true;
        } else {
            self.keep_key(n, Some(&k));
            say = format!("{} is now {}", JOBS[n].0, k.label());
        }
        self.ivars().recording.set(None);
        self.arm();
        self.note(&say);
        self.show_keys();
        true
    }

    fn note(&self, s: &str) { if let Some(o) = &*self.ivars().settings.borrow() { o.note.setStringValue(&ns(s)) } }

    fn show_keys(&self) {
        let now = self.ivars().recording.get();
        if let Some(o) = &*self.ivars().settings.borrow() {
            for (n, b) in o.keys.iter().enumerate() {
                b.setTitle(&ns(&if now == Some(n) { "Press keys…".into() } else { key(n).map_or("Not set".into(), |k| k.label()) }));
                b.setContentTintColor(if now == Some(n) { Some(NSColor::labelColor()) } else { None }.as_deref());
            }
        }
    }

    pub fn set_option(&self, n: isize, on: bool) {
        let i = self.ivars();
        let d = NSUserDefaults::standardUserDefaults();
        match n {
            NAMING => self.set_naming(on),
            LOGIN => { if let Err(e) = login::set(on) { self.note(&e) } self.show_login() }
            SHRINK => { i.stay.set(!on); d.setBool_forKey(!on, ns_string!("stayOpen")) }
            ATTITUDE => { i.attitude.set(on); d.setBool_forKey(on, ns_string!("attitude")) }
            AIRY => { i.airy.set(on); d.setBool_forKey(!on, ns_string!("inChat")); if !on { self.uncaption() } self.place() }
            _ => {}
        }
    }

    pub fn settings_view(&self) -> Retained<NSView> {
        let (i, mtm) = (self.ivars(), self.mtm());
        let v = NSView::initWithFrame(NSView::alloc(mtm), crate::rect(0.0, 0.0, WIDE, 420.0 + UP));
        let label = |s: &str, x: f64, y: f64, w: f64, bold: bool| {
            let l = NSTextField::labelWithString(&ns(s), mtm);
            l.setFont(Some(&*if bold { NSFont::boldSystemFontOfSize(12.0) } else { NSFont::systemFontOfSize(13.0) }));
            l.setFrame(crate::rect(x, y, w, 18.0));
            v.addSubview(&l);
            l
        };
        label("Shortcuts", 0.0, 400.0 + UP, 200.0, true);
        let mut keys = vec![];
        for (n, j) in JOBS.iter().enumerate() {
            let y = 368.0 + UP - 32.0 * n as f64;
            label(j.0, 0.0, y + 4.0, 220.0, false);
            let b = unsafe { NSButton::buttonWithTitle_target_action(&ns(""), Some(self), Some(sel!(recordKey:)), mtm) };
            b.setTag(n as isize);
            b.setAccessibilityLabel(Some(&ns(&format!("Shortcut: {}", j.0))));
            b.setFrame(crate::rect(228.0, y - 2.0, 172.0, 30.0));
            v.addSubview(&b);
            keys.push(b);
        }
        let note = label("", 0.0, 178.0 + UP, WIDE, false);
        note.setFont(Some(&NSFont::systemFontOfSize(11.0)));
        note.setTextColor(Some(&NSColor::secondaryLabelColor()));
        label("General", 0.0, 152.0 + UP, 200.0, true);
        let boxes = [("Listen for “Hey Updraft”", NAMING, i.naming.get()), ("Open when you log in", LOGIN, crate::test().is_none() && login::on()),
            ("Shrink the box when you look away", SHRINK, !i.stay.get()), ("Bossy attitude when it talks", ATTITUDE, i.attitude.get()), ("Show answers on the screen, not in the chat", AIRY, i.airy.get())];
        for (n, (t, tag, on)) in boxes.into_iter().enumerate() {
            let b = unsafe { NSButton::checkboxWithTitle_target_action(&ns(t), Some(self), Some(sel!(setOption:)), mtm) };
            b.setTag(tag);
            b.setState(if on { NSControlStateValueOn } else { NSControlStateValueOff });
            b.setFrame(crate::rect(0.0, 126.0 + UP - 24.0 * n as f64, WIDE, 20.0));
            v.addSubview(&b);
        }
        label("Brain", 0.0, UP - 8.0, 50.0, false);
        let p = NSPopUpButton::initWithFrame_pullsDown(NSPopUpButton::alloc(mtm), crate::rect(48.0, UP - 13.0, 160.0, 26.0), false);
        for b in BRAINS { p.addItemWithTitle(&ns(b.0)); }
        p.selectItemAtIndex(i.brain.get() as isize);
        unsafe { p.setTarget(Some(self)); p.setAction(Some(sel!(settingsBrain:))) };
        v.addSubview(&p);
        let voice = unsafe { NSButton::buttonWithTitle_target_action(&ns("Change the voice…"), Some(self), Some(sel!(studioOpen:)), mtm) };
        voice.setFrame(crate::rect(228.0, UP - 15.0, 172.0, 30.0));
        v.addSubview(&voice);
        let pick = |title: &str, x: f64, w: f64, names: &[&str], now: usize, a: objc2::runtime::Sel| {
            label(title, x, UP - 42.0, 60.0, false);
            let p = NSPopUpButton::initWithFrame_pullsDown(NSPopUpButton::alloc(mtm), crate::rect(x + 48.0, UP - 47.0, w, 26.0), false);
            for n in names { p.addItemWithTitle(&ns(n)); }
            p.selectItemAtIndex(now as isize);
            unsafe { p.setTarget(Some(self)); p.setAction(Some(a)) };
            v.addSubview(&p);
        };
        pick("Speed", 0.0, 160.0, &sky::PACES.map(|p| p.0), sky::PACE.load(std::sync::atomic::Ordering::Relaxed), sel!(pickPace:));
        pick("Colour", 228.0, 124.0, &sky::COLORS.map(|c| c.0), self.sky().color_now(), sel!(pickColor:));
        label("How should it work for you?", 0.0, UP - 74.0, WIDE, true);
        let scroll = NSTextView::scrollableTextView(mtm);
        scroll.setFrame(crate::rect(0.0, 0.0, WIDE, UP - 80.0));
        scroll.setBorderType(NSBorderType::BezelBorder);
        let wishes = scroll.documentView().unwrap().downcast::<NSTextView>().ok().unwrap();
        wishes.setRichText(false);
        wishes.setFont(Some(&NSFont::systemFontOfSize(13.0)));
        wishes.setString(&ns(&sky::wishes()));
        wishes.setAccessibilityLabel(Some(&ns("Your own instructions")));
        v.addSubview(&scroll);
        *i.settings.borrow_mut() = Some(Open { keys, note, wishes });
        self.show_keys();
        v
    }

    pub fn settings_alert(&self) -> Retained<NSAlert> {
        let a = self.alert("Settings", "Click a shortcut to change it. Shortcuts work in every app.", "Done", None);
        let v = self.settings_view();
        a.setAccessoryView(Some(&v));
        a.layout();
        a
    }

    pub fn settings_window(&self) {
        if self.ivars().settings.borrow().is_some() { return }
        let a = self.settings_alert();
        let keys = RcBlock::new(|e: std::ptr::NonNull<NSEvent>| -> *mut NSEvent {
            let ev = unsafe { e.as_ref() };
            let f = ev.modifierFlags();
            let mods = [(NSEventModifierFlags::Command, hotkey::CMD), (NSEventModifierFlags::Shift, hotkey::SHIFT), (NSEventModifierFlags::Option, hotkey::OPT), (NSEventModifierFlags::Control, hotkey::CTRL)]
                .iter().filter(|m| f.contains(m.0)).fold(0, |a, m| a | m.1);
            let typed = ev.charactersByApplyingModifiers(NSEventModifierFlags::empty()).map(|s| s.to_string()).unwrap_or_default();
            if crate::app().pressed(Key::new(ev.keyCode() as u32, mods, &typed)) { std::ptr::null_mut() } else { e.as_ptr() }
        });
        let m = unsafe { NSEvent::addLocalMonitorForEventsMatchingMask_handler(NSEventMask::KeyDown, &keys) };
        self.run(&a);
        if let Some(m) = m { unsafe { NSEvent::removeMonitor(&m) } }
        self.ivars().recording.set(None);
        let open = self.ivars().settings.borrow_mut().take();
        if let Some(w) = open.map(|o| o.wishes.string().to_string()).filter(|w| w.trim() != sky::wishes()) { sky::set_wishes(&w); self.renew() }
        self.arm();
    }
}

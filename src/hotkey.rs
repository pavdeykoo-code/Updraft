//! System-wide shortcuts through Carbon. They need no Accessibility permission, and the user can change them all.
use std::cell::Cell;
use std::ffi::c_void;
use std::ptr::null_mut;

#[repr(C)]
#[derive(Clone, Copy)]
struct Spec { class: u32, kind: u32 }
#[repr(C)]
#[derive(Clone, Copy)]
struct Id { sig: u32, id: u32 }
type Handler = extern "C" fn(*mut c_void, *mut c_void, *mut c_void) -> i32;

#[link(name = "Carbon", kind = "framework")]
extern "C" {
    fn GetApplicationEventTarget() -> *mut c_void;
    fn InstallEventHandler(t: *mut c_void, h: Handler, n: usize, s: *const Spec, d: *mut c_void, out: *mut *mut c_void) -> i32;
    fn RegisterEventHotKey(code: u32, mods: u32, id: Id, t: *mut c_void, opts: u32, out: *mut *mut c_void) -> i32;
    fn UnregisterEventHotKey(r: *mut c_void) -> i32;
    fn CreateEvent(a: *const c_void, class: u32, kind: u32, when: f64, attrs: u32, out: *mut *mut c_void) -> i32;
    fn SendEventToEventTarget(e: *mut c_void, t: *mut c_void) -> i32;
    fn GetEventParameter(e: *mut c_void, name: u32, kind: u32, got: *mut u32, size: usize, wrote: *mut usize, out: *mut c_void) -> i32;
    fn SetEventParameter(e: *mut c_void, name: u32, kind: u32, size: usize, data: *const c_void) -> i32;
}

const KEYB: u32 = u32::from_be_bytes(*b"keyb");
const DIRECT: u32 = u32::from_be_bytes(*b"----");
const HKID: u32 = u32::from_be_bytes(*b"hkid");
const SIG: u32 = u32::from_be_bytes(*b"updr");
const PRESSED: u32 = 5;
pub const CMD: u32 = 0x100;
pub const SHIFT: u32 = 0x200;
pub const OPT: u32 = 0x800;
pub const CTRL: u32 = 0x1000;

#[derive(Clone, Debug, PartialEq)]
pub struct Key { pub code: u32, pub mods: u32, pub name: String }

pub const OPEN: usize = 0;
pub const TALK: usize = 1;
pub const MUTE: usize = 2;
pub const TYPE: usize = 3;
pub const PICKED: usize = 4;
pub const SCREEN: usize = 5;
/// What a shortcut does, and what it is until the user changes it.
pub const JOBS: [(&str, Option<(u32, u32, &str)>); 6] = [
    ("Open or hide the box", Some((32, CTRL | SHIFT, "U"))),
    ("Start or stop talking", None),
    ("Mute while talking", Some((46, CTRL | SHIFT, "M"))),
    ("Type with your voice", None),
    ("Ask about selected text", Some((1, CTRL | SHIFT, "S"))),
    ("Ask about the screen", Some((14, CTRL | SHIFT, "E"))),
];

const FKEYS: [u32; 12] = [122, 120, 99, 118, 96, 97, 98, 100, 101, 109, 103, 111];

impl Key {
    /// `typed`: what the key types without any modifiers.
    pub fn new(code: u32, mods: u32, typed: &str) -> Key {
        let name = match code {
            36 => "Return".into(), 48 => "Tab".into(), 49 => "Space".into(), 51 => "Delete".into(), 117 => "Forward Delete".into(), 76 => "Enter".into(),
            123 => "←".into(), 124 => "→".into(), 125 => "↓".into(), 126 => "↑".into(),
            115 => "Home".into(), 119 => "End".into(), 116 => "Page Up".into(), 121 => "Page Down".into(),
            c => match FKEYS.iter().position(|k| *k == c) { Some(n) => format!("F{}", n + 1), None => typed.trim().to_uppercase() },
        };
        Key { code, mods, name: if name.is_empty() { format!("Key {code}") } else { name } }
    }
    pub fn label(&self) -> String {
        let m: String = [(CTRL, '⌃'), (OPT, '⌥'), (SHIFT, '⇧'), (CMD, '⌘')].iter().filter(|m| self.mods & m.0 != 0).map(|m| m.1).collect();
        if m.is_empty() { self.name.clone() } else { format!("{m} {}", self.name) }
    }
    /// Why this can't be a shortcut everywhere on the Mac, if it can't.
    pub fn trouble(&self) -> Option<&'static str> {
        if self.mods & (CMD | CTRL | OPT) == 0 && !FKEYS.contains(&self.code) { return Some("Add ⌘, ⌃ or ⌥, or use an F key") }
        // Copy, paste, quit, save, switching apps, Spotlight and such would stop working in every other app.
        let common = ["A", "C", "F", "N", "O", "P", "Q", "S", "T", "V", "W", "X", "Z", "Tab", "Space"];
        if (self.mods == CMD && common.contains(&self.name.as_str())) || (self.mods == CMD | SHIFT && ["Z", "Tab"].contains(&self.name.as_str())) { return Some("Your Mac already uses that one everywhere") }
        None
    }
    pub fn save(&self) -> String { format!("{} {} {}", self.code, self.mods, self.name) }
    pub fn parse(s: &str) -> Option<Key> {
        let mut p = s.splitn(3, ' ');
        Some(Key { code: p.next()?.parse().ok()?, mods: p.next()?.parse().ok()?, name: p.next()?.into() }).filter(|k| k.trouble().is_none())
    }
}

pub fn normal(n: usize) -> Option<Key> { JOBS[n].1.map(|k| Key { code: k.0, mods: k.1, name: k.2.into() }) }

/// The one list of shortcuts older versions offered.
pub fn older(n: isize) -> Option<Key> {
    let (code, mods, name) = *[(32, CTRL | SHIFT, "U"), (36, CMD, "Return"), (36, CMD | SHIFT, "Return"), (36, OPT, "Return"), (49, OPT, "Space")].get(usize::try_from(n).ok()?)?;
    Some(Key { code, mods, name: name.into() })
}

thread_local! {
    static HELD: [Cell<*mut c_void>; JOBS.len()] = const { [const { Cell::new(null_mut()) }; JOBS.len()] };
    static ACTION: Cell<Option<fn(usize)>> = const { Cell::new(None) };
}

extern "C" fn fire(_: *mut c_void, e: *mut c_void, _: *mut c_void) -> i32 {
    let mut id = Id { sig: 0, id: 0 };
    let ok = unsafe { GetEventParameter(e, DIRECT, HKID, null_mut(), size_of::<Id>(), null_mut(), &mut id as *mut Id as *mut c_void) } == 0;
    if let (true, SIG, Some(f)) = (ok, id.sig, ACTION.get()) {
        if (id.id as usize) < JOBS.len() { f(id.id as usize) }
    }
    0
}

pub fn install(action: fn(usize)) {
    ACTION.set(Some(action));
    let s = Spec { class: KEYB, kind: PRESSED };
    unsafe { InstallEventHandler(GetApplicationEventTarget(), fire, 1, &s, null_mut(), null_mut()) };
}

/// Switches a shortcut to this key, or off. False if macOS won't give it.
pub fn set(n: usize, key: Option<&Key>) -> bool {
    HELD.with(|h| unsafe {
        let old = h[n].replace(null_mut());
        if !old.is_null() { UnregisterEventHotKey(old); }
        let Some(k) = key else { return true };
        let mut r = null_mut();
        let ok = RegisterEventHotKey(k.code, k.mods, Id { sig: SIG, id: n as u32 }, GetApplicationEventTarget(), 0, &mut r) == 0;
        h[n].set(r);
        ok
    })
}
pub fn armed(n: usize) -> bool { HELD.with(|h| !h[n].get().is_null()) }

/// Self-test only: delivers the event macOS sends when a shortcut is pressed.
pub fn simulate(n: usize) {
    unsafe {
        let mut e = null_mut();
        CreateEvent(std::ptr::null(), KEYB, PRESSED, 0.0, 0, &mut e);
        let id = Id { sig: SIG, id: n as u32 };
        SetEventParameter(e, DIRECT, HKID, size_of::<Id>(), &id as *const Id as *const c_void);
        SendEventToEventTarget(e, GetApplicationEventTarget());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn keys_are_named_saved_and_checked() {
        let k = Key::new(17, CTRL | OPT, "t");
        assert_eq!(k.label(), "⌃⌥ T");
        assert_eq!(Key::parse(&k.save()), Some(k));
        assert_eq!(Key::new(96, 0, "").label(), "F5");
        assert!(Key::new(96, 0, "").trouble().is_none());
        assert!(Key::new(17, SHIFT, "t").trouble().is_some());
        assert!(Key::new(8, CMD, "c").trouble().is_some());
        assert!(Key::parse("8 256 C").is_none() && Key::parse("nonsense").is_none() && Key::parse("").is_none());
        assert_eq!(older(0), normal(OPEN));
        assert!(older(9).is_none() && older(-1).is_none());
    }
}

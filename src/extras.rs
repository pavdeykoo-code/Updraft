//! What goes along with a message (the screen, selected text, files), quick commands, and earlier questions.
use crate::{hotkey, mac, menus, skills, timers, App, Convo, Who, W};
use objc2::DefinedClass;
use objc2_app_kit::*;
use objc2_foundation::*;
use std::path::{Path, PathBuf};

/// Asked when something is sent along without a question.
pub const ABOUT: &str = "Take a look at this. If there's a problem or a question in it, help me with it. Otherwise tell me briefly what it is.";

/// `text` goes at the end of the message, `pic` along with it.
pub struct Clip { pub name: String, pub text: String, pub pic: Option<(String, String)> }

pub const COMMANDS: [(&str, &str); 11] = [
    ("/explain", "explain what you selected or attached"), ("/fix", "fix the mistakes in it"), ("/short", "make it shorter"),
    ("/screen", "ask about what's on your screen"), ("/timer", "set a timer, like /timer 10m tea"), ("/timers", "see your timers and reminders"), ("/new", "start a new chat"),
    ("/copy", "copy the last reply"), ("/voice", "change the voice"), ("/settings", "open the settings"), ("/help", "see this list"),
];

/// Commands that are a question to Claude.
fn meant(q: &str) -> Option<&'static str> {
    Some(match q {
        "/explain" => "Explain this simply, in a few short lines.",
        "/fix" => "Fix the mistakes in this. Give back only the fixed version.",
        "/short" => "Make this shorter and keep the meaning. Give back only the new version.",
        _ => return None,
    })
}

/// "12*(3+4)" -> 84. None: not a sum.
pub fn sum(q: &str) -> Option<String> {
    let s: Vec<char> = q.trim().trim_end_matches('=').replace(['×', 'x'], "*").replace('÷', "/").chars().filter(|c| *c != ' ' && *c != ',').collect();
    if s.len() > 60 || !s.iter().any(char::is_ascii_digit) || !s.iter().skip(1).any(|c| "+-*/^%".contains(*c)) || !s.iter().all(|c| c.is_ascii_digit() || "+-*/^%().".contains(*c)) { return None }
    fn atom(s: &[char], i: &mut usize) -> Option<f64> {
        let v = match *s.get(*i)? {
            '-' => { *i += 1; return Some(-power(s, i)?) }
            '(' => { *i += 1; let v = add(s, i)?; if s.get(*i) != Some(&')') { return None } *i += 1; v }
            _ => { let a = *i; while s.get(*i).is_some_and(|c| c.is_ascii_digit() || *c == '.') { *i += 1 } s[a..*i].iter().collect::<String>().parse().ok()? }
        };
        // 20% is 0.2, unless a number follows: then it is what's left over.
        if s.get(*i) == Some(&'%') && !s.get(*i + 1).is_some_and(|c| c.is_ascii_digit() || *c == '(') { *i += 1; return Some(v / 100.0) }
        Some(v)
    }
    fn power(s: &[char], i: &mut usize) -> Option<f64> { let a = atom(s, i)?; if s.get(*i) == Some(&'^') { *i += 1; return Some(a.powf(power(s, i)?)) } Some(a) }
    fn times(s: &[char], i: &mut usize) -> Option<f64> {
        let mut a = power(s, i)?;
        while let Some(c @ ('*' | '/' | '%')) = s.get(*i).copied() { *i += 1; let b = power(s, i)?; a = match c { '*' => a * b, '/' => a / b, _ => a % b } }
        Some(a)
    }
    fn add(s: &[char], i: &mut usize) -> Option<f64> {
        let mut a = times(s, i)?;
        while let Some(c @ ('+' | '-')) = s.get(*i).copied() { *i += 1; let b = times(s, i)?; if c == '+' { a += b } else { a -= b } }
        Some(a)
    }
    let mut i = 0;
    let v = add(&s, &mut i).filter(|v| i == s.len() && v.is_finite() && v.abs() < 1e15)?;
    let t = format!("{v:.6}");
    let t = t.trim_end_matches('0').trim_end_matches('.');
    Some(if t == "-0" { "0".into() } else { t.into() })
}

pub fn files(p: &NSPasteboard) -> Vec<PathBuf> {
    p.pasteboardItems().map(|v| v.iter().filter_map(|i| {
        let u = NSURL::URLWithString(&*i.stringForType(unsafe { NSPasteboardTypeFileURL })?)?;
        u.filePathURL()?.path().map(|p| PathBuf::from(p.to_string()))
    }).collect()).unwrap_or_default()
}

fn kind(p: &Path) -> Option<&'static str> {
    Some(match p.extension()?.to_str()?.to_lowercase().as_str() { "png" => "image/png", "jpg" | "jpeg" => "image/jpeg", "gif" => "image/gif", "webp" => "image/webp", _ => return None })
}

/// `reach`: Claude may open files itself.
pub fn clip_file(p: &Path, reach: bool) -> Result<Clip, String> {
    let name = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    let m = std::fs::metadata(p).map_err(|_| "That file can't be opened")?;
    let at = format!("\n\n<attached-file path=\"{}\"/>", p.display());
    if let Some(k) = kind(p).filter(|_| m.is_file() && m.len() < 4_000_000) {
        let d = std::fs::read(p).map_err(|_| "That file can't be opened")?;
        return Ok(Clip { name, text: at, pic: Some((k.into(), mac::base64(&d))) });
    }
    if m.is_file() && m.len() < 60_000 {
        if let Some(t) = std::fs::read(p).ok().and_then(|d| String::from_utf8(d).ok()) {
            return Ok(Clip { name, text: format!("\n\n<attached-file path=\"{}\">\n{t}\n</attached-file>", p.display()), pic: None });
        }
    }
    if reach { Ok(Clip { name, text: at, pic: None }) } else { Err("Turn on Mac control for that file".into()) }
}

impl App {
    pub fn attach(&self, c: Clip) {
        {
            let mut v = self.ivars().clips.borrow_mut();
            v.retain(|x| x.name != c.name);
            if v.len() < 10 { v.push(c) }
        }
        self.show_clips();
    }

    pub fn show_clips(&self) {
        let (ui, v) = (self.ui(), self.ivars().clips.borrow());
        ui.chip.setHidden(v.is_empty());
        let t = match v.as_slice() { [] => return, [c] => menus::brief(&c.name).chars().take(20).collect(), v => format!("{} things", v.len()) };
        ui.chip.setTitle(&NSString::from_str(&format!("{t}  ×")));
        let w = ui.chip.cell().map_or(100.0, |c| c.cellSize().width) + 18.0;
        let f = ui.chip.frame();
        ui.chip.setFrame(NSRect::new(NSPoint::new(W - 220.0 - w, f.origin.y), NSSize::new(w, f.size.height)));
    }

    /// Their names, and the words that go at the end of the message. Pictures wait in `pics`.
    pub fn take_clips(&self) -> (String, String) {
        let v = self.ivars().clips.take();
        self.show_clips();
        *self.ivars().pics.borrow_mut() = v.iter().filter_map(|c| c.pic.clone()).collect();
        (v.iter().map(|c| c.name.clone()).collect::<Vec<_>>().join(", "), v.into_iter().map(|c| c.text).collect())
    }

    pub fn take_files(&self, v: Vec<PathBuf>) -> bool {
        let mut any = false;
        for p in v.iter().take(10) {
            match clip_file(p, self.ivars().control.get()) { Ok(c) => { self.attach(c); any = true } Err(e) => self.status(&e) }
        }
        if any { self.show() }
        any
    }

    /// ⌘V with a picture on the clipboard, and no words.
    pub fn paste_picture(&self) -> bool {
        let p = NSPasteboard::generalPasteboard();
        let f = files(&p);
        if !f.is_empty() { return self.take_files(f) }
        if p.stringForType(unsafe { NSPasteboardTypeString }).is_some() { return false }
        let png = p.dataForType(unsafe { NSPasteboardTypePNG }).or_else(|| {
            let r = NSBitmapImageRep::imageRepWithData(&*p.dataForType(unsafe { NSPasteboardTypeTIFF })?)?;
            unsafe { r.representationUsingType_properties(NSBitmapImageFileType::PNG, &NSDictionary::new()) }
        });
        let Some(d) = png.map(|d| d.to_vec()) else { return false };
        if d.len() > 4_500_000 { self.status("That picture is too big"); return true }
        self.attach(Clip { name: "Picture".into(), text: String::new(), pic: Some(("image/png".into(), mac::base64(&d))) });
        true
    }

    pub fn ask_picked(&self) {
        let got = if self.ui().panel.isKeyWindow() { Ok(None) } else { mac::selected() };
        self.show();
        match got {
            Ok(Some(t)) => self.attach_words(&t),
            Ok(None) => self.status("Nothing is selected"),
            Err(e) => self.status(e),
        }
    }

    pub fn attach_words(&self, t: &str) {
        let cut: String = t.chars().take(20_000).collect();
        self.attach(Clip { name: "Selected text".into(), text: format!("\n\n<selected-text>\n{cut}\n</selected-text>"), pic: None });
    }

    pub fn ask_screen(&self) {
        // The box itself shouldn't be in the way.
        let shown = self.ui().panel.isVisible();
        if shown { self.ui().panel.setAlphaValue(0.0); self.ui().glow.setAlphaValue(0.0); self.wait_a_frame() }
        let got = mac::picture();
        if shown { self.ui().panel.setAlphaValue(1.0); self.ui().glow.setAlphaValue(1.0) }
        self.show();
        match got {
            Ok(d) => self.attach(Clip { name: "Screen".into(), text: String::new(), pic: Some(("image/jpeg".into(), d)) }),
            Err(_) => self.status("Needs Screen Recording permission"),
        }
    }

    fn wait_a_frame(&self) { NSRunLoop::currentRunLoop().runUntilDate(&NSDate::dateWithTimeIntervalSinceNow(0.06)) }

    // ---- quick commands ----
    /// An answer that needs no Claude.
    fn reply_here(&self, q: &str, said: &str) {
        self.set_text("");
        if self.chat().active() { return self.status(&menus::brief(said)) }
        self.end_voice();
        self.ivars().folded.set(false);
        let id = self.open_id();
        self.edit(id, |c| { c.turns.push((Who::Me, q.into())); c.turns.push((Who::Claude, said.into())) });
        self.save(id);
        self.buttons();
        self.place();
        self.render();
        if self.ivars().convo.get() != Convo::Off {
            self.ponder();
            self.speak(&crate::markdown::speakable(said));
            self.tell_ears("end");
        } else { self.idle() }
    }

    /// Handles what needs no Claude: commands, and plain timers. False: send it as usual.
    pub fn quick(&self, q: &str) -> bool {
        if let Some((secs, what)) = timers::parse(q) {
            let said = self.remind(secs, &what).unwrap_or_else(|e| e);
            self.reply_here(q, &said);
            return true;
        }
        if let Some(n) = sum(q).filter(|_| self.ivars().clips.borrow().is_empty()) { self.reply_here(q, &format!("**{n}**")); return true }
        match q {
            "/screen" => { self.set_text(""); self.ask_screen() }
            "/timer" => { self.set_text("/timer "); self.status("Like /timer 10m tea") }
            "/timers" => self.reply_here(q, &timers::list()),
            "/new" => { self.set_text(""); self.new_chat() }
            "/copy" => { self.set_text(""); self.copy() }
            "/voice" => { self.set_text(""); self.studio_window() }
            "/settings" => { self.set_text(""); self.settings_window() }
            "/help" => {
                let mut s: Vec<String> = COMMANDS.iter().map(|c| format!("- `{}` {}", c.0, c.1)).collect();
                s.extend((0..hotkey::JOBS.len()).filter_map(|n| crate::settings::key(n).map(|k| format!("- **{}** {}", k.label(), hotkey::JOBS[n].0.to_lowercase()))));
                self.reply_here(q, &s.join("\n"));
            }
            _ => return false,
        }
        true
    }

    fn matches(&self) -> Vec<String> {
        let t = self.ui().input.stringValue().to_string();
        if !t.starts_with('/') || t.contains(' ') { return vec![] }
        COMMANDS.iter().map(|c| c.0.to_string()).chain(skills::ready().into_iter().map(|s| format!("/{}", s.0))).filter(|c| c.starts_with(&t)).collect()
    }

    /// Shows which commands fit while one is being typed.
    pub fn suggest(&self) {
        let v = self.matches();
        if let Some(n) = sum(&self.ui().input.stringValue().to_string()) { return self.status(&format!("= {n}")) }
        if !v.is_empty() { self.status(&v.iter().take(3).cloned().collect::<Vec<_>>().join("  ")) }
        else if self.ui().status.stringValue().to_string().starts_with(['/', '=']) { self.idle() }
    }

    /// Tab finishes the command.
    pub fn complete(&self) -> bool {
        let Some(c) = self.matches().into_iter().next() else { return false };
        self.set_text(&format!("{c}{}", if c == "/timer" || !COMMANDS.iter().any(|x| x.0 == c) { " " } else { "" }));
        self.suggest();
        true
    }

    // ---- earlier questions ----
    pub fn recall_add(&self, q: &str) {
        let mut v = self.ivars().past.borrow_mut();
        if v.last().is_none_or(|l| l != q) && q != ABOUT { v.push(q.into()) }
        if v.len() > 100 { v.remove(0); }
        self.ivars().back.set(0);
    }

    /// The arrow keys go through what was asked before. A message being written is left alone.
    pub fn recall(&self, up: bool) -> bool {
        let i = self.ivars();
        let v = i.past.borrow().clone();
        let (now, at) = (self.ui().input.stringValue().to_string(), i.back.get());
        let mine = if at == 0 { now.is_empty() } else { v.len() >= at && v[v.len() - at] == now };
        if !mine { i.back.set(0); return false }
        let to = if up { (at + 1).min(v.len()) } else { at.saturating_sub(1) };
        i.back.set(to);
        self.set_text(if to == 0 { "" } else { &v[v.len() - to] });
        true
    }
}

/// What Claude gets for a message: a command spelled out, or the message itself.
pub fn spelled_out(q: String) -> String { meant(&q).map_or(q, String::from) }

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sums() {
        for (q, a) in [("12*45", "540"), ("2+2*3 =", "8"), ("(1+2)^2", "9"), ("1,000/3", "333.333333"), ("200*15%", "30"), ("10%3", "1"), ("-3+1", "-2"), ("0.1+0.2", "0.3"), ("3 x 4", "12")] { assert_eq!(sum(q).as_deref(), Some(a), "{q}") }
        for q in ["42", "hello", "1/0", "5+", "(2+3", "/fix", "-5", "1..2+1", "x", ""] { assert_eq!(sum(q), None, "{q}") }
    }
    #[test]
    fn files_go_along_in_the_right_way() {
        let d = std::env::temp_dir().join(format!("updraft-clip-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let put = |n: &str, b: &[u8]| { let p = d.join(n); std::fs::write(&p, b).unwrap(); p };
        let c = clip_file(&put("a.lua", b"print(1)"), false).unwrap();
        assert!(c.text.contains("print(1)") && c.pic.is_none() && c.name == "a.lua");
        assert_eq!(clip_file(&put("a.PNG", b"\x89PNG"), false).unwrap().pic.unwrap().0, "image/png");
        let big = put("a.bin", &[255u8; 100]);
        assert!(clip_file(&big, false).is_err() && clip_file(&big, true).unwrap().text.contains("a.bin"));
        assert!(clip_file(&d.join("none"), true).is_err());
        let _ = std::fs::remove_dir_all(&d);
    }
}

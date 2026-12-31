//! The menus under the agent's name, the task list, and the small windows for making agents and connections.
use crate::connect::{self, Place};
use crate::team::State;
use crate::{agents, skills, App, INPUT, SMALL, W};
use objc2::rc::Retained;
use objc2::{sel, DefinedClass, MainThreadOnly};
use objc2_app_kit::*;
use objc2_foundation::*;

/// Menus opened, for the tests: anyone using the Mac can close one early.
pub static OPENED: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

fn ns(s: &str) -> Retained<NSString> { NSString::from_str(s) }

/// Short enough for the top of the box.
pub fn brief(s: &str) -> String { if s.chars().count() > 30 { format!("{}…", s.chars().take(29).collect::<String>().trim_end()) } else { s.into() } }

/// Runs `opener thing` once the process is gone. Waits ten seconds at most, and then leaves it.
fn after(pid: u32, opener: &str, thing: &str) -> std::process::Command {
    let mut c = std::process::Command::new("/bin/sh");
    c.args(["-c", r#"n=0; while kill -0 "$0" 2>/dev/null; do n=$((n+1)); [ $n -gt 100 ] && exit 1; sleep 0.1; done; exec "$1" "$2""#, &pid.to_string(), opener, thing]);
    c.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    c
}

impl App {
    /// A menu line that runs a command from `menu_command`. "" makes a heading.
    fn line(&self, m: &NSMenu, title: &str, cmd: &str, on: bool) -> Retained<NSMenuItem> {
        let i = unsafe { m.addItemWithTitle_action_keyEquivalent(&ns(title), if cmd.is_empty() { None } else { Some(sel!(menuCommand:)) }, ns_string!("")) };
        if !cmd.is_empty() {
            unsafe { i.setTarget(Some(self)); i.setRepresentedObject(Some(&ns(cmd))) };
        }
        i.setState(if on { NSControlStateValueOn } else { NSControlStateValueOff });
        i
    }

    fn icon(&self, i: &NSMenuItem, name: &str) {
        i.setImage(NSImage::imageWithSystemSymbolName_accessibilityDescription(&ns(name), None).as_deref());
    }

    fn sub(&self, m: &NSMenu, title: &str) -> Retained<NSMenu> {
        let s = NSMenu::new(self.mtm());
        self.line(m, title, "", false).setSubmenu(Some(&s));
        s
    }

    fn gap(&self, m: &NSMenu) { m.addItem(&NSMenuItem::separatorItem(self.mtm())) }

    pub fn fill_agents(&self, m: &NSMenu) {
        m.removeAllItems();
        let now = self.chat().agent.clone();
        let mut mine = None;
        for (n, a) in agents::all().into_iter().enumerate() {
            let busy = self.ivars().chats.borrow().iter().any(|c| c.agent == a.id && c.busy);
            let i = self.line(m, &format!("{}{}", a.name, if busy { "  (working)" } else { "" }), &format!("open {}", a.id), a.id == now);
            if n < 9 { i.setKeyEquivalent(&ns(&(n + 1).to_string())) }
            if a.id == agents::MAIN { i.setImage(Some(&crate::logo::image(16.0))) } else { self.icon(&i, &a.icon) }
            if a.id == now { mine = Some(a) }
        }
        self.gap(m);
        let new = self.sub(m, "New agent");
        self.line(&new, "Start from nothing…", "new", false);
        self.gap(&new);
        for (n, t) in agents::templates().iter().enumerate() {
            let i = self.line(&new, &format!("{}…", t.name), &format!("template {n}"), false);
            self.icon(&i, &t.icon);
        }
        let Some(a) = mine else { return self.last_lines(m) };
        self.gap(m);
        if a.id != agents::MAIN { self.line(m, &format!("Change {}…", a.name), "change", false); }
        self.line(m, "Open its folder", "folder", false);
        self.line(m, "What it remembers", "memory", false);
        self.line(m, "What everyone remembers", "shared", false);
        if a.id != agents::MAIN {
            self.line(m, "Use a different folder…", "move", false);
            self.line(m, "Save as a template", "keep", false);
            self.line(m, &format!("Delete {}…", a.name), "delete", false);
        }
        self.last_lines(m);
    }

    fn last_lines(&self, m: &NSMenu) {
        self.gap(m);
        for (title, cmd, pic) in [("Settings…", "settings", "gearshape"), ("Change the voice…", "voice", "waveform"), ("Restart Updraft", "restart", "arrow.clockwise"), ("Quit Updraft", "quit", "power")] {
            let i = self.line(m, title, cmd, false);
            self.icon(&i, pic);
        }
    }

    /// Quits, and opens again if asked. Work that is still going would stop, so that needs a yes.
    pub fn leave(&self, again: bool) {
        if self.ivars().chats.borrow().iter().any(|c| c.active()) {
            let word = if again { "Restart" } else { "Quit" };
            let q = self.alert(&format!("{word} while it's working?"), "Updraft is in the middle of something, and that would stop.", word, Some("Cancel"));
            if self.run(&q) != NSAlertFirstButtonReturn { return }
        }
        if again {
            let app = NSBundle::mainBundle().bundlePath().to_string();
            if let Err(e) = after(std::process::id(), "/usr/bin/open", &app).spawn() { return self.tell_user("That didn't work", &e.to_string()) }
        }
        NSApplication::sharedApplication(self.mtm()).terminate(None);
    }

    pub fn fill_connections(&self, m: &NSMenu) {
        m.removeAllItems();
        for p in Place::ALL { self.line(m, &format!("{}…", p.name()), &format!("place {}", p.name()), p.on()); }
        self.gap(m);
        let all = connect::servers();
        self.line(m, if all.is_empty() { "No MCP servers yet" } else { "MCP servers" }, "", false).setEnabled(false);
        for s in &all { self.line(m, &s.name, &format!("server {}", s.key), s.on); }
        self.line(m, "Add an MCP server…", "add-server", false);
        if connect::own_file().exists() { self.line(m, "Edit the list…", "edit-servers", false); }
    }

    pub fn fill_skills(&self, m: &NSMenu) {
        m.removeAllItems();
        self.line(m, "Add from GitHub…", "add-skill", false);
        let all = skills::all();
        for (own, title) in [(true, "Installed"), (false, "From Claude Code")] {
            let some: Vec<_> = all.iter().filter(|s| s.own == own).collect();
            if some.is_empty() { continue }
            self.gap(m);
            self.line(m, title, "", false).setEnabled(false);
            for s in some {
                let i = self.line(m, &s.id, &format!("skill {}", s.id), s.on);
                if !s.what.is_empty() { i.setToolTip(Some(&ns(&crate::team::short(&s.what, 300)))) }
            }
        }
        if all.iter().any(|s| s.own) {
            self.gap(m);
            let r = self.sub(m, "Remove");
            for s in all.iter().filter(|s| s.own) { self.line(&r, &format!("{}…", s.id), &format!("drop-skill {}", s.id), false); }
        }
    }

    fn skill_window(&self) {
        let mut link = String::new();
        loop {
            let a = self.alert("Add a skill", "Paste a GitHub link. A skill teaches your agents how to do something, and they follow it, so add only ones you trust. You can also paste a link straight into the box.", "Install", Some("Cancel"));
            let f = NSTextField::initWithFrame(NSTextField::alloc(self.mtm()), crate::rect(0.0, 0.0, 360.0, 24.0));
            f.setPlaceholderString(Some(ns_string!("https://github.com/someone/some-skill")));
            f.setStringValue(&ns(&link));
            a.setAccessoryView(Some(&f));
            a.layout();
            a.window().setInitialFirstResponder(Some(&f));
            if self.run(&a) != NSAlertFirstButtonReturn { return }
            link = f.stringValue().to_string().trim().to_string();
            match skills::repo(&link) {
                Some(_) if self.chat().active() => self.tell_user("Updraft is busy", "Try again when it has finished what it is doing."),
                Some(r) => { self.show(); return self.install(&link, r) }
                None => self.tell_user("That isn't a GitHub link", "It should look like https://github.com/someone/some-skill"),
            }
        }
    }

    pub fn fill_tasks(&self, m: &NSMenu) {
        m.removeAllItems();
        let chats = self.ivars().chats.borrow();
        let mut live = 0;
        for c in chats.iter().filter(|c| c.task.is_some()).rev() {
            let t = c.task.as_ref().unwrap();
            let what: String = t.what.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(46).collect();
            let (word, icon) = match t.state {
                State::Waiting => ("waiting", "clock"), State::Working => ("working", "circle.dotted"), State::Done => ("done", "checkmark.circle"),
                State::Failed => ("didn't work", "exclamationmark.circle"), State::Stopped => ("stopped", "stop.circle"),
            };
            if c.active() { live += 1 }
            let i = self.line(m, &format!("{}: {what} ({word})", agents::get(&c.agent).name), &format!("task {}", c.id), c.id == self.open_id());
            self.icon(&i, icon);
        }
        self.gap(m);
        if live > 0 { self.line(m, "Stop all", "stop-tasks", false); }
        self.line(m, "Clear finished", "clear-tasks", false);
    }

    fn drop_down(&self, m: &NSMenu, x: f64) {
        let ui = self.ui();
        let y = ui.content.bounds().size.height - 36.0;
        if crate::hands_off() {
            OPENED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            // An open menu takes the mouse and keyboard from whoever is using the Mac, so a test opens it only if told that nobody is there.
            if std::env::var_os("UPDRAFT_MENUS").is_none() { return }
            let t = unsafe { NSTimer::timerWithTimeInterval_target_selector_userInfo_repeats(0.6, self, sel!(closeMenu:), Some(m), false) };
            unsafe { NSRunLoop::currentRunLoop().addTimer_forMode(&t, NSRunLoopCommonModes) };
        }
        m.popUpMenuPositioningItem_atLocation_inView(None, NSPoint::new(x, y), Some(&ui.content));
    }

    pub fn show_agents(&self) {
        let m = NSMenu::new(self.mtm());
        self.fill_agents(&m);
        self.gap(&m);
        let s = self.sub(&m, "Skills");
        self.fill_skills(&s);
        let c = self.sub(&m, "Connections");
        self.fill_connections(&c);
        self.drop_down(&m, 20.0);
    }

    pub fn show_tasks(&self) {
        let m = NSMenu::new(self.mtm());
        self.fill_tasks(&m);
        self.drop_down(&m, W - 292.0);
    }

    pub fn menu_command(&self, cmd: &str) {
        let (word, rest) = cmd.split_once(' ').unwrap_or((cmd, ""));
        let a = agents::get(&self.chat().agent.clone());
        let done = |r: Result<(), String>| if let Err(e) = r { self.tell_user("That didn't work", &e) };
        match word {
            "open" => self.open_agent(rest),
            "new" => self.agent_window(None, "", "", "sparkle", ""),
            "template" => if let Some(t) = rest.parse().ok().and_then(|n: usize| agents::templates().into_iter().nth(n)) {
                self.agent_window(None, &agents::free_name(&t.name), &t.job, &t.icon, "")
            },
            "change" => self.agent_window(Some(&a.id), &a.name, &a.job, &a.icon, &a.brain),
            "folder" => { let _ = std::fs::create_dir_all(&a.folder); open(&a.folder) }
            "memory" | "shared" => {
                let f = agents::memory_file((word == "memory").then_some(a.id.as_str()));
                if !f.exists() { done(agents::put(&f, "")) }
                let _ = std::process::Command::new("/usr/bin/open").arg("-t").arg(&f).status();
            }
            "move" => self.move_folder(a),
            "keep" => { done(agents::save_template(&a)); self.status("Saved as a template") }
            "delete" => self.delete_agent(&a),
            "task" => if let Ok(n) = rest.parse() { self.open_chat(n); if let Some(w) = self.ivars().webs.borrow().iter().find(|w| w.0 == n) { w.1.show(true) } },
            "stop-tasks" => self.stop_tasks(),
            "clear-tasks" => {
                if self.see(self.open_id(), |c| c.task.is_some() && !c.active()).unwrap_or(false) { self.open_agent(&a.id) }
                self.ivars().chats.borrow_mut().retain(|c| c.task.is_none() || c.active());
                self.buttons();
            }
            "place" => if let Some(p) = Place::from(rest) { self.place_window(p) },
            "server" => match connect::switch(rest) {
                Ok(on) => { self.status(if on { "Connected from your next message" } else { "Disconnected" }); self.renew() }
                Err(e) => done(Err(e)),
            },
            "add-skill" => self.skill_window(),
            "skill" => match skills::switch(rest) {
                Ok(on) => { self.renew(); self.status(&format!("{rest} is {}", if on { "on" } else { "off" })) }
                Err(e) => done(Err(e)),
            },
            "drop-skill" => {
                let q = self.alert(&format!("Remove {rest}?"), "It goes to the Trash.", "Remove", Some("Cancel"));
                if self.run(&q) == NSAlertFirstButtonReturn { done(skills::remove(rest)); self.renew() }
            }
            "voice" => self.studio_window(),
            "settings" => self.settings_window(),
            "restart" => self.leave(true),
            "quit" => self.leave(false),
            "add-server" => self.server_window(),
            "edit-servers" => { let _ = std::process::Command::new("/usr/bin/open").arg("-t").arg(connect::own_file()).status(); }
            _ => {}
        }
    }

    // ---- small windows ----
    pub fn alert(&self, title: &str, text: &str, yes: &str, no: Option<&str>) -> Retained<NSAlert> {
        let a = NSAlert::new(self.mtm());
        a.setMessageText(&ns(title));
        a.setInformativeText(&ns(text));
        a.addButtonWithTitle(&ns(yes));
        if let Some(n) = no { a.addButtonWithTitle(&ns(n)); }
        a.window().setLevel(crate::floor() + 1);
        a
    }

    pub fn run(&self, a: &NSAlert) -> isize {
        self.come_forward();
        a.runModal()
    }

    fn tell_user(&self, title: &str, text: &str) { self.run(&self.alert(title, text, "OK", None)); }

    fn field(&self, v: &NSView, label: &str, text: &str, hint: &str, y: f64) -> Retained<NSTextField> {
        let mtm = self.mtm();
        let l = NSTextField::labelWithString(&ns(label), mtm);
        l.setFont(Some(&NSFont::systemFontOfSize(12.0)));
        l.setFrame(crate::rect(0.0, y + 26.0, 360.0, 16.0));
        v.addSubview(&l);
        let f = NSTextField::textFieldWithString(&ns(text), mtm);
        f.setPlaceholderString(Some(&ns(hint)));
        f.setFrame(crate::rect(0.0, y, 360.0, 24.0));
        v.addSubview(&f);
        f
    }

    /// The window for making or changing an agent, not shown yet.
    pub fn agent_form(&self, id: Option<&str>, name: &str, job: &str, brain: &str) -> (Retained<NSAlert>, Retained<NSTextField>, Retained<NSTextView>, Retained<NSPopUpButton>) {
        let mtm = self.mtm();
        let a = self.alert(if id.is_some() { "Change this agent" } else { "New agent" }, "It gets its own chat, folder and memory.", if id.is_some() { "Save" } else { "Make it" }, Some("Cancel"));
        let v = NSView::initWithFrame(NSView::alloc(mtm), crate::rect(0.0, 0.0, 360.0, 262.0));
        let n = self.field(&v, "Name", name, "Coder", 216.0);
        let l = NSTextField::labelWithString(ns_string!("What it does, and how it should work"), mtm);
        l.setFont(Some(&NSFont::systemFontOfSize(12.0)));
        l.setFrame(crate::rect(0.0, 190.0, 360.0, 16.0));
        v.addSubview(&l);
        let s = NSTextView::scrollableTextView(mtm);
        s.setFrame(crate::rect(0.0, 48.0, 360.0, 138.0));
        s.setBorderType(NSBorderType::BezelBorder);
        let t = s.documentView().unwrap().downcast::<NSTextView>().ok().unwrap();
        t.setString(&ns(job));
        t.setFont(Some(&NSFont::systemFontOfSize(13.0)));
        t.setRichText(false);
        t.setTextContainerInset(NSSize::new(2.0, 5.0));
        v.addSubview(&s);
        let l = NSTextField::labelWithString(ns_string!("Brain"), mtm);
        l.setFont(Some(&NSFont::systemFontOfSize(12.0)));
        l.setFrame(crate::rect(0.0, 11.0, 50.0, 16.0));
        v.addSubview(&l);
        let b = NSPopUpButton::initWithFrame_pullsDown(NSPopUpButton::alloc(mtm), crate::rect(46.0, 6.0, 220.0, 26.0), false);
        b.addItemWithTitle(ns_string!("Same as Updraft"));
        for x in crate::BRAINS { b.addItemWithTitle(&ns(x.0)) }
        b.selectItemAtIndex(crate::BRAINS.iter().position(|x| x.1 == brain).map_or(0, |n| n as isize + 1));
        v.addSubview(&b);
        a.setAccessoryView(Some(&v));
        a.layout();
        a.window().setInitialFirstResponder(Some(&n));
        (a, n, t, b)
    }

    fn agent_window(&self, id: Option<&str>, name: &str, job: &str, icon: &str, brain: &str) {
        let (mut name, mut job, mut brain) = (name.to_string(), job.to_string(), brain.to_string());
        loop {
            let (a, n, t, b) = self.agent_form(id, &name, &job, &brain);
            if self.run(&a) != NSAlertFirstButtonReturn { return }
            name = n.stringValue().to_string();
            job = t.string().to_string();
            brain = usize::try_from(b.indexOfSelectedItem() - 1).ok().and_then(|n| crate::BRAINS.get(n)).map_or("", |x| x.1).into();
            let r = match id { Some(id) => agents::change(id, &name, &job, &brain), None => agents::make(&name, &job, icon, &brain) };
            match r {
                Ok(a) => { self.renew(); return self.open_agent(&a.id) }
                Err(e) => self.tell_user("That didn't work", &e), // back to the form, nothing lost
            }
        }
    }

    fn move_folder(&self, mut a: agents::Agent) {
        let p = NSOpenPanel::openPanel(self.mtm());
        p.setCanChooseDirectories(true);
        p.setCanChooseFiles(false);
        p.setCanCreateDirectories(true);
        p.setPrompt(Some(ns_string!("Work here")));
        p.setMessage(Some(&ns(&format!("Where should {} work? Nothing is moved.", a.name))));
        self.come_forward();
        if p.runModal() != NSModalResponseOK { return }
        let Some(f) = p.URL().and_then(|u| u.path()) else { return };
        a.folder = f.to_string().into();
        if let Err(e) = agents::save(&a) { return self.tell_user("That didn't work", &e) }
        // Claude keeps chats per folder, so this agent starts a new one there.
        self.forget_chat(&a.id);
        self.status(&format!("{} works there now", a.name));
    }

    fn delete_agent(&self, a: &agents::Agent) {
        let q = self.alert(&format!("Delete {}?", a.name), &format!("Its settings, memory and chat go to the Trash. Its folder of work stays where it is:\n{}", a.folder.display()), "Delete", Some("Cancel"));
        if self.run(&q) == NSAlertFirstButtonReturn { if let Err(e) = self.remove_agent(&a.id) { self.tell_user("That didn't work", &e) } }
    }

    /// Answers with where it went in the Trash.
    pub fn remove_agent(&self, id: &str) -> Result<String, String> {
        // Stopped first: a chat saves itself when it ends, which would put part of the record back.
        let theirs: Vec<u64> = self.ivars().chats.borrow().iter().filter(|c| c.agent == id).map(|c| c.id).collect();
        self.open_agent(agents::MAIN);
        self.cross_off(&theirs);
        for n in &theirs { self.stop_chat(*n) }
        let mut went = None;
        let u = NSURL::fileURLWithPath(&ns(&agents::record(id).to_string_lossy()));
        NSFileManager::defaultManager().trashItemAtURL_resultingItemURL_error(&u, Some(&mut went)).map_err(|e| e.localizedDescription().to_string())?;
        self.ivars().webs.borrow_mut().retain(|w| !theirs.contains(&w.0));
        self.ivars().chats.borrow_mut().retain(|c| c.agent != id);
        self.renew();
        Ok(went.and_then(|u| u.path()).map(|p| p.to_string()).unwrap_or_default())
    }

    fn place_window(&self, p: Place) {
        let how = match p {
            Place::Discord => "In Discord, open your server's Settings, then Integrations, Webhooks, New Webhook. Pick the channel and press Copy Webhook URL.",
            Place::Slack => "At api.slack.com/apps, make an app, turn on Incoming Webhooks, add one to a channel and copy its address.",
        };
        loop {
            let a = self.alert(&format!("Post to {}", p.name()), &format!("{how}\n\nYour agents can then post to that channel. They can't read it. The address is kept in your Keychain."), "Save", Some("Cancel"));
            if p.on() { a.addButtonWithTitle(ns_string!("Disconnect")); }
            let f = NSSecureTextField::initWithFrame(NSSecureTextField::alloc(self.mtm()), crate::rect(0.0, 0.0, 360.0, 24.0));
            f.setPlaceholderString(Some(ns_string!("Paste the webhook address")));
            a.setAccessoryView(Some(&f));
            a.layout();
            a.window().setInitialFirstResponder(Some(&f));
            let r = self.run(&a);
            let r = if r == NSAlertFirstButtonReturn { connect::set_place(p, Some(&f.stringValue().to_string())) }
                else if r == NSAlertThirdButtonReturn { connect::set_place(p, None) } else { return };
            match r {
                Ok(()) => { self.status(&format!("{} {}", p.name(), if p.on() { "is connected" } else { "is disconnected" })); return self.renew() }
                Err(e) => self.tell_user("That didn't work", &e),
            }
        }
    }

    fn server_window(&self) {
        let (mut name, mut what) = (String::new(), String::new());
        loop {
            let a = self.alert("Add an MCP server", "It runs with your permissions and your agents can use everything it offers, so add only ones you trust.", "Add", Some("Cancel"));
            let v = NSView::initWithFrame(NSView::alloc(self.mtm()), crate::rect(0.0, 0.0, 360.0, 98.0));
            let n = self.field(&v, "Name", &name, "github", 52.0);
            let w = self.field(&v, "Web address, or the command that starts it", &what, "npx -y some-mcp-server", 0.0);
            a.setAccessoryView(Some(&v));
            a.layout();
            a.window().setInitialFirstResponder(Some(&n));
            if self.run(&a) != NSAlertFirstButtonReturn { return }
            (name, what) = (n.stringValue().to_string(), w.stringValue().to_string());
            match connect::add(&name, &what) {
                Ok(()) => { self.status("Connected from your next message"); return self.renew() }
                Err(e) => self.tell_user("That didn't work", &e),
            }
        }
    }

    /// Copy, paste and close for the windows that aren't the box. The menu itself is never seen.
    pub fn main_menu(&self) {
        let (m, e) = (NSMenu::new(self.mtm()), NSMenu::new(self.mtm()));
        unsafe {
            for (t, s, k) in [("Undo", sel!(undo:), "z"), ("Redo", sel!(redo:), "Z"), ("Cut", sel!(cut:), "x"), ("Copy", sel!(copy:), "c"), ("Paste", sel!(paste:), "v"),
                ("Select All", sel!(selectAll:), "a"), ("Close", sel!(performClose:), "w"), ("Reload", sel!(reload:), "r")] {
                e.addItemWithTitle_action_keyEquivalent(&ns(t), Some(s), &ns(k));
            }
            m.addItemWithTitle_action_keyEquivalent(ns_string!("Edit"), None, ns_string!("")).setSubmenu(Some(&e));
        }
        NSApplication::sharedApplication(self.mtm()).setMainMenu(Some(&m));
    }

    /// Whether a point in the box is on the agent's name, which opens the menu when clicked.
    pub fn on_name(&self, p: NSPoint) -> bool {
        let ui = self.ui();
        let top = ui.content.bounds().size.height;
        p.y > top - SMALL && p.y < top - INPUT && p.x > 12.0 && p.x < ui.chev.frame().origin.x + 20.0
    }
}

fn open(p: &std::path::Path) { let _ = std::process::Command::new("/usr/bin/open").arg(p).status(); }


#[cfg(test)]
mod tests {
    #[test]
    fn opens_again_only_once_it_is_gone() {
        let f = std::env::temp_dir().join(format!("updraft-again-{}", std::process::id()));
        let _ = std::fs::remove_file(&f);
        let mut old = std::process::Command::new("/bin/sleep").arg("30").spawn().unwrap();
        let mut c = super::after(old.id(), "/usr/bin/touch", f.to_str().unwrap()).spawn().unwrap();
        std::thread::sleep(std::time::Duration::from_millis(400));
        assert!(!f.exists());
        old.kill().unwrap();
        old.wait().unwrap();
        assert!(c.wait().unwrap().success() && f.exists());
        let _ = std::fs::remove_file(&f);
    }
}

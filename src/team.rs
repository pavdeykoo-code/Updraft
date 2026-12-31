//! Agents working together: handing out tasks, waiting for replies, background work, notes and memory.
use crate::timers;
use crate::connect::{self, Place};
use crate::{agents, claude, skills, trace, App, Chat, Who};
use objc2::{DefinedClass, MainThreadOnly};
use objc2_app_kit::NSSound;
use objc2_foundation::ns_string;
use serde_json::{json, Value};
use std::time::Instant;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum State { Waiting, Working, Done, Failed, Stopped }

pub struct Task {
    pub what: String,
    /// The chat that wanted it.
    pub from: u64,
    /// Set when that chat is waiting for the reply.
    pub batch: Option<u64>,
    pub depth: u8,
    pub state: State,
    pub began: Instant,
}

/// One "ask": a tool call that is answered when all its tasks have finished.
pub struct Batch { id: u64, pub chat: u64, req: String, msg: Value, pub tasks: Vec<u64> }

/// How many agents work at the same moment. Each needs a few hundred megabytes.
pub fn at_once() -> usize {
    static N: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    *N.get_or_init(|| {
        let gb = std::process::Command::new("/usr/sbin/sysctl").args(["-n", "hw.memsize"]).output().ok()
            .and_then(|o| String::from_utf8_lossy(&o.stdout).trim().parse::<u64>().ok()).unwrap_or(0) >> 30;
        if gb >= 32 { 6 } else if gb >= 16 { 4 } else { 3 }
    })
}
/// An agent that was asked can ask others, but those can't ask again.
const DEEPEST: u8 = 2;

pub fn tools(task: bool, depth: u8) -> Value {
    let (s, n, b) = (json!({"type":"string"}), json!({"type":"integer"}), json!({"type":"boolean"}));
    let t = |name: &str, d: &str, props: Value, req: &[&str]| json!({"name":name,"description":d,"inputSchema":{"type":"object","properties":props,"required":req}});
    let jobs = |d: &str| json!({"type":"array","minItems":1,"maxItems":8,"items":{"type":"object","required":["agent","message"],
        "properties":{"agent":{"type":"string","description":"The agent's name."},"message":{"type":"string","description":d},
        "task":{"type":"integer","description":"The number of an earlier task, to carry on that conversation instead of starting a new one."}}}});
    let mut v = vec![
        t("remember", "Save one short fact to your memory, for every later chat. everyone shares it with all the agents; use that for facts about the user.", json!({"fact":s,"everyone":b}), &["fact"]),
        t("forget", "Remove every remembered line that contains these words.", json!({"words":s}), &["words"]),
        t("tell", "Leave a note for another agent. It is read the next time that agent works. For a reply, use ask.", json!({"agent":s,"message":s}), &["agent","message"]),
    ];
    if depth < DEEPEST {
        v.push(t("ask", "Give work to one or more agents, all at the same time, and wait for their replies.", json!({"jobs":jobs("Everything the agent needs to know, and what to send back.")}), &["jobs"]));
    }
    if !task {
        v.push(t("remind", "Remind the user of something later: Updraft shows it and says it out loud. Give minutes from now, or at as HH:MM in 24-hour time. days says which day at is on: 0 today, 1 tomorrow, and so on; without it, the next time the clock shows that. If you need to know what day it is, call reminders first.", json!({"text":s,"minutes":{"type":"number"},"at":s,"days":n}), &["text"]));
        v.push(t("reminders", "List the user's timers and reminders, and say what day and time it is now.", json!({}), &[]));
        v.push(t("cancel_reminder", "Cancel a timer or reminder by its number.", json!({"number":n}), &["number"]));
        v.push(t("start", "Give agents work to do in the background. Answers at once; the user is told as each one finishes.", json!({"jobs":jobs("Everything the agent needs to know, and what to hand in.")}), &["jobs"]));
        v.push(t("check", "See how background work is going, and read what finished tasks handed in. task picks one by number.", json!({"task":n}), &[]));
        v.push(t("stop", "Stop a background task.", json!({"task":n}), &["task"]));
        v.push(t("make_agent", "Make a new agent for the user. job says, in a few sentences, what it does and how it should work. smart uses a stronger model that costs far more; only if the user asks for it.", json!({"name":s,"job":s,"smart":b}), &["name","job"]));
    }
    if !skills::ready().is_empty() { v.push(t("skill", "Open one of the user's skills: how to do a certain kind of job.", json!({"name":s}), &["name"])) }
    let on: Vec<&str> = Place::ALL.into_iter().filter(|p| p.on()).map(Place::name).collect();
    if !on.is_empty() {
        v.push(t("post", "Post a message to the user's channel.", json!({"to":{"type":"string","enum":on},"text":s}), &["to","text"]));
    }
    Value::Array(v)
}

/// These only touch Updraft's own things, so they never need asking about. What the agents then do is still asked about.
pub const FREE: [&str; 11] = ["skill", "remember", "forget", "tell", "ask", "start", "check", "stop", "remind", "reminders", "cancel_reminder"];

pub fn short(s: &str, n: usize) -> String {
    let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if s.chars().count() <= n { s } else { s.chars().take(n - 1).collect::<String>() + "…" }
}

fn names(v: &[String]) -> String {
    match v { [] => String::new(), [a] => a.clone(), [rest @ .., z] => format!("{} and {z}", rest.join(", ")) }
}

impl Chat {
    /// Its reply so far.
    pub fn reply(&self) -> String {
        self.turns.iter().rev().find(|t| t.0 == Who::Claude && !t.1.is_empty()).map(|t| t.1.clone()).unwrap_or_default()
    }
}

impl App {
    /// A team or browser tool an agent is using, already allowed.
    pub fn call(&self, id: u64, req: String, server: &str, msg: Value) {
        let name = msg["params"]["name"].as_str().unwrap_or("").to_string();
        trace(&format!("tool {server} {name} for chat {id}"));
        if server == "browser" { return self.browse(id, req, msg) }
        let a = msg["params"]["arguments"].clone();
        let s = |k: &str| a[k].as_str().unwrap_or("").to_string();
        let Some((me, task)) = self.see(id, |c| (c.agent.clone(), c.task.is_some())) else { return };
        let me = agents::get(&me);
        let said = match name.as_str() {
            "ask" => match self.ask(id, &req, &msg, &a["jobs"]) { Ok(()) => return, Err(e) => Err(e) },
            "remind" if !task => match (a["minutes"].as_f64().map(|m| m * 60.0), a["at"].as_str().and_then(|t| timers::clock(t, a["days"].as_i64()))) {
                (Some(m), _) if (1.0..=86400.0 * 366.0).contains(&m) => self.remind(m, &s("text")),
                (None, Some(t)) => self.remind(t - timers::now(), &s("text")),
                _ => Err("Give minutes from now, or at as HH:MM, at a time that is still to come.".into()),
            },
            "reminders" if !task => Ok(format!("It is {}.\n{}", timers::today(), timers::list())),
            "cancel_reminder" if !task => timers::remove(a["number"].as_u64().unwrap_or(0)).map(|r| { self.plan_reminder(); format!("Cancelled: {}", if r.what.is_empty() { "the timer" } else { &r.what }) }),
            "start" if !task => self.start(id, &a["jobs"]),
            "check" if !task => Ok(self.progress(id, a["task"].as_u64())),
            "stop" if !task => self.stop_task(id, a["task"].as_u64().unwrap_or(0)),
            "tell" => match agents::find(&s("agent")) {
                Some(to) if to.id != me.id => agents::leave_note(&to.id, &me.name, &s("message")).map(|_| format!("Left a note for {}.", to.name)),
                Some(_) => Err("That is you. Use remember instead.".into()),
                None => Err(no_agent(&s("agent"))),
            },
            "remember" => agents::remember((a["everyone"] != true).then_some(me.id.as_str()), &s("fact")).map(|_| { self.say(id, "Remembering…"); "Saved.".into() }),
            "skill" => skills::read(&s("name")).map(|t| { self.say(id, &format!("Using {}…", s("name"))); t }),
            "forget" => agents::forget(&me.id, &s("words")).map(|g| if g.is_empty() { "Nothing in memory says that.".into() } else { format!("Forgot:\n{}", g.join("\n")) }),
            "make_agent" if !task => agents::make(&s("name"), &s("job"), "", if a["smart"] == true { "opus" } else { "" })
                .map(|n| format!("Made {}. The user can talk to it from the menu under Updraft's name, or by typing @{} first. You can give it work from your next message on.", n.name, n.name)),
            "post" => {
                let Some(p) = Place::from(&s("to")) else { return self.answer(id, &req, &msg, Err("Post to Discord or Slack.".into())) };
                self.say(id, &format!("Posting to {}…", p.name()));
                // Sending can take a moment, so it happens off to the side.
                if let Some(back) = self.see(id, |c| c.proc_.as_ref().map(|p| p.replier())).flatten() {
                    let (who, text) = (me.name, s("text"));
                    std::thread::spawn(move || back.answer(&req, &msg, connect::post(p, &who, &text).map(|_| claude::words("Posted."))));
                }
                return;
            }
            _ => Err(format!("There is no tool called {name}.")),
        };
        self.answer(id, &req, &msg, said.map(|t| claude::words(&t)));
    }

    pub fn answer(&self, id: u64, req: &str, msg: &Value, said: Result<Value, String>) {
        if let Some(back) = self.see(id, |c| c.proc_.as_ref().map(|p| p.replier())).flatten() {
            // Off to the side: a picture is big, and claude may take a moment to read it.
            let (req, msg) = (req.to_string(), msg.clone());
            std::thread::spawn(move || back.answer(&req, &msg, said));
        }
    }

    /// Work that hasn't started yet is simply crossed off.
    pub fn cross_off(&self, tasks: &[u64]) {
        for n in tasks {
            self.edit(*n, |c| if let Some(t) = c.task.as_mut().filter(|t| t.state == State::Waiting) {
                t.state = State::Stopped;
                if let Some(r) = c.turns.last_mut() { r.1 = "Stopped.".into() }
            });
        }
    }

    /// Checks every job before starting any of them.
    fn jobs(&self, from: u64, jobs: &Value) -> Result<Vec<(agents::Agent, String, Option<u64>)>, String> {
        let mut out = Vec::new();
        for j in jobs.as_array().into_iter().flatten() {
            let (who, what) = (j["agent"].as_str().unwrap_or(""), j["message"].as_str().unwrap_or("").trim());
            let mut a = agents::find(who).ok_or_else(|| no_agent(who))?;
            if what.is_empty() { return Err(format!("Say what {} should do.", a.name)) }
            let old = match j["task"].as_u64() {
                None => None,
                Some(n) => {
                    let (agent, busy) = self.see(n, |c| c.task.as_ref().filter(|t| t.from == from).map(|_| (c.agent.clone(), c.active()))).flatten().ok_or(format!("You have no task {n}."))?;
                    if busy || out.iter().any(|o: &(agents::Agent, String, Option<u64>)| o.2 == Some(n)) { return Err(format!("Task {n} is still being worked on.")) }
                    a = agents::get(&agent);
                    Some(n)
                }
            };
            out.push((a, what.to_string(), old));
        }
        if out.is_empty() { return Err("There are no jobs.".into()) }
        let live = self.ivars().chats.borrow().iter().filter(|c| c.task.is_some() && c.active()).count();
        if live + out.len() > 24 { return Err("Too many tasks are running already.".into()) }
        Ok(out)
    }

    fn ask(&self, id: u64, req: &str, msg: &Value, jobs: &Value) -> Result<(), String> {
        let depth = self.see(id, |c| c.depth()).unwrap_or(0);
        if depth >= DEEPEST { return Err("You can't pass this on. Do it yourself.".into()) }
        let jobs = self.jobs(id, jobs)?;
        let who = names(&jobs.iter().map(|j| j.0.name.clone()).collect::<Vec<_>>());
        self.say(id, &format!("{} {} on it…", short(&who, 40), if jobs.len() == 1 { "is" } else { "are" }));
        let batch = self.next();
        let tasks = jobs.into_iter().map(|(a, what, old)| self.add_task(&a.id, what, old, id, Some(batch), depth + 1)).collect();
        self.ivars().batches.borrow_mut().push(Batch { id: batch, chat: id, req: req.into(), msg: msg.clone(), tasks });
        self.start_waiting();
        Ok(())
    }

    fn start(&self, id: u64, jobs: &Value) -> Result<String, String> {
        let list: Vec<String> = self.jobs(id, jobs)?.into_iter().map(|(a, what, old)| {
            let n = self.add_task(&a.id, what, old, id, None, 1);
            format!("Task {n}: {}", a.name)
        }).collect();
        self.start_waiting();
        Ok(format!("Started.\n{}\nThe user will see each result when it is ready.", list.join("\n")))
    }

    fn progress(&self, from: u64, one: Option<u64>) -> String {
        let chats = self.ivars().chats.borrow();
        let list: Vec<String> = chats.iter().filter(|c| one.is_none_or(|n| c.id == n)).filter_map(|c| {
            let t = c.task.as_ref().filter(|t| t.from == from && t.batch.is_none())?;
            let reply = c.reply();
            let state = match t.state { State::Waiting => "waiting its turn".into(), State::Working => format!("working, {} seconds so far", t.began.elapsed().as_secs()),
                State::Done => "finished".into(), State::Failed => "didn't work".into(), State::Stopped => "stopped".to_string() };
            let said = if reply.is_empty() { String::new() } else { format!("\n{}", if one.is_some() { reply } else { short(&reply, 400) }) };
            Some(format!("Task {} ({}): {state}. Asked for: {}{said}", c.id, agents::get(&c.agent).name, short(&t.what, 160)))
        }).collect();
        if list.is_empty() { "There is no background work.".into() } else { list.join("\n\n") }
    }

    fn stop_task(&self, from: u64, n: u64) -> Result<String, String> {
        if !self.see(n, |c| c.active() && c.task.as_ref().is_some_and(|t| t.from == from)).unwrap_or(false) { return Err(format!("Task {n} isn't running.")) }
        self.stop_chat(n);
        Ok(format!("Stopped task {n}."))
    }

    pub fn add_task(&self, agent: &str, what: String, old: Option<u64>, from: u64, batch: Option<u64>, depth: u8) -> u64 {
        let task = Task { what: what.clone(), from, batch, depth, state: State::Waiting, began: Instant::now() };
        let turns = |c: &mut Chat| { c.turns.push((Who::Me, what)); c.turns.push((Who::Claude, String::new())) };
        if let Some(n) = old {
            self.edit(n, |c| { c.task = Some(task); turns(c) });
            return n;
        }
        let id = self.next();
        let mut c = Chat::new(id, agent);
        c.task = Some(task);
        c.pics = self.ivars().pics.take();
        turns(&mut c);
        let mut all = self.ivars().chats.borrow_mut();
        all.push(c);
        // Keep the last twenty finished tasks, and any whose reply is still to be passed on.
        let due: Vec<u64> = self.ivars().batches.borrow().iter().flat_map(|b| b.tasks.clone()).collect();
        let done: Vec<u64> = all.iter().filter(|c| c.task.is_some() && !c.active() && c.id != self.open_id() && !due.contains(&c.id)).map(|c| c.id).collect();
        for n in done.iter().take(done.len().saturating_sub(20)) { all.retain(|c| c.id != *n) }
        id
    }

    /// Work handed straight to an agent from the box, with @name or ⌘Return.
    pub fn hand_over(&self, agent: &agents::Agent, what: String) {
        let from = self.home();
        let n = self.add_task(&agent.id, what, None, from, None, 1);
        self.start_waiting();
        self.status(&if self.see(n, |c| c.active()).unwrap_or(false) { format!("{} is on it", agent.name) } else { "That didn't start".into() });
    }

    /// Starts tasks as places come free. One that is waiting for others doesn't take up a place.
    pub fn start_waiting(&self) {
        loop {
            let next = {
                let (all, b) = (self.ivars().chats.borrow(), self.ivars().batches.borrow());
                let on = |s: State| all.iter().filter(move |c| c.task.as_ref().is_some_and(|t| t.state == s));
                let working = on(State::Working).filter(|c| !b.iter().any(|b| b.chat == c.id)).count();
                if working >= at_once() { None } else {
                    // Helpers someone is waiting for go first, so half-done work doesn't pile up.
                    on(State::Waiting).min_by_key(|c| std::cmp::Reverse(c.depth())).map(|c| {
                        let t = c.task.as_ref().unwrap();
                        (c.id, c.agent.clone(), t.what.clone(), all.iter().find(|f| f.id == t.from).map(|f| f.agent.clone()), t.batch.is_some())
                    })
                }
            };
            let Some((id, agent, what, from, asked)) = next else { break };
            self.edit(id, |c| if let Some(t) = &mut c.task { t.state = State::Working; t.began = Instant::now() });
            let what = match from.filter(|f| asked && *f != agent) { Some(f) => format!("From {}:\n{what}", agents::get(&f).name), None => what };
            self.deliver(id, what);
        }
        self.buttons();
    }

    /// Passes a finished task's result on to whoever wanted it.
    pub fn task_done(&self, id: u64, state: State) {
        self.ivars().webs.borrow_mut().retain(|w| w.0 != id);
        let Some((from, batch, what, agent, reply)) = self.edit(id, |c| {
            if let Some(p) = c.proc_.take() { claude::release(p) }
            let reply = c.reply_now();
            let t = c.task.as_mut()?;
            t.state = state;
            Some((t.from, t.batch, t.what.clone(), c.agent.clone(), reply))
        }).flatten() else { return };
        let name = agents::get(&agent).name;
        match batch {
            Some(b) => {
                let ready = {
                    let (all, mut bs) = (self.ivars().chats.borrow(), self.ivars().batches.borrow_mut());
                    let open = |n: &u64| all.iter().any(|c| c.id == *n && c.active());
                    bs.iter().position(|x| x.id == b && !x.tasks.iter().any(open)).map(|i| bs.remove(i))
                };
                if let Some(b) = ready {
                    let parts: Vec<String> = b.tasks.iter().filter_map(|n| self.see(*n, |c| {
                        let how = match c.task.as_ref().map(|t| t.state) { Some(State::Done) => "", Some(State::Stopped) => " was stopped", _ => " ran into a problem" };
                        format!("## {}{how} (task {n})\n{}", agents::get(&c.agent).name, c.reply_now())
                    })).collect();
                    self.say(b.chat, "Working…");
                    self.answer(b.chat, &b.req, &b.msg, Ok(claude::words(&parts.join("\n\n"))));
                }
            }
            None if state != State::Stopped => {
                let how = if state == State::Done { "finished" } else { "couldn't finish" };
                let shown = format!("**{name} {how}:** {}\n\n{reply}", short(&what, 90));
                let news = format!("Task {id} ({name}) {how}. It was asked: {}\nIt handed in:\n{reply}", short(&what, 300));
                self.edit(from, |c| {
                    c.news.push(news);
                    if c.busy { c.later.push(shown) } else { c.turns.push((Who::Claude, shown)) }
                });
                self.save(from);
                if from == self.open_id() { if !self.busy() { if self.slim() { self.status(&format!("{name} {how} a task")) } else { self.idle() } self.place(); self.render() } } else if !self.busy() { self.status(&format!("{name} {how} a task")) }
                self.come_back(true);
            }
            None => if from == self.open_id() { self.idle() },
        }
        self.start_waiting();
    }

    /// Something finished: show the box if it's hidden, without taking the keyboard.
    pub fn come_back(&self, always: bool) {
        let ui = self.ui();
        if ui.panel.isKeyWindow() && !always { return }
        if !ui.panel.isVisible() { ui.panel.setAlphaValue(1.0); ui.glow.setAlphaValue(1.0); self.present() }
        if crate::hands_off() { return }
        if let Some(s) = NSSound::soundNamed(ns_string!("Glass")) { s.play(); }
    }

    // ---- the browser ----
    pub fn browse(&self, id: u64, req: String, msg: Value) {
        self.say(id, "Browsing…");
        let mine = self.see(id, |c| c.task.is_none()).unwrap_or(false);
        let who = self.see(id, |c| agents::get(&c.agent).name).unwrap_or_default();
        let mut webs = self.ivars().webs.borrow_mut();
        if !webs.iter().any(|w| w.0 == id) {
            let w = crate::browser::Web::new(self.mtm(), &who, self);
            // Your own chat's browser is in view, so you can watch or sign in. Background work stays out of sight.
            w.show(mine);
            webs.push((id, w));
        }
        let web = &mut webs.iter_mut().find(|w| w.0 == id).unwrap().1;
        web.call(req, msg);
        drop(webs);
        self.clock();
    }

    /// Closing a browser window ends its page.
    pub fn drop_closed_webs(&self) {
        let mut gone = Vec::new();
        self.ivars().webs.borrow_mut().retain_mut(|(id, w)| { let c = w.closed(); if c { gone.extend(w.unanswered().into_iter().map(|a| (*id, a))) } !c });
        for (id, (req, msg)) in gone { self.answer(id, &req, &msg, Err("The user closed the browser window.".into())) }
    }

    pub fn step_webs(&self) {
        let done: Vec<_> = self.ivars().webs.borrow_mut().iter_mut().filter_map(|(id, w)| w.step().map(|a| (*id, a))).collect();
        for (id, a) in done {
            self.answer(id, &a.req, &a.msg, a.said);
            self.say(id, "Working…");
        }
    }
}

fn no_agent(n: &str) -> String {
    format!("There is no agent called {n}. There are: {}.", agents::all().iter().map(|a| a.name.clone()).collect::<Vec<_>>().join(", "))
}

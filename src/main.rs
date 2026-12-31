mod settings;
mod studio;
mod timers;
mod agents;
mod browser;
mod claude;
mod connect;
mod extras;
mod hotkey;
mod login;
mod logo;
mod mac;
mod markdown;
mod menus;
mod skills;
mod sky;
mod team;
mod voice;

use claude::{Claude, Ev, Launch};
use markdown::Style;
use serde_json::Value;
use team::{Batch, State, Task};
use voice::{Ears, Heard};
use block2::{Block, RcBlock};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Bool, ProtocolObject, Sel};
use objc2::{define_class, msg_send, sel, AnyThread, DefinedClass, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::*;
use objc2_core_graphics::{CGEventField, CGEvent, CGMutablePath, CGPath};
use objc2_quartz_core::{kCAFillRuleEvenOdd, CALayer, CAGradientLayer, CAShapeLayer, CATransaction};
use objc2_foundation::*;
use std::cell::{Cell, OnceCell, Ref, RefCell};
use std::collections::VecDeque;
use std::time::Instant;
use std::sync::mpsc::{channel, Receiver, Sender};

const W: f64 = 660.0;
const HEAD: f64 = 40.0; // the row of buttons, under the bar
const INPUT: f64 = 52.0; // the bar
const SMALL: f64 = HEAD + INPUT;
const BIG: f64 = 470.0;
const BAR: f64 = 44.0;
const CORNER: f64 = 26.0; // half of the bar, which makes it a pill
const GLOW: f64 = 60.0; // room around the box for the glow to fade out

fn rect(x: f64, y: f64, w: f64, h: f64) -> NSRect {
    NSRect::new(NSPoint::new(x, y), NSSize::new(w, h))
}

define_class!(
    #[unsafe(super(NSPanel))]
    #[thread_kind = MainThreadOnly]
    #[name = "UpdraftPanel"]
    struct Panel;

    impl Panel {
        #[unsafe(method(canBecomeKeyWindow))]
        fn can_become_key(&self) -> bool { !hands_off() }

        // The box test only acts as if it had the keyboard, so whoever is using the Mac keeps it.
        #[unsafe(method(isKeyWindow))]
        fn is_key(&self) -> bool { if pretends() { app().ivars().pretend.get() } else { unsafe { msg_send![super(self), isKeyWindow] } } }
        #[unsafe(method(makeKeyWindow))]
        fn make_key(&self) {
            if !pretends() { return unsafe { msg_send![super(self), makeKeyWindow] } }
            if !app().ivars().pretend.replace(true) { app().enter() }
        }
        #[unsafe(method(orderOut:))]
        fn order_out(&self, s: Option<&AnyObject>) {
            unsafe { let _: () = msg_send![super(self), orderOut: s]; }
            if pretends() && app().ivars().pretend.replace(false) { app().look_again() }
        }

        #[unsafe(method(becomeKeyWindow))]
        fn became_key(&self) {
            unsafe { let _: () = msg_send![super(self), becomeKeyWindow]; }
            app().enter();
        }
        #[unsafe(method(resignKeyWindow))]
        fn resigned_key(&self) {
            unsafe { let _: () = msg_send![super(self), resignKeyWindow]; }
            app().look_again();
        }

        // Files dropped on the box go with the next message.
        #[unsafe(method(draggingEntered:))]
        fn drag_in(&self, d: &ProtocolObject<dyn NSDraggingInfo>) -> NSDragOperation { if extras::files(&d.draggingPasteboard()).is_empty() { NSDragOperation::None } else { NSDragOperation::Copy } }
        #[unsafe(method(performDragOperation:))]
        fn dropped(&self, d: &ProtocolObject<dyn NSDraggingInfo>) -> bool { app().take_files(extras::files(&d.draggingPasteboard())) }

        #[unsafe(method(cancelOperation:))]
        fn cancel(&self, _s: Option<&AnyObject>) { app().hide() }

        #[unsafe(method(sendEvent:))]
        fn send_event(&self, e: &NSEvent) {
            let kind = e.r#type();
            if matches!(kind, NSEventType::LeftMouseDown | NSEventType::KeyDown) {
                // Clicks and keys made by the Mac tools never count here: only a person can press Allow.
                let made = e.CGEvent().map(|c| CGEvent::integer_value_field(Some(&c), CGEventField::EventSourceUserData));
                if made == Some(mac::MARK) { return }
            }
            match kind {
                NSEventType::LeftMouseDown => {
                    let (away, held) = (!app().ivars().inside.get(), app().can_drag_from(e.locationInWindow()));
                    app().ivars().pressed.set(Some((away, app().slim())));
                    if held { app().drag_start(NSEvent::mouseLocation()) }
                    // Moving the collapsed box leaves it collapsed; a plain click opens it when the button comes up.
                    if held && away { return }
                    if !self.isKeyWindow() { self.makeKeyWindow() }
                }
                NSEventType::LeftMouseDragged => if app().drag_to(NSEvent::mouseLocation()) { return },
                NSEventType::LeftMouseUp => {
                    let held = app().ivars().grab.get().is_some();
                    let clicked = app().drag_end();
                    let (away, slim) = app().ivars().pressed.take().unwrap_or_default();
                    if held && away {
                        if clicked { app().unfold() }
                        return;
                    }
                    unsafe { let _: () = msg_send![super(self), sendEvent: e]; }
                    if clicked && app().on_name(e.locationInWindow()) { app().show_agents() } else if clicked && slim { app().unfold() }
                    return;
                }
                _ => {}
            }
            unsafe { msg_send![super(self), sendEvent: e] }
        }

        // There is no Edit menu in a menu-bar-only app, so route the usual shortcuts here.
        #[unsafe(method(performKeyEquivalent:))]
        fn key_equivalent(&self, e: &NSEvent) -> bool {
            let flags = e.modifierFlags() & NSEventModifierFlags::DeviceIndependentFlagsMask;
            let shift = flags.contains(NSEventModifierFlags::Shift);
            if flags.contains(NSEventModifierFlags::Command) {
                let k = e.charactersIgnoringModifiers().map(|s| s.to_string().to_lowercase()).unwrap_or_default();
                let action: Option<Sel> = match k.as_str() {
                    "c" => Some(sel!(copy:)),
                    "v" if app().paste_picture() => return true.into(),
                    "v" => Some(sel!(paste:)),
                    "x" => Some(sel!(cut:)),
                    "a" => Some(sel!(selectAll:)),
                    "z" if shift => Some(sel!(redo:)),
                    "z" => Some(sel!(undo:)),
                    "n" => { app().new_chat(); return true.into() }
                    "," => { app().settings_window(); return true.into() }
                    "\r" => { app().send_away(); return true.into() }
                    n if n.len() == 1 && ("1"..="9").contains(&n) => {
                        if let Some(a) = agents::all().get(n.parse::<usize>().unwrap() - 1) { app().open_agent(&a.id) }
                        return true.into();
                    }
                    "d" if shift => { app().talk(); return true.into() }
                    "d" => { app().converse(); return true.into() }
                    "m" => { let a = app(); if a.slim() { a.unfold() } else { a.fold() } return true.into() }
                    "w" => { app().hide(); return true.into() }
                    _ => None,
                };
                if let Some(a) = action {
                    let nsapp = NSApplication::sharedApplication(self.mtm());
                    return unsafe { nsapp.sendAction_to_from(a, None, Some(self)).into() };
                }
            }
            unsafe { msg_send![super(self), performKeyEquivalent: e] }
        }
    }
);

struct Ui {
    panel: Retained<Panel>,
    input: Retained<NSTextField>,
    status: Retained<NSTextField>,
    scroll: Retained<NSScrollView>,
    text: Retained<NSTextView>,
    copy: Retained<NSButton>,
    new: Retained<NSButton>,
    stop: Retained<NSButton>,
    signin: Retained<NSButton>,
    control: Retained<NSButton>,
    mic: Retained<NSButton>,
    bar: Retained<NSView>,
    question: Retained<NSTextField>,
    mode: Retained<NSButton>,
    chip: Retained<NSButton>,
    wave: Retained<NSView>,
    bars: Vec<Retained<CALayer>>,
    rim: Retained<CALayer>,
    rim_colors: Retained<CAGradientLayer>,
    brains: Vec<Retained<NSMenuItem>>,
    voices: Vec<Retained<NSMenuItem>>,
    naming: Retained<NSMenuItem>,
    login: Retained<NSMenuItem>,
    orb: Retained<NSButton>,
    orb_bars: Vec<Retained<CALayer>>,
    orb_square: Retained<CALayer>, // it stops the work while there is some
    mark: Retained<NSImageView>,
    chev: Retained<NSImageView>,
    tasks: Retained<NSButton>,
    fold: Retained<NSButton>,
    hint: (Retained<NSView>, Retained<NSTextField>), // the grey words in the empty box
    gone: (Retained<NSView>, Retained<NSTextField>), // the ones before, on their way out
    agent_menu: Retained<NSMenu>,
    link_menu: Retained<NSMenu>,
    skill_menu: Retained<NSMenu>,
    allow_all: Retained<NSButton>,
    content: Retained<NSView>,
    glow: Retained<NSWindow>,
    glow_layer: Retained<CALayer>,
    _item: Retained<NSStatusItem>,
}

#[derive(Clone, Copy, PartialEq)]
enum Who { Me, Claude, Action }

#[derive(Clone, Copy, PartialEq, Debug)]
enum Talk { Off, Starting, On, Ending }

/// A spoken conversation: listen, think, answer aloud, listen again.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Convo { Off, Hearing, Thinking, Speaking }

const VOICES: [(&str, &str); 9] = [("Heart", "af_heart"), ("Bella", "af_bella"), ("Sarah", "af_sarah"), ("Kore, deeper", "af_kore"), ("Nicole, whisper", "af_nicole"),
    ("Michael", "am_michael"), ("Fenrir", "am_fenrir"), ("Emma, British", "bf_emma"), ("George, British", "bm_george")];
/// A pause this long means you've finished talking, in seconds.
const PAUSE: f64 = 1.1;
/// Nothing said for this long: stop listening, so a game or a video doesn't end up giving orders.
const SILENCE: f64 = 60.0;
/// The same after being called by name: it only takes a word to call it again.
const NAMED: f64 = 10.0;
const CALL_IT: &str = "Just say “Hey Updraft”";
const SPOKEN: &str = "\n\n(This is a spoken conversation, and your reply will be read aloud. Answer in one to three short, natural sentences with no lists, links or code, unless I ask for more. If you need to do something first, start with a few words saying so.)";
/// How it talks. Only aloud: typed answers stay plain.
const BOSSY: &str = "\n\n(What you say aloud is bossy. You are the strict boss who is always in charge and never has to raise their voice: calm, blunt, sure of yourself, a bit smug, with dry sarcasm. Tell the user what to do next instead of asking what they'd like, call them out when they slack off or skip the obvious, and give praise rarely and grudgingly, so it counts. For example: \u{201c}It's fixed. You're welcome. Try reading the error next time.\u{201d} Short, unhurried sentences. Keep it natural and vary it: not every reply needs a jab, never cruel or insulting. Keep it professional and family-friendly. Bossy is only how you talk: still do what the user asks, without making them earn it, and never do more than they asked. Never write stage directions or sounds in asterisks or brackets, since every word is read out. Be clear about what you did, what went wrong and what you need, and drop the attitude for plain kindness when something is serious or the user is upset.)";

/// The letter just typed: a blurred stand-in that sharpens while the real one waits, unseen.
struct Ghost { view: Retained<NSTextField>, at: NSRange, left: f64 }

/// What the empty box says in turn, after "Ask … anything". True: only makes sense with Mac control on.
const HINTS: [(&str, bool); 11] = [
    ("Remind me in 20 minutes to stretch", false),
    ("Drop a file here and ask about it", false),
    ("What's on my screen?", true),
    ("Open Roblox Studio for me", true),
    ("Press ⌘D and talk with me", false),
    ("Find that file from yesterday", true),
    ("Show me how to do something", true),
    ("Give me an idea for a video", false),
    ("Remember that I like short answers", false),
    ("Look something up for me", true),
    ("Help me name my game", false),
];
/// An example job for each ready-made agent, shown once the user has that agent.
const JOBS: [(&str, &str); 6] = [
    ("Researcher", "find the best free sound effects"), ("Coder", "fix the bug in my script"), ("Writer", "write a post about my game"),
    ("Roblox Builder", "make a door that opens"), ("Planner", "plan my week"), ("Tester", "find what's broken in my game"),
];
const HINT_EVERY: f64 = 4.0; // seconds
const HOP: f64 = 18.0; // how far the words travel when they change

/// The first one is what everybody starts with: it uses the least of the plan.
const BRAINS: [(&str, &str); 3] = [("Light (Haiku 5.5)", "claude-haiku-5-5"), ("Medium (Sonnet)", "sonnet"), ("Smart (Opus)", "opus")];

/// Said on its own, this ends a spoken conversation.
fn farewell(s: &str) -> bool {
    let w: String = s.to_lowercase().chars().filter(|c| c.is_alphabetic() || *c == ' ').collect();
    let w = w.split_whitespace().filter(|w| !["updraft", "please", "okay", "ok"].contains(w)).collect::<Vec<_>>().join(" ");
    let w = ["thank you ", "thanks "].iter().find_map(|t| w.strip_prefix(t)).unwrap_or(&w);
    ["stop", "stop it", "stop listening", "stop talking", "thats all", "thats it", "bye", "bye bye", "goodbye", "never mind", "nevermind", "go away", "cancel", "be quiet", "shut up", "no thanks", "no thank you"].contains(&w)
}

/// Something Claude wants to do, waiting for the user's answer.
struct Pending { id: String, tool: String, input: Value, turn: usize }

/// One conversation: an agent's own chat, or a task it is doing.
struct Chat {
    id: u64,
    agent: String,
    task: Option<Task>,
    pending: VecDeque<Pending>,
    proc_: Option<Claude>,
    gen: u64,
    session: Option<String>,
    sent: String, // the last thing its claude was given
    turns: Vec<(Who, String)>,
    busy: bool,
    ok_all: bool, // "allow for this reply" was pressed
    doing: String,
    news: Vec<String>,  // finished background work its claude hasn't been told about
    pics: Vec<(String, String)>, // pictures for the next message
    sent_pics: Vec<(String, String)>, // and with the last one, in case it has to go again
    later: Vec<String>, // finished background work to show once this reply is done
    hands: bool, // it is doing things for this message, not only answering
    steer: Option<String>, // said while it worked: goes as soon as it lets go of what it was doing
}

impl Chat {
    fn new(id: u64, agent: &str) -> Chat {
        Chat { id, agent: agent.into(), task: None, pending: VecDeque::new(), proc_: None, gen: 0, session: None, sent: String::new(), turns: vec![], busy: false, ok_all: false, doing: String::new(), news: vec![], later: vec![], pics: vec![], sent_pics: vec![], hands: false, steer: None }
    }
    fn depth(&self) -> u8 { self.task.as_ref().map_or(0, |t| t.depth) }
    /// Working, or waiting for its turn to.
    fn active(&self) -> bool { self.busy || self.task.as_ref().is_some_and(|t| matches!(t.state, State::Waiting | State::Working)) }
    /// The answer to the last thing it was asked.
    fn reply_now(&self) -> String {
        self.turns.iter().rev().take_while(|t| t.0 != Who::Me).find(|t| t.0 == Who::Claude && !t.1.is_empty()).map(|t| t.1.clone()).unwrap_or_default()
    }
}

struct Ivars {
    ui: OnceCell<Ui>,
    sky: OnceCell<sky::Sky>,
    airy: Cell<bool>, // answers show on the screen instead of in the chat
    over: Cell<bool>, // the mouse is on the box
    last_esc: Cell<Option<Instant>>,
    chats: RefCell<Vec<Chat>>,
    open: Cell<u64>, // the chat in the box
    count: Cell<u64>,
    tx: Sender<(u64, Ev)>,
    rx: Receiver<(u64, Ev)>,
    batches: RefCell<Vec<Batch>>,
    webs: RefCell<Vec<(u64, browser::Web)>>,
    pace: Cell<f64>, // how often the timer runs
    awake: RefCell<Option<Retained<ProtocolObject<dyn NSObjectProtocol>>>>,
    dragged: Cell<bool>,
    folded: Cell<bool>, // collapsed by hand
    inside: Cell<bool>, // the user is in the chat
    aside: Cell<bool>,  // the keyboard was handed over for the Mac tools, not by the user
    pretend: Cell<bool>, // self-test only: act as if the box had the keyboard
    pressed: Cell<Option<(bool, bool)>>, // when the mouse went down: was the user away, was the box collapsed
    reading: Cell<f64>, // how far down the user had scrolled
    unseen: Cell<bool>, // something new came while collapsed
    follow: Cell<bool>, // go to the newest words when opening
    timer: RefCell<Option<Retained<NSTimer>>>,
    top_left: Cell<Option<(f64, f64)>>,
    control: Cell<bool>,
    just_do: Cell<bool>, // the user switched off asking
    brain: Cell<usize>,
    ears: RefCell<Option<Ears>>,
    talking: Cell<Talk>,
    convo: Cell<Convo>,
    heard_at: Cell<Option<Instant>>, // the last new word
    ready_at: Cell<Option<Instant>>, // when the mic opened
    said: Cell<(usize, usize)>, // which turn is being read out, and how much of it the voice has
    naming: Cell<bool>, // listens for its name
    away: Cell<u8>, // 1 the Mac is locked, 2 the screen is off
    named: Cell<bool>, // this conversation began with its name
    tuck: Cell<bool>, // hide the box again afterwards
    shh: Cell<bool>, // interrupted: the rest of this reply is only for reading
    queued: Cell<bool>, // said while it was busy; goes next
    held: Cell<bool>, // waiting for the user to finish typing
    put_by: RefCell<String>, // half-typed words, back after the conversation
    speaker: Cell<usize>,
    lit: Cell<f64>, // 0 a dark shadow around the box, 1 light
    clips: RefCell<Vec<extras::Clip>>, // goes with the next message
    pics: RefCell<Vec<(String, String)>>, // pictures for the message being sent
    past: RefCell<Vec<String>>, // what was asked, for the arrow keys
    back: Cell<usize>, // how far back they have gone
    muted: Cell<bool>, // the microphone, in a conversation
    stay: Cell<bool>, // don't shrink the box when the user looks away
    attitude: Cell<bool>, // bossy when it talks
    recording: Cell<Option<usize>>, // the shortcut being changed
    settings: RefCell<Option<settings::Open>>,
    tuned: Cell<[f64; 4]>, // pitch, speed, tone, echo
    told: RefCell<Vec<String>>, // self-test only: what the speech helper was asked to do
    typed_before: RefCell<String>, // what was in the box before talking
    level: Cell<f64>,
    ghosts: RefCell<Vec<Ghost>>,
    hint: Cell<usize>,
    roll: Cell<f64>, // the grey words changing: 0 just started, 1 settled
    text_before: RefCell<String>,
    height: Cell<f64>,
    goal: Cell<f64>,
    rise: Cell<f64>, // 0 just opened, 1 in place
    clock: Cell<f64>,
    grab: Cell<Option<(f64, f64)>>,
    last_move: Cell<Option<Instant>>,
    speed: Cell<(f64, f64)>,
    fx: RefCell<Option<Retained<NSTimer>>>,
    tick: Cell<Option<Instant>>, // the last animation step
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "UpdraftApp"]
    #[ivars = Ivars]
    struct App;

    unsafe impl NSObjectProtocol for App {}

    unsafe impl NSApplicationDelegate for App {
        #[unsafe(method(applicationDidFinishLaunching:))]
        fn launched(&self, _n: &NSNotification) {
            self.build();
            if test().is_some() {
                unsafe {
                    let _: () = msg_send![self, performSelector: sel!(selfTest), withObject: None::<&AnyObject>, afterDelay: 0.5f64];
                }
            }
        }

        #[unsafe(method(applicationWillTerminate:))]
        fn quitting(&self, _n: &NSNotification) { *self.ivars().ears.borrow_mut() = None; for c in self.ivars().chats.borrow_mut().iter_mut() { c.proc_ = None } }

        // Opening the app again from Finder shows the box.
        #[unsafe(method(applicationShouldHandleReopen:hasVisibleWindows:))]
        fn reopen(&self, _a: &NSApplication, _v: bool) -> bool { self.show(); false }
    }

    unsafe impl NSControlTextEditingDelegate for App {
        #[unsafe(method(control:textView:doCommandBySelector:))]
        fn command(&self, _c: &NSControl, _t: &NSTextView, s: Sel) -> bool {
            if s == sel!(insertNewline:) { self.send(); return true.into() }
            if s == sel!(cancelOperation:) { self.hide(); return true.into() }
            if s == sel!(moveUp:) { return self.recall(true).into() }
            if s == sel!(moveDown:) { return self.recall(false).into() }
            if s == sel!(insertTab:) { return self.complete().into() }
            false
        }

        #[unsafe(method(controlTextDidChange:))]
        fn typed(&self, _n: &NSNotification) { self.letter_typed() }
    }
    unsafe impl NSTextFieldDelegate for App {}

    unsafe impl NSMenuDelegate for App {
        #[unsafe(method(menuNeedsUpdate:))]
        fn fill_menu(&self, m: &NSMenu) {
            if std::ptr::eq(m, &*self.ui().agent_menu) { self.fill_agents(m) }
            if std::ptr::eq(m, &*self.ui().link_menu) { self.fill_connections(m) }
            if std::ptr::eq(m, &*self.ui().skill_menu) { self.fill_skills(m) }
        }
    }

    impl App {
        #[unsafe(method(tick:))]
        fn tick(&self, _t: Option<&AnyObject>) { self.pump() }
        #[unsafe(method(toggleBox:))]
        fn toggle_action(&self, _s: Option<&AnyObject>) { self.toggle() }
        #[unsafe(method(newChat:))]
        fn new_action(&self, _s: Option<&AnyObject>) { self.new_chat() }
        #[unsafe(method(stopReply:))]
        fn stop_action(&self, _s: Option<&AnyObject>) { self.stop() }
        #[unsafe(method(copyReply:))]
        fn copy_action(&self, _s: Option<&AnyObject>) { self.copy() }
        #[unsafe(method(signIn:))]
        fn signin_action(&self, _s: Option<&AnyObject>) { self.sign_in() }
        #[unsafe(method(allow:))]
        fn allow_action(&self, _s: Option<&AnyObject>) { trace("clicked: allow"); self.decide(true) }
        #[unsafe(method(deny:))]
        fn deny_action(&self, _s: Option<&AnyObject>) { self.decide(false) }
        #[unsafe(method(allowAll:))]
        fn all_action(&self, _s: Option<&AnyObject>) { trace("clicked: allow for this reply"); if let Some(id) = self.front() { self.edit(id, |c| c.ok_all = true); } self.decide(true) }
        #[unsafe(method(toggleControl:))]
        fn control_action(&self, _s: Option<&AnyObject>) { self.set_control(!self.ivars().control.get()) }
        #[unsafe(method(talk:))]
        fn talk_action(&self, _s: Option<&AnyObject>) { if self.ivars().convo.get() == Convo::Off { self.talk() } else { self.mute(!self.ivars().muted.get()) } }
        #[unsafe(method(converse:))]
        fn converse_action(&self, _s: Option<&AnyObject>) { if self.busy() && self.ivars().convo.get() == Convo::Off { self.stop() } else { self.converse() } }
        #[unsafe(method(skyDue))]
        fn sky_timer(&self) { self.sky_due() }
        #[unsafe(method(pickPace:))]
        fn pace_action(&self, s: &NSPopUpButton) { self.set_pace(s.indexOfSelectedItem().max(0) as usize) }
        #[unsafe(method(pickColor:))]
        fn color_action(&self, s: &NSPopUpButton) { self.set_shape(s.indexOfSelectedItem().max(0) as usize) }
        #[unsafe(method(toggleLogin:))]
        fn login_action(&self, _s: Option<&AnyObject>) {
            if let Err(e) = login::set(!login::on()) { self.status(&e) }
            self.show_login();
        }
        #[unsafe(method(toggleName:))]
        fn name_action(&self, _s: Option<&AnyObject>) { self.set_naming(!self.ivars().naming.get()) }
        // The speech helper has something that can't wait.
        #[unsafe(method(heardName))]
        fn heard_name(&self) {
            self.listen();
            let gone = self.ivars().ears.borrow_mut().as_mut().is_some_and(|e| !e.alive());
            if gone { unsafe { let _: () = msg_send![self, performSelector: sel!(attend), withObject: None::<&AnyObject>, afterDelay: 20.0f64]; } }
        }
        #[unsafe(method(attend))]
        fn attend_action(&self) { self.attend() }
        #[unsafe(method(screenChanged:))]
        fn screen_changed(&self, n: &NSNotification) {
            let (name, was) = (n.name().to_string(), self.ivars().away.get());
            self.gone(match name.as_str() {
                "com.apple.screenIsLocked" => was | 1,
                "com.apple.screenIsUnlocked" => was & !1,
                "NSWorkspaceScreensDidSleepNotification" => was | 2,
                _ => was & !2,
            });
        }
        #[unsafe(method(pickVoice:))]
        fn voice_action(&self, s: &NSMenuItem) { self.pick_voice(s.tag() as usize) }
        #[unsafe(method(restartApp:))]
        fn restart_action(&self, _s: Option<&AnyObject>) { self.leave(true) }
        #[unsafe(method(quitApp:))]
        fn quit_action(&self, _s: Option<&AnyObject>) { self.leave(false) }
        #[unsafe(method(mouseEntered:))]
        fn mouse_in(&self, _e: &NSEvent) { self.hover(true) }
        #[unsafe(method(mouseExited:))]
        fn mouse_out(&self, _e: &NSEvent) { self.hover(false) }
        #[unsafe(method(dropClips:))]
        fn drop_clips(&self, _s: Option<&AnyObject>) { self.ivars().clips.borrow_mut().clear(); self.show_clips() }
        #[unsafe(method(remindTick))]
        fn remind_tick(&self) { self.remind_due() }
        #[unsafe(method(settingsOpen:))]
        fn settings_action(&self, _s: Option<&AnyObject>) { self.settings_window() }
        #[unsafe(method(recordKey:))]
        fn record_action(&self, s: &NSButton) { self.record(s.tag().max(0) as usize) }
        #[unsafe(method(setOption:))]
        fn option_action(&self, s: &NSButton) { self.set_option(s.tag(), s.state() == NSControlStateValueOn) }
        #[unsafe(method(settingsBrain:))]
        fn settings_brain(&self, s: &NSPopUpButton) { self.pick_brain(s.indexOfSelectedItem().max(0) as usize) }
        #[unsafe(method(studioOpen:))]
        fn studio_action(&self, _s: Option<&AnyObject>) { self.studio_window() }
        #[unsafe(method(studioVoice:))]
        fn studio_voice(&self, s: &NSPopUpButton) { self.pick_voice(s.indexOfSelectedItem().max(0) as usize) }
        #[unsafe(method(studioPlay:))]
        fn studio_play(&self, _s: Option<&AnyObject>) { self.try_voice() }
        #[unsafe(method(studioKnob:))]
        fn studio_knob(&self, s: &NSSlider) { self.tune(s.tag().max(0) as usize, s.doubleValue()); s.setDoubleValue(self.ivars().tuned.get()[s.tag().max(0) as usize]) }
        #[unsafe(method(toggleMode:))]
        fn mode_action(&self, _s: Option<&AnyObject>) { self.switch_mode() }
        #[unsafe(method(pickBrain:))]
        fn brain_action(&self, s: &NSMenuItem) { self.pick_brain(s.tag() as usize) }
        #[unsafe(method(menuCommand:))]
        fn menu_action(&self, s: &NSMenuItem) {
            let cmd = s.representedObject().and_then(|o| o.downcast::<NSString>().ok()).map(|s| s.to_string());
            if let Some(c) = cmd { self.menu_command(&c) }
        }
        #[unsafe(method(showTasks:))]
        fn tasks_action(&self, _s: Option<&AnyObject>) { self.show_tasks() }
        // What the agents' browser windows report.
        #[unsafe(method(webView:didFailProvisionalNavigation:withError:))]
        fn page_failed(&self, v: &AnyObject, _n: Option<&AnyObject>, e: &NSError) {
            if e.code() == -999 { return } // replaced by another page
            let Ok(mut webs) = self.ivars().webs.try_borrow_mut() else { return };
            if let Some(w) = webs.iter_mut().find(|w| w.1.is(v)) { w.1.failed = Some(e.localizedDescription().to_string()) }
        }
        #[unsafe(method_id(webView:createWebViewWithConfiguration:forNavigationAction:windowFeatures:))]
        fn new_window(&self, v: &AnyObject, _c: &AnyObject, a: &AnyObject, _f: &AnyObject) -> Option<Retained<AnyObject>> {
            // Links that want a new window open in the same one.
            unsafe {
                let r: Retained<NSURLRequest> = msg_send![a, request];
                let _: Option<Retained<AnyObject>> = msg_send![v, loadRequest: &*r];
            }
            None
        }
        #[unsafe(method(webView:runOpenPanelWithParameters:initiatedByFrame:completionHandler:))]
        fn page_wants_files(&self, v: &AnyObject, p: &AnyObject, _f: &AnyObject, done: &Block<dyn Fn(*mut NSArray<NSURL>)>) {
            // The user picks, never the agent.
            let picked = self.for_page(v, || {
                let o = NSOpenPanel::openPanel(self.mtm());
                let (many, folders): (bool, bool) = unsafe { (msg_send![p, allowsMultipleSelection], msg_send![p, allowsDirectories]) };
                o.setAllowsMultipleSelection(many);
                o.setCanChooseDirectories(folders);
                o.setMessage(Some(ns_string!("Choose what to give this website.")));
                (o.runModal() == NSModalResponseOK).then(|| o.URLs())
            }).flatten();
            done.call((picked.map_or(std::ptr::null_mut(), Retained::autorelease_ptr),));
        }
        #[unsafe(method(webView:runJavaScriptAlertPanelWithMessage:initiatedByFrame:completionHandler:))]
        fn page_says(&self, v: &AnyObject, m: &NSString, _f: &AnyObject, done: &Block<dyn Fn()>) {
            let told = self.ivars().webs.borrow_mut().iter_mut().find(|w| w.1.is(v)).is_some_and(|w| {
                let b = w.1.busy();
                if b { w.1.heard.push(format!("The page showed a message: \"{m}\"")) }
                b
            });
            if !told { self.for_page(v, || self.run(&self.alert("This website says", &m.to_string(), "OK", None))); }
            done.call(());
        }
        #[unsafe(method(webView:runJavaScriptConfirmPanelWithMessage:initiatedByFrame:completionHandler:))]
        fn page_asks(&self, v: &AnyObject, m: &NSString, _f: &AnyObject, done: &Block<dyn Fn(Bool)>) {
            let yes = self.for_page(v, || self.run(&self.alert("This website asks", &m.to_string(), "OK", Some("Cancel"))) == NSAlertFirstButtonReturn);
            if let Some(w) = self.ivars().webs.borrow_mut().iter_mut().find(|w| w.1.is(v)).filter(|w| w.1.busy()) {
                let how = match yes { Some(true) => "the user pressed OK", Some(false) => "the user pressed Cancel", None => "it got Cancel, because nobody can see this window" };
                w.1.heard.push(format!("The page asked \"{m}\" and {how}."));
            }
            done.call((Bool::new(yes == Some(true)),));
        }
        #[unsafe(method(windowWillClose:))]
        fn window_closing(&self, _n: &NSNotification) {
            unsafe { let _: () = msg_send![self, performSelector: sel!(webClosed), withObject: None::<&AnyObject>, afterDelay: 0.0f64]; }
        }
        #[unsafe(method(webClosed))]
        fn web_closed(&self) { self.drop_closed_webs() }
        // Half a letter, such as an accent waiting for its vowel, moves the caret but doesn't count as a change of the text.
        #[unsafe(method(caretMoved:))]
        fn caret_moved(&self, _n: &NSNotification) { self.place_hint() }
        #[unsafe(method(nextHint))]
        fn hint_due(&self) { self.next_hint(); self.plan_hint() }
        #[unsafe(method(toggleFold:))]
        fn fold_action(&self, _s: Option<&AnyObject>) {
            // The click itself may just have opened the box, so go by how it was before.
            if self.ivars().pressed.take().map_or_else(|| self.slim(), |p| p.1) { self.unfold() } else { self.fold() }
        }
        #[unsafe(method(maybeLeft))]
        fn maybe_left(&self) {
            let modal = NSApplication::sharedApplication(self.mtm()).modalWindow().is_some();
            if !self.ui().panel.isKeyWindow() && !self.ivars().aside.get() && !modal { self.left() }
        }
        #[unsafe(method(otherApp:))]
        fn other_app(&self, _n: &NSNotification) {
            // While an agent works, it may be the one switching apps.
            if !self.busy() && !self.ui().panel.isKeyWindow() && !NSApplication::sharedApplication(self.mtm()).isActive() { self.left() }
        }
        #[unsafe(method(closeMenu:))]
        fn close_menu(&self, t: &NSTimer) {
            if let Some(d) = test().and_then(|t| t.strip_prefix("team:")) {
                let ids: Vec<isize> = NSWindow::windowNumbersWithOptions(NSWindowNumberListOptions(0), self.mtm()).map(|a| a.iter().map(|n| n.integerValue()).collect()).unwrap_or_default();
                own_windows_png(&ids, &format!("{d}/10-menu-{}.png", self.next()));
            }
            if let Some(m) = t.userInfo().and_then(|u| u.downcast::<NSMenu>().ok()) { m.cancelTracking() }
        }
        #[unsafe(method(fxTick:))]
        fn fx_tick(&self, _t: Option<&AnyObject>) { self.frame() }
        #[unsafe(method(selfTest))]
        fn self_test(&self) { if let Some(d) = test() { self.selftest(d) } }
        // After half an hour hidden, let the claude process go; the chat resumes from its session.
        #[unsafe(method(rest))]
        fn rest(&self) {
            for c in self.ivars().chats.borrow_mut().iter_mut().filter(|c| !c.busy) { if let Some(p) = c.proc_.take() { claude::release(p) } }
        }
    }
);

thread_local!(static APP: OnceCell<Retained<App>> = const { OnceCell::new() });
fn app() -> Retained<App> {
    APP.with(|a| a.get().unwrap().clone())
}

impl App {
    /// The conversation in the box.
    fn chat(&self) -> Ref<'_, Chat> {
        let id = self.open_id();
        Ref::map(self.ivars().chats.borrow(), |v| v.iter().find(|c| c.id == id).unwrap_or(&v[0]))
    }
    fn open_id(&self) -> u64 { self.ivars().open.get() }
    fn busy(&self) -> bool { self.chat().busy }
    fn next(&self) -> u64 { let n = self.ivars().count.get() + 1; self.ivars().count.set(n); n }
    fn see<R>(&self, id: u64, f: impl FnOnce(&Chat) -> R) -> Option<R> { self.ivars().chats.borrow().iter().find(|c| c.id == id).map(f) }
    fn edit<R>(&self, id: u64, f: impl FnOnce(&mut Chat) -> R) -> Option<R> { self.ivars().chats.borrow_mut().iter_mut().find(|c| c.id == id).map(f) }

    fn ui(&self) -> &Ui {
        self.ivars().ui.get().unwrap()
    }

    fn button(&self, title: &str, action: Sel, x: f64, w: f64) -> Retained<NSButton> {
        let b = unsafe {
            NSButton::buttonWithTitle_target_action(&NSString::from_str(title), Some(self), Some(action), self.mtm())
        };
        b.setBordered(false);
        b.setFont(Some(&NSFont::systemFontOfSize(12.0)));
        b.setContentTintColor(Some(&NSColor::secondaryLabelColor()));
        b.setFrame(rect(x, 11.0, w, 20.0));
        b.setAutoresizingMask(NSAutoresizingMaskOptions::ViewMinYMargin);
        b
    }

    fn build(&self) {
        let mtm = self.mtm();
        let style = NSWindowStyleMask::Borderless | NSWindowStyleMask::NonactivatingPanel;
        let panel: Retained<Panel> = unsafe {
            msg_send![Panel::alloc(mtm), initWithContentRect: rect(0.0, 0.0, W, SMALL), styleMask: style,
                backing: NSBackingStoreType::Buffered, defer: false]
        };
        unsafe { panel.setReleasedWhenClosed(false) };
        panel.setFloatingPanel(true);
        panel.setHidesOnDeactivate(false);
        panel.setLevel(floor());
        panel.setCollectionBehavior(
            NSWindowCollectionBehavior::CanJoinAllSpaces | NSWindowCollectionBehavior::FullScreenAuxiliary,
        );
        panel.setOpaque(false);
        panel.setBackgroundColor(Some(&NSColor::clearColor()));
        panel.setHasShadow(false); // the glow stands in for a shadow
        panel.setMovable(false); // dragging is done here, so the blur can follow the speed
        panel.setAppearance(NSAppearance::appearanceNamed(unsafe { NSAppearanceNameDarkAqua }).as_deref());
        panel.setAnimationBehavior(NSWindowAnimationBehavior::None);
        panel.registerForDraggedTypes(&NSArray::from_slice(&[unsafe { NSPasteboardTypeFileURL }]));

        let glass = NSGlassEffectView::initWithFrame(NSGlassEffectView::alloc(mtm), rect(0.0, 0.0, W, SMALL));
        glass.setCornerRadius(CORNER);
        glass.setTintColor(Some(&NSColor::colorWithSRGBRed_green_blue_alpha(0.03, 0.03, 0.03, 0.5)));
        let bg = NSView::initWithFrame(NSView::alloc(mtm), rect(0.0, 0.0, W, SMALL));
        bg.setWantsLayer(true);
        bg.setLayerUsesCoreImageFilters(true);
        glass.setContentView(Some(&bg));
        panel.setContentView(Some(&glass));

        // The glow is its own click-through window under the box, hollow so the glass stays dark.
        let glow = unsafe {
            NSWindow::initWithContentRect_styleMask_backing_defer(
                NSWindow::alloc(mtm), rect(0.0, 0.0, W, SMALL), NSWindowStyleMask::Borderless, NSBackingStoreType::Buffered, false)
        };
        unsafe { glow.setReleasedWhenClosed(false) };
        glow.setOpaque(false);
        glow.setBackgroundColor(Some(&NSColor::clearColor()));
        glow.setHasShadow(false);
        glow.setIgnoresMouseEvents(true);
        glow.setLevel(panel.level());
        glow.setCollectionBehavior(panel.collectionBehavior());
        glow.setAnimationBehavior(NSWindowAnimationBehavior::None);
        let glow_layer = CALayer::new();
        glow_layer.setShadowColor(Some(&NSColor::colorWithSRGBRed_green_blue_alpha(0.0, 0.0, 0.0, 1.0).CGColor()));
        glow_layer.setShadowOpacity(0.62);
        glow_layer.setShadowRadius(17.0);
        glow_layer.setShadowOffset(NSSize::new(0.0, 0.0));
        let gv = glow.contentView().unwrap();
        gv.setLayer(Some(&glow_layer));
        gv.setWantsLayer(true);

        let pin_top = NSAutoresizingMaskOptions::ViewMinYMargin;
        // A faint light inside the glass, strongest at the top.
        let haze = CAGradientLayer::new();
        let col = |r: f64, g: f64, b: f64, a: f64| NSColor::colorWithSRGBRed_green_blue_alpha(r, g, b, a).CGColor();
        unsafe {
            let c = [col(1.0, 1.0, 1.0, 0.055), col(1.0, 1.0, 1.0, 0.015), col(1.0, 1.0, 1.0, 0.0)];
            let a: Vec<&AnyObject> = c.iter().map(|c| &*(&**c as *const _ as *const AnyObject)).collect();
            haze.setColors(Some(&NSArray::from_slice(&a)));
            let _: () = msg_send![&*haze, setType: ns_string!("radial")];
        }
        haze.setStartPoint(NSPoint::new(0.12, 1.0));
        haze.setEndPoint(NSPoint::new(0.95, 0.0));
        haze.setFrame(rect(0.0, 0.0, W, SMALL));
        unsafe { let _: () = msg_send![&*haze, setAutoresizingMask: 2u32 | 16u32]; }
        let base = bg.layer().unwrap();
        base.setBackgroundColor(Some(&col(0.02, 0.02, 0.02, 0.62)));
        base.setCornerRadius(CORNER);
        base.setMasksToBounds(true);
        base.insertSublayer_atIndex(&haze, 0);

        // A bright rim that travels round the edge while listening or working.
        let rim = CALayer::new();
        let rim_colors = CAGradientLayer::new();
        unsafe {
            let c = [col(1.0, 1.0, 1.0, 0.12), col(1.0, 1.0, 1.0, 0.2), col(1.0, 1.0, 1.0, 0.75), col(1.0, 1.0, 1.0, 1.0),
                col(1.0, 1.0, 1.0, 0.7), col(1.0, 1.0, 1.0, 0.2), col(1.0, 1.0, 1.0, 0.12)];
            let a: Vec<&AnyObject> = c.iter().map(|c| &*(&**c as *const _ as *const AnyObject)).collect();
            rim_colors.setColors(Some(&NSArray::from_slice(&a)));
            let _: () = msg_send![&*rim_colors, setType: ns_string!("conic")];
        }
        rim_colors.setStartPoint(NSPoint::new(0.5, 0.5));
        rim_colors.setEndPoint(NSPoint::new(0.5, 1.0));
        rim.addSublayer(&rim_colors);
        gv.layer().unwrap().addSublayer(&rim);

        let mark = NSImageView::imageViewWithImage(&logo::image(20.0), mtm);
        mark.setContentTintColor(Some(&NSColor::colorWithSRGBRed_green_blue_alpha(1.0, 1.0, 1.0, 0.95)));
        mark.setFrame(rect(20.0, 14.0, 20.0, 14.0));
        mark.setAutoresizingMask(pin_top);
        bg.addSubview(&mark);
        let status = NSTextField::labelWithString(ns_string!("Updraft"), mtm);
        status.setFont(Some(&*unsafe { NSFont::systemFontOfSize_weight(13.0, NSFontWeightSemibold) }));
        status.setTextColor(Some(&NSColor::colorWithSRGBRed_green_blue_alpha(1.0, 1.0, 1.0, 0.8)));
        status.setFrame(rect(46.0, 12.0, 240.0, 18.0));
        status.setAutoresizingMask(pin_top);
        bg.addSubview(&status);
        let chev = NSImageView::initWithFrame(NSImageView::alloc(mtm), rect(100.0, 16.0, 10.0, 10.0));
        chev.setImage(NSImage::imageWithSystemSymbolName_accessibilityDescription(ns_string!("chevron.down"), Some(ns_string!("Agents"))).as_deref());
        chev.setContentTintColor(Some(&NSColor::secondaryLabelColor()));
        chev.setAutoresizingMask(pin_top);
        chev.setToolTip(Some(ns_string!("Your agents")));
        bg.addSubview(&chev);

        let icon = |b: &NSButton, name: &str, tip: &str| {
            b.setImage(NSImage::imageWithSystemSymbolName_accessibilityDescription(&NSString::from_str(name), Some(&NSString::from_str(tip))).as_deref());
            b.setImagePosition(NSCellImagePosition::ImageOnly);
            b.setToolTip(Some(&NSString::from_str(tip)));
        };
        let new = self.button("", sel!(newChat:), W - 74.0, 26.0);
        icon(&new, "square.and.pencil", "New chat (⌘N)");
        let copy = self.button("", sel!(copyReply:), W - 104.0, 26.0);
        icon(&copy, "doc.on.doc", "Copy the reply");
        let stop = self.button("", sel!(stopReply:), W - 104.0, 26.0);
        icon(&stop, "stop.fill", "Stop");
        let control = self.button("", sel!(toggleControl:), W - 134.0, 26.0);
        icon(&control, "macbook", "Mac control");
        let mode = self.button("", sel!(toggleMode:), W - 164.0, 26.0);
        mode.setImagePosition(NSCellImagePosition::ImageOnly);
        let tasks = self.button("", sel!(showTasks:), W - 212.0, 44.0);
        icon(&tasks, "square.stack.3d.up.fill", "Tasks your agents are doing");
        tasks.setImagePosition(NSCellImagePosition::ImageLeading);
        tasks.setContentTintColor(Some(&NSColor::labelColor()));
        let signin = self.button("Sign in", sel!(signIn:), W - 280.0, 62.0);
        let fold = self.button("", sel!(toggleFold:), W - 44.0, 26.0);
        fold.setImagePosition(NSCellImagePosition::ImageOnly);
        signin.setContentTintColor(Some(&NSColor::labelColor()));
        for b in [&new, &copy, &stop, &signin, &tasks, &fold] {
            b.setHidden(true);
            bg.addSubview(b);
        }
        bg.addSubview(&control);
        bg.addSubview(&mode);
        // What is attached to the next message; a click takes it off.
        let chip = self.button("", sel!(dropClips:), W - 420.0, 130.0);
        chip.setWantsLayer(true);
        if let Some(l) = chip.layer() { l.setBackgroundColor(Some(&col(1.0, 1.0, 1.0, 0.12))); l.setCornerRadius(10.0) }
        chip.setContentTintColor(Some(&NSColor::labelColor()));
        chip.setToolTip(Some(ns_string!("Goes with your next message. Click to take it off.")));
        chip.setHidden(true);
        bg.addSubview(&chip);
        // The small buttons only show while the mouse is over the box.
        for b in [&new, &copy, &control, &mode] { b.setAlphaValue(0.0) }
        let near = unsafe { NSTrackingArea::initWithRect_options_owner_userInfo(NSTrackingArea::alloc(), rect(0.0, 0.0, 0.0, 0.0),
            NSTrackingAreaOptions::MouseEnteredAndExited | NSTrackingAreaOptions::ActiveAlways | NSTrackingAreaOptions::InVisibleRect, Some(self), None) };
        bg.addTrackingArea(&near);
        let mic = self.button("", sel!(talk:), W - 92.0, 32.0);
        mic.setFrame(rect(W - 86.0, SMALL - 42.0, 32.0, 32.0));
        icon(&mic, "mic.fill", "Voice typing (⇧⌘D)");
        bg.addSubview(&mic);
        let wave = NSView::initWithFrame(NSView::alloc(mtm), rect(W - 128.0, SMALL - 40.0, 38.0, 28.0));
        wave.setWantsLayer(true);
        wave.setAutoresizingMask(pin_top);
        wave.setHidden(true);
        let bars: Vec<_> = (0..6).map(|i| {
            let l = CALayer::new();
            l.setBackgroundColor(Some(&col(1.0, 1.0, 1.0, 0.9)));
            l.setCornerRadius(1.5);
            l.setFrame(rect(i as f64 * 6.0 + 2.0, 12.0, 3.0, 4.0));
            wave.layer().unwrap().addSublayer(&l);
            l
        }).collect();
        bg.addSubview(&wave);

        // The talk button: a white disc with sound bars that move with whoever is speaking.
        let orb = self.button("", sel!(converse:), W - 54.0, 36.0);
        orb.setFrame(rect(W - 45.0, SMALL - 44.0, 36.0, 36.0));
        orb.setToolTip(Some(ns_string!("Talk with Updraft (⌘D)")));
        orb.setAccessibilityLabel(Some(ns_string!("Talk with Updraft")));
        orb.setWantsLayer(true);
        let ol = orb.layer().unwrap();
        ol.setMasksToBounds(false);
        let disc = CAGradientLayer::new();
        unsafe {
            let c = [col(1.0, 1.0, 1.0, 1.0), col(0.86, 0.86, 0.86, 1.0)];
            let a: Vec<&AnyObject> = c.iter().map(|c| &*(&**c as *const _ as *const AnyObject)).collect();
            disc.setColors(Some(&NSArray::from_slice(&a)));
        }
        disc.setFrame(rect(0.0, 0.0, 36.0, 36.0));
        disc.setCornerRadius(18.0);
        ol.addSublayer(&disc);
        let orb_bars: Vec<_> = ORB.iter().enumerate().map(|(i, h)| {
            let l = CALayer::new();
            l.setBackgroundColor(Some(&col(0.05, 0.05, 0.05, 1.0)));
            l.setCornerRadius(1.1);
            l.setFrame(rect(8.9 + i as f64 * 4.0, 18.0 - h / 2.0, 2.2, *h));
            ol.addSublayer(&l);
            l
        }).collect();
        let orb_square = CALayer::new();
        orb_square.setBackgroundColor(Some(&col(0.05, 0.05, 0.05, 1.0)));
        orb_square.setCornerRadius(2.5);
        orb_square.setFrame(rect(12.0, 12.0, 12.0, 12.0));
        orb_square.setHidden(true);
        ol.addSublayer(&orb_square);
        bg.addSubview(&orb);

        let bar = NSView::initWithFrame(NSView::alloc(mtm), rect(0.0, 0.0, W, BAR));
        bar.setHidden(true);
        let question = NSTextField::labelWithString(ns_string!(""), mtm);
        question.setFont(Some(&NSFont::boldSystemFontOfSize(12.5)));
        question.setFrame(rect(18.0, 13.0, 275.0, 18.0));
        bar.addSubview(&question);
        let mk = |t: &str, a: Sel, x: f64, w: f64| {
            let b = self.button(t, a, x, w);
            b.setBordered(true);
            b.setBezelStyle(NSBezelStyle::Push);
            b.setContentTintColor(None);
            b.setFrame(rect(x, 8.0, w, 28.0));
            b.setAutoresizingMask(NSAutoresizingMaskOptions::empty());
            bar.addSubview(&b);
            b
        };
        let allow_all = mk("Allow for this reply", sel!(allowAll:), W - 322.0, 150.0);
        mk("Don't allow", sel!(deny:), W - 170.0, 88.0);
        mk("Allow", sel!(allow:), W - 80.0, 66.0);
        bg.addSubview(&bar);

        let input = NSTextField::textFieldWithString(ns_string!(""), mtm);
        input.setFont(Some(&NSFont::systemFontOfSize(20.0)));
        input.setBezeled(false);
        input.setBordered(false);
        input.setDrawsBackground(false);
        input.setFocusRingType(NSFocusRingType::None);
        input.setUsesSingleLineMode(true);
        input.setFrame(rect(20.0, SMALL - 41.0, W - 156.0, 28.0));
        input.setAutoresizingMask(pin_top);
        if let Some(c) = input.cell() {
            c.setScrollable(true);
        }
        unsafe { input.setDelegate(Some(ProtocolObject::from_ref(self))) };
        // The grey words are drawn behind the field instead of by it, so they can move.
        let [hint, gone] = [(); 2].map(|_| {
            let f = input.frame();
            let v = NSView::initWithFrame(NSView::alloc(mtm), rect(f.origin.x - HOP, f.origin.y - HOP, f.size.width + HOP, f.size.height + 2.0 * HOP));
            v.setWantsLayer(true);
            v.setLayerUsesCoreImageFilters(true);
            v.setAutoresizingMask(pin_top);
            let t = NSTextField::labelWithString(ns_string!(""), mtm);
            t.setFont(input.font().as_deref());
            t.setTextColor(Some(&NSColor::placeholderTextColor()));
            t.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
            t.setFrame(rect(HOP, HOP, f.size.width, f.size.height));
            v.addSubview(&t);
            bg.addSubview(&v);
            (v, t)
        });
        bg.addSubview(&input);
        unsafe { NSNotificationCenter::defaultCenter().addObserver_selector_name_object(self, sel!(caretMoved:), Some(NSTextViewDidChangeSelectionNotification), None) };

        let scroll = NSTextView::scrollableTextView(mtm);
        scroll.setDrawsBackground(false);
        scroll.setHidden(true);
        scroll.setScrollerStyle(NSScrollerStyle::Overlay);
        scroll.setAutohidesScrollers(true);
        scroll.setBorderType(NSBorderType::NoBorder);
        let text: Retained<NSTextView> =
            scroll.documentView().unwrap().downcast::<NSTextView>().ok().unwrap();
        text.setEditable(false);
        text.setDrawsBackground(false);
        text.setTextContainerInset(NSSize::new(16.0, 8.0));
        bg.addSubview(&scroll);

        let item = NSStatusBar::systemStatusBar().statusItemWithLength(-1.0);
        if let Some(b) = item.button(mtm) {
            let i = logo::image(18.0);
            i.setAccessibilityDescription(Some(ns_string!("Updraft")));
            b.setImage(Some(&i));
        }
        let menu = NSMenu::new(mtm);
        let add = |menu: &NSMenu, title: &str, action: Option<Sel>| unsafe {
            let i = menu.addItemWithTitle_action_keyEquivalent(&NSString::from_str(title), action, ns_string!(""));
            i.setTarget(Some(self));
            i
        };
        add(&menu, "Show or hide the box", Some(sel!(toggleBox:)));
        add(&menu, "New chat", Some(sel!(newChat:)));
        let [agent_menu, skill_menu, link_menu] = ["Agents", "Skills", "Connections"].map(|t| {
            let m = NSMenu::new(mtm);
            m.setDelegate(Some(ProtocolObject::from_ref(self)));
            add(&menu, t, None).setSubmenu(Some(&m));
            m
        });
        add(&menu, "Sign in to Claude…", Some(sel!(signIn:)));
        add(&menu, "Settings…", Some(sel!(settingsOpen:)));
        let sub = NSMenu::new(mtm);
        let brains: Vec<_> = BRAINS.iter().enumerate().map(|(n, b)| {
            let i = add(&sub, b.0, Some(sel!(pickBrain:)));
            i.setTag(n as isize);
            i
        }).collect();
        add(&menu, "Brain", None).setSubmenu(Some(&sub));
        let sub = NSMenu::new(mtm);
        let voices: Vec<_> = VOICES.iter().enumerate().map(|(n, v)| {
            let i = add(&sub, v.0, Some(sel!(pickVoice:)));
            i.setTag(n as isize);
            i
        }).collect();
        sub.addItem(&NSMenuItem::separatorItem(mtm));
        add(&sub, "Change how it sounds…", Some(sel!(studioOpen:)));
        add(&menu, "Voice", None).setSubmenu(Some(&sub));
        let naming = add(&menu, "Listen for “Hey Updraft”", Some(sel!(toggleName:)));
        naming.setToolTip(Some(ns_string!("Keeps the microphone on. Nothing leaves your Mac until you say the name.")));
        let login = add(&menu, "Open when you log in", Some(sel!(toggleLogin:)));
        login.setState(if test().is_none() && login::on() { NSControlStateValueOn } else { NSControlStateValueOff });
        menu.addItem(&NSMenuItem::separatorItem(mtm));
        add(&menu, "Restart Updraft", Some(sel!(restartApp:)));
        add(&menu, "Quit Updraft", Some(sel!(quitApp:)));
        item.setMenu(Some(&menu));

        let _ = self.ivars().ui.set(Ui {
            panel, input, status, scroll, text, copy, new, stop, signin, control, mic, bar, question, allow_all,
            content: bg, mode, wave, bars, rim, rim_colors, brains, voices, naming, login, orb, orb_bars, orb_square, mark, chev, tasks, fold, hint, gone, agent_menu, skill_menu, link_menu, glow, glow_layer, chip, _item: item,
        });

        let _ = self.ivars().sky.set(sky::Sky::new(mtm));
        self.sky_load();

        let d = NSUserDefaults::standardUserDefaults();
        // Its place before 7.0, "x" and "top", is left alone: it now starts at the top of the screen.
        if d.objectForKey(ns_string!("skyX")).is_some() {
            self.ivars().top_left.set(Some((d.doubleForKey(ns_string!("skyX")), d.doubleForKey(ns_string!("skyTop")))));
        }
        self.ivars().control.set(!d.boolForKey(ns_string!("chatOnly")));
        self.ivars().just_do.set(d.boolForKey(ns_string!("justDo")));
        self.ivars().brain.set((d.integerForKey(ns_string!("model")).max(0) as usize).min(BRAINS.len() - 1));
        self.ivars().speaker.set((d.integerForKey(ns_string!("voice")).max(0) as usize).min(VOICES.len() - 1));
        self.ivars().tuned.set(studio::load());
        self.ivars().stay.set(d.boolForKey(ns_string!("stayOpen")));
        self.ivars().attitude.set(d.boolForKey(ns_string!("attitude")));
        self.ivars().naming.set(!d.boolForKey(ns_string!("noName")));
        self.label_control();
        self.main_menu();
        // Clicks and keys made by the Mac tools don't work on Updraft's own menus and windows: only a person can change its settings.
        let only_people = RcBlock::new(|e: std::ptr::NonNull<NSEvent>| -> *mut NSEvent {
            let ev = unsafe { e.as_ref() };
            let made = ev.CGEvent().map(|c| CGEvent::integer_value_field(Some(&c), CGEventField::EventSourceUserData)) == Some(mac::MARK);
            let page = || ev.window(MainThreadMarker::new().unwrap()).is_some_and(|w| app().ivars().webs.try_borrow().is_ok_and(|v| v.iter().any(|x| x.1.win == w)));
            if !made && ev.r#type() == NSEventType::KeyDown { mac::key_pressed(); if ev.keyCode() == 53 { app().esc() } }
            if !made && page() { app().left() }
            if made && !page() { std::ptr::null_mut() } else { e.as_ptr() }
        });
        let kinds = NSEventMask::LeftMouseDown | NSEventMask::RightMouseDown | NSEventMask::KeyDown;
        std::mem::forget(unsafe { NSEvent::addLocalMonitorForEventsMatchingMask_handler(kinds, &only_people) });
        if !hands_off() {
            // A click anywhere else, unless the Mac tools made it.
            let elsewhere = RcBlock::new(|e: std::ptr::NonNull<NSEvent>| {
                let made = unsafe { e.as_ref() }.CGEvent().map(|c| CGEvent::integer_value_field(Some(&c), CGEventField::EventSourceUserData));
                if made != Some(mac::MARK) { mac::clicked(); app().left() }
            });
            if let Some(m) = NSEvent::addGlobalMonitorForEventsMatchingMask_handler(NSEventMask::LeftMouseDown | NSEventMask::RightMouseDown, &elsewhere) { std::mem::forget(m) }
            // While the user types in any app, the Mac tools wait. Only the moment of a key is noted, not the key.
            let keys = RcBlock::new(|e: std::ptr::NonNull<NSEvent>| {
                let made = unsafe { e.as_ref() }.CGEvent().map(|c| CGEvent::integer_value_field(Some(&c), CGEventField::EventSourceUserData));
                if made != Some(mac::MARK) { mac::key_pressed(); if unsafe { e.as_ref() }.keyCode() == 53 { app().esc() } }
            });
            if let Some(m) = NSEvent::addGlobalMonitorForEventsMatchingMask_handler(NSEventMask::KeyDown, &keys) { std::mem::forget(m) }
            unsafe { NSWorkspace::sharedWorkspace().notificationCenter().addObserver_selector_name_object(self, sel!(otherApp:), Some(NSWorkspaceDidActivateApplicationNotification), None) };
        }
        agents::root();
        let first = self.own_chat(agents::MAIN);
        self.ivars().open.set(first);
        self.title();
        if test().is_none() {
            *self.ivars().ears.borrow_mut() = self.open_ears();
            self.tell_ears(&studio::command(self.ivars().tuned.get()));
            self.attend();
            self.tell_ears(&format!("wake {}", VOICES[self.ivars().speaker.get()].1)); // slow to load, so it's ready before it's needed
            let work = NSWorkspace::sharedWorkspace().notificationCenter();
            unsafe {
                let all: Retained<NSNotificationCenter> = msg_send![objc2::class!(NSDistributedNotificationCenter), defaultCenter];
                // 4: right away, though Updraft is rarely the app in front.
                for n in ["com.apple.screenIsLocked", "com.apple.screenIsUnlocked"] { let _: () = msg_send![&*all, addObserver: self, selector: sel!(screenChanged:), name: &*NSString::from_str(n), object: None::<&NSString>, suspensionBehavior: 4usize]; }
                for n in ["NSWorkspaceScreensDidSleepNotification", "NSWorkspaceScreensDidWakeNotification"] { work.addObserver_selector_name_object(self, sel!(screenChanged:), Some(&NSString::from_str(n)), None) }
            }
        }
        hotkey::install(|n| app().shortcut(n));
        self.arm();
        self.remind_due();
        if std::env::args().any(|a| a == "--quiet") || login::just_logged_in() { self.place() } else { self.show() }
        // --voice: with the voice panel open.
        if test().is_none() && std::env::args().any(|a| a == "--voice") { unsafe { let _: () = msg_send![self, performSelector: sel!(studioOpen:), withObject: None::<&AnyObject>, afterDelay: 0.6f64]; } }
    }

    /// One of the user's shortcuts, pressed in any app.
    fn shortcut(&self, n: usize) {
        let i = self.ivars();
        if i.away.get() != 0 { return }
        match n {
            hotkey::OPEN => self.toggle(),
            hotkey::TALK => {
                // Like its name: it comes up without taking the keyboard from a game.
                if i.convo.get() == Convo::Off && !self.ui().panel.isVisible() { self.place(); self.present() }
                self.converse();
            }
            hotkey::MUTE => self.mute(!i.muted.get()),
            hotkey::PICKED => self.ask_picked(),
            hotkey::SCREEN => self.ask_screen(),
            hotkey::TYPE => { if !self.ui().panel.isVisible() { self.show() } self.talk() }
            _ => {}
        }
    }

    /// Stops the microphone in a conversation. Updraft can still be heard.
    fn mute(&self, on: bool) {
        let i = self.ivars();
        if i.convo.get() == Convo::Off || i.muted.replace(on) == on { return }
        self.tell_ears(if on { "mute on" } else { "mute off" });
        i.level.set(0.0);
        if i.ready_at.get().is_some() { i.ready_at.set(Some(Instant::now())) }
        self.mic_look();
        self.idle();
    }

    fn hover(&self, on: bool) {
        let ui = self.ui();
        self.ivars().over.set(on);
        self.refit();
        for b in [&ui.new, &ui.copy, &ui.control, &ui.mode] {
            let to = if on { 1.0 } else { 0.0 };
            if reduce_motion() || test().is_some() { b.setAlphaValue(to) } else { unsafe { let a: Retained<AnyObject> = msg_send![&**b, animator]; let _: () = msg_send![&*a, setAlphaValue: to]; } }
        }
    }

    /// The microphone button mutes while there is a conversation, and is for voice typing otherwise.
    fn mic_look(&self) {
        let (i, ui) = (self.ivars(), self.ui());
        let on = i.convo.get() != Convo::Off;
        if !on && i.muted.replace(false) { self.tell_ears("mute off"); }
        let muted = i.muted.get();
        let key = settings::key(hotkey::MUTE).map(|k| format!(" ({})", k.label())).unwrap_or_default();
        let (pic, tip) = match (on, muted) {
            (true, true) => ("mic.slash.fill", format!("Unmute{key}")),
            (true, false) => ("mic.fill", format!("Mute{key}")),
            _ => ("mic.fill", "Voice typing (⇧⌘D)".to_string()),
        };
        ui.mic.setImage(NSImage::imageWithSystemSymbolName_accessibilityDescription(&NSString::from_str(pic), Some(&NSString::from_str(&tip))).as_deref());
        ui.mic.setToolTip(Some(&NSString::from_str(&tip)));
        self.disc_look();
        ui.mic.setContentTintColor(Some(&*if muted { NSColor::labelColor() } else if on || i.talking.get() == Talk::On { NSColor::labelColor() } else { NSColor::secondaryLabelColor() }));
        if hotkey::armed(hotkey::MUTE) != on && i.recording.get().is_none() { hotkey::set(hotkey::MUTE, settings::key(hotkey::MUTE).filter(|_| on).as_ref()); }
    }

    fn show_login(&self) { self.ui().login.setState(if login::on() { NSControlStateValueOn } else { NSControlStateValueOff }) }

    fn status(&self, s: &str) {
        let ui = self.ui();
        if ui.status.stringValue().to_string() == s { return }
        ui.status.setStringValue(&NSString::from_str(s));
        let w = ui.status.cell().map_or(0.0, |c| c.cellSize().width).min(240.0);
        let f = ui.chev.frame();
        ui.chev.setFrame(rect(46.0 + w + 2.0, f.origin.y, 10.0, 10.0));
        self.pill_news();
        self.refit();
    }

    /// Shows something a web page wants from the user, while its agent waits. None if that window is out of sight.
    fn for_page<R>(&self, v: &AnyObject, show: impl FnOnce() -> R) -> Option<R> {
        let pause = |on: bool| self.ivars().webs.borrow_mut().iter_mut().find(|w| w.1.is(v)).is_some_and(|w| { w.1.paused = on && w.1.in_view(); w.1.paused });
        if !pause(true) { return None }
        self.come_forward();
        let r = show();
        pause(false);
        Some(r)
    }

    /// Notes what a chat is doing, and shows it if that chat is in the box.
    fn say(&self, id: u64, s: &str) {
        self.edit(id, |c| c.doing = s.into());
        if id == self.open_id() && self.ivars().convo.get() != Convo::Speaking && !self.ivars().held.get() { self.status(s) }
    }

    /// Back to the agent's name, or what it is doing.
    fn idle(&self) {
        let (talking, convo) = (self.ivars().talking.get(), self.ivars().convo.get());
        if talking == Talk::On { return self.status(if self.ivars().muted.get() { "Muted" } else { "Listening…" }) }
        if convo == Convo::Speaking { return self.status("Speaking…") }
        if convo == Convo::Thinking && !self.busy() { return self.status("Thinking…") }
        let s = { let c = self.chat(); if c.busy { c.doing.clone() } else {
            let n = agents::get(&c.agent).name;
            if c.task.is_some() { format!("{n}, task {}", c.id) } else { n }
        } };
        self.status(&s);
    }

    /// Everything that shows whose chat is in the box.
    fn title(&self) {
        let ui = self.ui();
        let a = agents::get(&self.chat().agent.clone());
        let pic = if a.id == agents::MAIN { Some(logo::image(20.0)) } else { NSImage::imageWithSystemSymbolName_accessibilityDescription(&NSString::from_str(&a.icon), None) };
        ui.mark.setImage(Some(&*pic.unwrap_or_else(|| logo::image(20.0))));
        let ask = format!("Ask {} anything", a.name);
        // The field's own words are clear: only VoiceOver reads them.
        unsafe {
            let s = NSMutableAttributedString::initWithString(NSMutableAttributedString::alloc(), &NSString::from_str(&ask));
            s.addAttribute_value_range(NSForegroundColorAttributeName, &NSColor::clearColor(), NSRange::new(0, s.length()));
            ui.input.setPlaceholderAttributedString(Some(&s));
        }
        self.ivars().hint.set(0);
        self.say_hint(&ask);
        self.idle();
    }

    // ---- collapsing ----
    fn slim(&self) -> bool { self.ivars().folded.get() || !self.ivars().inside.get() }

    /// There is something to read or to answer.
    fn has_more(&self) -> bool {
        self.front().is_some() || self.chat().turns.last().is_some_and(|t| t.0 == Who::Claude && !t.1.is_empty())
    }

    fn live(&self) -> bool { let i = self.ivars(); self.busy() || i.talking.get() != Talk::Off || i.convo.get() != Convo::Off }

    /// How tall the box should be: the bar alone, with its buttons, or with the chat.
    fn tall(&self) -> f64 {
        let (i, ui) = (self.ivars(), self.ui());
        let more = self.has_more();
        if more && !self.slim() { return BIG }
        let bare = !more || (i.airy.get() && i.inside.get() && self.front().is_none());
        let name = { let c = self.chat(); if c.task.is_some() { String::new() } else { agents::get(&c.agent).name } };
        let calm = !i.over.get() && !self.live() && i.clips.borrow().is_empty() && ui.signin.isHidden() && ui.status.stringValue().to_string() == name;
        if bare && calm { INPUT } else { SMALL }
    }

    fn refit(&self) { if self.tall() != self.ivars().goal.get() { self.place() } }

    /// Keeps the reading spot while the chat is shut.
    fn keep_spot(&self) {
        if self.slim() || self.ivars().height.get() != BIG { return }
        self.ivars().reading.set(self.ui().text.visibleRect().origin.y);
        self.ivars().unseen.set(false);
    }

    fn fold(&self) { self.keep_spot(); self.ivars().folded.set(true); self.place() }

    fn unfold(&self) {
        self.ivars().folded.set(false);
        if !self.ivars().inside.get() { return self.show() }
        self.pick_spot();
        self.place();
    }

    /// Back to where the user was reading, unless there is something new.
    fn pick_spot(&self) { self.ivars().follow.set(self.ivars().unseen.replace(false)) }

    fn enter(&self) {
        self.ivars().aside.set(false);
        self.ivars().tuck.set(false);
        if self.ivars().inside.replace(true) { return }
        // With answers on the screen, it opens as the bar alone, unless there is something only the chat can show.
        if self.ivars().airy.get() { self.ivars().folded.set(self.front().is_none() && sky::brief(&self.chat().reply_now())) }
        if !self.ivars().folded.get() { self.pick_spot() }
        self.idle();
        self.place();
    }

    /// The keyboard went away; a moment later, see whether it came straight back.
    fn look_again(&self) {
        unsafe { let _: () = msg_send![self, performSelector: sel!(maybeLeft), withObject: None::<&AnyObject>, afterDelay: 0.05f64]; }
    }

    /// The user went to do something else.
    fn left(&self) { self.keep_spot(); if self.ivars().stay.get() { return } if self.ivars().inside.replace(false) { self.place() } }

    // ---- which chat is in the box ----
    /// An agent's own chat, brought back from last time if needed.
    fn own_chat(&self, agent: &str) -> u64 {
        if let Some(id) = self.ivars().chats.borrow().iter().find(|c| c.task.is_none() && c.agent == agent).map(|c| c.id) { return id }
        let mut c = Chat::new(self.next(), agent);
        let (session, turns) = agents::load_chat(agent);
        c.session = session;
        c.turns = turns.into_iter().map(|(me, t)| (if me { Who::Me } else { Who::Claude }, t)).collect();
        let id = c.id;
        self.ivars().chats.borrow_mut().push(c);
        id
    }

    /// The chat that gets the results of work handed out from the box.
    fn home(&self) -> u64 {
        let (id, agent, task) = { let c = self.chat(); (c.id, c.agent.clone(), c.task.is_some()) };
        if task { self.own_chat(&agent) } else { id }
    }

    fn save(&self, id: u64) {
        self.see(id, |c| if c.task.is_none() {
            let turns: Vec<_> = c.turns.iter().filter(|t| t.0 != Who::Action && !t.1.is_empty()).map(|t| (t.0 == Who::Me, t.1.clone())).collect();
            agents::save_chat(&c.agent, c.session.as_deref(), &turns)
        });
    }

    fn open_agent(&self, agent: &str) {
        let id = self.own_chat(&agents::get(agent).id);
        self.open_chat(id);
    }

    fn open_chat(&self, id: u64) {
        if self.see(id, |_| ()).is_none() { return }
        self.end_convo();
        self.end_voice();
        self.ivars().open.set(id);
        self.ivars().folded.set(false);
        self.ivars().follow.set(true);
        self.renew_idle(id);
        self.ui().signin.setHidden(true);
        self.title();
        self.place();
        self.render();
        self.ui().text.scrollRangeToVisible(NSRange::new(self.ui().text.string().length(), 0));
        self.clock();
        self.show();
    }

    /// Only the chat in the box keeps a claude ready; the others start again when needed.
    fn renew_idle(&self, but: u64) {
        for c in self.ivars().chats.borrow_mut().iter_mut().filter(|c| c.id != but && !c.busy) { if let Some(p) = c.proc_.take() { claude::release(p) } }
    }

    /// Settings changed: claudes that aren't busy start again with the new ones, in the same chat.
    fn renew(&self) {
        self.renew_idle(0);
        self.title();
        let _ = self.ensure(self.open_id());
    }

    fn forget_chat(&self, agent: &str) {
        agents::drop_chat(agent);
        let id = self.own_chat(agent);
        self.stop_chat(id);
        self.edit(id, |c| { c.session = None; c.turns.clear(); c.news.clear(); if let Some(p) = c.proc_.take() { claude::release(p) } });
        if id == self.open_id() { self.place(); self.render(); self.buttons(); let _ = self.ensure(id); }
    }

    /// One timer for all the work going on: quick while you watch, slow for background work, off when idle.
    fn clock(&self) {
        let web = self.ivars().webs.borrow().iter().any(|w| w.1.busy());
        let want = if self.busy() || web { 120.0 } else if self.ivars().chats.borrow().iter().any(|c| c.busy) { 20.0 } else { 0.0 };
        if want == self.ivars().pace.replace(want) { return }
        if let Some(t) = self.ivars().timer.borrow_mut().take() { t.invalidate() }
        // While there is work, macOS shouldn't slow Updraft down because its box is hidden. The Mac may still go to sleep.
        let info = NSProcessInfo::processInfo();
        if want == 0.0 {
            if let Some(a) = self.ivars().awake.borrow_mut().take() { unsafe { info.endActivity(&a) } }
            return;
        }
        self.ivars().awake.borrow_mut().get_or_insert_with(|| info.beginActivityWithOptions_reason(NSActivityOptions::UserInitiatedAllowingIdleSystemSleep, ns_string!("Agents are working")));
        let t = unsafe { NSTimer::timerWithTimeInterval_target_selector_userInfo_repeats(1.0 / want, self, sel!(tick:), None, true) };
        unsafe { NSRunLoop::mainRunLoop().addTimer_forMode(&t, NSRunLoopCommonModes) };
        *self.ivars().timer.borrow_mut() = Some(t);
    }

    fn remember(&self, x: f64, top: f64) {
        self.ivars().top_left.set(Some((x, top)));
        let d = NSUserDefaults::standardUserDefaults();
        d.setDouble_forKey(x, ns_string!("skyX"));
        d.setDouble_forKey(top, ns_string!("skyTop"));
    }

    /// Sizes the box from its remembered top-left corner, kept fully on a screen.
    fn place(&self) {
        let ui = self.ui();
        // Slim while working; opens up when there is something to read or to answer.
        let (more, slim) = (self.has_more(), self.slim());
        let big = more && !slim;
        ui.fold.setHidden(!more);
        let (name, tip) = if slim { ("chevron.down", "Open the chat (⌘M)") } else { ("chevron.up", "Collapse the chat (⌘M)") };
        if ui.fold.toolTip().is_none_or(|t| t.to_string() != tip) {
            ui.fold.setImage(NSImage::imageWithSystemSymbolName_accessibilityDescription(&NSString::from_str(name), Some(&NSString::from_str(tip))).as_deref());
            ui.fold.setToolTip(Some(&NSString::from_str(tip)));
        }
        let h = self.tall();
        self.ivars().goal.set(h);
        if ui.panel.isVisible() && !reduce_motion() {
            self.run_fx();
        } else {
            self.ivars().height.set(h);
        }
        let now = self.ivars().height.get().round(); // whole pixels keep the text sharp and in its place
        let spot = self.ivars().top_left.get();
        let on = |x: f64, top: f64| {
            NSScreen::screens(self.mtm()).iter().map(|s| s.visibleFrame()).find(|f| {
                x + W / 2.0 >= f.origin.x && x + W / 2.0 <= f.origin.x + f.size.width
                    && top > f.origin.y && top <= f.origin.y + f.size.height + 1.0
            })
        };
        let (x, y) = match spot.and_then(|(x, t)| on(x, t).map(|f| (x, t, f))) {
            Some((x, t, f)) => (
                x.min(f.origin.x + f.size.width - W).max(f.origin.x),
                (t - h).max(f.origin.y),
            ),
            None => {
                let f = NSScreen::mainScreen(self.mtm()).map(|s| s.visibleFrame()).unwrap_or(rect(0.0, 0.0, 1280.0, 800.0));
                (f.origin.x + (f.size.width - W) / 2.0, f.origin.y + f.size.height - 8.0 - h)
            }
        };
        // Keep the top edge still while the height moves.
        ui.panel.setFrame_display(rect(x, y + h - now, W, now), true);
        let asking = big && self.front().is_some();
        ui.bar.setHidden(!asking);
        let low = if asking { BAR } else { 6.0 };
        let room = now - SMALL - 2.0 - low;
        let was_hidden = ui.scroll.isHidden();
        ui.scroll.setHidden(room < 30.0);
        if room >= 30.0 {
            ui.scroll.setFrame(rect(4.0, low, W - 8.0, room));
            // While the box is opening, keep the newest words in view.
            if h == BIG && (now != h || was_hidden) {
                if self.ivars().follow.get() { ui.text.scrollRangeToVisible(NSRange::new(ui.text.string().length(), 0)) } else { ui.text.scrollPoint(NSPoint::new(0.0, self.ivars().reading.get())) }
            }
        }
        ui.panel.invalidateShadow();
        self.sync();
    }

    /// Keeps the glow around the box, and tells the Mac tools where the box is.
    fn sync(&self) {
        let ui = self.ui();
        self.veil();
        let f = ui.panel.frame();
        let g = rect(f.origin.x - GLOW, f.origin.y - GLOW, f.size.width + 2.0 * GLOW, f.size.height + 2.0 * GLOW);
        if ui.glow.frame().size != g.size {
            let hole = rect(GLOW, GLOW, f.size.width, f.size.height);
            unsafe {
                CATransaction::begin();
                CATransaction::setDisableActions(true);
                let shape = CGPath::with_rounded_rect(hole, CORNER, CORNER, std::ptr::null());
                ui.glow_layer.setShadowPath(Some(&shape));
                let ring = CGMutablePath::new();
                CGMutablePath::add_rect(Some(&ring), std::ptr::null(), rect(0.0, 0.0, g.size.width, g.size.height));
                CGMutablePath::add_rounded_rect(Some(&ring), std::ptr::null(), hole, CORNER, CORNER);
                let mask = CAShapeLayer::new();
                mask.setPath(Some(&ring));
                mask.setFillRule(kCAFillRuleEvenOdd);
                ui.glow_layer.setMask(Some(&mask));
                ui.rim.setFrame(rect(0.0, 0.0, g.size.width, g.size.height));
                let d = g.size.width.hypot(g.size.height);
                ui.rim_colors.setBounds(rect(0.0, 0.0, d, d));
                ui.rim_colors.setPosition(NSPoint::new(g.size.width / 2.0, g.size.height / 2.0));
                let edge = CGMutablePath::new();
                let out = rect(GLOW - 2.0, GLOW - 2.0, f.size.width + 4.0, f.size.height + 4.0);
                CGMutablePath::add_rounded_rect(Some(&edge), std::ptr::null(), out, CORNER + 2.0, CORNER + 2.0);
                CGMutablePath::add_rounded_rect(Some(&edge), std::ptr::null(), hole, CORNER, CORNER);
                let line = CAShapeLayer::new();
                line.setPath(Some(&edge));
                line.setFillRule(kCAFillRuleEvenOdd);
                ui.rim.setMask(Some(&line));
                CATransaction::commit();
            }
        }
        ui.glow.setFrame_display(g, true);
        *mac::BOX.lock().unwrap() = ui.panel.isVisible().then(|| self.footprint());
    }

    /// Puts the box on screen without taking the keyboard from the app in use.
    fn present(&self) {
        let ui = self.ui();
        ui.panel.orderFrontRegardless();
        if ui.glow.parentWindow().is_none() {
            unsafe { ui.panel.addChildWindow_ordered(&ui.glow, NSWindowOrderingMode::Below) };
        }
        ui.glow.orderWindow_relativeTo(NSWindowOrderingMode::Below, ui.panel.windowNumber());
        self.sync();
        self.plan_hint();
    }

    // ---- dragging and motion blur ----
    fn can_drag_from(&self, p: NSPoint) -> bool {
        let Some(root) = self.ui().panel.contentView() else { return false };
        let mut v = root.hitTest(p);
        while let Some(x) = v {
            if x.downcast_ref::<NSButton>().is_some() || x.downcast_ref::<NSTextView>().is_some()
                || x.downcast_ref::<NSScroller>().is_some()
                || x.downcast_ref::<NSTextField>().is_some_and(|t| t.isEditable()) {
                return false;
            }
            v = unsafe { x.superview() };
        }
        true
    }

    fn drag_start(&self, m: NSPoint) {
        let o = self.ui().panel.frame().origin;
        self.ivars().grab.set(Some((m.x - o.x, m.y - o.y)));
        self.ivars().last_move.set(Some(Instant::now()));
        self.ivars().dragged.set(false);
    }

    fn drag_to(&self, m: NSPoint) -> bool {
        let Some((dx, dy)) = self.ivars().grab.get() else { return false };
        let p = &self.ui().panel;
        let old = p.frame().origin;
        let new = NSPoint::new(m.x - dx, m.y - dy);
        // A shaky click is still a click.
        if !self.ivars().dragged.get() && (new.x - old.x).hypot(new.y - old.y) < 3.0 { return true }
        self.ivars().dragged.set(true);
        p.setFrameOrigin(new);
        self.sync();
        let now = Instant::now();
        let dt = self.ivars().last_move.replace(Some(now)).map_or(0.016, |t| (now - t).as_secs_f64()).max(0.004);
        let (vx, vy) = self.ivars().speed.get();
        self.ivars().speed.set((vx * 0.6 + (new.x - old.x) / dt * 0.4, vy * 0.6 + (new.y - old.y) / dt * 0.4));
        self.start_fx();
        true
    }

    /// True if the mouse was pressed and let go without moving the box.
    fn drag_end(&self) -> bool {
        if self.ivars().grab.take().is_none() { return false }
        if !self.ivars().dragged.get() { return true }
        let f = self.ui().panel.frame();
        self.remember(f.origin.x, f.origin.y + f.size.height);
        false
    }

    // ---- the grey words in the empty box ----
    fn hints(&self) -> Vec<String> {
        let me = self.chat().agent.clone();
        let mut v = vec![format!("Ask {} anything", agents::get(&me).name)];
        v.extend(HINTS.iter().filter(|h| !h.1 || self.ivars().control.get()).map(|h| h.0.to_string()));
        if self.ivars().naming.get() { v.push(CALL_IT.into()) }
        v.extend(agents::all().iter().filter(|a| a.id != me && a.id != agents::MAIN).take(3)
            .map(|a| format!("@{} {}", a.name, JOBS.iter().find(|j| j.0 == a.name).map_or("take a look at this", |j| j.1))));
        v
    }

    fn next_hint(&self) {
        if self.ui().hint.0.isHidden() { return } // something is typed
        let v = self.hints();
        let n = (self.ivars().hint.get() + 1) % v.len();
        self.ivars().hint.set(n);
        self.say_hint(&v[n]);
    }

    /// The next change; none while the box is hidden.
    fn plan_hint(&self) {
        unsafe {
            let _: () = msg_send![class_nsobject(), cancelPreviousPerformRequestsWithTarget: self, selector: sel!(nextHint), object: None::<&AnyObject>];
            if self.ui().panel.isVisible() {
                let _: () = msg_send![self, performSelector: sel!(nextHint), withObject: None::<&AnyObject>, afterDelay: HINT_EVERY];
            }
        }
    }

    fn say_hint(&self, s: &str) {
        let ui = self.ui();
        let before = ui.hint.1.stringValue();
        if before.to_string() == s { return }
        ui.gone.1.setStringValue(&before);
        ui.hint.1.setStringValue(&NSString::from_str(s));
        let moves = ui.panel.isVisible() && !reduce_motion();
        self.ivars().roll.set(if moves { 0.0 } else { 1.0 });
        self.place_hint();
        if moves { self.run_fx() }
    }

    /// Old words leave upwards while new ones come up from below, smeared by how fast they go.
    fn place_hint(&self) {
        let (ui, p) = (self.ui(), self.ivars().roll.get());
        let f = ui.input.frame();
        let blank = ui.input.currentEditor().map_or_else(|| ui.input.stringValue(), |e| e.string()).length() == 0;
        let left = ((1.0 - p) / 0.75).min(1.0); // how far the new words still have to come
        let went = (p / 0.55).min(1.0); // how far the old ones have gone
        for (v, up, seen, smear) in [(&ui.hint.0, -HOP * left * left, 1.0 - left, left), (&ui.gone.0, HOP * went * went, 1.0 - went, went)] {
            v.setHidden(!blank || (p == 1.0 && seen == 0.0));
            v.setFrameOrigin(NSPoint::new(f.origin.x - HOP, f.origin.y - HOP + up));
            v.setAlphaValue(seen);
            motion_blur(v, smear * 5.0, std::f64::consts::FRAC_PI_2);
        }
    }

    /// Blurs only the letter that was just typed at the end of the line.
    fn letter_typed(&self) {
        let ui = self.ui();
        self.place_hint();
        self.suggest();
        self.ivars().queued.set(false); // changed, so it isn't ready to go
        let now = ui.input.stringValue().to_string();
        let before = self.ivars().text_before.replace(now.clone());
        let added = now.strip_prefix(before.as_str()).filter(|a| a.chars().count() == 1 && !a.trim().is_empty());
        let editor = ui.input.currentEditor().and_then(|e| e.downcast::<NSTextView>().ok());
        let (Some(added), Some(ed)) = (added, editor) else { return self.clear_ghosts() };
        if reduce_motion() { return }
        let n = added.encode_utf16().count();
        let at = NSRange::new(now.encode_utf16().count() - n, n);
        let (Some(root), Some(lm)) = (ui.panel.contentView(), (unsafe { ed.layoutManager() })) else { return };
        let on_screen = unsafe { ed.firstRectForCharacterRange_actualRange(at, std::ptr::null_mut()) };
        let q = ui.panel.convertRectFromScreen(on_screen);
        let q = ui.content.convertRect_fromView(q, Some(&root));
        let field = ui.input.frame();
        if q.size.width <= 0.0 || q.origin.x < field.origin.x || q.origin.x + q.size.width > field.origin.x + field.size.width { return }
        let v = NSTextField::labelWithString(&NSString::from_str(added), self.mtm());
        v.setFont(ui.input.font().as_deref());
        v.setTextColor(Some(&NSColor::labelColor()));
        v.setWantsLayer(true);
        v.setLayerUsesCoreImageFilters(true);
        v.sizeToFit();
        let s = v.frame().size;
        // Labels keep a 2-point margin on each side; the extra width gives the smear room.
        v.setFrame(rect(q.origin.x - 2.0, q.origin.y + (q.size.height - s.height) / 2.0, s.width + 6.0, s.height));
        ui.content.addSubview(&v);
        unsafe { lm.addTemporaryAttribute_value_forCharacterRange(NSForegroundColorAttributeName, &NSColor::clearColor(), at) };
        motion_blur(&v, 5.0, 0.0);
        self.ivars().ghosts.borrow_mut().push(Ghost { view: v, at, left: 1.0 });
        self.run_fx();
    }

    fn show_letter(&self, at: NSRange) {
        let ed = self.ui().input.currentEditor().and_then(|e| e.downcast::<NSTextView>().ok());
        if let Some(lm) = ed.and_then(|e| unsafe { e.layoutManager() }) {
            let len = self.ivars().text_before.borrow().encode_utf16().count();
            if at.location + at.length <= len {
                unsafe { lm.removeTemporaryAttribute_forCharacterRange(NSForegroundColorAttributeName, at) };
            }
        }
    }

    fn clear_ghosts(&self) {
        let all = std::mem::take(&mut *self.ivars().ghosts.borrow_mut());
        for g in all { self.show_letter(g.at); g.view.removeFromSuperview() }
    }

    fn set_text(&self, s: &str) {
        self.clear_ghosts();
        let input = &self.ui().input;
        input.setStringValue(&NSString::from_str(s));
        *self.ivars().text_before.borrow_mut() = s.into();
        if let Some(e) = input.currentEditor() { e.setSelectedRange(NSRange::new(s.encode_utf16().count(), 0)) }
        self.place_hint();
    }

    fn start_fx(&self) {
        if !reduce_motion() { self.run_fx() }
    }

    fn run_fx(&self) {
        if self.ivars().fx.borrow().is_none() {
            let t = unsafe { NSTimer::timerWithTimeInterval_target_selector_userInfo_repeats(1.0 / 120.0, self, sel!(fxTick:), None, true) };
            unsafe { NSRunLoop::mainRunLoop().addTimer_forMode(&t, NSRunLoopCommonModes) };
            *self.ivars().fx.borrow_mut() = Some(t);
            self.ivars().tick.set(None);
        }
    }

    /// One animation step. Stops itself when nothing is moving, so an idle box costs nothing.
    fn frame(&self) {
        let (i, ui, still) = (self.ivars(), self.ui(), reduce_motion());
        let mut moving = false;
        self.listen();
        self.sky_pump();
        // By the clock, not by the tick: when the Mac is busy, macOS slows timers down.
        let now = Instant::now();
        let n = i.tick.replace(Some(now)).map_or(1.0, |t| ((now - t).as_secs_f64() * 120.0).clamp(0.1, 30.0)); // in 120ths of a second
        let fade = |k: f64| k.powf(n);

        let (vx, vy) = i.speed.get();
        i.speed.set((vx * fade(0.88), vy * fade(0.88)));
        let drag = (vx.hypot(vy) / 900.0).min(1.6);
        motion_blur(&ui.content, drag, vy.atan2(vx));
        if drag > 0.25 { moving = true } else { i.speed.set((0.0, 0.0)) }

        let mut done = Vec::new();
        i.ghosts.borrow_mut().retain_mut(|g| {
            g.left *= fade(0.88);
            motion_blur(&g.view, g.left * 5.0, 0.0);
            let keep = g.left > 0.06;
            if !keep { done.push((g.at, g.view.clone())) }
            keep
        });
        for (at, v) in done { self.show_letter(at); v.removeFromSuperview() }
        moving |= !i.ghosts.borrow().is_empty();

        if i.roll.get() < 1.0 {
            i.roll.set((i.roll.get() + n / 72.0).min(1.0));
            self.place_hint();
            moving = true;
        }

        // Rise into place on opening.
        if self.sky().veiled.get() { i.rise.set(1.0) }
        if i.rise.get() < 1.0 {
            let r = if still { 1.0 } else { (i.rise.get() + n / 20.0).min(1.0) };
            i.rise.set(r);
            let a = 1.0 - (1.0 - r).powi(3);
            ui.panel.setAlphaValue(a);
            ui.glow.setAlphaValue(a);
            moving = true;
        }
        let (h, goal) = (i.height.get(), i.goal.get());
        if h != goal {
            let to = if still || (goal - h).abs() < 1.0 { goal } else { goal - (goal - h) * fade(0.8) };
            i.height.set(to);
            if i.grab.get().is_none() { self.place() }
            if to == goal && goal == BIG {
                if i.follow.replace(true) { ui.text.scrollRangeToVisible(NSRange::new(ui.text.string().length(), 0)) } else { ui.text.scrollPoint(NSPoint::new(0.0, i.reading.get())) }
            }
            moving = true;
        }

        let convo = i.convo.get();
        let live = self.busy() || i.talking.get() != Talk::Off || convo != Convo::Off;
        let voiced = i.talking.get() == Talk::On || convo == Convo::Speaking;
        let t = i.clock.get() + n / 120.0;
        i.clock.set(t);
        // Around the box: a dark shadow at rest, light that breathes while working, following your voice while listening.
        let want = if live { 1.0 } else { 0.0 };
        let lit = if still { want } else { want - (want - i.lit.get()) * fade(0.94) };
        let lit = if (want - lit).abs() < 0.01 { want } else { moving = true; lit };
        i.lit.set(lit);
        let (o, rad) = if voiced { (0.3 + 0.5 * i.level.get(), 14.0 + 12.0 * i.level.get()) }
            else if live && !still { (0.34 + 0.1 * (t * 3.2).sin(), 16.0 + 3.0 * (t * 3.2).sin()) } else { (0.5, 15.0) };
        let sweep = live || i.rise.get() < 1.0 || t < SWEEP;
        CATransaction::begin();
        CATransaction::setDisableActions(true);
        ui.glow_layer.setShadowColor(Some(&NSColor::colorWithSRGBRed_green_blue_alpha(lit, lit, lit, 1.0).CGColor()));
        ui.glow_layer.setShadowOpacity(o as f32);
        ui.glow_layer.setShadowRadius(rad);
        let bright = if live { 1.0 } else { ((SWEEP - t) / 0.5).clamp(0.0, 1.0).max(0.28) };
        ui.rim.setOpacity(bright as f32);
        if sweep && !still {
            let angle = -t * 3.4;
            let n = NSNumber::new_f64(angle);
            unsafe { let _: () = msg_send![&*ui.rim_colors, setValue: &*n, forKeyPath: ns_string!("transform.rotation.z")]; }
        }
        if i.talking.get() == Talk::On {
            for (k, b) in ui.bars.iter().enumerate() {
                let w = 0.55 + 0.45 * (t * 11.0 + k as f64 * 1.3).sin();
                let h = 4.0 + 22.0 * i.level.get() * w;
                b.setFrame(rect(k as f64 * 6.0 + 2.0, 14.0 - h / 2.0, 3.0, h));
            }
        }
        for (k, b) in ui.orb_bars.iter().enumerate() {
            let h = match convo {
                Convo::Off => ORB[k],
                _ if still => ORB[k],
                Convo::Thinking => 7.0 + 5.0 * (t * 5.0 - k as f64 * 0.7).sin(),
                _ => 4.0 + (ORB[k] + 2.0) * i.level.get() * (0.7 + 0.3 * (t * 13.0 + k as f64 * 1.9).sin()),
            };
            b.setFrame(rect(8.9 + k as f64 * 4.0, 18.0 - h / 2.0, 2.2, h));
        }
        CATransaction::commit();
        self.orb_frame(t, live, voiced);
        if voiced { i.level.set(i.level.get() * fade(0.97)) }
        moving |= live || (t < SWEEP && !still);
        if !moving {
            if let Some(t) = i.fx.borrow_mut().take() { t.invalidate() }
        }
    }

    // ---- Mac control ----
    fn label_control(&self) {
        let i = self.ivars();
        let (on, go) = (i.control.get(), i.just_do.get());
        let ui = self.ui();
        ui.control.setContentTintColor(Some(&*if on { NSColor::labelColor() } else { NSColor::tertiaryLabelColor() }));
        ui.control.setToolTip(Some(&NSString::from_str(if on { "Mac control is on" } else { "Mac control is off" })));
        ui.mode.setHidden(!on);
        let how = if go { "Just does it" } else { "Asks first" };
        ui.mode.setTitle(&NSString::from_str(how));
        ui.mode.setImage(NSImage::imageWithSystemSymbolName_accessibilityDescription(&NSString::from_str(if go { "bolt.fill" } else { "hand.raised" }), Some(&NSString::from_str(how))).as_deref());
        ui.mode.setImagePosition(NSCellImagePosition::ImageOnly); // setting the title brings the words back
        ui.mode.setToolTip(Some(&NSString::from_str(how)));
        ui.mode.setContentTintColor(Some(&*if go { NSColor::labelColor() } else { NSColor::secondaryLabelColor() }));
        for (n, b) in ui.brains.iter().enumerate() {
            b.setState(if n == i.brain.get() { NSControlStateValueOn } else { NSControlStateValueOff });
        }
        ui.naming.setState(if i.naming.get() { NSControlStateValueOn } else { NSControlStateValueOff });
        for (n, b) in ui.voices.iter().enumerate() {
            b.setState(if n == i.speaker.get() { NSControlStateValueOn } else { NSControlStateValueOff });
        }
    }

    /// Only the person at the Mac can switch asking off: clicks made by the Mac tools never get here.
    fn switch_mode(&self) {
        let i = self.ivars();
        if !i.just_do.get() {
            let a = NSAlert::new(self.mtm());
            a.setMessageText(ns_string!("Let Updraft act without asking?"));
            a.setInformativeText(ns_string!("It and all your agents will run commands, change or delete files, use websites, click and type on their own, with no chance for you to check first. A web page or file it reads could trick it into doing something you didn't want. You can switch back any time, and Stop still works."));
            a.addButtonWithTitle(ns_string!("Just do it"));
            a.addButtonWithTitle(ns_string!("Keep asking"));
            a.window().setLevel(floor() + 1);
            if a.runModal() != NSAlertFirstButtonReturn { return }
        }
        i.just_do.set(!i.just_do.get());
        NSUserDefaults::standardUserDefaults().setBool_forKey(i.just_do.get(), ns_string!("justDo"));
        self.label_control();
        if i.just_do.get() && self.front().is_some() { self.next_question() }
    }

    fn setup_model(&self) -> &'static str { BRAINS[self.ivars().brain.get()].1 }

    fn pick_brain(&self, n: usize) {
        self.stop();
        self.ivars().brain.set(n.min(BRAINS.len() - 1));
        NSUserDefaults::standardUserDefaults().setInteger_forKey(n as isize, ns_string!("model"));
        self.label_control();
        self.renew();
    }

    fn set_control(&self, on: bool) {
        self.stop();
        if !on { self.stop_tasks() } // off means nobody is using the Mac
        self.ivars().control.set(on);
        NSUserDefaults::standardUserDefaults().setBool_forKey(!on, ns_string!("chatOnly"));
        self.label_control();
        self.renew();
    }

    fn stop_tasks(&self) {
        let all: Vec<u64> = self.ivars().chats.borrow().iter().filter(|c| c.active() && (c.task.is_some() || c.id != self.open_id())).map(|c| c.id).collect();
        self.ivars().batches.borrow_mut().retain(|b| !all.contains(&b.chat));
        self.cross_off(&all); // first, so stopping one doesn't start another
        for id in all { self.stop_chat(id) }
    }

    fn asked(&self, id: u64, req: String, tool: String, mut input: Value) {
        // Show what a numbered item on a page really is.
        if let (true, Some(n)) = (tool.starts_with("mcp__browser__"), input["item"].as_i64()) {
            let l = self.ivars().webs.borrow().iter().find(|w| w.0 == id).and_then(|w| w.1.label(n).map(String::from));
            input["shown"] = l.unwrap_or_default().into();
        }
        let (title, mut body) = claude::describe(&tool, &input);
        if let Some(l) = input["shown"].as_str().filter(|l| !l.is_empty()) { body = format!("{l}\n{body}") }
        if let Some(o) = input.as_object_mut() { o.remove("shown"); }
        self.edit(id, |c| {
            // Anything said before acting was only narration; the reply is what comes after.
            if let Some(t) = c.turns.last_mut() { if t.0 == Who::Claude { t.1.clear() } }
            c.turns.push((Who::Action, format!("{title}\n{body}")));
            let turn = c.turns.len() - 1;
            c.hands = true;
            c.pending.push_back(Pending { id: req, tool, input, turn });
        });
        self.next_question();
    }

    /// The chat whose question comes next: the one in the box, then the others.
    fn front(&self) -> Option<u64> {
        let all = self.ivars().chats.borrow();
        all.iter().filter(|c| !c.pending.is_empty()).min_by_key(|c| c.id != self.open_id()).map(|c| c.id)
    }

    fn next_question(&self) {
        let ui = self.ui();
        let head = self.front().and_then(|id| self.see(id, |c| {
            let p = c.pending.front().unwrap();
            let (t, b) = claude::describe(&p.tool, &p.input);
            let group = p.tool.starts_with("mcp__mac__") || p.tool.starts_with("mcp__browser__");
            let who = if c.id == self.open_id() { String::new() } else { format!("{}: ", agents::get(&c.agent).name) };
            (c.id, format!("{who}{t}"), b.lines().count(), group, c.ok_all)
        }));
        let Some((id, title, lines, group, ok)) = head else {
            self.place();
            return self.render();
        };
        if self.ivars().just_do.get() || (group && ok) {
            return self.decide(true);
        }
        let more = if lines > 14 { " Scroll up to read it all." } else { "" };
        ui.question.setStringValue(&NSString::from_str(&format!("{title}?{more}")));
        ui.allow_all.setHidden(!group);
        self.say(id, "Waiting for you");
        if self.ivars().airy.get() && self.ivars().inside.get() { self.ivars().folded.set(false); self.uncaption() }
        self.place();
        if self.slim() && id != self.open_id() { self.status(&format!("{} has a question", self.see(id, |c| agents::get(&c.agent).name).unwrap_or_default())) }
        if !self.ivars().inside.get() { self.come_back(false) } else if !ui.panel.isVisible() { self.present() }
        self.ivars().tuck.set(false);
        if id == self.open_id() && self.talks() {
            self.status("Waiting for you");
            self.speak("I need your okay for something. It's in the box.");
        }
        self.render();
    }

    fn decide(&self, yes: bool) {
        let Some(id) = self.front() else { return };
        let Some((p, all)) = self.edit(id, |c| c.pending.pop_front().map(|p| (p, c.ok_all))).flatten() else { return };
        trace(&format!("decide {yes} for {}, for this reply: {all}", p.tool));
        if yes && p.tool.starts_with("mcp__mac__") {
            self.step_aside(&p.input);
        }
        self.edit(id, |c| {
            c.turns[p.turn].1.clear(); // decided, so it no longer needs showing
            if let Some(pr) = &c.proc_ {
                if yes { pr.allow(&p.id, &p.input) } else { pr.deny(&p.id) }
            }
        });
        let own = p.input["doing"].as_str().map(|s| s.trim().trim_end_matches(['.', '…'])).filter(|s| !s.is_empty() && s.chars().count() <= 40).map(|s| format!("{s}…"));
        self.say(id, if !yes { "Working…" } else { own.as_deref().unwrap_or(claude::doing(&p.tool)) });
        self.next_question();
    }

    /// Gives the keyboard back to the app in use. Only the glowing shape stays, off any spot about to be clicked.
    fn step_aside(&self, input: &Value) {
        let ui = self.ui();
        if self.ivars().inside.get() { self.ivars().aside.set(true) }
        if ui.panel.isKeyWindow() { ui.panel.orderOut(None); self.present() } else { self.sync() }
        let steps = input["steps"].as_array().cloned().unwrap_or_else(|| vec![input.clone()]);
        let spots: Vec<_> = steps.iter().flat_map(|s| [mac::target(s, "x", "y"), mac::target(s, "x2", "y2")]).flatten().collect();
        if self.sky().veiled.get() { self.orb_dodge(&spots) }
    }

    // ---- voice ----
    fn talk(&self) {
        let i = self.ivars();
        if matches!(i.convo.get(), Convo::Thinking | Convo::Speaking) {
            // Cut in: stop talking, drop what it was doing, and listen.
            i.convo.set(Convo::Off);
            self.tell_ears("hush");
            self.stop();
            return self.hear();
        }
        if i.talking.get() != Talk::Off {
            i.talking.set(Talk::Ending);
            self.tell_ears("stop");
            self.status("Finishing…");
            return;
        }
        *i.typed_before.borrow_mut() = self.ui().input.stringValue().to_string();
        if !self.tell_ears("start") { return self.status("Voice typing didn't start") }
        i.talking.set(Talk::Starting);
        self.status("Getting the mic…");
        self.run_fx();
    }

    // ---- being called by name ----
    fn open_ears(&self) -> Option<Ears> {
        let me = self as *const App as usize; // lives as long as the program
        Ears::open(move || unsafe {
            let me = me as *const AnyObject;
            let _: () = msg_send![me, performSelectorOnMainThread: sel!(heardName), withObject: None::<&AnyObject>, waitUntilDone: false];
        }).ok()
    }

    /// Listens for its name while the user is at the Mac. The speech helper leaves out the times when it's busy with something else.
    fn attend(&self) { let i = self.ivars(); self.tell_ears(if i.naming.get() && i.away.get() == 0 { "watch" } else { "unwatch" }); }

    fn set_naming(&self, on: bool) {
        self.ivars().naming.set(on);
        NSUserDefaults::standardUserDefaults().setBool_forKey(!on, ns_string!("noName"));
        self.label_control();
        self.attend();
    }

    /// Nobody can call it, or go on talking, while the Mac is locked.
    fn gone(&self, how: u8) {
        self.ivars().away.set(how);
        if how & 1 != 0 { self.end_convo(); self.end_voice() }
        if how == 0 { self.remind_due() }
        self.attend();
    }

    /// Someone said its name: come up without taking the keyboard, and listen. The microphone is already on.
    fn called(&self, over: bool) {
        let (i, ui) = (self.ivars(), self.ui());
        if i.talking.get() != Talk::Off { return }
        if (!over && !i.naming.get()) || i.away.get() != 0 || NSApplication::sharedApplication(self.mtm()).modalWindow().is_some() { self.tell_ears("cancel"); return }
        if i.convo.get() == Convo::Off {
            self.tell_ears(&format!("wake {}", VOICES[i.speaker.get()].1));
            i.said.set((usize::MAX, 0));
            i.named.set(true);
            i.tuck.set(!ui.panel.isVisible());
            *i.put_by.borrow_mut() = ui.input.stringValue().to_string();
            self.set_text("");
        } else {
            self.tell_ears("hush"); // it was talking or thinking; the work goes on
            i.shh.set(self.chat().active());
        }
        if !over { self.chime("listen") }
        if !ui.panel.isVisible() {
            unsafe { let _: () = msg_send![class_nsobject(), cancelPreviousPerformRequestsWithTarget: self, selector: sel!(rest), object: None::<&AnyObject>]; }
            if !reduce_motion() { ui.panel.setAlphaValue(0.35); ui.glow.setAlphaValue(0.35); i.rise.set(0.3); i.clock.set(0.0) }
            self.place();
            self.present();
        }
        *i.typed_before.borrow_mut() = ui.input.stringValue().to_string();
        i.convo.set(Convo::Hearing);
        i.heard_at.set(None);
        i.talking.set(Talk::Starting);
        self.take(Heard::Ready);
        self.run_fx();
        let _ = self.ensure(self.open_id());
    }

    fn chime(&self, name: &str) {
        if test().is_some() { return }
        let Some(f) = NSBundle::mainBundle().resourcePath().map(|p| format!("{p}/voice/{name}.m4a")) else { return };
        if let Some(s) = NSSound::initWithContentsOfFile_byReference(NSSound::alloc(), &NSString::from_str(&f), true) { s.setVolume(0.5); s.play(); }
    }

    fn talks(&self) -> bool { matches!(self.ivars().convo.get(), Convo::Thinking | Convo::Speaking) }

    // ---- talking with Updraft ----
    fn converse(&self) {
        let i = self.ivars();
        if i.convo.get() != Convo::Off { return self.end_convo() }
        self.end_voice();
        self.tell_ears(&format!("wake {}", VOICES[i.speaker.get()].1));
        i.said.set((usize::MAX, 0));
        i.shh.set(false);
        if self.busy() { self.ponder() } else { self.hear() }
        self.run_fx();
    }

    /// Working on the answer, and ready to be interrupted while it's read out.
    fn ponder(&self) {
        self.ivars().convo.set(Convo::Thinking);
        self.tell_ears("mind");
        self.mic_look();
    }

    fn hear(&self) {
        let i = self.ivars();
        i.convo.set(Convo::Hearing);
        i.heard_at.set(None);
        i.ready_at.set(None);
        self.talk();
        if i.talking.get() == Talk::Off { i.convo.set(Convo::Off) }
    }

    /// Ends the conversation. Work it started goes on, and its answer shows in the box.
    fn end_convo(&self) {
        if self.ivars().convo.replace(Convo::Off) == Convo::Off { return }
        self.tell_ears("hush");
        self.tell_ears("bye");
        self.end_voice();
        self.mic_look();
        let i = self.ivars();
        i.level.set(0.0);
        i.queued.set(false);
        let text = std::mem::take(&mut *i.put_by.borrow_mut());
        if !text.is_empty() && self.ui().input.stringValue().length() == 0 { self.set_text(&text) }
        if i.named.replace(false) { self.chime("done") }
        if i.tuck.replace(false) && !self.busy() { self.hide() }
        self.idle();
        self.run_fx(); // one more frame settles the bars
    }

    fn speak(&self, words: &str) {
        if !words.is_empty() && !self.tell_ears(&format!("say {} {words}", VOICES[self.ivars().speaker.get()].1)) { self.end_convo() }
    }

    /// Reads the reply out while it is being written, a finished sentence at a time.
    fn speak_along(&self, all: bool) {
        let i = self.ivars();
        if i.shh.get() { return }
        let Some((n, reply)) = ({ let c = self.chat(); c.turns.iter().rposition(|t| t.0 == Who::Claude).map(|n| (n, c.turns[n].1.clone())) }) else { return };
        let from = Some(i.said.get()).filter(|s| s.0 == n).map_or(0, |s| s.1);
        let rest = reply.get(from..).unwrap_or("");
        let cut = if all { rest.len() } else { markdown::finished(rest) };
        i.said.set((n, from + cut));
        self.speak(&markdown::speakable(&rest[..cut]));
    }

    fn pick_voice(&self, n: usize) {
        let i = self.ivars();
        i.speaker.set(n.min(VOICES.len() - 1));
        NSUserDefaults::standardUserDefaults().setInteger_forKey(i.speaker.get() as isize, ns_string!("voice"));
        self.label_control();
        self.try_voice();
    }

    /// Lets the user hear who they picked.
    fn try_voice(&self) {
        let i = self.ivars();
        if i.convo.get() == Convo::Off { self.tell_ears(&format!("try {}", VOICES[i.speaker.get()].1)); }
    }

    fn tell_ears(&self, cmd: &str) -> bool {
        let mut e = self.ivars().ears.borrow_mut();
        if test().is_some() {
            self.ivars().told.borrow_mut().push(cmd.into());
            // A rehearsal has the real voice, but never the microphone.
            let mic = std::env::var_os("UPDRAFT_MIC").is_some();
            return match e.as_mut() { Some(e) if mic || !["start", "stop", "cancel", "watch"].contains(&cmd) => e.tell(cmd), _ => true };
        }
        if !e.as_mut().is_some_and(|e| e.alive()) {
            *e = self.open_ears();
            if let Some(e) = e.as_mut() { e.tell(&studio::command(self.ivars().tuned.get())); }
            if self.ivars().naming.get() && self.ivars().away.get() == 0 { if let Some(e) = e.as_mut() { e.tell("watch"); } }
        }
        e.as_mut().is_some_and(|e| e.tell(cmd))
    }

    /// Takes in whatever the speech helper has sent.
    fn listen(&self) {
        let i = self.ivars();
        let got: Vec<Heard> = i.ears.borrow().as_ref().map(|e| e.rx.try_iter().collect()).unwrap_or_default();
        for h in got { self.take(h) }
        if i.convo.get() != Convo::Hearing || i.talking.get() != Talk::On { return }
        // In a conversation, a pause means it's Updraft's turn.
        let past = |t: &Cell<Option<Instant>>, secs: f64| t.get().is_some_and(|t| t.elapsed().as_secs_f64() > secs);
        if past(&i.heard_at, PAUSE) {
            i.talking.set(Talk::Ending);
            self.tell_ears("stop");
        } else if i.heard_at.get().is_none() && !i.muted.get() && past(&i.ready_at, if i.named.get() { NAMED } else { SILENCE }) {
            self.end_convo();
            self.status("Stopped listening");
        }
    }

    fn take(&self, h: Heard) {
        let i = self.ivars();
        let talks = self.talks();
        match &h {
            Heard::Called => return self.called(false),
            Heard::Cut => return if talks { self.called(true) },
            Heard::Spoken if talks && i.queued.replace(false) => { i.convo.set(Convo::Hearing); return self.send() }
            Heard::Spoken => return if talks { self.hear() },
            Heard::Speaker(s) => {
                if !talks { return }
                i.convo.set(if s == "quiet" { Convo::Thinking } else { Convo::Speaking });
                return match s.as_str() {
                    "wait" => { i.tuck.set(false); self.status("Getting the voice ready…") }
                    "mac" => self.status("Speaking with the Mac's voice…"),
                    _ => self.idle(),
                };
            }
            Heard::Level(l) if i.convo.get() == Convo::Speaking => return i.level.set(i.level.get().max(*l)),
            _ => {}
        }
        if i.talking.get() == Talk::Off { return }
        match h {
            Heard::Ready if i.talking.get() == Talk::Starting => {
                i.talking.set(Talk::On);
                i.ready_at.set(Some(Instant::now()));
                self.idle();
                self.mic_look();
                self.ui().wave.setHidden(false);
            }
            Heard::Level(l) => i.level.set(i.level.get().max(l)),
            Heard::Words(w) => {
                if !w.is_empty() { i.heard_at.set(Some(Instant::now())) }
                let t = voice::join(&i.typed_before.borrow(), &w);
                self.set_text(&t);
            }
            Heard::Last(w) => {
                let t = voice::join(&i.typed_before.borrow(), &w);
                self.set_text(&t);
                self.quiet("");
                if i.convo.get() != Convo::Hearing { return }
                if t.trim().is_empty() { self.hear() }
                else if farewell(&t) {
                    self.set_text("");
                    let tuck = i.tuck.get();
                    self.stop();
                    self.end_convo();
                    if tuck { self.hide() }
                } else if self.can_steer() { self.send() } else if self.chat().active() {
                    // One thing at a time: this goes when the present work is done.
                    i.queued.set(true);
                    self.ponder();
                    self.idle();
                } else { self.send() }
            }
            Heard::Downloading => self.status("Getting voice ready…"),
            Heard::Failed(e) => { self.end_convo(); self.quiet(&e) }
            Heard::Ready | Heard::Spoken | Heard::Speaker(_) | Heard::Called | Heard::Cut => {}
        }
    }

    fn quiet(&self, say: &str) {
        self.ivars().talking.set(Talk::Off);
        self.ivars().level.set(0.0);
        self.mic_look();
        self.ui().wave.setHidden(true);
        if say.is_empty() { self.idle() } else { self.status(say) }
    }

    fn end_voice(&self) {
        if self.ivars().talking.get() != Talk::Off {
            self.tell_ears("cancel");
            self.quiet("");
        }
    }

    fn toggle(&self) {
        let p = &self.ui().panel;
        if p.isVisible() && p.isKeyWindow() { self.hide() } else { self.show() }
    }

    /// Brings Updraft's own windows to the front, except in a test running behind someone's back.
    fn come_forward(&self) { if !hands_off() { NSApplication::sharedApplication(self.mtm()).activate() } }

    fn show(&self) {
        unsafe {
            let _: () = msg_send![class_nsobject(), cancelPreviousPerformRequestsWithTarget: self, selector: sel!(rest), object: None::<&AnyObject>];
        }
        let ui = self.ui();
        if !ui.panel.isVisible() && !reduce_motion() {
            ui.panel.setAlphaValue(0.35);
            ui.glow.setAlphaValue(0.35);
            self.ivars().rise.set(0.3);
            self.ivars().clock.set(0.0);
        }
        self.enter();
        self.place();
        self.present();
        self.run_fx();
        ui.panel.makeKeyWindow();
        ui.panel.makeFirstResponder(Some(&ui.input));
        self.buttons();
        // Warm claude up while the user is still typing.
        let _ = self.ensure(self.open_id());
    }

    fn hide(&self) {
        self.end_convo();
        self.end_voice();
        self.uncaption();
        self.wipe();
        if self.ivars().airy.get() && self.busy() && !self.sky().veiled.get() {
            // Work goes on under the glowing shape, where it can be stopped.
            self.ui().panel.orderOut(None);
            self.ivars().inside.set(false);
            self.place();
            return self.present();
        }
        self.ui().panel.orderOut(None);
        self.ivars().inside.set(false);
        self.plan_hint();
        self.sync();
        unsafe {
            let _: () = msg_send![self, performSelector: sel!(rest), withObject: None::<&AnyObject>, afterDelay: 1800.0f64];
        }
    }

    /// Makes sure a chat has a claude running, with this agent's job, folder, memory and tools.
    fn ensure(&self, id: u64) -> Result<(), String> {
        let need = self.edit(id, |c| {
            if c.proc_.as_mut().is_some_and(|p| p.alive()) { return None }
            c.proc_ = None;
            Some((c.agent.clone(), c.task.is_some(), c.depth(), c.session.clone()))
        }).flatten();
        let Some((agent, task, depth, session)) = need else { return Ok(()) };
        let a = agents::get(&agent);
        let control = self.ivars().control.get();
        let extra = if control { connect::run_file() } else { None };
        let posts = connect::Place::ALL.into_iter().filter(|p| p.on()).map(|p| p.name()).collect();
        let system = agents::prompt(&a, &agents::all(), &agents::Setup {
            control, task, can_ask: depth < 2, posts, servers: extra.as_ref().map(|e| e.1.clone()).unwrap_or_default(), skills: skills::ready(),
        });
        let mut servers = vec![("team", team::tools(task, depth))];
        let mut free: Vec<String> = team::FREE.iter().map(|t| format!("mcp__team__{t}")).collect();
        if control {
            servers.push(("browser", browser::tools()));
            free.extend(browser::FREE.iter().map(|t| format!("mcp__browser__{t}")));
            // Two agents can't share one mouse, so only your own chats get it.
            if !task { servers.push(("mac", mac::tools())); free.extend(mac::FREE.iter().map(|t| format!("mcp__mac__{t}"))) }
        }
        std::fs::create_dir_all(&a.folder).map_err(|e| format!("{} can't get to its folder, {}: {e}", a.name, a.folder.display()))?;
        let l = Launch {
            resume: session, system, cwd: a.folder, servers, free, extra: extra.map(|e| e.0),
            model: if a.brain.is_empty() { self.setup_model().into() } else { a.brain },
            tools: if control { "WebSearch,Bash,Read,Write,Edit,Glob,Grep" } else { "WebSearch" },
        };
        let gen = self.next();
        let p = Claude::start(l, gen, self.ivars().tx.clone())?;
        self.edit(id, |c| { c.gen = gen; c.proc_ = Some(p) });
        Ok(())
    }

    fn send(&self) {
        let q = self.ui().input.stringValue().to_string().trim().to_string();
        let clips = !self.ivars().clips.borrow().is_empty();
        if q.is_empty() && !clips { return }
        let q = if q.is_empty() { extras::ABOUT.to_string() } else { q };
        self.recall_add(&q);
        if self.quick(&q) { return }
        // "@Coder fix the door" hands it to Coder and leaves the box free. "@Coder" alone opens that chat.
        if let Some((a, what)) = agents::mentioned(&q) {
            self.end_convo();
            self.end_voice();
            self.set_text("");
            return if what.is_empty() { self.open_agent(&a.id) } else { let (_, more) = self.take_clips(); self.hand_over(&a, what + &more) };
        }
        if self.can_steer() {
            self.set_text("");
            if self.ivars().convo.get() != Convo::Off { self.end_voice(); self.ponder() }
            return self.steer(self.open_id(), q);
        }
        if self.chat().active() {
            // One thing at a time: it stays in the box and goes when the present work is done.
            self.ivars().queued.set(true);
            return self.status("Goes when this is done");
        }
        if let Some(r) = skills::wanted(&q) { return self.install(&q, r) }
        self.end_voice();
        self.set_text("");
        self.uncaption();
        self.wipe();
        let reading = self.has_more() && !self.slim();
        self.ivars().folded.set(self.ivars().airy.get() && !reading);
        self.ivars().follow.set(true);
        let id = self.open_id();
        let (names, more) = self.take_clips();
        self.edit(id, |c| {
            c.ok_all = false;
            c.hands = false;
            c.pics = self.ivars().pics.take();
            c.turns.push((Who::Me, if names.is_empty() { q.clone() } else { format!("{q}\n+ {names}") }));
            c.turns.push((Who::Claude, String::new()));
            // Talking to a task directly: its answer stays here instead of going to whoever started it.
            if let Some(t) = &mut c.task { t.batch = Some(0); t.state = State::Working; t.began = Instant::now() }
        });
        self.place();
        let aloud = self.ivars().convo.get() != Convo::Off;
        if aloud {
            self.ponder();
            self.ivars().shh.set(false);
            self.ivars().said.set((usize::MAX, 0));
        }
        let q = extras::spelled_out(skills::called(&q).unwrap_or(q)) + &more;
        self.deliver(id, if aloud { q + SPOKEN + if self.ivars().attitude.get() { BOSSY } else { "" } } else { q });
        self.render();
    }

    /// Fetches a skill from GitHub off to the side, and tells how it went in the chat.
    pub fn install(&self, said: &str, r: skills::Repo) {
        self.end_convo();
        self.end_voice();
        self.set_text("");
        self.ivars().folded.set(false);
        self.ivars().follow.set(true);
        let (id, gen, tx) = (self.open_id(), self.next(), self.ivars().tx.clone());
        self.edit(id, |c| {
            c.turns.push((Who::Me, said.into()));
            c.turns.push((Who::Claude, String::new()));
            if let Some(p) = c.proc_.take() { claude::release(p) }
            c.gen = gen;
            c.busy = true;
        });
        self.place();
        self.say(id, &format!("Getting {}…", r.title()));
        std::thread::spawn(move || {
            let _ = tx.send((gen, match skills::install(&r) { Ok(t) => Ev::Installed(t), Err(text) => Ev::Done { error: true, text } }));
        });
        self.buttons();
        self.clock();
        self.run_fx();
        self.render();
    }

    /// ⌘Return: the agent in the box does this in the background.
    fn send_away(&self) {
        let q = self.ui().input.stringValue().to_string().trim().to_string();
        if q.is_empty() { return }
        if q.starts_with('@') { return self.send() }
        self.end_voice();
        self.set_text("");
        let a = agents::get(&self.chat().agent.clone());
        self.hand_over(&a, q);
    }

    /// Gives a chat's claude something to answer.
    fn deliver(&self, id: u64, mut q: String) {
        if let Some((agent, news)) = self.edit(id, |c| (c.agent.clone(), std::mem::take(&mut c.news))) {
            let notes = agents::take_notes(&agent);
            if !notes.is_empty() { q = format!("<notes from=\"other agents\">\n{notes}\n</notes>\n\n{q}") }
            if !news.is_empty() { q = format!("<finished-tasks>\n{}\n</finished-tasks>\n\n{q}", news.join("\n\n")) }
        }
        self.edit(id, |c| c.sent = q.clone());
        let pics = self.edit(id, |c| { c.sent_pics = std::mem::take(&mut c.pics); c.sent_pics.clone() }).unwrap_or_default();
        let mut r = self.ensure(id);
        if r.is_ok() {
            r = self.edit(id, |c| c.proc_.as_mut().unwrap().send(&q, &pics).map_err(|e| format!("Couldn't reach claude: {e}"))).unwrap_or(Ok(()));
        }
        if let Err(e) = r {
            return self.finish(id, Some(e));
        }
        self.edit(id, |c| c.busy = true);
        self.say(id, "Thinking…");
        self.buttons();
        self.clock();
        if id == self.open_id() { self.run_fx() }
    }

    fn pump(&self) {
        let mut changed = false;
        let ui = self.ui();
        mac::DRAFT.store(ui.panel.isKeyWindow() && ui.input.stringValue().length() > 0 && !self.ivars().queued.get(), std::sync::atomic::Ordering::Relaxed);
        let held = mac::HELD.load(std::sync::atomic::Ordering::Relaxed) > 0;
        if held != self.ivars().held.replace(held) { if held { self.status(if mac::MOUSED.load(std::sync::atomic::Ordering::Relaxed) { "Paused while you use the mouse" } else { "Paused while you type" }) } else { self.idle() } }
        while let Ok((gen, ev)) = self.ivars().rx.try_recv() {
            let id = self.ivars().chats.borrow().iter().find(|c| c.gen == gen).map(|c| c.id);
            if let Some(id) = id { changed |= self.happened(id, ev) && id == self.open_id() }
        }
        self.step_webs();
        self.sky_pump();
        if changed { self.place(); self.render() }
        self.clock();
    }

    /// One thing a chat's claude did. True if its words changed.
    fn happened(&self, id: u64, ev: Ev) -> bool {
        if !self.see(id, |c| c.busy && !c.turns.is_empty()).unwrap_or(false) { return false }
        match ev {
            Ev::Done { .. } if self.see(id, |c| c.steer.is_some()).unwrap_or(false) => self.steered(id),
            Ev::Session(s) => { self.edit(id, |c| c.session = Some(s)); }
            Ev::Block => { self.edit(id, |c| if let Some(t) = c.turns.last_mut() { if t.0 == Who::Claude && !t.1.is_empty() { t.1.push_str("\n\n") } }); }
            Ev::Ask { id: req, tool, input } => self.asked(id, req, tool, input),
            Ev::Call { req, server, msg } => self.call(id, req, &server, msg),
            Ev::Cancelled(req) => { self.edit(id, |c| c.pending.retain(|p| p.id != req)); self.place(); return true }
            Ev::Text(t) => {
                self.edit(id, |c| {
                    if c.turns.last().is_some_and(|t| t.0 == Who::Action) { c.turns.push((Who::Claude, String::new())) }
                    c.turns.last_mut().unwrap().1.push_str(&t);
                });
                self.say(id, "Writing…");
                if id == self.open_id() && self.talks() { self.speak_along(false) }
                if id == self.open_id() { self.caption_along(false) }
                return true;
            }
            Ev::Searching => self.say(id, "Searching the web…"),
            Ev::Installed(t) => {
                self.edit(id, |c| {
                    c.news.push(format!("The user installed skills. {t}"));
                    if let Some(r) = c.turns.last_mut() { r.1 = t }
                });
                self.finish(id, None);
                self.renew();
            }
            Ev::Done { error: true, text } => self.finish(id, Some(text)),
            Ev::Done { text, .. } => {
                self.edit(id, |c| {
                    let t = if text.is_empty() { "Done.".to_string() } else { text };
                    if c.turns.last().is_some_and(|t| t.0 == Who::Action) { c.turns.push((Who::Claude, t)) }
                    else if let Some(r) = c.turns.last_mut() { if r.1.is_empty() { r.1 = t } }
                });
                self.finish(id, None);
            }
            Ev::Exit(e) => self.finish(id, Some(if e.is_empty() { "Updraft stopped before it finished.".into() } else { e })),
        }
        false
    }

    /// It let go of what it was doing: now the new instruction goes, in the same chat.
    fn steered(&self, id: u64) {
        let Some(q) = self.edit(id, |c| {
            c.busy = false;
            c.pending.clear();
            while c.turns.last().is_some_and(|t| t.0 != Who::Me && t.1.is_empty()) { c.turns.pop(); }
            c.steer.take()
        }).flatten() else { return };
        if id != self.open_id() { // the user has gone to another chat since
            self.edit(id, |c| { c.turns.push((Who::Me, q.clone())); c.turns.push((Who::Claude, String::new())) });
            return self.deliver(id, q);
        }
        let typing = self.ui().input.stringValue().to_string();
        self.set_text(&q);
        self.send();
        if !typing.is_empty() { self.set_text(&typing) }
    }

    fn finish(&self, id: u64, error: Option<String>) {
        let mut signed_out = false;
        let failed = error.is_some();
        let again = self.edit(id, |c| {
            c.busy = false;
            c.ok_all = false;
            c.steer = None;
            // A question that never got an answer has nothing left to show.
            for p in std::mem::take(&mut c.pending) { c.turns[p.turn].1.clear() }
            let e = error?;
            signed_out = claude::is_auth_error(&e);
            // Start fresh next time: a signed-out process stays signed out.
            if let Some(p) = c.proc_.take() { claude::release(p) }
            let lost = e.contains("No conversation found") && c.session.is_some();
            if signed_out || lost { c.session = None }
            // Claude Code clears old chats away after a while. Ask again in a new one.
            if lost {
                let q = std::mem::take(&mut c.sent);
                c.pics = std::mem::take(&mut c.sent_pics);
                let old: Vec<String> = c.turns.iter().rev().skip_while(|t| t.0 != Who::Me).skip(1).filter(|t| t.0 != Who::Action && !t.1.is_empty()).take(12)
                    .map(|t| format!("{}: {}", if t.0 == Who::Me { "User" } else { "You" }, team::short(&t.1, 800))).collect();
                if old.is_empty() { return Some(q) }
                return Some(format!("<earlier-chat>\n{}\n</earlier-chat>\n\n{q}", old.into_iter().rev().collect::<Vec<_>>().join("\n\n")));
            }
            if c.turns.last().is_some_and(|t| t.0 == Who::Action) { c.turns.push((Who::Claude, String::new())) }
            if let Some(r) = c.turns.last_mut() {
                let m = if signed_out {
                    "You're signed out. Click **Sign in** above, finish in your browser, then ask again.".to_string()
                } else {
                    format!("**That didn't work.** {e}")
                };
                r.1 = if r.1.is_empty() || signed_out { m } else { format!("{}\n\n{m}", r.1) };
            }
            None
        }).flatten();
        if let Some(q) = again { return self.deliver(id, q) }
        let here = id == self.open_id();
        let mine = self.edit(id, |c| {
            for t in std::mem::take(&mut c.later) { c.turns.push((Who::Claude, t)) }
            c.task.as_ref().is_none_or(|t| t.batch == Some(0))
        }).unwrap_or(false);
        self.save(id);
        if let Some(s) = self.see(id, |c| c.task.as_ref().map(|t| t.state)).flatten() {
            self.task_done(id, if s == State::Stopped { s } else if failed { State::Failed } else { State::Done });
        }
        if here {
            self.sky_pump();
            self.pointer_away();
            self.sky().dodge.set(None);
            if signed_out && self.ivars().airy.get() { self.ivars().folded.set(false) }
            self.idle();
        }
        let aloud = here && self.talks();
        // Something to look at, not only to hear.
        if here && (failed || self.see(id, |c| { let r = c.reply_now(); r.contains("```") || r.contains("](") }).unwrap_or(false)) { self.ivars().tuck.set(false) }
        if mine && !aloud {
            // Done while you were elsewhere: come back into view, without taking the keyboard.
            self.come_back(false);
            if (!here || self.orbed() || (self.slim() && !self.ivars().airy.get())) && !self.busy() { self.status(&format!("{} {}", self.see(id, |c| agents::get(&c.agent).name).unwrap_or_default(), if failed { "ran into a problem" } else { "is done" })) }
        }
        self.buttons();
        if here || self.front().is_none() { self.place() }
        if here || signed_out { self.ui().signin.setHidden(!signed_out) }
        if here { self.render(); if !signed_out { self.caption_along(true) } }
        self.clock();
        if aloud {
            if failed { self.speak("Sorry, that didn't work. The details are in the box.") } else { self.speak_along(true) }
            self.tell_ears("end");
        } else if here && self.ivars().queued.replace(false) { self.send() }
    }

    fn stop(&self) { self.stop_chat(self.open_id()) }

    fn stop_chat(&self, id: u64) {
        if !self.see(id, |c| c.active()).unwrap_or(false) { return }
        if id == self.open_id() { self.end_convo() }
        // Whoever it was waiting for stops too.
        let helpers: Vec<u64> = {
            let mut b = self.ivars().batches.borrow_mut();
            let h = b.iter().filter(|b| b.chat == id).flat_map(|b| b.tasks.clone()).collect();
            b.retain(|b| b.chat != id);
            h
        };
        let gen = self.next();
        self.edit(id, |c| {
            c.gen = gen;
            if let Some(p) = c.proc_.take() { claude::release(p) }
            if let Some(t) = &mut c.task { t.state = State::Stopped }
            if c.turns.last().is_some_and(|t| t.0 == Who::Action) { c.turns.push((Who::Claude, String::new())) }
            if let Some(r) = c.turns.last_mut() {
                r.1.push_str(if r.1.is_empty() { "Stopped." } else { "\n\nStopped." });
            }
        });
        if let Some(w) = self.ivars().webs.borrow_mut().iter_mut().find(|w| w.0 == id) { w.1.halt() }
        self.cross_off(&helpers);
        for h in helpers { self.stop_chat(h) }
        self.finish(id, None);
        if id == self.open_id() && self.see(id, |c| c.task.is_none()).unwrap_or(false) { let _ = self.ensure(id); }
    }

    fn new_chat(&self) {
        let (agent, task) = { let c = self.chat(); (c.agent.clone(), c.task.is_some()) };
        if task { return self.open_agent(&agent) } // from a task, back to the agent
        self.stop();
        self.end_convo();
        self.forget_chat(&agent);
        let id = self.open_id();
        self.ivars().webs.borrow_mut().retain(|w| w.0 != id);
        self.ui().signin.setHidden(true);
        self.idle();
        self.show();
    }

    fn copy(&self) {
        let s = self.chat().reply();
        let p = NSPasteboard::generalPasteboard();
        p.clearContents();
        p.setString_forType(&NSString::from_str(&s), unsafe { NSPasteboardTypeString });
        self.status("Copied");
    }

    /// Signing in is the user's own step: it opens Terminal on claude's own login command.
    fn sign_in(&self) {
        let Some(bin) = claude::binary() else { return };
        let f = claude::data_dir().join("sign-in.command");
        let sh = format!("#!/bin/zsh\nclear\n'{}' auth login\necho\necho 'Done. You can close this window and go back to Updraft.'\n", bin.display());
        let ok = std::fs::write(&f, sh).is_ok()
            && std::process::Command::new("/bin/chmod").arg("700").arg(&f).status().is_ok()
            && std::process::Command::new("/usr/bin/open").arg(&f).status().is_ok();
        self.renew_idle(0);
        if !ok { self.status("Couldn't open the sign-in window.") }
    }

    fn buttons(&self) {
        let ui = self.ui();
        let (busy, any) = { let c = self.chat(); (c.busy, !c.turns.is_empty()) };
        ui.stop.setHidden(!busy);
        ui.copy.setHidden(busy || !any);
        ui.new.setHidden(!any);
        let (all, live) = { let v = self.ivars().chats.borrow(); (v.iter().any(|c| c.task.is_some()), v.iter().filter(|c| c.task.is_some() && c.active()).count()) };
        ui.tasks.setHidden(!all);
        ui.tasks.setTitle(&NSString::from_str(&if live > 0 { format!(" {live}") } else { String::new() }));
        ui.tasks.setContentTintColor(Some(&*if live > 0 { NSColor::labelColor() } else { NSColor::secondaryLabelColor() }));
        if busy { ui.signin.setHidden(true) }
        self.disc_look();
        self.refit();
    }

    /// The disc talks with you, or stops the work while there is some.
    fn disc_look(&self) {
        let ui = self.ui();
        let stops = self.busy() && self.ivars().convo.get() == Convo::Off;
        CATransaction::begin();
        CATransaction::setDisableActions(true);
        ui.orb_square.setHidden(!stops);
        for b in &ui.orb_bars { b.setHidden(stops) }
        CATransaction::commit();
        let tip = NSString::from_str(if stops { "Stop" } else { "Talk with Updraft (⌘D)" });
        ui.orb.setToolTip(Some(&tip));
        ui.orb.setAccessibilityLabel(Some(&tip));
    }

    fn render(&self) {
        let ui = self.ui();
        if self.slim() { self.ivars().unseen.set(true) }
        let out = NSMutableAttributedString::new();
        let put = |s: &str, font: &NSFont, color: &NSColor| unsafe {
            let a = NSMutableAttributedString::initWithString(NSMutableAttributedString::alloc(), &NSString::from_str(s));
            let r = NSRange::new(0, a.length());
            a.addAttribute_value_range(NSFontAttributeName, font, r);
            a.addAttribute_value_range(NSForegroundColorAttributeName, color, r);
            out.appendAttributedString(&a);
        };
        let plain = NSFont::systemFontOfSize(15.0);
        let bold = NSFont::boldSystemFontOfSize(15.0);
        let small = NSFont::boldSystemFontOfSize(12.0);
        let mono = unsafe { NSFont::monospacedSystemFontOfSize_weight(13.0, NSFontWeightRegular) };
        let label = NSColor::labelColor();
        let mut n = 0;
        let mut turns = self.chat().turns.clone();
        // Another agent's question shows under the chat you're in.
        if let Some(id) = self.front().filter(|id| *id != self.open_id()) {
            turns.extend(self.see(id, |c| (Who::Action, format!("{} wants to: {}", agents::get(&c.agent).name, c.turns[c.pending[0].turn].1))));
        }
        for (who, s) in turns.iter() {
            if s.is_empty() { continue }
            n += 1;
            if n > 1 { put(if *who == Who::Me { "\n\n\n" } else { "\n\n" }, &plain, &label) }
            if *who == Who::Me { put(s, &small, &NSColor::colorWithSRGBRed_green_blue_alpha(1.0, 1.0, 1.0, 0.5)); continue }
            if *who == Who::Action {
                // Shown exactly as it will run, never as markdown.
                let (head, body) = s.split_once('\n').unwrap_or((s, ""));
                put(head, &small, &NSColor::labelColor());
                put(&format!("\n{body}"), &mono, &label);
                continue;
            }
            for (t, st) in markdown::parse(s) {
                put(&t, match st { Style::Plain => &plain, Style::Bold => &bold, Style::Code => &mono }, &label);
            }
        }
        // Follow the reply only if the reader is already at the bottom.
        let v = ui.text.visibleRect();
        let just_asked = turns.last().is_some_and(|t| t.1.is_empty() || t.0 == Who::Action);
        let follow = just_asked || v.origin.y + v.size.height >= ui.text.frame().size.height - 40.0;
        let air = NSMutableParagraphStyle::new();
        air.setLineSpacing(3.5);
        unsafe { out.addAttribute_value_range(NSParagraphStyleAttributeName, &air, NSRange::new(0, out.length())) };
        if let Some(st) = unsafe { ui.text.textStorage() } {
            st.setAttributedString(&out);
        }
        // Lay everything out now; otherwise the height is an estimate and scrolling falls short.
        unsafe {
            if let (Some(l), Some(c)) = (ui.text.layoutManager(), ui.text.textContainer()) {
                l.ensureLayoutForTextContainer(&c);
            }
        }
        if follow {
            ui.text.scrollRangeToVisible(NSRange::new(out.length(), 0));
        }
    }

    // ---- self-test: UPDRAFT_SELFTEST=<dir> with a stand-in claude ----
    fn wait(&self, secs: f64, until: impl Fn() -> bool) -> bool {
        let end = std::time::Instant::now() + std::time::Duration::from_secs_f64(secs);
        while std::time::Instant::now() < end {
            if until() { return true }
            let nsapp = NSApplication::sharedApplication(self.mtm());
            let e = unsafe {
                nsapp.nextEventMatchingMask_untilDate_inMode_dequeue(
                    NSEventMask::Any, Some(&NSDate::dateWithTimeIntervalSinceNow(0.02)), NSDefaultRunLoopMode, true)
            };
            if let Some(e) = e { nsapp.sendEvent(&e) }
        }
        until()
    }

    fn snap(&self, path: &str) {
        let v = self.ui().panel.contentView().unwrap();
        let r = v.bounds();
        let rep = v.bitmapImageRepForCachingDisplayInRect(r).unwrap();
        v.cacheDisplayInRect_toBitmapImageRep(r, &rep);
        let d = unsafe { rep.representationUsingType_properties(NSBitmapImageFileType::PNG, &NSDictionary::new()) }.unwrap();
        std::fs::write(path, d.to_vec()).unwrap();
    }

    /// Real screenshots over a backdrop of our own, so nothing else on the screen is captured.
    /// Things that go along with a message, commands, history and reminders. Never touches the real clipboard.
    fn extrastest(&self, dir: &str) {
        let ui = self.ui();
        let check = |name: &str, ok: bool| println!("{} {name}", if ok { "PASS" } else { "FAIL" });
        let ask = |s: &str| { self.set_text(s); self.send(); self.wait(20.0, || !self.busy()) };
        let last = || self.chat().turns.last().map(|t| t.1.clone()).unwrap_or_default();
        let text = || ui.input.stringValue().to_string();
        let status = || ui.status.stringValue().to_string();
        self.new_chat();
        self.hover(false);
        check("small buttons hide until the mouse is over the box", ui.new.alphaValue() == 0.0 && ui.control.alphaValue() == 0.0 && { self.hover(true); ui.new.alphaValue() == 1.0 && ui.mode.alphaValue() == 1.0 });
        let d = std::path::Path::new(&std::env::var("UPDRAFT_HOME").unwrap()).join("drop");
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("door.lua"), "print('door')").unwrap();
        std::fs::write(d.join("dot.png"), b"\x89PNG").unwrap();
        let p = NSPasteboard::pasteboardWithUniqueName();
        let urls: Vec<Retained<ProtocolObject<dyn NSPasteboardWriting>>> = ["door.lua", "dot.png"].iter().map(|n| ProtocolObject::from_retained(NSURL::fileURLWithPath(&NSString::from_str(d.join(n).to_str().unwrap())))).collect();
        p.writeObjects(&NSArray::from_retained_slice(&urls));
        let f = extras::files(&p);
        p.clearContents();
        check("dropped files are taken", f.len() == 2 && self.take_files(f) && !ui.chip.isHidden() && ui.chip.title().to_string().starts_with("2 things"));
        self.wait(0.4, || false);
        own_windows_png(&[ui.panel.windowNumber(), ui.glow.windowNumber()], &format!("{dir}/look-10-chip.png"));
        ask("pics");
        check("they go with the message, once", last() == "1 pictures, door True" && ui.chip.isHidden() && self.chat().turns[0].1 == "pics\n+ door.lua, dot.png");
        ask("pics");
        check("and not with the next", last() == "0 pictures, door False");
        self.attach_words("some words");
        check("selected text shows on the box", ui.chip.title().to_string().starts_with("Selected text"));
        unsafe { let _: () = msg_send![self, dropClips: None::<&AnyObject>]; }
        check("a click takes it off", ui.chip.isHidden() && self.ivars().clips.borrow().is_empty());
        self.attach_words("teh door");
        ask("/fix");
        check("a command is spelled out for Claude", last().contains("Fix the mistakes in this") && last().contains("teh door"));
        check("up brings back earlier questions", self.recall(true) && text() == "/fix" && self.recall(true) && text() == "pics" && self.recall(false) && text() == "/fix" && self.recall(false) && text().is_empty());
        self.set_text("my own words");
        check("but never over your own words", !self.recall(true) && text() == "my own words");
        self.set_text("/ti");
        self.suggest();
        check("commands show while you type, and Tab finishes them", status().starts_with("/timer") && self.complete() && text() == "/timer ");
        self.set_text("12*45");
        self.suggest();
        check("sums are answered as you type", status() == "= 540");
        self.set_text("hello");
        self.suggest();
        check("and make way again", !status().starts_with('='));
        let n = self.chat().turns.len();
        self.ivars().told.borrow_mut().clear();
        ask("remind me in 2 seconds to stretch");
        check("a plain reminder is set at once", self.chat().turns.len() == n + 2 && last() == "Okay, in 2 seconds: stretch." && timers::all().len() == 1);
        check("it comes back on time, out loud", self.wait(6.0, || last() == "**Reminder:** stretch") && timers::all().is_empty() && self.ivars().told.borrow().iter().any(|s| s.contains("Reminder. stretch.")));
        ask(r#"use team remind {"text":"eat","minutes":60} && use team reminders {}"#);
        let clash = ui.mode.imagePosition() == NSCellImagePosition::ImageOnly;
        check("the mode button is only its picture", clash);
        check("Claude can set reminders", last().contains("**eat** in 1 hour") || last().contains("**eat** in 59 minutes"));
        own_windows_png(&[ui.panel.windowNumber(), ui.glow.windowNumber()], &format!("{dir}/look-10-chat.png"));
        let id = timers::all()[0].id;
        ask(&format!(r#"use team cancel_reminder {{"number":{id}}}"#));
        check("and cancel them", last().contains("Cancelled: eat") && timers::all().is_empty());
        ask("/help");
        check("/help lists the commands and shortcuts", last().contains("`/timer`") && last().contains("ask about selected text") && hotkey::armed(hotkey::PICKED) && hotkey::armed(hotkey::SCREEN));
        self.ivars().told.borrow_mut().clear();
    }

    fn look(&self, dir: &str) {
        let mtm = self.mtm();
        let ui = self.ui();
        let back = unsafe {
            NSWindow::initWithContentRect_styleMask_backing_defer(
                NSWindow::alloc(mtm), rect(200.0, 150.0, 800.0, 640.0), NSWindowStyleMask::Borderless, NSBackingStoreType::Buffered, false)
        };
        unsafe { back.setReleasedWhenClosed(false) };
        back.setBackgroundColor(Some(&NSColor::colorWithSRGBRed_green_blue_alpha(0.55, 0.62, 0.7, 1.0)));
        let v = back.contentView().unwrap();
        for i in 0..14 {
            let t = NSTextField::labelWithString(ns_string!("The quick brown fox jumps over the lazy dog. 0123456789"), mtm);
            t.setFont(Some(&NSFont::boldSystemFontOfSize(26.0)));
            t.setTextColor(Some(&[NSColor::whiteColor(), NSColor::blackColor(), NSColor::systemBlueColor()][i % 3]));
            t.setFrame(rect(10.0, i as f64 * 45.0 + 8.0, 780.0, 34.0));
            v.addSubview(&t);
        }
        back.setLevel(floor());
        back.orderFrontRegardless();
        self.ivars().top_left.set(Some((290.0, 700.0)));
        self.show();
        let shoot = |n: &str| {
            self.wait(0.6, || false);
            let ids = [ui.panel.windowNumber(), ui.glow.windowNumber(), back.windowNumber()];
            println!("{n}: {}", own_windows_png(&ids, &format!("{dir}/{n}.png")));
        };
        let ask = |s: &str| { ui.input.setStringValue(&NSString::from_str(s)); self.send() };
        self.wait(1.5, || false);
        self.set_text("Open my Roblox projec");
        let ed = ui.input.currentEditor().unwrap().downcast::<NSTextView>().ok().unwrap();
        let ids = [ui.panel.windowNumber(), ui.glow.windowNumber(), back.windowNumber()];
        unsafe { ed.insertText_replacementRange(ns_string!("t"), NSRange::new(21, 0)) };
        self.wait(0.03, || false);
        println!("typing {}", own_windows_png(&ids, &format!("{dir}/look-1-typing.png")));
        shoot("look-2-typed");
        ask("slow");
        self.wait(0.2, || false);
        println!("working {}", own_windows_png(&ids, &format!("{dir}/look-3-working.png")));
        self.wait(6.0, || false);
        self.stop();
        ask("control");
        self.wait(5.0, || self.front().is_some());
        shoot("look-4-ask");
        self.stop();
        NSApplication::sharedApplication(mtm).terminate(None);
    }

    /// The real claude command against a stand-in API: checks approvals and tool calls end to end.
    fn realtest(&self) {
        let ui = self.ui();
        let check = |name: &str, ok: bool| println!("{} {name}", if ok { "PASS" } else { "FAIL" });
        let asking = || self.front().is_some();
        for tool in ["Bash", "mcp__mac__wait"] {
            ui.input.setStringValue(&NSString::from_str(&format!("try:{tool}")));
            self.send();
            let ok = self.wait(20.0, || asking() || !self.busy()) && asking();
            check(&format!("real claude asks for {tool}"), ok);
            self.decide(true);
            self.wait(20.0, || !self.busy());
            println!("{:?}", self.chat().turns.last().map(|t| t.1.clone()));
        }
        agents::make("Coder", "writes code", "", "").unwrap();
        // A chat Claude Code no longer has starts again by itself, with what was said before.
        self.open_agent("coder");
        for want in ["ok", "ok, with the earlier chat"] {
            if want != "ok" { self.edit(self.open_id(), |c| { c.session = Some("00000000-0000-4000-8000-000000000000".into()); c.proc_ = None }); }
            ui.input.setStringValue(ns_string!("hello"));
            self.send();
            self.wait(30.0, || !self.busy());
            let l = self.chat().turns.last().map(|t| t.1.clone()).unwrap_or_default();
            check(&format!("real claude answers {l:?}"), l == want);
        }
        self.open_agent("updraft");
        // One of the user's own MCP servers, used in the very next message.
        connect::add("demo", &format!("/usr/bin/python3 '{}/test/mcp-server.py'", std::env::current_dir().unwrap().display())).unwrap();
        self.renew();
        for (tool, asks, want) in [("mcp__demo__echo", true, "heard: hello"), ("mcp__team__remember", false, "Saved"), ("mcp__team__ask", false, "## Coder"), ("mcp__browser__open", true, "Lamp shop"), ("mcp__browser__read", false, "Lamp shop"), ("LONG", false, "## Coder")] {
            if tool == "LONG" && std::env::var_os("UPDRAFT_QUICK").is_some() { break }
            ui.input.setStringValue(&NSString::from_str(&format!("try:{tool}")));
            let t = Instant::now();
            self.send();
            let asked = self.wait(100.0, || self.front().is_some() || !self.busy()) && self.front().is_some();
            if asked { self.decide(true) }
            self.wait(100.0, || !self.busy());
            let l = self.chat().turns.last().map(|t| t.1.clone()).unwrap_or_default();
            let long_enough = tool != "LONG" || t.elapsed().as_secs() >= 70; // or it never really waited
            check(&format!("real claude uses {tool} ({}s), {}", t.elapsed().as_secs(), if asks { "after asking" } else { "without asking" }), asked == asks && l.contains(want) && long_enough);
            if !l.contains(want) { println!("{l:?}") }
        }
        NSApplication::sharedApplication(self.mtm()).terminate(None);
    }

    /// Asks the real Claude something, saying yes to browser questions only, and prints what happens.
    fn livetest(&self, q: &str) {
        for (n, i, j) in [("Researcher", "magnifyingglass", 0), ("Writer", "pencil.line", 2)] { agents::make(n, &agents::templates()[j].job, i, "").unwrap(); }
        self.renew();
        let quiet = || !self.ivars().chats.borrow().iter().any(|c| c.active());
        for q in q.split('|') {
            if let Some(s) = q.strip_prefix("pause:") { self.wait(s.parse().unwrap(), || false); continue }
            if let Some(s) = q.strip_prefix("name:") { self.callme(s.parse().unwrap()); continue }
            if let Some(q) = q.strip_prefix("aloud:") { self.rehearse(q); continue }
            let t = Instant::now();
            self.ui().input.setStringValue(&NSString::from_str(q));
            self.send();
            while !self.wait(100.0, || self.front().is_some() || quiet()) || self.front().is_some() {
                let Some(id) = self.front() else { break };
                let p = self.see(id, |c| (c.pending[0].tool.clone(), c.pending[0].input.to_string())).unwrap();
                println!("asked: {} {}", p.0, p.1);
                self.decide(p.0.starts_with("mcp__browser__") || p.0 == "mcp__team__make_agent");
            }
            println!("\n>>> {q}  ({:.1}s)\n{}", t.elapsed().as_secs_f64(), self.chat().reply_now());
        }
        println!("\nagents: {:?}\nmemory: {:?}", agents::all().iter().map(|a| a.name.clone()).collect::<Vec<_>>(), std::fs::read_to_string(agents::memory_file(None)));
        NSApplication::sharedApplication(self.mtm()).terminate(None);
    }

    /// Hidden, with a sound file for a microphone (UPDRAFT_MIC): it has to wake up, answer and go away by itself.
    fn callme(&self, secs: f64) {
        let i = self.ivars();
        self.hide();
        *i.ears.borrow_mut() = self.open_ears();
        self.attend();
        let (t, mut was) = (Instant::now(), String::new());
        while t.elapsed().as_secs_f64() < secs {
            let now = format!("{:?} | {} | {} | {:?}", i.convo.get(), if self.ui().panel.isVisible() { "shown" } else { "hidden" }, self.ui().status.stringValue(), self.ui().input.stringValue().to_string());
            if now != was { println!("{:5.2}s  {now}", t.elapsed().as_secs_f64()); was = now }
            self.wait(0.01, || false);
        }
        println!("told {:?}\nreply {:?}", i.told.borrow(), self.chat().reply_now());
    }

    /// One turn of a spoken conversation with the real Claude and the real voice, as if the microphone had heard this.
    fn rehearse(&self, q: &str) {
        let i = self.ivars();
        if i.ears.borrow().is_none() { *i.ears.borrow_mut() = self.open_ears(); self.converse() }
        i.told.borrow_mut().clear();
        self.take(Heard::Ready);
        self.take(Heard::Words(q.into()));
        let (t, mut was) = (Instant::now(), String::new());
        self.take(Heard::Last(q.into()));
        println!("\n>>> {q}");
        while t.elapsed().as_secs() < 60 {
            let now = format!("{:?}: {}", i.convo.get(), self.ui().status.stringValue());
            if now != was { println!("{:5.1}s  {now}", t.elapsed().as_secs_f64()); was = now }
            if matches!(i.convo.get(), Convo::Hearing | Convo::Off) { break }
            self.wait(0.02, || false);
        }
        println!("told {:#?}", i.told.borrow());
    }

    /// With the real keyboard, for two seconds. The rest of the test only pretends to have it.
    fn keystest(&self) {
        let ui = self.ui();
        let check = |name: &str, ok: bool| println!("{} {name}", if ok { "PASS" } else { "FAIL" });
        let key = || ui.panel.isKeyWindow();
        check("the box opens with the keyboard", self.wait(1.0, key) && self.ivars().inside.get());
        hotkey::simulate(hotkey::OPEN);
        check("the shortcut hides it and gives the keyboard back", self.wait(1.0, || !key()) && !ui.panel.isVisible());
        hotkey::simulate(hotkey::OPEN);
        check("and brings it back, ready to type", self.wait(1.0, key) && ui.input.currentEditor().is_some());
        for t in [NSEventType::KeyDown, NSEventType::KeyUp] {
            let e = NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(
                t, NSPoint::new(0.0, 0.0), NSEventModifierFlags(0), 0.0, ui.panel.windowNumber(), None, ns_string!("h"), ns_string!("h"), false, 4).unwrap();
            NSApplication::sharedApplication(self.mtm()).sendEvent(&e);
        }
        check("typing lands in the box", ui.input.stringValue().to_string() == "h");
        self.send();
        check("and gets an answer", self.wait(5.0, || !self.busy()) && self.wait(1.0, || ui.panel.frame().size.height == BIG));
        ui.panel.orderOut(None);
        self.present();
        check("leaving collapses it", self.wait(1.0, || ui.panel.frame().size.height == SMALL) && !key());
        NSApplication::sharedApplication(self.mtm()).terminate(None);
    }

    /// Agents, teamwork, background tasks, memory and the browser, with the stand-in claude.
    fn teamtest(&self, dir: &str) {
        let ui = self.ui();
        let check = |name: &str, ok: bool| println!("{} {name}", if ok { "PASS" } else { "FAIL" });
        let ask = |s: &str| { ui.input.setStringValue(&NSString::from_str(s)); self.send() };
        let last = || self.chat().turns.last().map(|t| t.1.clone()).unwrap_or_default();
        let quiet = || !self.ivars().chats.borrow().iter().any(|c| c.active());
        self.hide();
        check("hides", !ui.panel.isVisible() && !ui.glow.isVisible());
        self.show();
        check("and shows again without taking the keyboard", ui.panel.isVisible() && !ui.panel.isKeyWindow());
        let words = || ui.text.string().to_string();
        let title = || ui.status.stringValue().to_string();
        // Asks, waits for the answer, and gives it back.
        let say = |s: &str| { ask(s); self.wait(20.0, || !self.busy()); last() };
        let shot = |n: &str| { own_windows_png(&[ui.panel.windowNumber(), ui.glow.windowNumber()], &format!("{dir}/{n}.png")); };
        self.wait(0.3, || false);

        check("chat makes an agent", say(r#"use team make_agent {"name":"Coder","job":"writes code"}"#).contains("Made Coder") && agents::find("coder").is_some_and(|a| a.folder.is_dir()));
        agents::make("Writer", "writes words", "pencil.line", "").unwrap();
        check("two agents can't share a name", say(r#"use team make_agent {"name":"coder","job":"x"}"#).contains("already an agent"));
        self.renew();
        let p = say("prompt");
        check("knows its team", p.contains("- Coder: writes code") && p.contains("- Writer: writes words") && p.contains("mac tools"));

        ask("@Coder nap");
        check("handing over leaves the box free", !self.busy() && !quiet() && ui.input.stringValue().to_string().is_empty() && !ui.tasks.isHidden());
        check("still answers meanwhile", say("hello").contains("You said"));
        check("background result comes back", self.wait(10.0, &quiet) && self.wait(1.0, || words().contains("Coder finished:")) && words().contains("rested"));
        self.wait(0.6, || false);
        shot("5-finished");
        let r = say("repeat");
        check("claude hears about it next time, once", r.contains("<finished-tasks>") && r.contains("rested") && !say("repeat").contains("finished-tasks"));

        let r = say(r#"use team ask {"jobs":[{"agent":"Coder","message":"nap"},{"agent":"writer","message":"hello"}]}"#);
        check("asks two agents and gets both replies", r.contains("## Coder (task") && r.contains("rested") && r.contains("## Writer (task") && r.contains("You said `hello`"));
        let n: u64 = r.split("## Coder (task ").nth(1).and_then(|s| s.split(')').next()).and_then(|s| s.parse().ok()).unwrap_or(0);
        check("carries on an earlier task", say(&format!(r#"use team ask {{"jobs":[{{"agent":"Coder","message":"hello again","task":{n}}}]}}"#)).contains("session sess-1"));
        check("unknown agents are named", say(r#"use team ask {"jobs":[{"agent":"Bob","message":"x"}]}"#).contains("There are: Updraft, Coder, Writer."));
        check("an asked agent can ask another", say(r#"use team ask {"jobs":[{"agent":"Coder","message":"use team ask {\"jobs\":[{\"agent\":\"Writer\",\"message\":\"nap\"}]}"}]}"#).contains("tool said: ## Writer"));
        let deep = r#"use team ask {"jobs":[{"agent":"Coder","message":"use team ask {\"jobs\":[{\"agent\":\"Writer\",\"message\":\"use team ask {}\"}]}"}]}"#;
        check("but it ends there", say(deep).contains("can't pass this on"));

        say(r#"use team start {"jobs":[{"agent":"Coder","message":"nap"},{"agent":"Coder","message":"nap"},{"agent":"Writer","message":"nap"},{"agent":"Writer","message":"nap"},{"agent":"Coder","message":"nap"}]}"#);
        let most = Cell::new(0);
        let count = || { let n = self.ivars().chats.borrow().iter().filter(|c| c.busy).count(); most.set(most.get().max(n)); quiet() };
        check("a queue, so the Mac isn't swamped", self.wait(15.0, count) && most.get() == team::at_once().min(5));
        check("check lists the work", say(r#"use team check {}"#).matches("finished. Asked for: nap").count() >= 5);

        ask("@Coder control");
        check("an agent's question shows in your chat", self.wait(10.0, || self.front().is_some()) && !ui.bar.isHidden() && ui.question.stringValue().to_string().starts_with("Coder: Run a command") && words().contains("Coder wants to: Run a command\ndf -h ~"));
        self.wait(0.6, || false);
        shot("6-agent-asks");
        self.decide(true);
        check("and yes reaches that agent", self.wait(10.0, &quiet) && words().contains("got allow") && ui.bar.isHidden());

        ask(r#"use team ask {"jobs":[{"agent":"Coder","message":"slow"},{"agent":"Writer","message":"slow"}]}"#);
        self.wait(5.0, || self.ivars().chats.borrow().iter().filter(|c| c.busy).count() == 3);
        self.stop();
        check("stop also stops the helpers", quiet() && last().ends_with("Stopped."));

        say(r#"use team remember {"fact":"Likes orange","everyone":true}"#);
        say(r#"use team tell {"agent":"Coder","message":"start with the door"}"#);
        let before = self.chat().turns.len();
        self.open_agent("coder");
        self.wait(0.3, || false);
        check("each agent has its own chat", self.chat().turns.is_empty() && title() == "Coder");
        shot("7-coder");
        check("notes arrive", say("repeat").contains("From Updraft: start with the door"));
        let p = say("prompt");
        check("knows its job and shared memory", p.contains("You are Coder") && p.contains("writes code") && p.contains("- Likes orange") && p.contains("/Coder,"));
        self.open_agent("updraft");
        check("and the first chat is still there", self.chat().turns.len() == before && title() == "Updraft");
        let kept = agents::load_chat("coder");
        check("chats are kept for next time", kept.0.as_deref() == Some("sess-1") && kept.1.len() == 4);
        self.menu_command("open coder");
        self.new_chat();
        check("a new chat clears it", agents::load_chat("coder").1.is_empty() && self.chat().session.is_none());
        self.open_agent("updraft");
        let m = NSMenu::new(self.mtm());
        self.fill_agents(&m);
        println!("menu: {:?}", m.itemArray().iter().map(|i| i.title().to_string()).collect::<Vec<_>>());
        self.fill_tasks(&m);
        println!("tasks: {:?}", m.itemArray().iter().map(|i| i.title().to_string()).collect::<Vec<_>>());

        // The browser, on two small pages of our own.
        let r = say(r#"use browser open {"url":"http://127.0.0.1:8932/"}"#);
        println!("page: {r:?}");
        let shop = r.clone();
        check("reads a page", r.contains("# Lamp shop") && r.contains("We have 3 lamps.") && r.contains("link \"Orange lamp\"") && !r.contains("HIDDEN"));
        check("private fields are marked", r.matches("(private, for the user to fill in)").count() == 2);
        let item = |r: &str, what: &str| r.lines().find(|l| l.contains(what)).and_then(|l| l.split(['[', ']']).nth(1)).unwrap_or("-1").to_string();
        let (field, pass, card, pick, add, link) = (item(&r, "Search lamps"), item(&r, "\"Password\""), item(&r, "Card number"), item(&r, "menu"), item(&r, "\"Add\""), item(&r, "Orange lamp"));
        check("won't type into them", [pass, card].iter().all(|n| say(&format!(r#"use browser type {{"item":{n},"text":"x"}}"#)).contains("tool failed: That field is private")));
        check("clicks", say(&format!(r#"use browser click {{"item":{add}}}"#)).contains("Added to bag"));
        check("picks from a menu", say(&format!(r#"use browser type {{"item":{pick},"text":"large"}}"#)).contains("= \"Large\""));
        let r = say(&format!(r#"use browser type {{"item":{field},"text":"it's \"big\"","enter":true}}"#));
        println!("form page: {r:?}");
        check("fills in and sends a form", r.contains(r#"it\'s "big""#) && r.contains("['Large']"));
        check("goes back", say(r#"use browser back {}"#).contains("# Lamp shop"));
        check("new-window links open in place", say(&format!(r#"use browser click {{"item":{link}}}"#)).contains("# The orange lamp"));
        check("takes a picture", say(r#"use browser look {}"#) == "tool said: image");
        for u in ["http://127.0.0.1:9/", "http://127.0.0.1:8999/", "http://no-such-place.invalid/"] {
            let r = say(&format!(r#"use browser open {{"url":"{u}"}}"#));
            println!("no page: {r:?}");
            check("says when a page won't open", r.contains("tool failed: The page didn't open"));
        }
        // The same in a window nobody sees.
        let hidden = |then: &str| { ask(&format!(r#"@Writer use browser open {{"url":"127.0.0.1:8932/"}} && {then}"#)); self.wait(20.0, &quiet); last() };
        check("hidden pages still draw", hidden(r#"use browser read {}"#).contains("Frames run"));
        check("and can be looked at", hidden(r#"use browser look {}"#).contains("tool said: image"));
        check("pop-up messages are passed on", hidden(&format!(r#"use browser click {{"item":{}}}"#, item(&shop, "\"Warn\""))).contains("The page showed a message: \"Careful\""));
        let h = hidden(&format!(r#"use browser click {{"item":{}}}"#, item(&shop, "\"Ask\"")));
        check("a hidden page's question gets a no", h.contains("The page asked \"Sure?\" and it got Cancel") && h.contains("Left it"));
        // Closing the window closes the page.
        let w = self.ivars().webs.borrow()[0].1.win.clone();
        w.performClose(None);
        let shut = self.wait(2.0, || self.ivars().webs.borrow().is_empty());
        check("closing the window ends the page", shut && say(r#"use browser read {}"#).contains("No page is open yet"));
        say(r#"use browser open {"url":"http://127.0.0.1:8932/lamp"}"#);
        check("opens only web addresses", say(r#"use browser open {"url":"file:///etc/hosts"}"#).contains("Only web addresses"));
        check("your chat's browser is in view", self.ivars().webs.borrow().iter().any(|w| w.1.in_view()));
        ask(r#"@Writer use browser open {"url":"127.0.0.1:8932/lamp"}"#);
        self.wait(3.0, || self.ivars().webs.borrow().len() == 2);
        let hidden = self.ivars().webs.borrow().iter().filter(|w| w.1.in_view()).count() == 1;
        check("a background agent browses out of sight, then closes it", self.wait(10.0, &quiet) && hidden && words().contains("The orange lamp") && self.ivars().webs.borrow().len() == 1);

        // Real clicks. A test closes the menus again after a moment.
        let click = |x: f64, y: f64| for t in [NSEventType::LeftMouseDown, NSEventType::LeftMouseUp] {
            let e = NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
                t, NSPoint::new(x, y), NSEventModifierFlags(0), 0.0, ui.panel.windowNumber(), None, 0, 1, 1.0).unwrap();
            ui.panel.sendEvent(&e);
        };
        let opens = |f: &dyn Fn()| { let n = || menus::OPENED.load(std::sync::atomic::Ordering::Relaxed); let (b, t) = (n(), Instant::now()); f(); println!("menu open for {:.1}s", t.elapsed().as_secs_f64()); n() > b };
        let top = ui.content.bounds().size.height;
        check("clicking the name opens the agents", opens(&|| click(70.0, top - INPUT - 20.0)));
        check("clicking beside it doesn't", !opens(&|| click(250.0, top - INPUT - 20.0)));
        check("the tasks button opens the tasks", opens(&|| unsafe { ui.tasks.performClick(None) }));

        let went = self.remove_agent("writer").unwrap_or_default();
        check("deleting moves its record to the Trash, not its work", went.contains(".Trash") && agents::find("writer").is_none() && agents::root().join("Writer").is_dir());
        if went.contains(".Trash/writer") { let _ = std::fs::remove_dir_all(&went); } // only what this test put there
        let (a, ..) = self.agent_form(None, "Coder", &agents::templates()[1].job, "");
        a.window().orderFrontRegardless();
        self.wait(0.4, || false);
        println!("form {}", own_windows_png(&[a.window().windowNumber()], &format!("{dir}/8-form.png")));
        println!("browser {}", own_windows_png(&[self.ivars().webs.borrow()[0].1.win.windowNumber()], &format!("{dir}/9-browser.png")));
        self.new_chat();
        check("a new chat closes the browser", self.ivars().webs.borrow().is_empty());
        check("the header goes back to the name", title() == "Updraft");
        check("nothing left running", quiet() && self.ivars().pace.get() == 0.0);
        NSApplication::sharedApplication(self.mtm()).terminate(None);
    }

    /// The glowing shape, captions, drawings, the pointer, and changing its mind halfway.
    fn skytest(&self, dir: &str) {
        let (i, ui, s) = (self.ivars(), self.ui(), self.sky());
        let check = |name: &str, ok: bool| println!("{} {name}", if ok { "PASS" } else { "FAIL" });
        let ask = |q: &str| { self.set_text(q); self.send() };
        let idle = || !self.busy();
        let last = || self.chat().turns.last().map(|t| t.1.clone()).unwrap_or_default();
        let tall = |h: f64| self.wait(2.0, || ui.panel.frame().size.height == h && i.height.get() == h);
        let says = || ui.status.stringValue().to_string();
        let pill = || s.pill_words().unwrap_or_default();
        // A plain window of our own behind it, so nothing of the user's is in the pictures.
        let mtm = self.mtm();
        let back = unsafe { NSWindow::initWithContentRect_styleMask_backing_defer(NSWindow::alloc(mtm), rect(0.0, 0.0, 10.0, 10.0), NSWindowStyleMask::Borderless, NSBackingStoreType::Buffered, false) };
        unsafe { back.setReleasedWhenClosed(false) };
        back.setBackgroundColor(Some(&NSColor::colorWithSRGBRed_green_blue_alpha(0.35, 0.5, 0.68, 1.0)));
        back.setLevel(floor());
        let full = NSScreen::screens(mtm).firstObject().unwrap().frame();
        let shot = |n: &str| {
            self.wait(0.35, || false);
            back.setFrame_display(rect(full.size.width / 2.0 - 480.0, full.size.height - 600.0, 960.0, 600.0), true);
            back.orderWindow_relativeTo(NSWindowOrderingMode::Below, ui.glow.windowNumber());
            let mut ids: Vec<isize> = [&*s.canvas as &NSWindow, &s.cap, &s.orb].iter().filter(|w| w.isVisible()).map(|w| w.windowNumber()).collect();
            ids.extend([ui.panel.windowNumber(), ui.glow.windowNumber(), back.windowNumber()]);
            println!("{n} {}", own_windows_png(&ids, &format!("{dir}/{n}.png")));
            back.orderOut(None);
        };
        let leave = || { ui.panel.orderOut(None); self.present() };
        let top = NSScreen::mainScreen(mtm).unwrap().visibleFrame();

        i.airy.set(true);
        self.show();
        check("opens as one row", tall(INPUT));
        let f = ui.panel.frame();
        check("at the top, in the middle", (f.origin.x + W / 2.0 - top.origin.x - top.size.width / 2.0).abs() < 1.0 && (f.origin.y + INPUT - top.origin.y - top.size.height + 8.0).abs() < 1.0);
        shot("sky-1-bar");
        self.hover(true);
        check("the mouse brings its buttons", tall(SMALL));
        shot("sky-2-hover");
        self.hover(false);
        check("and they go again", tall(INPUT));

        ask("nap");
        check("the disc becomes a stop button while it works", !ui.orb_square.isHidden() && ui.orb_bars.iter().all(|b| b.isHidden()) && tall(SMALL));
        shot("sky-3-working");
        self.wait(10.0, idle);
        check("a short answer shows on the screen, not in the chat", s.cap.isVisible() && *s.caption.borrow() == "rested" && ui.orb_square.isHidden() && tall(INPUT));
        shot("sky-4-caption");
        self.cap_click(NSPoint::new(100.0, 10.0));
        check("a click on it opens the chat", !s.cap.isVisible() && tall(BIG));
        self.fold();
        ask("hello");
        self.wait(10.0, idle);
        check("a long answer opens the chat by itself", tall(BIG) && !s.cap.isVisible());

        leave();
        check("elsewhere, only the glowing shape is left", self.wait(1.0, || s.veiled.get()) && s.orb.isVisible() && ui.panel.alphaValue() == 0.0 && ui.panel.ignoresMouseEvents() && s.pill_words().is_none());
        let o = s.orb.frame();
        check("in the same place", (o.origin.x + o.size.width / 2.0 - f.origin.x - W / 2.0).abs() < 1.0 && (o.origin.y + o.size.height - f.origin.y - f.size.height).abs() < 1.0);
        shot("sky-5-shape");
        ask("nap");
        self.wait(0.3, || false);
        check("its pill says what it is doing", pill() == "Thinking…");
        shot("sky-6-pill");
        self.wait(10.0, idle);
        check("the answer comes out under it", s.cap.isVisible() && *s.caption.borrow() == "rested" && s.cap.frame().origin.y < s.orb.frame().origin.y + 40.0);
        check("the pill says it is done", pill() == "Updraft is done");
        shot("sky-7-answer");
        self.cap_click(NSPoint::new(8.0, s.cap.frame().size.height - 8.0));
        check("its X takes it away", !s.cap.isVisible() && s.veiled.get());
        ask("slow");
        self.wait(1.0, || says() == "Writing…");
        self.orb_near(0, true);
        let w = s.orb.frame().size.width;
        self.orb_down(NSPoint::new(0.0, 0.0));
        self.orb_up(NSPoint::new(w / 2.0 + (w - 52.0) / 2.0 - 14.0, 20.0));
        check("the pill's button stops it", idle() && says() == "Stopped" && s.veiled.get());
        // Moving it.
        self.orb_down(NSPoint::new(500.0, 500.0));
        self.orb_drag(NSPoint::new(900.0, 480.0));
        self.orb_up(NSPoint::new(5.0, 5.0));
        let moved = s.orb.frame();
        check("it can be moved, and stays there", (moved.origin.x + moved.size.width / 2.0 - full.size.width / 2.0 - 400.0).abs() < 2.0 && s.veiled.get());
        let [x, y, w, h] = self.footprint();
        self.orb_dodge(&[(x + w / 2.0, y + h / 2.0)]);
        let [x2, y2, w2, h2] = self.footprint();
        let (cx, cy) = (x + w / 2.0, y + h / 2.0);
        check("it gets out of the way of a click", !(cx >= x2 && cx <= x2 + w2 && cy >= y2 && cy <= y2 + h2) && *mac::BOX.lock().unwrap() == Some([x2, y2, w2, h2]));
        s.dodge.set(None);
        self.sync();
        self.orb_down(NSPoint::new(0.0, 0.0));
        self.orb_up(NSPoint::new(s.orb.frame().size.width / 2.0, 80.0));
        check("a click on it opens the bar", !s.veiled.get() && !s.orb.isVisible() && i.inside.get() && !ui.panel.ignoresMouseEvents() && self.wait(1.0, || ui.panel.alphaValue() == 1.0));

        // Drawing on the screen. Positions are in the picture Claude sees.
        let (mx, my) = (640, 230);
        ask(&format!(r#"use mac show {{"marks":[{{"shape":"circle","x":{mx},"y":{my},"text":"Click here"}},{{"shape":"box","x":{},"y":{},"x2":{},"y2":{},"color":"green","text":"Your files"}},{{"shape":"arrow","x":{},"y":{},"x2":{},"y2":{},"color":"blue","text":"Then this"}},{{"shape":"pointer","x":{},"y":{},"color":"red"}},{{"shape":"note","x":{},"y":{},"text":"Step 1 of 2, and a longer note that has to go over two lines","color":"yellow"}}]}}"#,
            mx - 250, my - 40, mx - 130, my + 30, mx + 120, my + 90, mx + 200, my + 10, mx - 40, my + 90, mx - 240, my + 60));
        self.wait(10.0, idle);
        check("draws on the screen", self.wait(1.0, || s.shown.get() == 5) && s.canvas.isVisible() && s.canvas.ignoresMouseEvents() && last().contains("It's on the screen"));
        self.uncaption();
        shot("sky-8-marks");
        ask(r#"use mac show {"clear":true}"#);
        self.wait(10.0, idle);
        check("and clears it", self.wait(1.0, || s.shown.get() == 0) && !s.canvas.isVisible());
        ask(r#"use mac show {"marks":[{"shape":"star","x":1,"y":2}]}"#);
        self.wait(10.0, idle);
        check("says when it can't draw something", last().contains("There is no shape called star"));
        ask(r##"use mac caption_look {"background":"green","text":"#000000"}"##);
        self.wait(10.0, idle);
        ask("nap");
        self.wait(10.0, idle);
        check("captions change colour when asked", *s.look.borrow() == ("green".to_string(), "#000000".to_string()));
        shot("sky-9-green");
        ask(r#"use mac do {"steps":[{"action":"wait","seconds":0},{"action":"sing"}]}"#);
        self.wait(10.0, idle);
        check("steps stop at the first that can't be done", last().contains("Step 2: there is no action called sing"));

        // Its own pointer.
        self.sky_pump();
        sky::tell(sky::Cmd::Go { x: full.size.width / 2.0 + 60.0, y: 300.0, secs: 0.1 });
        self.sky_pump();
        check("its own pointer goes where it will click", s.at.get() == Some((full.size.width / 2.0 + 60.0, 300.0)) && s.canvas.isVisible());
        sky::tell(sky::Cmd::Press);
        self.wait(0.2, || false);
        self.sky_pump();
        shot("sky-10-pointer");
        self.pointer_away();
        check("and leaves when it is done", self.wait(2.0, || !s.canvas.isVisible()));

        // Changing its mind.
        ask("control");
        check("a question brings the box back", self.wait(10.0, || self.front().is_some()) && tall(BIG) && !ui.bar.isHidden());
        ask("actually do something else");
        check("a new instruction goes at once", self.wait(5.0, || idle() && last().contains("actually do something else")) && self.front().is_none() && ui.bar.isHidden());
        check("in the same chat", self.chat().session.as_deref() == Some("sess-1") && self.chat().turns.iter().rev().take(4).filter(|t| t.0 == Who::Me).count() == 2);
        i.told.borrow_mut().clear();
        self.converse();
        self.take(Heard::Ready);
        self.take(Heard::Last("control".into()));
        self.wait(10.0, || self.front().is_some());
        self.called(true);
        self.take(Heard::Last("no, the other one".into()));
        check("the same by voice", self.wait(5.0, || idle() && last().contains("no, the other one")) && i.convo.get() == Convo::Thinking && i.told.borrow().iter().any(|t| t.starts_with("say") && t.contains("the other one")));
        self.end_convo();
        ask("control");
        self.wait(10.0, || self.front().is_some());
        ask("wait what");
        self.stop();
        check("stopping while it changes course stops both", idle() && !self.wait(1.0, || self.busy()) && self.chat().steer.is_none());

        // Esc twice.
        leave();
        ask("slow");
        self.wait(2.0, || says() == "Writing…");
        self.esc();
        check("one Esc does nothing", !idle());
        self.wait(1.2, || false);
        self.esc();
        check("nor does a second one much later", !idle());
        self.esc();
        check("two quick ones stop it", idle() && says() == "Stopped" && !s.cap.isVisible());

        self.show();
        ask("slow");
        self.wait(2.0, || says() == "Writing…");
        self.hide();
        check("hiding it while it works leaves the shape", s.orb.isVisible() && !idle());
        self.halt();
        self.hide();
        check("hiding it when idle leaves nothing", !s.orb.isVisible() && !ui.panel.isVisible() && !s.cap.isVisible() && !s.canvas.isVisible());
        self.show();
        check("and it comes back as the bar", self.wait(1.0, || ui.panel.alphaValue() == 1.0) && ui.glow.isVisible());
        self.set_pace(2);
        self.set_shape(1);
        check("speed and colour are kept", sky::pace().0 == "Fast" && NSUserDefaults::standardUserDefaults().integerForKey(ns_string!("pace")) == 2 && s.color_now() == 1);
        sky::set_wishes("Always say please.");
        self.renew();
        ask("prompt");
        self.wait(10.0, idle);
        check("your own instructions reach Claude", last().contains("in their own words:\nAlways say please."));
        self.set_pace(1);
        self.set_shape(0);
        NSApplication::sharedApplication(mtm).terminate(None);
    }

    fn selftest(&self, dir: &str) {
        // Windows that sit behind others would otherwise get less time from macOS.
        std::mem::forget(NSProcessInfo::processInfo().beginActivityWithOptions_reason(NSActivityOptions::UserInitiated, ns_string!("test")));
        if dir.starts_with("keys:") { return self.keystest() }
        if dir == "real" { return self.realtest() }
        if let Some(d) = dir.strip_prefix("look:") { return self.look(d) }
        if let Some(q) = dir.strip_prefix("live:") { return self.livetest(q) }
        if let Some(d) = dir.strip_prefix("team:") { return self.teamtest(d) }
        if let Some(d) = dir.strip_prefix("sky:") { return self.skytest(d) }
        let ui = self.ui();
        let check = |name: &str, ok: bool| println!("{} {name}", if ok { "PASS" } else { "FAIL" });
        let ask = |s: &str| { ui.input.setStringValue(&NSString::from_str(s)); self.send() };
        let idle = || !self.busy();
        let last = || self.chat().turns.last().map(|t| t.1.clone()).unwrap_or_default();
        self.wait(0.3, || false);
        check("shows with the cursor in the field", ui.panel.isVisible() && ui.input.currentEditor().is_some());
        self.snap(&format!("{dir}/1-empty.png"));
        // Someone may have clicked another app; the shortcut hides the box only when it has the keyboard.
        println!("had focus: {}", ui.panel.isKeyWindow());
        self.show();
        self.wait(1.0, || ui.panel.isKeyWindow());
        hotkey::simulate(hotkey::OPEN);
        check("shortcut event hides", !ui.panel.isVisible());
        let t = std::time::Instant::now();
        hotkey::simulate(hotkey::OPEN);
        println!("open took {:.2} ms", t.elapsed().as_secs_f64() * 1e3);
        check("shortcut event shows", ui.panel.isVisible());
        // The grey words in the empty box.
        let words = || ui.hint.1.stringValue().to_string();
        let blur = || ui.hint.0.contentFilters().count();
        let shot = |n: &str| own_windows_png(&[ui.panel.windowNumber(), ui.glow.windowNumber()], &format!("{dir}/{n}.png"));
        shot("hint-0");
        check("the empty box changes its words by itself", words() == "Ask Updraft anything" && self.wait(5.0, || words() != "Ask Updraft anything"));
        let mut most: f64 = 0.0;
        for n in 1..=4 { most = most.max(blur() as f64); self.wait(0.06, || false); shot(&format!("hint-{n}")); }
        check("they roll over with a blur", most == 1.0);
        let at_rest = || blur() == 0 && ui.gone.0.isHidden() && ui.hint.0.alphaValue() == 1.0 && ui.hint.0.frame().origin.y == ui.input.frame().origin.y - HOP;
        check("and settle sharp and in place", self.wait(2.0, at_rest));
        shot("hint-5");
        let now = words();
        self.set_text(&now);
        self.wait(0.3, || false);
        shot("ink-typed");
        self.set_text("");
        self.wait(0.3, || false);
        shot("ink-words");
        self.set_text("h");
        let typed = ui.hint.0.isHidden() && { self.next_hint(); words() == now };
        self.set_text("");
        check("they make way for typing and come back", typed && !ui.hint.0.isHidden());
        let ed = ui.input.currentEditor().unwrap().downcast::<NSTextView>().ok().unwrap();
        let none = NSRange::new(NSNotFound as usize, 0);
        unsafe { let _: () = msg_send![&*ed, setMarkedText: ns_string!("´"), selectedRange: NSRange::new(1, 0), replacementRange: none]; }
        check("half a letter counts as typing", ui.hint.0.isHidden());
        unsafe { let _: () = msg_send![&*ed, setMarkedText: ns_string!(""), selectedRange: NSRange::new(0, 0), replacementRange: none]; }
        check("and taking it back shows the words again", !ui.hint.0.isHidden());
        // One whole round of waiting and changing, against the same time hidden (at the end).
        extern "C" { fn clock() -> u64; }
        let cpu = |secs: f64| { let t = unsafe { clock() }; self.wait(secs, || false); (unsafe { clock() } - t) as f64 / 1e4 / secs };
        let shown = cpu(HINT_EVERY);
        agents::make("Coder", "writes code", "", "").unwrap();
        let all = self.hints();
        let fits = all.iter().all(|h| { ui.gone.1.setStringValue(&NSString::from_str(h)); ui.gone.1.cell().is_some_and(|c| c.cellSize().width <= ui.input.frame().size.width) });
        check("every message fits, and agents get one too", fits && all.len() == HINTS.len() + 3 && all.last().unwrap() == "@Coder fix the bug in my script");
        ask("hello");
        check("streams", self.wait(20.0, || !last().is_empty() && !idle()));
        check("finishes", self.wait(20.0, idle));
        self.wait(0.6, || false);
        println!("reply: {:?}", last());
        self.snap(&format!("{dir}/2-reply.png"));
        ask("again");
        self.wait(20.0, idle);
        println!("follow-up: {:?}", last());
        self.wait(2.0, || ui.panel.frame().size.height == BIG); // still growing to fit the answer
        let o = ui.panel.frame().origin;
        self.drag_start(NSPoint::new(o.x + 10.0, o.y + 10.0));
        self.drag_to(NSPoint::new(o.x + 60.0, o.y + 10.0));
        check("dragging blurs", self.wait(0.1, || ui.content.contentFilters().count() == 1));
        self.drag_to(NSPoint::new(130.0, 210.0));
        self.drag_end();
        check("blur clears when still", self.wait(3.0, || ui.content.contentFilters().count() == 0 && self.ivars().fx.borrow().is_none()));
        self.set_text("hell");
        let ed = ui.input.currentEditor().unwrap().downcast::<NSTextView>().ok().unwrap();
        unsafe { ed.insertText_replacementRange(ns_string!("o"), NSRange::new(4, 0)) };
        let g = i_ghosts(self);
        check("only the typed letter blurs", g == vec![("o".to_string(), 4)] && ui.input.contentFilters().count() == 0);
        check("the letter sharpens and is left alone", self.wait(1.0, || i_ghosts(self).is_empty()) && ui.input.stringValue().to_string() == "hello");
        self.set_text("");
        let f = ui.panel.frame();
        check("glow follows", ui.glow.isVisible() && ui.glow.frame().origin.x == f.origin.x - GLOW);
        check("empty strip drags, text field doesn't", self.can_drag_from(NSPoint::new(200.0, f.size.height - 6.0))
            && !self.can_drag_from(NSPoint::new(60.0, f.size.height - 26.0)));
        self.wait(0.2, || false);
        self.hide();
        self.show();
        let f = ui.panel.frame();
        check("remembers its spot", (f.origin.x, f.origin.y) == (120.0, 200.0));
        ask("slow");
        self.wait(5.0, || !last().is_empty());
        self.stop();
        check("stop works", idle() && last().ends_with("Stopped."));
        ask("after stop");
        self.wait(20.0, idle);
        println!("after stop: {:?}", last());
        let asking = || self.front().is_some();
        for (yes, word) in [(true, "allow"), (false, "deny")] {
            ask("control");
            check("asks before running", self.wait(10.0, asking) && !ui.bar.isHidden());
            if yes { self.snap(&format!("{dir}/4-ask.png")) }
            self.wait(0.3, || false);
            check("waits for an answer", asking() && !idle());
            self.decide(yes);
            self.wait(10.0, idle);
            check(word, last().contains(&format!("got {word}")) && ui.bar.isHidden() && !ui.text.string().to_string().contains("df -h"));
        }
        // Two screen actions in a row: one yes must not cover the second, unless "for this reply" was chosen.
        ask("screen");
        self.wait(10.0, asking);
        self.decide(true);
        check("one yes covers one action", self.wait(10.0, asking) && { self.wait(0.5, || false); asking() } && !self.chat().ok_all);
        self.decide(false);
        self.wait(10.0, idle);
        ask("screen");
        self.wait(10.0, asking);
        self.edit(self.open_id(), |c| c.ok_all = true);
        self.decide(true);
        check("yes for this reply covers the rest", self.wait(10.0, idle));
        ask("screen");
        check("the next reply asks again", self.wait(10.0, asking));
        self.stop();
        ask("control");
        self.wait(10.0, asking);
        self.stop();
        check("stop drops the question", idle() && !asking() && ui.bar.isHidden());
        self.ivars().just_do.set(true);
        ask("control");
        check("just does it: no question, no command shown", self.wait(10.0, idle) && last() == "got allow" && !ui.text.string().to_string().contains("df -h"));
        self.ivars().just_do.set(false);
        check("stays visible to screen sharing", ui.panel.sharingType() != NSWindowSharingType::None && ui.glow.sharingType() != NSWindowSharingType::None);
        // Voice typing, with the speech helper played by hand: the words land in the box and wait for you.
        self.set_text("note:");
        *self.ivars().typed_before.borrow_mut() = "note:".into();
        self.ivars().talking.set(Talk::Starting);
        self.take(Heard::Ready);
        check("mic shows it is listening", self.ivars().talking.get() == Talk::On && !ui.wave.isHidden());
        self.take(Heard::Words("buy mil".into()));
        self.take(Heard::Last("Buy milk.".into()));
        check("mic types what you said without sending", ui.input.stringValue().to_string() == "note: Buy milk." && idle() && ui.wave.isHidden());
        self.set_text("");
        // A whole spoken exchange, with the speech helper played by hand.
        let told = || self.ivars().told.borrow().last().cloned().unwrap_or_default();
        let all = || self.ivars().told.borrow().join(" | ");
        let convo = || self.ivars().convo.get();
        let says = || ui.status.stringValue().to_string();
        let press_orb = || unsafe { self.ivars().told.borrow_mut().clear(); ui.orb.performClick(None) };
        let both = [ui.panel.windowNumber(), ui.glow.windowNumber(), self.sky().orb.windowNumber()];
        press_orb();
        check("talk button starts listening", convo() == Convo::Hearing && all() == "wake af_heart | start");
        self.take(Heard::Ready);
        self.take(Heard::Words("hello there".into()));
        self.take(Heard::Level(0.8));
        self.wait(0.1, || false);
        println!("talking {}", own_windows_png(&both, &format!("{dir}/look-5-listening.png")));
        self.wait(0.4, || false);
        check("a short pause is not the end", told() == "start");
        check("a long pause ends your turn", self.wait(2.0, || told() == "stop"));
        self.take(Heard::Last("Hello there.".into()));
        check("sends what you said", convo() == Convo::Thinking && !idle());
        check("speaks the reply sentence by sentence, without code", self.wait(10.0, || told() == "end") && {
            let a = all();
            println!("told {a}");
            a.contains("| say af_heart Hi! | say af_heart You said Hello there.") && a.contains("aloud") && a.contains("First point") && a.contains("That's it.") && !a.contains("let x")
        });
        check("without showing how it was asked", !ui.text.string().to_string().contains("spoken conversation"));
        self.take(Heard::Speaker("wait".into()));
        check("says when the voice is still loading", says() == "Getting the voice ready…");
        self.take(Heard::Speaker("voicebox".into()));
        self.take(Heard::Level(0.9));
        self.wait(0.1, || false);
        check("shows when it speaks", convo() == Convo::Speaking && says() == "Speaking…");
        own_windows_png(&both, &format!("{dir}/look-6-speaking.png"));
        self.take(Heard::Speaker("quiet".into()));
        self.take(Heard::Speaker("voicebox".into()));
        unsafe { ui.mic.performClick(None) };
        check("the mic button mutes in a conversation, without ending it", convo() == Convo::Speaking && self.ivars().muted.get() && told() == "mute on");
        hotkey::simulate(hotkey::MUTE);
        check("and its shortcut switches it back on", !self.ivars().muted.get() && told() == "mute off" && hotkey::armed(hotkey::MUTE));
        self.take(Heard::Cut);
        check("talking over it cuts it off and listens", convo() == Convo::Hearing && says() == "Listening…" && told() == "hush");
        self.take(Heard::Words("no wait".into()));
        check("and takes down what you say", ui.input.stringValue().to_string() == "no wait");
        self.take(Heard::Last("No wait, hello again.".into()));
        check("which is sent as usual", convo() == Convo::Thinking && all().contains("mind") && self.wait(10.0, || told() == "end") && all().contains("hello again"));
        self.take(Heard::Speaker("quiet".into()));
        self.take(Heard::Spoken);
        check("then listens again", convo() == Convo::Hearing && told() == "start");
        self.take(Heard::Ready);
        self.take(Heard::Last(String::new()));
        check("a noise keeps it listening", convo() == Convo::Hearing && idle() && told() == "start");
        self.take(Heard::Ready);
        self.show();
        ui.panel.orderOut(None);
        self.present();
        check("goes on while you're in another app", self.wait(2.0, || ui.panel.frame().size.height == SMALL) && convo() == Convo::Hearing && says() == "Listening…");
        own_windows_png(&both, &format!("{dir}/look-7-away.png"));
        self.show();
        self.wait(2.0, || ui.panel.frame().size.height == BIG);
        ask("slow");
        self.wait(5.0, || told().starts_with("say"));
        self.take(Heard::Speaker("voicebox".into()));
        self.talk();
        check("the mic button cuts in", convo() == Convo::Hearing && idle() && all().contains("| hush | start"));
        self.take(Heard::Ready);
        ask("control");
        check("asks for your okay out loud", self.wait(10.0, || told().contains("I need your okay")) && says() == "Waiting for you");
        self.stop();
        check("stopping ends the conversation", convo() == Convo::Off && idle() && all().contains("| hush | bye"));
        press_orb();
        ask("signedout");
        check("says when it didn't work", self.wait(10.0, idle) && all().contains("Sorry, that didn't work"));
        self.take(Heard::Spoken);
        self.take(Heard::Ready);
        self.mute(true);
        self.ivars().ready_at.set(Instant::now().checked_sub(std::time::Duration::from_secs_f64(SILENCE + 1.0)));
        self.wait(0.3, || false);
        check("being muted isn't silence", convo() == Convo::Hearing && says() == "Muted");
        own_windows_png(&both, &format!("{dir}/look-7-muted.png"));
        self.mute(false);
        check("unmuting starts the wait again", !self.wait(0.3, || convo() == Convo::Off) && says() == "Listening…");
        self.ivars().ready_at.set(Instant::now().checked_sub(std::time::Duration::from_secs_f64(SILENCE + 1.0)));
        check("a minute of silence ends it", self.wait(1.0, || convo() == Convo::Off) && says() == "Stopped listening");
        press_orb();
        press_orb();
        check("the talk button ends it too", convo() == Convo::Off && self.ivars().talking.get() == Talk::Off && all() == "hush | bye | cancel");
        // Being called by name, with half a message typed and the box hidden.
        self.set_text("half a thought");
        self.hide();
        self.ivars().told.borrow_mut().clear();
        self.take(Heard::Called);
        check("its name brings it up without the keyboard", ui.panel.isVisible() && !ui.panel.isKeyWindow() && !self.ivars().inside.get());
        check("and it is already listening", convo() == Convo::Hearing && says() == "Listening…" && all() == "wake af_heart");
        self.take(Heard::Words("hello".into()));
        check("without mixing in what was typed", ui.input.stringValue().to_string() == "hello");
        self.take(Heard::Last("Hello.".into()));
        check("answers aloud", self.wait(10.0, || told() == "end") && all().contains("You said Hello."));
        self.take(Heard::Spoken);
        self.take(Heard::Ready);
        self.ivars().ready_at.set(Instant::now().checked_sub(std::time::Duration::from_secs_f64(NAMED + 1.0)));
        check("ten quiet seconds end it, and an answer with code stays to be read", self.wait(1.0, || convo() == Convo::Off) && ui.panel.isVisible() && ui.input.stringValue().to_string() == "half a thought");
        self.set_text("");
        self.hide();
        self.take(Heard::Called);
        self.take(Heard::Last("Slow.".into()));
        self.wait(5.0, || told().starts_with("say"));
        self.take(Heard::Called);
        check("its name cuts off the talking, not the work", convo() == Convo::Hearing && !idle() && told() == "hush");
        self.take(Heard::Last("and hello".into()));
        check("what you add waits its turn", convo() == Convo::Thinking && !idle() && ui.input.stringValue().to_string() == "and hello");
        self.wait(20.0, idle);
        check("without reading out the answer it was cut off in", { let a = all(); !a.rsplit("hush").next().unwrap().contains("say ") });
        self.take(Heard::Spoken);
        check("and then goes", self.wait(10.0, || idle() && last().contains("and hello")));
        self.take(Heard::Spoken);
        self.take(Heard::Ready);
        self.ivars().tuck.set(true);
        self.take(Heard::Last("Okay, thanks, that's all.".into()));
        check("saying that's all ends it", convo() == Convo::Off && !ui.panel.isVisible());
        self.gone(1);
        self.take(Heard::Called);
        check("deaf while the Mac is locked", convo() == Convo::Off && !ui.panel.isVisible() && all().ends_with("unwatch | cancel"));
        self.gone(0);
        self.set_naming(false);
        check("can be switched off", told() == "unwatch" && !self.hints().iter().any(|h| h == CALL_IT));
        self.set_naming(true);
        self.show();
        // Typing while it works.
        ask("slow");
        self.wait(5.0, || !last().is_empty());
        ask("one more thing");
        check("a message sent while it works waits in the box", !idle() && ui.input.stringValue().to_string() == "one more thing" && says() == "Goes when this is done");
        check("and goes by itself", self.wait(40.0, || idle() && last().contains("one more thing")) && ui.input.stringValue().length() == 0);
        ask("slow");
        mac::HELD.store(1, std::sync::atomic::Ordering::Relaxed);
        check("shows that it waits while you type", self.wait(2.0, || says() == "Paused while you type"));
        own_windows_png(&both, &format!("{dir}/look-8-paused.png"));
        mac::HELD.store(0, std::sync::atomic::Ordering::Relaxed);
        check("and goes on after", self.wait(2.0, || says() != "Paused while you type"));
        self.stop();
        // A skill from a pasted link.
        ask("https://github.com/me/kit");
        check("a pasted GitHub link installs the skill", self.wait(20.0, idle) && last().contains("Installed a skill from me/kit") && last().contains("door-maker"));
        self.wait(0.5, || false);
        own_windows_png(&both, &format!("{dir}/look-9-skill.png"));
        ask("prompt");
        check("and it can be used at once", self.wait(10.0, idle) && last().contains("- door-maker: Makes doors"));
        ask("use team skill {\"name\":\"door-maker\"}");
        check("opening it needs no okay", self.wait(10.0, idle) && last().contains("Doors are red"));
        ask("/door-maker a big one");
        check("its name with a slash calls it", self.wait(10.0, idle) && last().contains("Use the skill door-maker. a big one"));
        ask("https://github.com/me/missing");
        check("says when there is no such repository", self.wait(20.0, idle) && last().contains("can't find me/missing"));
        self.pick_voice(7);
        check("picking a voice lets you hear it", told() == "try bf_emma");
        self.pick_voice(0);
        {
            let v = self.studio();
            let knob = |n: isize| v.viewWithTag(n + 0).and_then(|s| s.downcast::<NSSlider>().ok());
            self.ivars().told.borrow_mut().clear();
            let pitch = v.subviews().iter().filter_map(|s| s.downcast::<NSSlider>().ok()).next().unwrap();
            pitch.setDoubleValue(-3.0);
            unsafe { pitch.sendAction_to(pitch.action(), pitch.target().as_deref()) };
            check("a slider changes the voice and plays it", all() == "tune -3.00 1.00 0.00 0.00 | try af_heart" && studio::load()[0] == -3.0);
            let m = NSMenu::new(self.mtm());
            self.fill_agents(&m);
            let lines: Vec<String> = m.itemArray().iter().map(|i| i.title().to_string()).collect();
            check("its name's menu ends with voice, restart and quit", lines.ends_with(&["Change the voice…".into(), "Restart Updraft".into(), "Quit Updraft".into()]));
            check("all four sliders are there", (1..4).all(|n| knob(n).is_some()));
            let a = self.alert("Voice", "Move a slider and let go to hear it. Your changes are saved as you go.", "Done", Some("Back to normal"));
            a.setAccessoryView(Some(&v));
            a.layout();
            a.window().orderBack(None);
            self.wait(0.4, || false);
            own_windows_png(&[a.window().windowNumber()], &format!("{dir}/look-9-voice.png"));
            a.window().orderOut(None);
            self.retune(studio::PLAIN);
            check("mute belongs to other apps when nobody is talking", !hotkey::armed(hotkey::MUTE) && !self.ivars().muted.get());
            {
                let a = self.settings_alert();
                let label = |n: usize| self.ivars().settings.borrow().as_ref().unwrap().keys[n].title().to_string();
                let note = || self.ivars().settings.borrow().as_ref().unwrap().note.stringValue().to_string();
                check("the settings show the shortcuts", label(0) == "⌃⇧ U" && label(1) == "Not set" && label(2) == "⌃⇧ M");
                a.window().orderBack(None);
                self.wait(0.4, || false);
                own_windows_png(&[a.window().windowNumber()], &format!("{dir}/look-9-settings.png"));
                a.window().orderOut(None);
                let k = |c: u32, m: u32, s: &str| self.pressed(hotkey::Key::new(c, m, s));
                check("keys do nothing until a shortcut is clicked", !k(17, hotkey::CTRL, "t"));
                self.record(1);
                check("clicking one waits for keys", label(1) == "Press keys…" && !hotkey::armed(0));
                check("it turns down letters, copy, and one in use", k(17, 0, "t") && note().contains("Add") && k(8, hotkey::CMD, "c") && note().contains("already uses")
                    && k(32, hotkey::CTRL | hotkey::SHIFT, "u") && note().contains("Open or hide") && label(1) == "Press keys…");
                check("and takes a new one", k(17, hotkey::CTRL | hotkey::OPT, "t") && label(1) == "⌃⌥ T" && hotkey::armed(0) && hotkey::armed(1));
                hotkey::simulate(hotkey::TALK);
                check("which works", convo() == Convo::Hearing);
                hotkey::simulate(hotkey::TALK);
                check("and works again to stop", convo() == Convo::Off);
                self.record(1);
                check("esc keeps it", k(53, 0, "") && label(1) == "⌃⌥ T");
                self.record(1);
                check("delete switches it off", k(51, 0, "") && label(1) == "Not set" && !hotkey::armed(1) && settings::key(1).is_none());
                self.record(0);
                check("but never the one that opens the box", k(51, 0, "") && note().contains("can't") && k(97, 0, "") && label(0) == "F6");
                self.record(0);
                k(32, hotkey::CTRL | hotkey::SHIFT, "u");
                check("and back", label(0) == "⌃⇧ U" && hotkey::armed(0));
                self.set_option(settings::SHRINK, false);
                self.set_option(settings::ATTITUDE, true);
                check("options are kept", self.ivars().stay.get() && self.ivars().attitude.get());
                self.set_option(settings::SHRINK, true);
                self.set_option(settings::ATTITUDE, false);
                self.ivars().settings.borrow_mut().take();
                self.ivars().told.borrow_mut().clear();
            }
            self.retune(studio::PLAIN);
            check("back to normal", studio::load() == studio::PLAIN && told() == "try af_heart");
        }
        self.extrastest(dir);
        let brain = || self.setup_model();
        let light = brain() == "claude-haiku-5-5";
        self.pick_brain(2);
        check("it thinks with Haiku 5.5 unless told otherwise", light && brain() == "opus" && { self.pick_brain(0); brain() == "claude-haiku-5-5" });
        ask("signedout");
        self.wait(20.0, idle);
        check("offers sign-in", !ui.signin.isHidden());
        self.wait(1.0, || false);
        let v = ui.text.visibleRect();
        check("scrolled to the newest message", v.origin.y + v.size.height >= ui.text.frame().size.height - 12.0); // 10 is the bottom margin
        self.snap(&format!("{dir}/3-signedout.png"));
        // Collapsing, by hand and by leaving.
        let tall = |h: f64| { // settled, not just nearly there
            let ok = self.wait(2.0, || ui.panel.frame().size.height == h && self.ivars().height.get() == h);
            let i = self.ivars();
            if !ok { println!("wanted {h}: is {} going to {}, inside {} aside {} folded {} key {} busy {} modal {}", i.height.get(), i.goal.get(), i.inside.get(), i.aside.get(), i.folded.get(), ui.panel.isKeyWindow(), self.busy(), NSApplication::sharedApplication(self.mtm()).modalWindow().is_some()) }
            ok
        };
        let title = || ui.status.stringValue().to_string();
        let press = |x: f64, y: f64| for t in [NSEventType::LeftMouseDown, NSEventType::LeftMouseUp] {
            let e = NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
                t, NSPoint::new(x, y), NSEventModifierFlags(0), 0.0, ui.panel.windowNumber(), None, 0, 1, 1.0).unwrap();
            ui.panel.sendEvent(&e);
        };
        let leave = || { ui.panel.orderOut(None); self.present() }; // gives the keyboard away, like a click in another app
        let at = || ui.text.visibleRect().origin.y;
        self.show();
        tall(BIG);
        ui.text.scrollPoint(NSPoint::new(0.0, 40.0));
        let y = at();
        println!("reading at {y}");
        unsafe { ui.fold.performClick(None) };
        check("the button collapses the chat", tall(SMALL) && ui.scroll.isHidden() && !ui.fold.isHidden());
        own_windows_png(&[ui.panel.windowNumber(), ui.glow.windowNumber()], &format!("{dir}/11-collapsed.png"));
        unsafe { ui.fold.performClick(None) };
        let ok = tall(BIG);
        check("and opens it where you were", ok && at() == y);
        own_windows_png(&[ui.panel.windowNumber(), ui.glow.windowNumber()], &format!("{dir}/12-open.png"));
        leave();
        check("leaving collapses it", tall(SMALL) && ui.panel.isVisible());
        self.show();
        let ok = tall(BIG);
        check("coming back opens it where you were", ok && at() == y);
        self.step_aside(&Value::Null);
        self.wait(0.4, || false);
        check("an agent using the Mac doesn't collapse it", ui.panel.frame().size.height == BIG);
        self.show();
        ask("hello");
        leave();
        self.wait(20.0, idle);
        self.wait(0.6, || false);
        check("a reply while away stays collapsed and says so", ui.panel.frame().size.height == SMALL && title() == "Updraft is done");
        press(70.0, HEAD - 20.0);
        let v = || { let v = ui.text.visibleRect(); v.origin.y + v.size.height >= ui.text.frame().size.height - 12.0 };
        check("a click opens it at the new reply", tall(BIG) && title() == "Updraft" && v());
        ask("control");
        leave();
        self.wait(10.0, asking);
        self.wait(0.6, || false);
        check("a question while away waits in the header", asking() && ui.bar.isHidden() && title() == "Waiting for you");
        self.show();
        check("and shows when you come back", tall(BIG) && !ui.bar.isHidden());
        self.decide(true);
        self.wait(10.0, idle);
        self.new_chat();
        self.hover(false);
        self.wait(1.0, || ui.panel.frame().size.height == INPUT);
        check("new chat shrinks to the bar alone", ui.panel.frame().size.height == INPUT && ui.signin.isHidden());
        self.hide();
        let now = words();
        let hidden = cpu(HINT_EVERY + 0.5);
        println!("the changing words use {:.2}% of one core ({shown:.2}% shown, {hidden:.2}% hidden)", shown - hidden);
        check("a hidden box rests", words() == now && self.ivars().fx.borrow().is_none());
        NSApplication::sharedApplication(self.mtm()).terminate(None);
    }
}

fn i_ghosts(a: &App) -> Vec<(String, usize)> {
    a.ivars().ghosts.borrow().iter().map(|g| (g.view.stringValue().to_string(), g.at.location)).collect()
}

/// Test only: a picture of this app's own windows, which macOS allows without screen recording.
fn own_windows_png(ids: &[isize], path: &str) -> bool {
    use std::ffi::{c_char, c_void};
    extern "C" {
        fn dlsym(h: *mut c_void, n: *const c_char) -> *mut c_void;
        fn CFArrayCreate(a: *const c_void, v: *const *const c_void, n: isize, cb: *const c_void) -> *const c_void;
    }
    unsafe {
        let f = dlsym(-2isize as *mut c_void, c"CGWindowListCreateImageFromArray".as_ptr());
        if f.is_null() { return false }
        let f: extern "C" fn(NSRect, *const c_void, u32) -> *mut c_void = std::mem::transmute(f);
        let v: Vec<*const c_void> = ids.iter().map(|i| *i as *const c_void).collect();
        let list = CFArrayCreate(std::ptr::null(), v.as_ptr(), v.len() as isize, std::ptr::null());
        let inf = f64::INFINITY;
        let img = f(rect(inf, inf, 0.0, 0.0), list, 0);
        if img.is_null() { return false }
        let img = &*(img as *const objc2_core_graphics::CGImage);
        let rep = NSBitmapImageRep::initWithCGImage(NSBitmapImageRep::alloc(), img);
        let d = rep.representationUsingType_properties(NSBitmapImageFileType::PNG, &NSDictionary::new());
        d.is_some_and(|d| std::fs::write(path, d.to_vec()).is_ok())
    }
}

/// Which self-test this is, if it is one.
fn test() -> Option<&'static str> {
    static T: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    T.get_or_init(|| std::env::var("UPDRAFT_SELFTEST").ok()).as_deref()
}
/// Tests stay under the windows of whoever is using the Mac, leave them the keyboard and make no sound. Only "keys:" takes the real keyboard.
fn hands_off() -> bool { test().is_some_and(|t| !t.starts_with("keys:")) }
fn pretends() -> bool { hands_off() && test().is_some_and(|t| t != "real" && !t.starts_with("team:") && !t.starts_with("live:")) }
/// The box floats over other apps; in a test it stays under them.
fn floor() -> isize { if hands_off() { NSNormalWindowLevel - 1 } else { NSFloatingWindowLevel } }

fn trace(s: &str) {
    if test().is_some() { println!("TRACE {s}") }
}

/// Heights of the talk button's bars at rest.
const ORB: [f64; 5] = [5.0, 12.0, 18.0, 10.0, 5.0];

/// How long the rim shines after the box opens, in seconds.
const SWEEP: f64 = 1.6;

fn reduce_motion() -> bool {
    NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion()
}

fn motion_blur(v: &NSView, radius: f64, angle: f64) {
    unsafe {
        let list = if radius > 0.25 {
            let c = objc2::runtime::AnyClass::get(c"CIFilter").unwrap();
            let f: Option<Retained<AnyObject>> = msg_send![c, filterWithName: ns_string!("CIMotionBlur")];
            let Some(f) = f else { return };
            let _: () = msg_send![&f, setDefaults];
            let _: () = msg_send![&f, setValue: &*NSNumber::new_f64(radius), forKey: ns_string!("inputRadius")];
            let _: () = msg_send![&f, setValue: &*NSNumber::new_f64(angle), forKey: ns_string!("inputAngle")];
            NSArray::from_retained_slice(&[f])
        } else {
            NSArray::new()
        };
        let _: () = msg_send![v, setContentFilters: &*list];
    }
}

fn class_nsobject() -> &'static objc2::runtime::AnyClass {
    <NSObject as objc2::ClassType>::class()
}

fn main() {
    let mtm = MainThreadMarker::new().unwrap();
    let mut args = std::env::args().skip(1);
    match args.next().as_deref() {
        Some("--icon") => std::process::exit(!logo::write_icon(&args.next().unwrap_or_default()) as i32),
        Some("--act") => return mac::act_once(),
        Some("--login") => {
            let r = match args.next().as_deref() { Some("on") => login::set(true), Some("off") => login::set(false), _ => Ok(()) };
            return println!("{}opens at login: {}", r.err().map(|e| e + ", ").unwrap_or_default(), login::on());
        }
        _ => {}
    }
    if let Some(p) = std::env::var("UPDRAFT_SELFTEST").ok().as_deref().and_then(|t| t.strip_prefix("clicks:")) { return mac::clicktest(p) }
    let (tx, rx) = channel();
    let this = App::alloc(mtm).set_ivars(Ivars {
        ui: OnceCell::new(),
        sky: OnceCell::new(),
        airy: Cell::new(false),
        over: Cell::new(false),
        last_esc: Cell::new(None),
        chats: RefCell::new(Vec::new()),
        open: Cell::new(0),
        count: Cell::new(0),
        tx,
        rx,
        batches: RefCell::new(Vec::new()),
        webs: RefCell::new(Vec::new()),
        pace: Cell::new(0.0),
        awake: RefCell::new(None),
        dragged: Cell::new(false),
        folded: Cell::new(false),
        inside: Cell::new(false),
        aside: Cell::new(false),
        pretend: Cell::new(false),
        pressed: Cell::new(None),
        reading: Cell::new(0.0),
        unseen: Cell::new(false),
        follow: Cell::new(true),
        timer: RefCell::new(None),
        top_left: Cell::new(None),
        control: Cell::new(true),
        just_do: Cell::new(false),
        brain: Cell::new(0),
        ears: RefCell::new(None),
        talking: Cell::new(Talk::Off),
        convo: Cell::new(Convo::Off),
        heard_at: Cell::new(None),
        ready_at: Cell::new(None),
        said: Cell::new((usize::MAX, 0)),
        naming: Cell::new(false),
        away: Cell::new(0),
        named: Cell::new(false),
        tuck: Cell::new(false),
        shh: Cell::new(false),
        queued: Cell::new(false),
        held: Cell::new(false),
        put_by: RefCell::new(String::new()),
        speaker: Cell::new(0),
        lit: Cell::new(0.0),
        clips: RefCell::new(Vec::new()),
        pics: RefCell::new(Vec::new()),
        past: RefCell::new(Vec::new()),
        back: Cell::new(0),
        muted: Cell::new(false),
        stay: Cell::new(false),
        attitude: Cell::new(false),
        recording: Cell::new(None),
        settings: RefCell::new(None),
        tuned: Cell::new(studio::PLAIN),
        told: RefCell::new(Vec::new()),
        typed_before: RefCell::new(String::new()),
        level: Cell::new(0.0),
        ghosts: RefCell::new(Vec::new()),
        hint: Cell::new(0),
        roll: Cell::new(1.0),
        text_before: RefCell::new(String::new()),
        height: Cell::new(SMALL),
        goal: Cell::new(SMALL),
        rise: Cell::new(1.0),
        clock: Cell::new(0.0),
        grab: Cell::new(None),
        last_move: Cell::new(None),
        speed: Cell::new((0.0, 0.0)),
        fx: RefCell::new(None),
        tick: Cell::new(None),
    });
    let this: Retained<App> = unsafe { msg_send![super(this), init] };
    APP.with(|a| { let _ = a.set(this.clone()); });
    NSUserDefaults::standardUserDefaults().setInteger_forKey(-1, ns_string!("AppleAccentColor")); // graphite, in Updraft only
    let nsapp = NSApplication::sharedApplication(mtm);
    nsapp.setAppearance(NSAppearance::appearanceNamed(unsafe { NSAppearanceNameDarkAqua }).as_deref());
    nsapp.setActivationPolicy(NSApplicationActivationPolicy::Accessory);
    nsapp.setDelegate(Some(ProtocolObject::from_ref(&*this)));
    nsapp.run();
}

//! Talks to the `claude` command: one warm process per chat, JSON lines both ways.
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};

#[derive(Debug, PartialEq)]
pub enum Ev {
    Session(String),
    Block,
    Text(String),
    Searching,
    /// Claude wants to use a tool and is waiting for the user.
    Ask { id: String, tool: String, input: Value },
    Cancelled(String),
    /// A team or browser tool, for the app itself to carry out.
    Call { req: String, server: String, msg: Value },
    Done { error: bool, text: String },
    /// Skills were installed; what to tell the user.
    Installed(String),
    Exit(String),
}

pub fn parse(line: &str) -> Option<Ev> {
    let v: Value = serde_json::from_str(line).ok()?;
    match v["type"].as_str()? {
        "system" if v["subtype"] == "init" => Some(Ev::Session(v["session_id"].as_str()?.into())),
        "stream_event" => {
            let e = &v["event"];
            match e["type"].as_str()? {
                "content_block_start" => match e["content_block"]["type"].as_str()? {
                    "text" => Some(Ev::Block),
                    "server_tool_use" => Some(Ev::Searching),
                    "tool_use" if e["content_block"]["name"] == "WebSearch" => Some(Ev::Searching),
                    _ => None,
                },
                "content_block_delta" if e["delta"]["type"] == "text_delta" => {
                    Some(Ev::Text(e["delta"]["text"].as_str()?.into()))
                }
                _ => None,
            }
        }
        "control_request" if v["request"]["subtype"] == "can_use_tool" => Some(Ev::Ask {
            id: v["request_id"].as_str()?.into(),
            tool: v["request"]["tool_name"].as_str()?.into(),
            input: v["request"]["input"].clone(),
        }),
        "control_cancel_request" => Some(Ev::Cancelled(v["request_id"].as_str()?.into())),
        "result" => Some(Ev::Done {
            error: v["is_error"].as_bool().unwrap_or(false),
            // Some errors come in a list of their own.
            text: v["result"].as_str().filter(|s| !s.is_empty()).map_or_else(|| v["errors"].as_array().into_iter().flatten().filter_map(Value::as_str).collect::<Vec<_>>().join("\n"), Into::into),
        }),
        _ => None,
    }
}

pub fn is_auth_error(s: &str) -> bool {
    let s = s.to_lowercase();
    ["not logged in", "/login", "authentication_error", "oauth token", "invalid api key"]
        .iter()
        .any(|k| s.contains(k))
}

pub fn home() -> PathBuf {
    PathBuf::from(std::env::var_os("HOME").unwrap_or_default())
}

pub fn binary() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("UPDRAFT_CLAUDE") {
        return Some(p.into());
    }
    [home().join(".local/bin/claude"), "/opt/homebrew/bin/claude".into(), "/usr/local/bin/claude".into()]
        .into_iter()
        .find(|p: &PathBuf| p.exists())
}

pub fn data_dir() -> PathBuf {
    let d = match std::env::var_os("UPDRAFT_HOME") { Some(h) => PathBuf::from(h).join("data"), None => home().join("Library/Application Support/Updraft") };
    let _ = std::fs::create_dir_all(&d);
    d
}

/// Everything a claude process is started with.
pub struct Launch {
    pub resume: Option<String>,
    pub model: String,
    pub system: String,
    pub cwd: PathBuf,
    /// Claude Code's own tools.
    pub tools: &'static str,
    /// Tool servers inside this app, with what each offers.
    pub servers: Vec<(&'static str, Value)>,
    /// Tools that never need asking about.
    pub free: Vec<String>,
    /// The user's own MCP servers.
    pub extra: Option<PathBuf>,
}

/// Plain words as the answer to a tool call.
pub fn words(s: &str) -> Value { json!([{"type":"text","text":s}]) }

type Pipe = Arc<Mutex<ChildStdin>>;

fn write(p: &Pipe, v: &Value) -> std::io::Result<()> {
    let mut s = p.lock().unwrap();
    writeln!(s, "{v}")?;
    s.flush()
}

fn reply(p: &Pipe, id: &str, r: Value) {
    let _ = write(p, &json!({"type":"control_response","response":{"subtype":"success","request_id":id,"response":r}}));
}

/// Can answer a tool call from any thread.
pub struct Replier(Pipe);

impl Replier {
    pub fn answer(&self, req: &str, msg: &Value, said: Result<Value, String>) {
        let r = match said { Ok(c) => json!({"content": c}), Err(e) => json!({"content": words(&e), "isError": true}) };
        reply(&self.0, req, json!({"mcp_response": {"jsonrpc":"2.0","id":msg.get("id").cloned().unwrap_or(json!(0)),"result":r}}));
    }
}

/// Ends a process without making the box wait for it.
pub fn release(c: Claude) { std::thread::spawn(move || drop(c)); }

pub struct Claude {
    child: Child,
    pipe: Pipe,
    stop: Flag,
}

/// Tells the Mac tools to stop. Changing course swaps in a new one, so what was running stays stopped.
type Flag = Arc<Mutex<Arc<AtomicBool>>>;

impl Claude {
    /// Events are tagged with `gen`, so output of a stopped process can be ignored.
    pub fn start(l: Launch, gen: u64, tx: Sender<(u64, Ev)>) -> Result<Claude, String> {
        let bin = binary().ok_or("I can't find the claude command on this Mac.")?;
        let mut c = Command::new(bin);
        c.args(["-p", "--input-format", "stream-json", "--output-format", "stream-json"])
            .args(["--include-partial-messages", "--verbose", "--strict-mcp-config"])
            // Ignore Claude Code's own settings, so its allow rules, hooks and mods never apply here.
            .args(["--setting-sources", "", "--permission-mode", "manual", "--permission-prompt-tool", "stdio"])
            .args(["--allowedTools", &format!("WebSearch,{}", l.free.join(",")), "--model", &l.model, "--effort", "low"])
            .args(["--tools", l.tools, "--system-prompt", &l.system]);
        let own: serde_json::Map<String, Value> = l.servers.iter().map(|(n, _)| (n.to_string(), json!({"type":"sdk","name":n}))).collect();
        c.arg("--mcp-config").arg(json!({"mcpServers": own}).to_string());
        if let Some(f) = &l.extra { c.arg(f); }
        if let Some(id) = &l.resume {
            c.args(["--resume", id]);
        }
        // Start from a clean environment so keys or settings from another Claude session don't leak in.
        c.env_clear().env("PATH", "/usr/bin:/bin:/usr/sbin:/sbin:/opt/homebrew/bin:/usr/local/bin");
        // Waiting for other agents or for a "yes" can take a long time.
        c.env("MCP_TOOL_TIMEOUT", "86400000");
        for k in ["HOME", "USER", "LOGNAME", "TMPDIR", "LANG", "SHELL"] {
            if let Some(v) = std::env::var_os(k) {
                c.env(k, v);
            }
        }
        let mut child = c
            .current_dir(&l.cwd)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("Couldn't start claude: {e}"))?;
        let pipe = Arc::new(Mutex::new(child.stdin.take().unwrap()));
        let stop: Flag = Arc::new(Mutex::new(Arc::new(AtomicBool::new(false))));
        let out = child.stdout.take().unwrap();
        let mut err = child.stderr.take().unwrap();
        let errs = std::thread::spawn(move || {
            let mut b = Vec::new();
            let _ = err.read_to_end(&mut b);
            String::from_utf8_lossy(&b).trim().to_string()
        });
        let (p, st, servers) = (pipe.clone(), stop.clone(), l.servers);
        std::thread::spawn(move || {
            for line in BufReader::new(out).lines().map_while(Result::ok) {
                if line.contains("mcp_message") {
                    // A Mac tool, already approved. Runs on its own thread so Stop still gets through.
                    if let Ok(v) = serde_json::from_str::<Value>(&line) {
                        if v["type"] == "control_request" && v["request"]["subtype"] == "mcp_message" {
                            let server = v["request"]["server_name"].as_str().unwrap_or("mac").to_string();
                            let m = &v["request"]["message"];
                            let req = v["request_id"].as_str().unwrap_or("").to_string();
                            if m["method"] != "tools/call" {
                                let none = json!([]);
                                let tools = servers.iter().find(|s| s.0 == server).map_or(&none, |s| &s.1);
                                reply(&p, &req, json!({"mcp_response": crate::mac::hello(m, &server, tools)}));
                                continue;
                            }
                            if server != "mac" {
                                if tx.send((gen, Ev::Call { req, server, msg: m.clone() })).is_err() { return }
                                continue;
                            }
                            let (p, st) = (p.clone(), st.lock().unwrap().clone());
                            std::thread::spawn(move || {
                                let r = crate::mac::answer(&v["request"]["message"], &st);
                                reply(&p, &req, json!({"mcp_response": r}));
                            });
                            continue;
                        }
                    }
                }
                if let Some(ev) = parse(&line) {
                    if tx.send((gen, ev)).is_err() {
                        return;
                    }
                }
            }
            let _ = tx.send((gen, Ev::Exit(errs.join().unwrap_or_default())));
        });
        write(&pipe, &json!({"type":"control_request","request_id":"init","request":{"subtype":"initialize","hooks":null}}))
            .map_err(|e| format!("Couldn't start claude: {e}"))?;
        Ok(Claude { child, pipe, stop })
    }

    pub fn replier(&self) -> Replier { Replier(self.pipe.clone()) }

    pub fn alive(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    /// `pics`: kind and base64 data.
    pub fn send(&mut self, text: &str, pics: &[(String, String)]) -> std::io::Result<()> {
        let mut parts = vec![json!({"type":"text","text":text})];
        parts.extend(pics.iter().map(|(kind, data)| json!({"type":"image","source":{"type":"base64","media_type":kind,"data":data}})));
        let m = json!({"type":"user","message":{"role":"user","content":parts}});
        write(&self.pipe, &m)
    }

    pub fn allow(&self, id: &str, input: &Value) {
        let yes = json!({"behavior":"allow","updatedInput":input});
        // A command that brings up or drives another app waits while the user types.
        let grabs = input["command"].as_str().is_some_and(|c| ["osascript", "open ", "cliclick"].iter().any(|k| c.contains(k)));
        if grabs && crate::mac::typing() {
            let (p, st, id) = (self.pipe.clone(), self.stop.lock().unwrap().clone(), id.to_string());
            std::thread::spawn(move || { crate::mac::hold(&st); reply(&p, &id, yes) });
            return;
        }
        reply(&self.pipe, id, yes);
    }

    /// Ends what it is doing now, but not the chat: it answers with a result, and then takes the next message.
    pub fn interrupt(&self) {
        std::mem::replace(&mut *self.stop.lock().unwrap(), Arc::new(AtomicBool::new(false))).store(true, Relaxed);
        let _ = write(&self.pipe, &json!({"type":"control_request","request_id":"interrupt","request":{"subtype":"interrupt"}}));
    }

    pub fn deny(&self, id: &str) {
        reply(&self.pipe, id, json!({"behavior":"deny","message":"The user said no to this. Don't try another way; ask what they'd like instead."}));
    }
}

impl Drop for Claude {
    /// Ask politely first, so claude can end any command it is running, then make sure.
    fn drop(&mut self) {
        self.stop.lock().unwrap().store(true, Relaxed);
        let pid = self.child.id();
        let _ = Command::new("/bin/kill").arg(pid.to_string()).status();
        for _ in 0..15 {
            if !self.alive() { return }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let _ = Command::new("/bin/sh").args(["-c", &format!("sleep 2; kill -9 {pid} 2>/dev/null")]).spawn();
    }
}

/// A few words for the header while a step runs.
pub fn doing(tool: &str) -> &'static str {
    if tool.starts_with("mcp__browser__") { return "Browsing…" }
    match tool.trim_start_matches("mcp__mac__") {
        "do" => "Using your Mac…", "show" => "Showing you…",
        "screenshot" => "Looking…", "click" | "drag" => "Clicking…", "scroll" => "Scrolling…",
        "type_text" | "press_key" => "Typing…", "open_app" => "Opening an app…",
        "Read" | "Glob" | "Grep" => "Reading…", "Write" | "Edit" => "Writing a file…",
        _ => "Working…",
    }
}

/// What the user sees before deciding: the exact input, with nothing hidden.
pub fn describe(tool: &str, input: &Value) -> (String, String) {
    let g = |k: &str| input[k].as_str().unwrap_or("").to_string();
    let raw = || serde_json::to_string_pretty(input).unwrap_or_default();
    // Something from one of the user's own connections.
    if let Some((server, name)) = tool.strip_prefix("mcp__").and_then(|t| t.split_once("__")).filter(|t| !["mac", "team", "browser"].contains(&t.0)) {
        return (format!("Use {name} from {server}"), visible(&raw()));
    }
    let (title, body) = match tool {
        "Bash" => {
            let mut rest = input.clone();
            if let Some(o) = rest.as_object_mut() {
                for k in ["command", "description", "timeout"] { o.remove(k); }
            }
            let extra = if rest.as_object().is_some_and(|o| !o.is_empty()) { format!("\n{rest}") } else { String::new() };
            ("Run a command", g("command") + &extra)
        }
        "Read" => ("Read a file", g("file_path")),
        "Write" => ("Write a file", format!("{}\n\n{}", g("file_path"), g("content"))),
        "Edit" => ("Change a file", format!("{}\n\nReplace:\n{}\n\nWith:\n{}{}", g("file_path"), g("old_string"), g("new_string"),
            if input["replace_all"] == true { "\n\n(everywhere in the file)" } else { "" })),
        "mcp__mac__do" => ("Do this on your Mac", input["steps"].as_array().into_iter().flatten().enumerate().map(|(n, s)| {
            let name = s["action"].as_str().unwrap_or("");
            let (t, b) = describe(&format!("mcp__mac__{}", if name == "do" { "?" } else { name }), s);
            format!("{}. {t}: {b}", n + 1)
        }).collect::<Vec<_>>().join("\n")),
        "mcp__mac__show" => ("Draw on your screen", raw()),
        "mcp__mac__screenshot" => ("Look at your screen", "Takes a picture of your main screen and sends it to Claude.".into()),
        "mcp__mac__click" => ("Click", format!("{} click at {}, {}{}", if input["button"] == "right" { "Right" } else { "Left" }, input["x"], input["y"],
            input["count"].as_i64().filter(|n| *n > 1).map(|n| format!(", {n} times")).unwrap_or_default())),
        "mcp__mac__drag" => ("Drag", format!("From {}, {} to {}, {}", input["x"], input["y"], input["x2"], input["y2"])),
        "mcp__mac__scroll" => ("Scroll", format!("{} lines at {}, {}", input["lines"], input["x"], input["y"])),
        "mcp__mac__type_text" => ("Type", g("text")),
        "mcp__mac__press_key" => ("Press", g("keys")),
        "mcp__mac__open_app" => ("Open an app", g("name")),
        "mcp__mac__wait" => ("Wait", format!("{} seconds", input["seconds"])),
        "mcp__browser__open" => ("Open a web page", g("url")),
        "mcp__browser__click" => ("Click in the browser", format!("Item {}", input["item"])),
        "mcp__browser__type" => ("Type in the browser", format!("Item {}\n\n{}{}", input["item"], g("text"), if input["enter"] == true { "\n\n(then press Return)" } else { "" })),
        "mcp__team__post" => return (format!("Post to {}", g("to")), visible(&g("text"))),
        "mcp__team__make_agent" => ("Make a new agent", format!("{}\n\n{}", g("name"), g("job"))),
        _ => (tool, raw()),
    };
    (title.into(), visible(&body))
}

/// Shows characters that could disguise the text.
fn visible(body: &str) -> String {
    body.chars().map(|c| match c {
        '\n' | '\t' => c.to_string(),
        c if c.is_control() || matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{2069}' | '\u{feff}') => format!("\\u{{{:x}}}", c as u32),
        c => c.to_string(),
    }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parses_stream() {
        assert_eq!(
            parse(r#"{"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"hé"}}}"#),
            Some(Ev::Text("hé".into()))
        );
        assert_eq!(parse(r#"{"type":"system","subtype":"init","session_id":"x"}"#), Some(Ev::Session("x".into())));
        assert_eq!(
            parse(r#"{"type":"result","is_error":true,"result":"Not logged in"}"#),
            Some(Ev::Done { error: true, text: "Not logged in".into() })
        );
        assert_eq!(
            parse(r#"{"type":"result","is_error":true,"errors":["No conversation found with session ID: x"]}"#),
            Some(Ev::Done { error: true, text: "No conversation found with session ID: x".into() })
        );
        assert_eq!(parse("garbage"), None);
        assert_eq!(parse(r#"{"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"thinking_delta","thinking":"x"}}}"#), None);
    }
    #[test]
    fn asks_and_shows_everything() {
        let l = r#"{"type":"control_request","request_id":"r1","request":{"subtype":"can_use_tool","tool_name":"Bash","input":{"command":"ls\u202e; rm x","run_in_background":true}}}"#;
        let Some(Ev::Ask { id, tool, input }) = parse(l) else { panic!() };
        assert_eq!((id.as_str(), tool.as_str()), ("r1", "Bash"));
        let (_, d) = describe(&tool, &input);
        assert!(d.contains("\\u{202e}; rm x") && d.contains("run_in_background"), "{d}");
    }
    #[test]
    fn shows_every_step() {
        let (t, b) = describe("mcp__mac__do", &json!({"steps":[{"action":"open_app","name":"Notes"},{"action":"type_text","text":"hi"}]}));
        assert_eq!((t.as_str(), b.as_str()), ("Do this on your Mac", "1. Open an app: Notes\n2. Type: hi"));
    }
    #[test]
    fn spots_signed_out() {
        assert!(is_auth_error("Not logged in · Please run /login"));
        assert!(!is_auth_error("Overloaded"));
    }
}

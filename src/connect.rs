//! Connections to other things: MCP servers, and Discord or Slack channels to post to.
use crate::agents::{put, read_json};
use crate::claude::{data_dir, home};
use serde_json::{json, Map, Value};
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};

// ---- MCP servers ----
pub struct Server { pub key: String, pub name: String, pub config: Value, pub on: bool }

fn settings() -> PathBuf { data_dir().join("connections.json") }
pub fn own_file() -> PathBuf { data_dir().join("mcp.json") }

fn change(f: impl FnOnce(&mut Map<String, Value>)) -> Result<(), String> {
    let mut m = read_json(&settings()).as_object().cloned().unwrap_or_default();
    f(&mut m);
    put(&settings(), &Value::Object(m).to_string())
}

/// Servers already set up in the Claude app or Claude Code, and ones added here. Nothing is used until it is switched on.
pub fn servers() -> Vec<Server> {
    let on: Vec<String> = serde_json::from_value(read_json(&settings())["on"].clone()).unwrap_or_default();
    let mut out: Vec<Server> = Vec::new();
    let mut from = |tag: &str, f: PathBuf| {
        for (n, c) in read_json(&f)["mcpServers"].as_object().into_iter().flatten() {
            let name: String = n.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' { c } else { '_' }).collect();
            if ["mac", "team", "browser"].contains(&name.as_str()) || out.iter().any(|s| s.name == name) || !(c["command"].is_string() || c["url"].is_string()) { continue }
            let key = format!("{tag}:{n}");
            out.push(Server { on: on.contains(&key), key, name, config: c.clone() });
        }
    };
    from("mine", own_file());
    from("app", home().join("Library/Application Support/Claude/claude_desktop_config.json"));
    from("code", home().join(".claude.json"));
    out
}

pub fn switch(key: &str) -> Result<bool, String> {
    let mut now = false;
    change(|m| {
        let mut on: Vec<String> = m.get("on").and_then(|v| serde_json::from_value(v.clone()).ok()).unwrap_or_default();
        now = !on.iter().any(|k| k == key);
        if now { on.push(key.into()) } else { on.retain(|k| k != key) }
        m.insert("on".into(), json!(on));
    })?;
    Ok(now)
}

/// `what` is a web address, or the command that starts the server.
pub fn add(name: &str, what: &str) -> Result<(), String> {
    let (name, what) = (name.trim(), what.trim());
    if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || "-_".contains(c)) { return Err("Use only letters, numbers, - and _ in the name.".into()) }
    if what.is_empty() { return Err("Add the server's address or command.".into()) }
    if servers().iter().any(|s| s.name.eq_ignore_ascii_case(name)) || ["mac", "team", "browser"].contains(&name) { return Err(format!("{name} is already on the list.")) }
    let c = if what.starts_with("https://") || what.starts_with("http://") {
        json!({"type": if what.trim_end_matches('/').ends_with("/sse") { "sse" } else { "http" }, "url": what})
    } else { json!({"command": "/bin/zsh", "args": ["-c", what]}) };
    let mut all = read_json(&own_file());
    if !all.is_object() { all = json!({}) }
    if !all["mcpServers"].is_object() { all["mcpServers"] = json!({}) }
    all["mcpServers"][name] = c;
    put(&own_file(), &serde_json::to_string_pretty(&all).unwrap())?;
    switch(&format!("mine:{name}")).map(|_| ())
}

/// The switched-on servers in one file for claude. It can hold keys, so only this user can read it.
pub fn run_file() -> Option<(PathBuf, Vec<String>)> {
    let on: Vec<Server> = servers().into_iter().filter(|s| s.on).collect();
    let p = data_dir().join("mcp-in-use.json");
    if on.is_empty() { let _ = std::fs::remove_file(&p); return None }
    let names = on.iter().map(|s| s.name.clone()).collect();
    let all: Map<String, Value> = on.into_iter().map(|s| (s.name, s.config)).collect();
    // Swapped in whole, since another agent may be reading it right now.
    let t = p.with_extension("new");
    let _ = std::fs::remove_file(&t);
    let mut f = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&t).ok()?;
    f.write_all(json!({"mcpServers": all}).to_string().as_bytes()).ok()?;
    std::fs::rename(&t, &p).ok()?;
    Some((p, names))
}

// ---- Discord and Slack ----
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Place { Discord, Slack }

impl Place {
    pub const ALL: [Place; 2] = [Place::Discord, Place::Slack];
    pub fn name(self) -> &'static str { match self { Place::Discord => "Discord", Place::Slack => "Slack" } }
    pub fn from(s: &str) -> Option<Place> { Place::ALL.into_iter().find(|p| p.name().eq_ignore_ascii_case(s.trim())) }
    /// Only the real services' webhook addresses, so nothing can be sent anywhere else.
    pub fn valid(self, url: &str) -> bool {
        let start: &[&str] = match self {
            Place::Discord => &["https://discord.com/api/webhooks/", "https://discordapp.com/api/webhooks/", "https://ptb.discord.com/api/webhooks/", "https://canary.discord.com/api/webhooks/"],
            Place::Slack => &["https://hooks.slack.com/services/"],
        };
        start.iter().any(|s| url.strip_prefix(s).is_some_and(|r| r.len() > 10 && r.chars().all(|c| c.is_ascii_alphanumeric() || "/-_".contains(c))))
    }
    fn item(self) -> String { format!("Updraft {}", self.name()) }
    pub fn on(self) -> bool { read_json(&settings())[self.name()] == true }
}

/// The address is a secret, so it lives in the Keychain. It goes in on stdin, where other programs can't see it.
fn security(cmd: &str) -> Option<String> {
    let mut c = Command::new("/usr/bin/security").arg("-i").stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok()?;
    c.stdin.take()?.write_all(format!("{cmd}\n").as_bytes()).ok()?;
    let o = c.wait_with_output().ok()?;
    o.status.success().then(|| String::from_utf8_lossy(&o.stdout).trim().to_string())
}

fn saved(p: Place) -> Option<String> { security(&format!("find-generic-password -w -a webhook -s \"{}\"", p.item())).filter(|u| p.valid(u)) }

pub fn set_place(p: Place, url: Option<&str>) -> Result<(), String> {
    match url {
        Some(u) => {
            let u = u.trim();
            if !p.valid(u) { return Err(format!("That isn't a {} webhook address.", p.name())) }
            security(&format!("add-generic-password -U -a webhook -s \"{}\" -w \"{u}\"", p.item()));
            if saved(p).as_deref() != Some(u) { return Err("The Keychain didn't save it.".into()) }
        }
        None => { security(&format!("delete-generic-password -a webhook -s \"{}\"", p.item())); }
    }
    change(|m| { m.insert(p.name().into(), json!(url.is_some())); })
}

fn quoted(s: &str) -> String { s.replace('\\', "\\\\").replace('"', "\\\"").replace('\n', "\\n").replace('\r', "") }

fn deliver(url: &str, body: &Value) -> Result<(), String> {
    let mut c = Command::new("/usr/bin/curl").args(["-sS", "-m", "20", "-w", "\n%{http_code}", "-K", "-"])
        .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(|e| e.to_string())?;
    let conf = format!("url = \"{}\"\nheader = \"Content-Type: application/json\"\ndata-binary = \"{}\"\n", quoted(url), quoted(&body.to_string()));
    c.stdin.take().unwrap().write_all(conf.as_bytes()).map_err(|e| e.to_string())?;
    let o = c.wait_with_output().map_err(|e| e.to_string())?;
    let out = String::from_utf8_lossy(&o.stdout).to_string();
    let (said, code) = out.rsplit_once('\n').unwrap_or(("", ""));
    if code.starts_with('2') { return Ok(()) }
    if code == "404" || code == "401" || code == "403" { return Err("The webhook no longer works. The user can add a new one under Connections.".into()) }
    let why = if code == "000" { "it couldn't be reached".to_string() } else { format!("it answered {code} {}", said.chars().take(200).collect::<String>()) };
    Err(format!("The message wasn't sent: {why}."))
}

/// Pieces that fit in one message, split at line ends where possible.
fn pieces(text: &str, max: usize) -> Vec<String> {
    let mut out = vec![String::new()];
    for line in text.trim().split_inclusive('\n') {
        for c in line.chars().collect::<Vec<_>>().chunks(max) {
            let last = out.last_mut().unwrap();
            if last.chars().count() + c.len() > max && !last.is_empty() { out.push(c.iter().collect()) } else { last.extend(c) }
        }
    }
    out.into_iter().map(|s| s.trim_end().to_string()).filter(|s| !s.is_empty()).collect()
}

fn body(p: Place, who: &str, text: &str) -> Value {
    match p {
        // Never pings anyone: @everyone and the like show as plain text.
        Place::Discord => json!({"content": text, "username": if who.to_lowercase().contains("discord") { "Updraft" } else { who }, "allowed_mentions": {"parse": []}}),
        Place::Slack => json!({"text": text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")}),
    }
}

pub fn post(p: Place, who: &str, text: &str) -> Result<(), String> {
    let url = saved(p).ok_or(format!("{} isn't connected. The user can add it under Connections.", p.name()))?;
    let parts = pieces(text, 1900);
    if parts.is_empty() { return Err("There is nothing to post.".into()) }
    if parts.len() > 5 { return Err("That is too long to post. Make it shorter.".into()) }
    for t in parts { deliver(&url, &body(p, who, &t))? }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Read};
    #[test]
    fn only_real_webhooks() {
        assert!(Place::Discord.valid("https://discord.com/api/webhooks/123456789/abc-DEF_ghi"));
        assert!(Place::Slack.valid("https://hooks.slack.com/services/T000/B000/xxxxxxxx"));
        for bad in ["http://discord.com/api/webhooks/123456789/abc", "https://discord.com.evil.io/api/webhooks/1234567890", "https://evil.io/https://discord.com/api/webhooks/1",
            "https://discord.com/api/webhooks/123456789/a\"\nurl = \"x", "https://hooks.slack.com/services/T000/B000/xxxxxxxx", ""] {
            assert!(!Place::Discord.valid(bad), "{bad}");
        }
    }
    #[test]
    fn splits_long_posts() {
        assert_eq!(pieces("a\nb", 10), ["a\nb"]);
        assert_eq!(pieces("aaaa\nbbbb\ncccc", 10), ["aaaa\nbbbb", "cccc"]);
        assert_eq!(pieces(&"é".repeat(25), 10).iter().map(|s| s.chars().count()).collect::<Vec<_>>(), [10, 10, 5]);
        assert!(pieces("  \n", 10).is_empty());
    }
    #[test]
    fn sends_exactly_what_was_written() {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/hook", l.local_addr().unwrap());
        let t = std::thread::spawn(move || {
            let (mut s, _) = l.accept().unwrap();
            let mut r = BufReader::new(s.try_clone().unwrap());
            let mut n = 0;
            loop {
                let mut h = String::new();
                r.read_line(&mut h).unwrap();
                if let Some(v) = h.to_lowercase().strip_prefix("content-length:") { n = v.trim().parse().unwrap() }
                if h.trim().is_empty() { break }
            }
            let mut b = vec![0; n];
            r.read_exact(&mut b).unwrap();
            s.write_all(b"HTTP/1.1 204 No Content\r\n\r\n").unwrap();
            serde_json::from_slice::<Value>(&b).unwrap()
        });
        let text = "He said \"hi\" \\ \n@everyone é\tok";
        deliver(&url, &body(Place::Discord, "Coder", text)).unwrap();
        let got = t.join().unwrap();
        assert_eq!((got["content"].as_str().unwrap(), got["username"].as_str().unwrap()), (text, "Coder"));
        assert_eq!(got["allowed_mentions"]["parse"], json!([]));
        assert!(deliver("http://127.0.0.1:1/x", &json!({})).unwrap_err().contains("couldn't be reached"));
    }
    #[test]
    fn servers_switch_on_and_off() {
        let _g = crate::agents::test_home();
        add("docs", "https://example.com/mcp").unwrap();
        add("local", "npx -y some-server --dir 'My Files'").unwrap();
        assert!(add("docs", "x").is_err() && add("bad name", "x").is_err() && add("team", "x").is_err());
        let mine: Vec<_> = servers().into_iter().filter(|s| s.key.starts_with("mine:")).collect();
        assert!(mine.len() == 2 && mine.iter().all(|s| s.on));
        assert_eq!(mine.iter().find(|s| s.name == "local").unwrap().config["args"][1], "npx -y some-server --dir 'My Files'");
        switch("mine:local").unwrap();
        let (p, names) = run_file().unwrap();
        assert_eq!(names, ["docs"]);
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(&p).unwrap().permissions().mode() & 0o777, 0o600);
        switch("mine:docs").unwrap();
        assert!(run_file().is_none());
    }
}

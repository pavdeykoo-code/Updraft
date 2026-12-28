//! Skills: folders with a SKILL.md that teach the agents how to do something. The same kind Claude Code uses.
use crate::agents::{put, read_json};
use crate::claude::{data_dir, home};
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Clone, Debug)]
pub struct Skill {
    /// Unique, and the name used for it: "door-maker".
    pub id: String,
    pub what: String,
    pub folder: PathBuf,
    pub on: bool,
    /// Installed here, instead of borrowed from Claude Code.
    pub own: bool,
    /// The repository it came from.
    pub from: String,
}

/// More than this at once start switched off: every skill that is on takes room in each chat.
const MANY: usize = 12;
const FILES: usize = 3000;

fn dir() -> PathBuf { data_dir().join("skills") }
fn list() -> PathBuf { data_dir().join("skills.json") }

fn change(f: impl FnOnce(&mut Map<String, Value>)) -> Result<(), String> {
    let mut m = read_json(&list()).as_object().cloned().unwrap_or_default();
    f(&mut m);
    put(&list(), &Value::Object(m).to_string())
}

fn plain(s: &str) -> String {
    let s: String = s.to_lowercase().chars().map(|c| if c.is_ascii_alphanumeric() || c == '_' { c } else { '-' }).collect();
    s.split('-').filter(|p| !p.is_empty()).collect::<Vec<_>>().join("-").chars().take(64).collect()
}

/// The name and description at the top of a SKILL.md.
pub fn header(text: &str) -> (String, String) {
    let (mut name, mut what, mut last) = (String::new(), String::new(), 0);
    let mut lines = text.trim_start_matches('\u{feff}').lines();
    if lines.next().map(str::trim) != Some("---") { return (name, what) }
    for l in lines {
        if l.trim() == "---" { break }
        if l.starts_with([' ', '\t']) {
            if last == 2 { what = format!("{what} {}", l.trim()) } // carried on from the line above
            continue;
        }
        last = 0;
        let Some((k, v)) = l.split_once(':') else { continue };
        let v = v.trim();
        let v = if ["|", ">", "|-", ">-", "|+", ">+"].contains(&v) { "" } else { v };
        match k.trim() { "name" => { name = v.into(); last = 1 } "description" => { what = v.into(); last = 2 } _ => {} }
    }
    let bare = |s: &str| s.trim().trim_matches(|c| c == '"' || c == '\'').trim().to_string();
    (bare(&name), bare(&what))
}

fn file_in(d: &Path) -> Option<PathBuf> {
    std::fs::read_dir(d).ok()?.flatten().find(|e| e.file_name().to_string_lossy().eq_ignore_ascii_case("skill.md") && e.file_type().is_ok_and(|t| t.is_file())).map(|e| e.path())
}

/// Installed ones first, then the user's Claude Code skills, which stay off until switched on.
pub fn all() -> Vec<Skill> {
    let set = read_json(&list());
    let has = |k: &str, id: &str| set[k].as_array().is_some_and(|v| v.iter().any(|x| x == id));
    let mut out: Vec<Skill> = Vec::new();
    for (own, root) in [(true, dir()), (false, home().join(".claude/skills"))] {
        if !own && std::env::var_os("UPDRAFT_HOME").is_some() { continue } // tests don't look at the user's own
        let mut found: Vec<Skill> = std::fs::read_dir(root).into_iter().flatten().flatten().filter_map(|e| {
            let folder = e.path();
            let (name, what) = header(&std::fs::read_to_string(file_in(&folder)?).ok()?);
            let id = if own { e.file_name().to_string_lossy().into_owned() } else { plain(if name.is_empty() { folder.file_name()?.to_str()? } else { &name }) };
            let on = if own { !has("off", &id) } else { has("borrowed", &id) };
            let from = set["from"][&id].as_str().filter(|_| own).unwrap_or("").into();
            Some(Skill { on, own, from, what, folder, id })
        }).collect();
        found.sort_by(|a, b| a.id.cmp(&b.id));
        for s in found { if !out.iter().any(|o| o.id == s.id) { out.push(s) } }
    }
    out
}

pub fn find(id: &str) -> Option<Skill> {
    let k = plain(id.trim_start_matches('/'));
    all().into_iter().find(|s| s.id == k)
}

/// Name and description of each one that is on.
pub fn ready() -> Vec<(String, String)> {
    all().into_iter().filter(|s| s.on).map(|s| (s.id, s.what.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(500).collect())).collect()
}

/// "/door-maker a red one" -> what to ask for, if there is a skill by that name.
pub fn called(q: &str) -> Option<String> {
    let (n, rest) = q.strip_prefix('/')?.split_once(char::is_whitespace).unwrap_or((&q[1..], ""));
    let s = find(n).filter(|s| s.on && !n.is_empty())?;
    Some(format!("Use the skill {}. {}", s.id, rest.trim()).trim().into())
}

pub fn switch(id: &str) -> Result<bool, String> {
    let s = find(id).ok_or("That skill is gone.")?;
    let key = if s.own { "off" } else { "borrowed" };
    change(|m| {
        let mut v: Vec<String> = m.get(key).and_then(|v| serde_json::from_value(v.clone()).ok()).unwrap_or_default();
        if v.contains(&s.id) { v.retain(|x| *x != s.id) } else { v.push(s.id.clone()) }
        m.insert(key.into(), json!(v));
    })?;
    Ok(!s.on)
}

/// What an agent gets when it opens a skill.
pub fn read(id: &str) -> Result<String, String> {
    let s = find(id).filter(|s| s.on).ok_or(format!("There is no skill called {id}."))?;
    let t = file_in(&s.folder).and_then(|f| std::fs::read_to_string(f).ok()).ok_or("That skill can't be read.")?;
    let at = s.folder.to_string_lossy();
    let t = t.replace("${CLAUDE_SKILL_DIR}", &at);
    let t: String = t.chars().take(60_000).collect();
    Ok(format!("This skill's folder is {at}. Files it names are in there.\n\n{t}"))
}

// ---- installing ----
#[derive(Debug, PartialEq, Clone)]
pub struct Repo { pub owner: String, pub name: String, pub branch: String, pub path: String }

impl Repo {
    pub fn title(&self) -> String { format!("{}/{}", self.owner, self.name) }
}

/// github.com/owner/repo, with or without a branch and a folder.
pub fn repo(link: &str) -> Option<Repo> {
    let l = link.trim_matches(|c: char| "<>()[]\"'.,!".contains(c));
    let l = l.strip_prefix("https://").or(l.strip_prefix("http://")).or(l.strip_prefix("git@")).unwrap_or(l);
    let l = l.strip_prefix("www.").unwrap_or(l);
    let l = l.strip_prefix("github.com/").or(l.strip_prefix("github.com:"))?;
    let p: Vec<&str> = l.split(['?', '#']).next()?.split('/').filter(|s| !s.is_empty()).collect();
    let fine = |s: &str| !s.starts_with('.') && s.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c));
    if p.len() < 2 || !p.iter().all(|s| fine(s) || (s.starts_with('.') && *s != "." && *s != ".." && fine(&s[1..]))) { return None }
    let name = p[1].strip_suffix(".git").unwrap_or(p[1]);
    let (branch, mut path) = match p.get(2) { None => ("HEAD", vec![]), Some(&"tree" | &"blob") if p.len() > 3 => (p[3], p[4..].to_vec()), _ => return None };
    if path.last().is_some_and(|f| f.eq_ignore_ascii_case("skill.md")) { path.pop(); }
    if name.is_empty() || !fine(p[0]) || !fine(name) || !fine(branch) { return None }
    Some(Repo { owner: p[0].into(), name: name.into(), branch: branch.into(), path: path.join("/") })
}

/// A message that is only a GitHub link, or a few words such as "install this skill" around one.
pub fn wanted(q: &str) -> Option<Repo> {
    let w: Vec<&str> = q.split_whitespace().collect();
    let links: Vec<Repo> = w.iter().filter_map(|w| repo(w)).collect();
    let [r] = &links[..] else { return None };
    let says = |k: &str| w.iter().any(|x| x.to_lowercase().starts_with(k));
    (w.len() == 1 || (w.len() <= 9 && (says("install") || says("add")) && !q.contains('?'))).then(|| r.clone())
}

fn search(d: &Path, deep: usize, out: &mut Vec<PathBuf>) {
    if file_in(d).is_some() { return out.push(d.into()) }
    if deep == 0 { return }
    let mut v: Vec<_> = std::fs::read_dir(d).into_iter().flatten().flatten().filter(|e| e.file_type().is_ok_and(|t| t.is_dir()) && e.file_name() != "node_modules" && e.file_name() != ".git").map(|e| e.path()).collect();
    v.sort();
    for p in v { search(&p, deep - 1, out) }
}

/// Plain files only: a link could point anywhere on the Mac.
fn copy(a: &Path, b: &Path, left: &mut usize) -> std::io::Result<()> {
    std::fs::create_dir_all(b)?;
    for e in std::fs::read_dir(a)?.flatten() {
        let t = e.file_type()?;
        if e.file_name() == ".git" { continue }
        *left = left.checked_sub(1).ok_or(std::io::Error::other("too many files"))?;
        if t.is_dir() { copy(&e.path(), &b.join(e.file_name()), left)? } else if t.is_file() { std::fs::copy(e.path(), b.join(e.file_name()))?; }
    }
    Ok(())
}

/// Fetches a repository and keeps the skills in it. Nothing in it is run. Answers with what to tell the user.
pub fn install(r: &Repo) -> Result<String, String> {
    let t = std::env::temp_dir().join(format!("updraft-skill-{}-{:?}", std::process::id(), std::thread::current().id()).replace(['(', ')'], ""));
    let _ = std::fs::remove_dir_all(&t);
    std::fs::create_dir_all(t.join("in")).map_err(|e| e.to_string())?;
    let out = unpack(r, &t);
    let _ = std::fs::remove_dir_all(&t);
    out
}

fn unpack(r: &Repo, t: &Path) -> Result<String, String> {
    let base = std::env::var("UPDRAFT_GITHUB").unwrap_or("https://codeload.github.com".into());
    let zip = t.join("repo.tgz");
    let got = Command::new("/usr/bin/curl").args(["-q", "-fsSL", "--proto-redir", "=https", "--max-time", "90", "--max-filesize", "80000000", "-o"]).arg(&zip)
        .arg(format!("{base}/{}/{}/tar.gz/{}", r.owner, r.name, r.branch)).output().map_err(|e| e.to_string())?;
    if !got.status.success() {
        return Err(match got.status.code() {
            Some(22 | 37) => format!("I can't find {} on GitHub. It may be private, or the link may have a typo.", r.title()),
            Some(63) => format!("{} is too big for a skill.", r.title()),
            _ => "I couldn't reach GitHub. Check your internet and try again.".into(),
        });
    }
    let ok = Command::new("/usr/bin/tar").arg("-xzf").arg(&zip).arg("-C").arg(t.join("in")).output().is_ok_and(|o| o.status.success());
    let top = std::fs::read_dir(t.join("in")).into_iter().flatten().flatten().next().map(|e| e.path()).filter(|_| ok).ok_or("What GitHub sent couldn't be opened.")?;
    let mut found = Vec::new();
    search(&top.join(&r.path), 6, &mut found);
    if found.is_empty() { return Err(format!("There's no skill in {}: a skill has a file called SKILL.md.", r.title())) }
    let (old, from) = (all(), format!("https://github.com/{}", r.title()));
    let mut done: Vec<(String, String, bool)> = Vec::new();
    for f in &found {
        let (name, what) = header(&std::fs::read_to_string(file_in(f).unwrap()).unwrap_or_default());
        let first = [name.as_str(), if *f == top { &r.name } else { f.file_name().and_then(|n| n.to_str()).unwrap_or("") }, "skill"].iter().map(|n| plain(n)).find(|n| !n.is_empty()).unwrap();
        // The same skill from the same place is replaced; a stranger with the same name gets a number.
        let free = |id: &str| !done.iter().any(|d| d.0 == id) && old.iter().find(|s| s.id == id).is_none_or(|s| s.own && s.from == from);
        let id = std::iter::once(first.clone()).chain((2..).map(|n| format!("{first}-{n}"))).find(|i| free(i)).unwrap();
        let (new, to) = (t.join("out").join(&id), dir().join(&id));
        copy(f, &new, &mut FILES.clone()).map_err(|e| format!("Couldn't copy {id}: {e}"))?;
        std::fs::create_dir_all(dir()).map_err(|e| e.to_string())?;
        let was = to.exists();
        if was { trash(&to)? }
        if std::fs::rename(&new, &to).is_err() { copy(&new, &to, &mut FILES.clone()).map_err(|e| format!("Couldn't save {id}: {e}"))? }
        done.push((id, what, was));
    }
    let many = done.len() > MANY;
    change(|m| {
        let mut off: Vec<String> = m.get("off").and_then(|v| serde_json::from_value(v.clone()).ok()).unwrap_or_default();
        let mut src = m.get("from").and_then(|v| v.as_object().cloned()).unwrap_or_default();
        for (id, _, was) in &done {
            if !was { off.retain(|x| x != id); if many { off.push(id.clone()) } }
            src.insert(id.clone(), json!(from));
        }
        m.insert("off".into(), json!(off));
        m.insert("from".into(), Value::Object(src));
    })?;
    let line = |d: &(String, String, bool)| {
        let w = crate::team::short(&d.1, 140);
        format!("- **{}**{}{}", d.0, if d.2 { " (updated)" } else { "" }, if w.is_empty() { String::new() } else { format!(": {w}") })
    };
    let names: Vec<String> = done.iter().take(20).map(line).collect();
    let rest = if done.len() > 20 { format!("\n- and {} more", done.len() - 20) } else { String::new() };
    let end = if many { "That's a lot, so they start switched off. Turn on the ones you want in the Skills menu.".to_string() }
        else { format!("Just ask for what you need, or start with `/{}`.", done[0].0) };
    Ok(format!("Installed {} from {}:\n\n{}{rest}\n\n{end}", if done.len() == 1 { "a skill".into() } else { format!("{} skills", done.len()) }, r.title(), names.join("\n")))
}

pub fn trash(p: &Path) -> Result<(), String> {
    if std::env::var_os("UPDRAFT_HOME").is_some() { return std::fs::remove_dir_all(p).map_err(|e| e.to_string()) } // tests leave no trash
    let u = objc2_foundation::NSURL::fileURLWithPath(&objc2_foundation::NSString::from_str(&p.to_string_lossy()));
    objc2_foundation::NSFileManager::defaultManager().trashItemAtURL_resultingItemURL_error(&u, None).map_err(|e| e.localizedDescription().to_string())
}

pub fn remove(id: &str) -> Result<(), String> {
    let s = find(id).filter(|s| s.own).ok_or("That skill is gone.")?;
    trash(&s.folder)?;
    change(|m| for k in ["off", "from"] {
        match m.get_mut(k) { Some(Value::Array(v)) => v.retain(|x| *x != json!(s.id)), Some(Value::Object(o)) => { o.remove(&s.id); } _ => {} }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn links() {
        let r = |o: &str, n: &str, b: &str, p: &str| Some(Repo { owner: o.into(), name: n.into(), branch: b.into(), path: p.into() });
        assert_eq!(repo("https://github.com/anthropics/skills"), r("anthropics", "skills", "HEAD", ""));
        assert_eq!(repo("github.com/a/b.git"), r("a", "b", "HEAD", ""));
        assert_eq!(repo("https://github.com/a/b/tree/main/skills/pdf/"), r("a", "b", "main", "skills/pdf"));
        assert_eq!(repo("https://github.com/a/b/blob/main/.claude/skills/x/SKILL.md"), r("a", "b", "main", ".claude/skills/x"));
        for bad in ["https://github.com/a", "https://evil.com/a/b", "https://github.com/a/b/issues/3", "https://github.com/a/b/tree/main/../../x", "https://github.com/a/b;rm", "hello"] { assert_eq!(repo(bad), None, "{bad}") }
        assert!(wanted("https://github.com/a/b").is_some() && wanted("install this skill pls https://github.com/a/b").is_some());
        assert!(wanted("what does https://github.com/a/b do?").is_none() && wanted("compare https://github.com/a/b and https://github.com/c/d").is_none());
        assert!(wanted("write a review of https://github.com/a/b for me").is_none());
    }
    #[test]
    fn headers() {
        assert_eq!(header("---\nname: \"Door Maker\"\ndescription: >\n  Makes doors.\n  Red ones.\nlicense: x\n---\nhi"), ("Door Maker".into(), "Makes doors. Red ones.".into()));
        assert_eq!(header("no header"), (String::new(), String::new()));
    }
    #[test]
    fn installs_updates_and_removes() {
        let _g = crate::agents::test_home();
        let h = PathBuf::from(std::env::var("UPDRAFT_HOME").unwrap());
        std::env::set_var("UPDRAFT_GITHUB", format!("file://{}/web", h.display()));
        let pack = |repo: &str, files: &[(&str, &str)]| {
            let top = h.join("make").join("top-1");
            let _ = std::fs::remove_dir_all(&top);
            for (f, s) in files { put(&top.join(f), s).unwrap() }
            let _ = std::os::unix::fs::symlink("/etc/hosts", top.join("doors/link"));
            let d = h.join("web").join(repo).join("tar.gz");
            std::fs::create_dir_all(&d).unwrap();
            assert!(Command::new("/usr/bin/tar").arg("-czf").arg(d.join("HEAD")).arg("-C").arg(h.join("make")).arg("top-1").status().unwrap().success());
        };
        pack("me/kit", &[("README.md", "x"), ("doors/SKILL.md", "---\nname: Door Maker\ndescription: Makes doors\n---\nRun ${CLAUDE_SKILL_DIR}/go.sh"), ("doors/go.sh", "1"), ("more/walls/SKILL.md", "Walls.")]);
        let r = repo("https://github.com/me/kit").unwrap();
        let said = install(&r).unwrap();
        assert!(said.contains("Installed 2 skills from me/kit") && said.contains("**door-maker**: Makes doors") && said.contains("**walls**"), "{said}");
        assert!(ready().contains(&("door-maker".into(), "Makes doors".into())));
        let t = read("door-maker").unwrap();
        assert!(t.contains("skills/door-maker/go.sh") && !t.contains("${"), "{t}");
        assert!(!find("door-maker").unwrap().folder.join("link").exists());
        assert_eq!(called("/door-maker a red one").unwrap(), "Use the skill door-maker. a red one");
        assert!(called("/nope").is_none() && called("/").is_none());
        // Switched off stays off through an update; the same name from elsewhere doesn't replace it.
        assert!(!switch("door-maker").unwrap() && read("door-maker").is_err());
        assert!(install(&r).unwrap().contains("(updated)") && !find("door-maker").unwrap().on && all().len() == 2);
        pack("other/kit", &[("SKILL.md", "---\nname: door-maker\n---\n")]);
        install(&repo("github.com/other/kit").unwrap()).unwrap();
        assert!(find("door-maker-2").unwrap().from.ends_with("other/kit"));
        remove("door-maker-2").unwrap();
        assert_eq!(all().len(), 2);
        pack("me/none", &[("README.md", "x")]);
        assert!(install(&repo("github.com/me/none").unwrap()).unwrap_err().contains("no skill"));
        assert!(install(&repo("github.com/me/missing").unwrap()).is_err());
        let lots: Vec<(String, &str)> = (0..15).map(|i| (format!("s{i}/SKILL.md"), "x")).collect();
        pack("me/lots", &lots.iter().map(|(a, b)| (a.as_str(), *b)).collect::<Vec<_>>());
        assert!(install(&repo("github.com/me/lots").unwrap()).unwrap().contains("switched off") && ready().len() == 1);
    }
}

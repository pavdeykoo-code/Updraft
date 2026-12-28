//! Voice typing: talks to the small speech helper (voice.swift), which is kept ready so it starts at once.
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{channel, Receiver};

#[derive(Debug, PartialEq)]
pub enum Heard { Ready, Level(f64), Words(String), Last(String), Downloading, Failed(String), Spoken, Speaker(String), Called, Cut }

pub fn parse(l: &str) -> Option<Heard> {
    let (k, s) = l.split_once(' ').unwrap_or((l, ""));
    Some(match k {
        "R" => Heard::Ready,
        "L" => Heard::Level(s.parse().ok()?),
        "P" => Heard::Words(s.into()),
        "F" => Heard::Last(s.into()),
        "W" => Heard::Called, // someone said its name
        "B" => Heard::Cut, // someone talked over the voice, which has stopped
        "Q" => Heard::Spoken, // everything has been said
        "V" => Heard::Speaker(s.into()), // which voice is talking now, or quiet
        "D" => Heard::Downloading,
        "E" => Heard::Failed(s.into()),
        _ => return None,
    })
}

pub struct Ears { child: Child, pipe: ChildStdin, pub rx: Receiver<Heard> }

impl Ears {
    /// `poke` is called when something came that can't wait until Updraft looks by itself.
    pub fn open(poke: impl Fn() + Send + 'static) -> Result<Ears, String> {
        let bin = std::env::current_exe().map_err(|e| e.to_string())?.with_file_name("updraft-ears");
        let mut child = Command::new(bin).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn()
            .map_err(|e| format!("Voice typing didn't start: {e}"))?;
        let pipe = child.stdin.take().unwrap();
        let out = child.stdout.take().unwrap();
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            for l in BufReader::new(out).lines().map_while(Result::ok) {
                if let Some(h) = parse(&l) {
                    let now = matches!(h, Heard::Called | Heard::Cut);
                    if tx.send(h).is_err() { return }
                    if now { poke() }
                }
            }
            let _ = tx.send(Heard::Failed("Voice typing stopped".into()));
            poke();
        });
        Ok(Ears { child, pipe, rx })
    }
    pub fn alive(&mut self) -> bool { matches!(self.child.try_wait(), Ok(None)) }
    pub fn tell(&mut self, cmd: &str) -> bool { writeln!(self.pipe, "{cmd}").and_then(|_| self.pipe.flush()).is_ok() }
}

impl Drop for Ears {
    fn drop(&mut self) { let _ = self.child.kill(); let _ = self.child.wait(); }
}

pub fn join(a: &str, b: &str) -> String {
    let a = a.trim_end();
    if a.is_empty() || b.is_empty() { format!("{a}{b}") } else { format!("{a} {b}") }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reads_helper_lines() {
        assert_eq!(parse("P hello there"), Some(Heard::Words("hello there".into())));
        assert_eq!(parse("L 0.25"), Some(Heard::Level(0.25)));
        assert_eq!(parse("W "), Some(Heard::Called));
        assert_eq!(parse("B "), Some(Heard::Cut));
        assert_eq!(parse("R "), Some(Heard::Ready));
        assert_eq!(join("note: ", "buy milk"), "note: buy milk");
    }
}

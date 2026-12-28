//! Timers and reminders. Plain ones are understood here, at once; anything harder goes to Claude, which has a tool for it.
use crate::{agents, claude, App, Convo, Who, VOICES};
use objc2::{msg_send, sel, DefinedClass};
use objc2::runtime::AnyObject;
use objc2_foundation::*;
use serde_json::{json, Value};

#[derive(Clone, Debug, PartialEq)]
pub struct Reminder { pub id: u64, pub at: f64, pub what: String }

fn file() -> std::path::PathBuf { claude::data_dir().join("reminders.json") }
pub fn now() -> f64 { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64()) }

pub fn all() -> Vec<Reminder> {
    let mut v: Vec<Reminder> = agents::read_json(&file()).as_array().into_iter().flatten().filter_map(|r| {
        Some(Reminder { id: r["id"].as_u64()?, at: r["at"].as_f64()?, what: r["what"].as_str()?.into() })
    }).collect();
    v.sort_by(|a, b| a.at.total_cmp(&b.at));
    v
}
fn keep(v: &[Reminder]) -> Result<(), String> {
    agents::put(&file(), &Value::Array(v.iter().map(|r| json!({"id":r.id,"at":r.at,"what":r.what})).collect()).to_string())
}
pub fn add(at: f64, what: &str) -> Result<Reminder, String> {
    let mut v = all();
    if v.len() >= 100 { return Err("There are too many reminders already.".into()) }
    let r = Reminder { id: v.iter().map(|r| r.id).max().unwrap_or(0) + 1, at, what: what.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(300).collect() };
    v.push(r.clone());
    keep(&v).map(|_| r)
}
pub fn remove(id: u64) -> Result<Reminder, String> {
    let mut v = all();
    let i = v.iter().position(|r| r.id == id).ok_or("There is no reminder with that number.")?;
    let r = v.remove(i);
    keep(&v).map(|_| r)
}

/// "20 minutes", "1 hour 5 minutes".
pub fn long(secs: f64) -> String {
    let s = secs.round().max(0.0) as u64;
    let part = |n: u64, w: &str| (n > 0).then(|| format!("{n} {w}{}", if n == 1 { "" } else { "s" }));
    let p = if s >= 86400 { [part(s / 86400, "day"), part(s % 86400 / 3600, "hour")] } else if s >= 3600 { [part(s / 3600, "hour"), part(s % 3600 / 60, "minute")] } else { [part(s / 60, "minute"), part(s % 60, "second")] };
    let v: Vec<String> = p.into_iter().flatten().collect();
    if v.is_empty() { "a moment".into() } else { v.join(" ") }
}

fn number(w: &str) -> Option<f64> {
    const WORDS: [(&str, f64); 21] = [("a", 1.0), ("an", 1.0), ("one", 1.0), ("two", 2.0), ("three", 3.0), ("four", 4.0), ("five", 5.0), ("six", 6.0), ("seven", 7.0), ("eight", 8.0), ("nine", 9.0),
        ("ten", 10.0), ("twelve", 12.0), ("fifteen", 15.0), ("twenty", 20.0), ("twenty-five", 25.0), ("thirty", 30.0), ("forty", 40.0), ("forty-five", 45.0), ("fifty", 50.0), ("ninety", 90.0)];
    WORDS.iter().find(|x| x.0 == w).map(|x| x.1).or_else(|| w.parse().ok().filter(|n: &f64| n.is_finite() && *n > 0.0 && w.starts_with(|c: char| c.is_ascii_digit())))
}
fn unit(w: &str) -> Option<f64> {
    Some(match w { "s" | "sec" | "secs" | "second" | "seconds" => 1.0, "m" | "min" | "mins" | "minute" | "minutes" => 60.0, "h" | "hr" | "hrs" | "hour" | "hours" => 3600.0, _ => return None })
}
/// How long the words from here on say, and how many of them it takes.
fn span(w: &[String]) -> Option<(f64, usize)> {
    let get = |i: usize| w.get(i).map(String::as_str).unwrap_or("");
    if get(0) == "half" && ["an", "a"].contains(&get(1)) && get(2) == "hour" { return Some((1800.0, 3)) }
    let (mut secs, mut n) = if let (Some(k), Some(u)) = (number(get(0)), unit(get(1))) { (k * u, 2) } else {
        let i = get(0).find(|c: char| c.is_ascii_alphabetic())?;
        let (a, b) = get(0).split_at(i);
        (number(a)? * unit(b)?, 1)
    };
    let skip = n + (get(n) == "and") as usize;
    if skip < w.len() { if let Some((more, k)) = span(&w[skip..]).filter(|m| m.0 < secs) { secs += more; n = skip + k } }
    Some((secs, n))
}

/// "remind me in 20 minutes to stretch", "set a timer for 5 min", "/timer 10m tea". None: not one of the plain ones.
pub fn parse(q: &str) -> Option<(f64, String)> {
    let words: Vec<&str> = q.split_whitespace().collect();
    let low: Vec<String> = words.iter().map(|w| w.trim_matches(|c: char| ",.!?".contains(c)).to_lowercase()).collect();
    let mut i = 0;
    while ["please", "hey", "ok", "okay", "can", "could", "you", "updraft", "and"].contains(&low.get(i)?.as_str()) { i += 1 }
    let remind = low[i] == "remind" && low.get(i + 1).is_some_and(|w| w == "me");
    let timer = ["timer", "/timer", "/remind"].contains(&low[i].as_str()) || (["set", "start"].contains(&low[i].as_str()) && low[i..].iter().take(6).any(|w| w == "timer"));
    if !remind && !timer { return None }
    // Another day or again and again is for Claude to work out.
    if low.iter().any(|w| ["every", "tomorrow", "daily", "tonight", "each", "or"].contains(&w.as_str())) { return None }
    let at = (i..low.len()).find(|k| (timer || (*k > 0 && low[k - 1] == "in")) && span(&low[*k..]).is_some())?;
    let (secs, n) = span(&low[at..])?;
    if !(1.0..=86400.0 * 7.0).contains(&secs) { return None }
    let from = if remind { i + 2 } else { i };
    let filler = ["set", "start", "a", "an", "timer", "/timer", "/remind", "in", "for", "me"];
    let mut rest: Vec<&str> = Vec::new();
    for k in (from..low.len()).filter(|k| *k < at || *k >= at + n) {
        if (timer && k < at && filler.contains(&low[k].as_str())) || (k + 1 == at && ["in", "for"].contains(&low[k].as_str())) || (timer && low[k] == "timer") { continue }
        rest.push(words[k]);
    }
    while rest.first().is_some_and(|w| ["to", "that", "about", "for"].contains(&w.to_lowercase().as_str())) { rest.remove(0); }
    Some((secs, rest.join(" ").trim_end_matches(['.', '!', '?']).to_string()))
}

/// The next time the clock shows this, such as "17:30", or that time some days from today.
pub fn clock(s: &str, days: Option<i64>) -> Option<f64> {
    let (h, m) = s.trim().split_once(':')?;
    let (h, m): (isize, isize) = (h.parse().ok()?, m.parse().ok()?);
    if !(0..24).contains(&h) || !(0..60).contains(&m) { return None }
    let c = NSCalendar::currentCalendar();
    if let Some(d) = days {
        let day = c.dateByAddingUnit_value_toDate_options(NSCalendarUnit::Day, isize::try_from(d).ok()?, &NSDate::now(), NSCalendarOptions(0))?;
        return c.dateBySettingHour_minute_second_ofDate_options(h, m, 0, &day, NSCalendarOptions(0)).map(|d| d.timeIntervalSince1970()).filter(|t| *t > now());
    }
    c.nextDateAfterDate_matchingHour_minute_second_options(&NSDate::now(), h, m, 0, NSCalendarOptions::MatchNextTime).map(|d| d.timeIntervalSince1970())
}

/// Today's day and the time, so nobody has to look them up.
pub fn today() -> String {
    let f = NSDateFormatter::new();
    f.setDateFormat(Some(ns_string!("EEEE d MMMM yyyy, HH:mm")));
    f.stringFromDate(&NSDate::now()).to_string()
}

pub fn list() -> String {
    let v = all();
    if v.is_empty() { return "No reminders.".into() }
    v.iter().map(|r| format!("- **{}** in {} (number {})", if r.what.is_empty() { "Timer" } else { &r.what }, long(r.at - now()), r.id)).collect::<Vec<_>>().join("\n")
}

impl App {
    pub fn remind(&self, secs: f64, what: &str) -> Result<String, String> {
        add(now() + secs, what)?;
        self.plan_reminder();
        Ok(if what.is_empty() { format!("Timer set for {}.", long(secs)) } else { format!("Okay, in {}: {what}.", long(secs)) })
    }

    /// Looks again when the next one is due, and at least now and then: the clock can jump when the Mac sleeps.
    pub fn plan_reminder(&self) {
        unsafe {
            let _: () = msg_send![objc2::class!(NSObject), cancelPreviousPerformRequestsWithTarget: self, selector: sel!(remindTick), object: None::<&AnyObject>];
            if let Some(r) = all().first() {
                let _: () = msg_send![self, performSelector: sel!(remindTick), withObject: None::<&AnyObject>, afterDelay: (r.at - now()).clamp(0.05, 20.0)];
            }
        }
    }

    pub fn remind_due(&self) {
        // Nobody would hear it while the Mac is locked: it waits.
        if self.ivars().away.get() == 0 {
            for r in all().into_iter().filter(|r| r.at <= now()) {
                if remove(r.id).is_err() { continue }
                let late = now() - r.at;
                let what = if r.what.is_empty() { "Time's up".to_string() } else { r.what.clone() };
                let shown = format!("**{}** {what}{}", if r.what.is_empty() { "Timer:" } else { "Reminder:" }, if late > 90.0 { format!(" ({} ago)", long(late)) } else { String::new() });
                let id = self.open_id();
                self.edit(id, |c| if c.busy { c.later.push(shown) } else { c.turns.push((Who::Claude, shown)) });
                self.save(id);
                self.ivars().folded.set(false);
                self.come_back(true);
                self.place();
                self.render();
                if !self.busy() { self.status(&crate::menus::brief(&what)) }
                // In a conversation it would talk over you, or hear itself.
                if self.ivars().convo.get() == Convo::Off {
                    self.tell_ears(&format!("say {} {}", VOICES[self.ivars().speaker.get()].1, if r.what.is_empty() { "Time's up.".into() } else { format!("Reminder. {what}.") }));
                    self.tell_ears("end");
                }
            }
        }
        self.plan_reminder();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn plain_reminders_are_understood() {
        let p = |s: &str| parse(s).map(|(a, b)| (a as u64, b));
        let is = |s: &str, n: u64, w: &str| assert_eq!(p(s), Some((n, w.to_string())), "{s}");
        is("Remind me in 20 minutes to stretch.", 1200, "stretch");
        is("remind me to call Mum in an hour", 3600, "call Mum");
        is("set a timer for 5 minutes", 300, "");
        is("Set a 10 minute timer", 600, "");
        is("/timer 10m tea", 600, "tea");
        is("remind me in 1 hour and 5 minutes to eat", 3900, "eat");
        is("can you remind me in half an hour about the pizza", 1800, "the pizza");
        is("set a timer for twenty minutes for pasta", 1200, "pasta");
    }
    #[test]
    fn others_are_left_to_claude() {
        for s in ["remind me tomorrow to stretch", "remind me at 5pm to eat", "what is a timer", "remind me every 20 minutes to drink", "make a timer in my game", "set the timer script to 5 seconds or 10", "remind me", "hey", ""] {
            assert_eq!(parse(s), None, "{s}");
        }
    }
    #[test]
    fn lengths_read_well() {
        assert_eq!(long(1200.0), "20 minutes");
        assert_eq!(long(3661.0), "1 hour 1 minute");
        assert_eq!(long(1.0), "1 second");
        assert!(clock("25:00", None).is_none() && clock("x", None).is_none() && clock("09:00", Some(-1)).is_none());
        let t = clock("09:00", Some(1)).unwrap() - now();
        assert!(t > 8.0 * 3600.0 && t < 34.0 * 3600.0);
        let t = clock("17:30", None).unwrap() - now();
        assert!(t > 0.0 && t <= 90000.0);
    }
}

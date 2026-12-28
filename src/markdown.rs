//! Just enough markdown for chat replies: headings, bullets, bold, inline code, code blocks.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Style {
    Plain,
    Bold,
    Code,
}

pub fn parse(src: &str) -> Vec<(String, Style)> {
    let mut out = Vec::new();
    let mut code = false;
    for (i, line) in src.lines().enumerate() {
        if line.trim_start().starts_with("```") {
            code = !code;
            continue;
        }
        if i > 0 && !out.is_empty() {
            out.push(("\n".into(), Style::Plain));
        }
        if code {
            out.push((line.into(), Style::Code));
            continue;
        }
        let t = line.trim_start();
        let hashes = t.chars().take_while(|c| *c == '#').count();
        if (1..=6).contains(&hashes) && t[hashes..].starts_with(' ') {
            out.push((t[hashes..].trim().replace("**", ""), Style::Bold));
            continue;
        }
        if let Some(rest) = t.strip_prefix("- ").or_else(|| t.strip_prefix("* ")) {
            out.push((format!("{}•  ", &line[..line.len() - t.len()]), Style::Plain));
            inline(rest, &mut out);
        } else {
            inline(line, &mut out);
        }
    }
    out
}

/// What to say out loud: the words, without code blocks or marks.
pub fn speakable(src: &str) -> String {
    let mut code = false;
    let prose: Vec<&str> = src.lines().filter(|l| {
        if l.trim_start().starts_with("```") { code = !code; return false }
        !code
    }).collect();
    let flat: String = parse(&prose.join("\n")).into_iter().map(|x| x.0).collect();
    flat.lines().map(|l| l.replace(['*', '`', '•'], "").trim().to_string()).filter(|l| !l.is_empty())
        .map(|l| if l.ends_with(['.', '!', '?', ':', ',']) { l } else { format!("{l}.") })
        .collect::<Vec<_>>().join(" ")
}

/// How much of a half-written reply can already be said: up to the end of its last finished sentence outside code.
pub fn finished(s: &str) -> usize {
    let (mut code, mut cut, mut at) = (false, 0, 0);
    for l in s.split_inclusive('\n') {
        if l.trim_start().starts_with("```") { code = !code }
        else if !code && l.ends_with('\n') { cut = at + l.len() }
        else if !code {
            for (i, c) in l.char_indices().filter(|(_, c)| ".!?".contains(*c)) {
                let after = l[i + 1..].trim_start_matches(['*', '_', '`', '"', '\'', ')', '”', '’']);
                let Some(gap) = after.chars().next().filter(|c| c.is_whitespace()) else { continue };
                // "2. " and "e.g. " don't end a sentence.
                let word = l[..i].rsplit(char::is_whitespace).next().unwrap_or("").to_lowercase();
                let short = word.chars().count() < 2 || word.chars().all(|c| c.is_ascii_digit()) || ["e.g", "i.e", "mr", "mrs", "ms", "dr", "vs", "etc"].contains(&word.as_str());
                if c != '.' || !short { cut = at + l.len() - after.len() + gap.len_utf8() }
            }
        }
        at += l.len();
    }
    cut
}

fn inline(mut s: &str, out: &mut Vec<(String, Style)>) {
    while !s.is_empty() {
        let next = [("**", Style::Bold), ("`", Style::Code)]
            .into_iter()
            .filter_map(|(m, st)| {
                let a = s.find(m)?;
                let len = s[a + m.len()..].find(m)?;
                (len > 0).then_some((a, m.len(), len, st))
            })
            .min_by_key(|x| x.0);
        let Some((a, m, len, st)) = next else {
            out.push((s.into(), Style::Plain));
            return;
        };
        if a > 0 {
            out.push((s[..a].into(), Style::Plain));
        }
        out.push((s[a + m..a + m + len].into(), st));
        s = &s[a + m + len + m..];
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn flat(s: &str) -> String {
        parse(s).into_iter().map(|x| x.0).collect()
    }
    #[test]
    fn renders() {
        assert_eq!(flat("# Hi\n- a **b** `c`\n\nend"), "Hi\n•  a b c\n\nend");
        assert!(parse("a **b**").contains(&("b".into(), Style::Bold)));
        assert_eq!(flat("x\n```rs\nlet a = b**c;\n```\ny"), "x\nlet a = b**c;\ny");
    }
    #[test]
    fn speaks_plainly() {
        assert_eq!(speakable("**Done.** Two things:\n- a `file`\n- more\n```\nrm x\n```\nBye"), "Done. Two things: a file. more. Bye.");
        assert_eq!(speakable("**Hello there."), "Hello there.");
    }
    #[test]
    fn speaks_as_it_comes_in() {
        for (said, waits) in [("Sure! I'll open it. Give me a", "Give me a"), ("Sure", "Sure"), ("It costs 3.50 now", "It costs 3.50 now"), ("Do this:\n1. Op", "1. Op"),
            ("Use e.g. a cube", "Use e.g. a cube"), ("Look.\n```\nx = 1. y", "```\nx = 1. y"), ("Look.\n```\nx\n```\nDone. No", "No"), ("Héé. Ça va? Où", "Où"), ("**Hi!** You (see `a.b`.) said", "said")] {
            assert_eq!(&said[finished(said)..], waits, "{said}");
        }
    }
    #[test]
    fn survives_half_streamed_text() {
        for s in ["**bo", "`", "****", "é **é", "```", "#", "2 * 3 ** 4"] {
            parse(s);
        }
        assert_eq!(flat("**bo"), "**bo");
    }
}

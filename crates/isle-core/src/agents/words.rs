// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 zickrian

//! What an alert of an AI agent says, as alerts.js has it.

use super::{Event, Request};

/// AGENT_NAMES: what an alert calls the AI.
pub fn agent_name(provider: &str) -> &'static str {
    match provider {
        "claude" => "Claude",
        "codex" => "Codex",
        "grok" => "Grok",
        _ => "Your AI",
    }
}

/// AGENT_APPS: the AI's program.
pub fn app(provider: &str) -> &'static str {
    match provider {
        "claude" => "Claude Code",
        "codex" => "Codex",
        "grok" => "Grok",
        _ => "",
    }
}

/// The light round an alert that asks (amber), and one that tells an agent is done (green); on glass each runs one
/// way, deep to light (ASKING_GLOW, DONE_GLOW, GLASS_ASKING_GLOW, GLASS_DONE_GLOW in alerts.js).
pub const ASKING_GLOW: [[f64; 3]; 3] = [[1.0, 0.62, 0.04], [1.0, 0.42, 0.25], [1.0, 0.8, 0.3]];
pub const DONE_GLOW: [[f64; 3]; 3] = [[0.19, 0.82, 0.35], [0.35, 0.88, 0.75], [0.7, 0.94, 0.35]];
pub const GLASS_ASKING_GLOW: [[f64; 3]; 3] =
    [[0.99, 0.48, 0.06], [0.93, 0.62, 0.07], [0.86, 0.75, 0.33]];
pub const GLASS_DONE_GLOW: [[f64; 3]; 3] =
    [[0.21, 0.64, 0.05], [0.07, 0.72, 0.45], [0.31, 0.86, 0.74]];

/// An alert's words: its title and the line under it.
#[derive(Debug, Clone, PartialEq)]
pub struct Words {
    pub title: String,
    pub subtitle: String,
}

/// An AI needs the user (`permission`, `waiting`): alerts.js's `agent`. Done is `done_words`.
pub fn event_words(event: &Event) -> Words {
    let name = agent_name(&event.provider);
    let title = match event.kind.as_str() {
        "permission" => format!("{name} needs your OK"),
        "waiting" => format!("{name} is waiting for you"),
        _ => format!("{name} is done"),
    };
    // Said once: the title already says it needs an OK; the tool it asks for, as a question.
    let detail = match event.kind.as_str() {
        "permission" => permission_tool(&event.message)
            .map(|tool| format!("Allow {tool}?"))
            .unwrap_or_default(),
        "waiting" => String::new(),
        _ => event.message.trim().to_owned(),
    };
    Words {
        title,
        subtitle: joined(&[&event.project, &detail], " · "),
    }
}

/// Whether an event waits on the user (it shows longer, and rings).
pub fn waits(event: &Event) -> bool {
    matches!(event.kind.as_str(), "permission" | "waiting")
}

/// One alert per AI session: a newer word from the same one replaces it.
pub fn event_key(event: &Event) -> String {
    let session = if event.session.is_empty() {
        &event.project
    } else {
        &event.session
    };
    format!("agent:{}:{session}", event.provider)
}

/// "Claude needs your permission to use Bash." → "Bash" (`/permission to use (.+?)\.?$/i`).
fn permission_tool(message: &str) -> Option<String> {
    const SAID: &str = "permission to use ";
    let at = message.to_ascii_lowercase().find(SAID)?;
    let rest = &message[at + SAID.len()..];
    let tool = rest
        .strip_suffix('.')
        .filter(|t| !t.is_empty())
        .unwrap_or(rest);
    (!tool.is_empty()).then(|| tool.to_owned())
}

/// An AI finished: its last words' first sentence, and where (alerts.js's `agentDone`).
pub fn done_words(event: &Event) -> Words {
    let summary = first_sentence(&event.message);
    Words {
        title: if summary.is_empty() {
            "Finished".to_owned()
        } else {
            summary
        },
        subtitle: format!(
            "{} finished",
            joined(&[&event.project, app(&event.provider)], " · ")
        ),
    }
}

/// An AI asks to run something (alerts.js's `agentAsks`): its title and line, and the command it would run.
pub fn asks_words(request: &Request) -> (Words, String) {
    let app = app(&request.provider);
    let who = if request.project.is_empty() {
        app
    } else {
        &request.project
    };
    let words = Words {
        title: format!("{who} needs permission"),
        subtitle: if request.project.is_empty() {
            String::new()
        } else {
            app.to_owned()
        },
    };
    (words, tool_line(&request.tool, &request.input))
}

/// What a tool call asks to do, on one line: a shell command as it is, else the tool and what it touches.
pub fn tool_line(tool: &str, input: &str) -> String {
    let line = input.split('\n').next().unwrap_or_default();
    let shell = ["bash", "shell", "exec_command", "local_shell"]
        .iter()
        .any(|name| tool.eq_ignore_ascii_case(name));
    if shell && !line.is_empty() {
        return line.to_owned();
    }
    joined(&[tool, line], " ")
}

/// The alerts from `provider` could not be turned on (alerts.js's `agentRefused`).
pub fn refused_title(provider: &str) -> String {
    format!("Couldn\u{2019}t turn on {} alerts", agent_name(provider))
}

/// The parts that say something, joined by `with`.
fn joined(parts: &[&str], with: &str) -> String {
    parts
        .iter()
        .filter(|part| !part.is_empty())
        .copied()
        .collect::<Vec<_>>()
        .join(with)
}

/// Whether a window `title` names `project` as a word of its own: "isle — Terminal", not "WhatsApp" for "app"
/// (actionRules.js's `namesProject`).
pub fn names_project(title: &str, project: &str) -> bool {
    if project.is_empty() {
        return false;
    }
    let word = |c: char| c.is_alphanumeric() || c == '_' || c == '-';
    title.match_indices(project).any(|(at, _)| {
        let before = title[..at].chars().next_back();
        let after = title[at + project.len()..].chars().next();
        !before.is_some_and(word) && !after.is_some_and(word)
    })
}

/// The first sentence of an AI's last words, cut to a line's worth (alerts.js's `firstSentence`): its words first
/// (`{"say":"…"}` is that sentence), then the first line that says something, not a heading alone ("## Summary").
pub fn first_sentence(text: &str) -> String {
    let words = spoken(text);
    let lines_of = |part: &str| -> Vec<String> {
        part.split('\n')
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .map(str::to_owned)
            .collect()
    };
    let line = lines_of(&without_fences(&words))
        .into_iter()
        .find(|line| !heading_or_rule(line))
        .or_else(|| lines_of(&words).into_iter().next())
        .unwrap_or_default();
    let plain = answer_plain(first_of(&line));
    let plain = plain.trim_start_matches(|c: char| c == '#' || c == '>' || c.is_whitespace());
    let plain = unmarked(&unmarked(plain, '_'), '*');
    let first = plain.trim();
    if first.chars().count() > 140 {
        let short: String = first.chars().take(139).collect();
        format!("{}…", short.trim_end())
    } else {
        first.to_owned()
    }
}

/// Format.spoken: the `say` of an answer written as `{"say":"…"}` (also fenced), else the text.
fn spoken(text: &str) -> String {
    super::payload::spoken(text.trim()).unwrap_or_else(|| text.to_owned())
}

/// Format.answerPlain: lines as one, a list's dash as "•", bold and code marks taken off.
fn answer_plain(text: &str) -> String {
    spoken(text)
        .split('\n')
        .map(|line| {
            let trimmed = line.trim_start();
            let bullet = trimmed
                .strip_prefix(['-', '*', '•'])
                .filter(|rest| rest.starts_with(char::is_whitespace));
            let line = match bullet {
                Some(rest) => format!("• {}", rest.trim_start()),
                None => line.to_owned(),
            };
            let line = paired(&line, "**", false);
            paired(&line, "`", true).trim().to_owned()
        })
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// `text` with `mark`…`mark` pairs replaced by what is between them (at least a character; `plain`: none of the
/// mark inside).
fn paired(text: &str, mark: &str, plain: bool) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(open) = rest.find(mark) {
        let inside = &rest[open + mark.len()..];
        let close = inside
            .char_indices()
            .skip(1)
            .map(|(at, _)| at)
            .find(|&at| inside[at..].starts_with(mark));
        match close {
            Some(close) if !(plain && inside[..close].contains(mark)) => {
                out.push_str(&rest[..open]);
                out.push_str(&inside[..close]);
                rest = &inside[close + mark.len()..];
            }
            _ => {
                out.push_str(&rest[..open + mark.len()]);
                rest = inside;
            }
        }
    }
    out.push_str(rest);
    out
}

/// Fenced code (```…```, or to the end) taken out.
fn without_fences(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(open) = rest.find("```") {
        out.push_str(&rest[..open]);
        let inside = &rest[open + 3..];
        rest = match inside.find("```") {
            Some(close) => &inside[close + 3..],
            None => "",
        };
    }
    out.push_str(rest);
    out
}

/// A heading alone ("## Summary") or a rule ("---", "* * *").
fn heading_or_rule(line: &str) -> bool {
    let hashes = line.chars().take_while(|&c| c == '#').count();
    let heading = (1..=6).contains(&hashes) && line[hashes..].starts_with(char::is_whitespace);
    let marks = line.chars().filter(|c| "-*_".contains(*c)).count();
    let rule = line.starts_with(['-', '*', '_'])
        && marks >= 3
        && line.chars().all(|c| "-*_".contains(c) || c.is_whitespace());
    heading || rule
}

/// Up to the first sentence's end: a ".", "!" or "?" and the space after it.
fn first_of(line: &str) -> &str {
    let mut last = None;
    for (at, c) in line.char_indices() {
        if c.is_whitespace() && matches!(last, Some('.' | '!' | '?')) {
            return &line[..at];
        }
        last = Some(c);
    }
    line
}

/// `_word_` (or `*word*`) as "word"; a name's own underscore stays ("user_id").
fn unmarked(text: &str, mark: char) -> String {
    let word = |c: char| c.is_ascii_alphanumeric() || c == '_' || (mark == '*' && c == '*');
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == mark && (i == 0 || !word(chars[i - 1])) {
            let close = chars[i + 1..]
                .iter()
                .position(|&c| c == mark)
                .map(|at| i + 1 + at);
            if let Some(close) = close
                && close > i + 1
                && chars.get(close + 1).is_none_or(|&c| !word(c))
            {
                out.extend(&chars[i + 1..close]);
                i = close + 1;
                continue;
            }
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}

/// Isle connected to `provider` for the first time (alerts.js's `agentConnected`).
pub fn connected_words(provider: &str) -> Words {
    Words {
        title: format!("{} is connected", app(provider)),
        subtitle: match provider {
            "codex" => "In Codex, type /hooks once and allow Isle",
            _ => "Answer it from here when it asks",
        }
        .to_owned(),
    }
}

/// The AI's icon (agentIcon), Antigravity's its own; Claude's for anything unknown.
pub fn agent_icon(provider: &str) -> &'static str {
    match provider {
        "codex" => "isle-openai",
        "agy" => "isle-agy",
        _ => "isle-claude",
    }
}

/// The model picked for the assistant isn't on `provider`'s plan now: its icon and words (alerts.js's
/// `modelSwitched`).
pub fn model_switched_words(
    provider: &str,
    plan: &str,
    picked: &str,
    used: &str,
) -> (&'static str, Words) {
    let name = match provider {
        "claude" => "Claude",
        "codex" => "ChatGPT",
        "agy" => "Antigravity",
        _ => "Your AI",
    };
    let icon = match provider {
        "claude" => "isle-claude",
        "codex" => "isle-openai",
        "agy" => "isle-agy",
        _ => "isle-sparkle-symbolic",
    };
    let title = if plan.is_empty() {
        format!("{picked} isn\u{2019}t available")
    } else {
        format!("{name} {plan} doesn\u{2019}t include {picked}")
    };
    (
        icon,
        Words {
            title,
            subtitle: format!("Using {used} for now"),
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(kind: &str, message: &str) -> Event {
        Event {
            provider: "claude".into(),
            kind: kind.into(),
            project: "isle".into(),
            message: message.into(),
            session: "s1".into(),
            ..Event::default()
        }
    }

    #[test]
    fn alerts_say_what_gnome_s_say() {
        let asked = event_words(&event(
            "permission",
            "Claude needs your permission to use Bash.",
        ));
        assert_eq!(asked.title, "Claude needs your OK");
        assert_eq!(asked.subtitle, "isle · Allow Bash?");
        let waiting = event_words(&event("waiting", "Claude is waiting for your input"));
        assert_eq!(
            (waiting.title.as_str(), waiting.subtitle.as_str()),
            ("Claude is waiting for you", "isle")
        );
        assert_eq!(event_key(&event("waiting", "")), "agent:claude:s1");
        let done = done_words(&event("done", "Fixed the build. Then more."));
        assert_eq!(
            (done.title.as_str(), done.subtitle.as_str()),
            ("Fixed the build.", "isle · Claude Code finished")
        );
        assert_eq!(done_words(&event("done", "")).title, "Finished");
        let request = Request {
            provider: "codex".into(),
            tool: "shell".into(),
            input: "cargo test".into(),
            ..Request::default()
        };
        let (words, code) = asks_words(&request);
        assert_eq!(
            (words.title.as_str(), words.subtitle.as_str(), code.as_str()),
            ("Codex needs permission", "", "cargo test")
        );
        assert_eq!(tool_line("Edit", "src/main.rs"), "Edit src/main.rs");
        assert_eq!(tool_line("Bash", ""), "Bash");
        assert_eq!(
            connected_words("codex").subtitle,
            "In Codex, type /hooks once and allow Isle"
        );
        assert_eq!(refused_title("codex"), "Couldn’t turn on Codex alerts");
        let (icon, switched) = model_switched_words("codex", "Plus", "o5", "o4");
        assert_eq!(icon, "isle-openai");
        assert_eq!(switched.title, "ChatGPT Plus doesn’t include o5");
        assert_eq!(
            model_switched_words("claude", "", "M", "N").1.title,
            "M isn’t available"
        );
        // Antigravity in its own mark and colour, never Claude's or the sparkle.
        assert_eq!(model_switched_words("agy", "Pro", "M", "N").0, "isle-agy");
        assert_eq!(agent_icon("agy"), "isle-agy");
    }

    #[test]
    fn the_first_sentence_is_read_plainly() {
        assert_eq!(
            first_sentence("## Summary\n\n**Fixed** the `user_id` bug. And more."),
            "Fixed the user_id bug."
        );
        assert_eq!(first_sentence("{\"say\": \"Done! Next.\"}"), "Done!");
        assert_eq!(first_sentence("```\ncode\n```\n> _All_ good"), "All good");
        assert_eq!(first_sentence("- a *list* item"), "• a list item");
        assert_eq!(first_sentence("---"), "---");
        assert_eq!(first_sentence(""), "");
        let long = first_sentence(&"word ".repeat(60));
        assert!(long.chars().count() == 140 && long.ends_with('…'));
    }

    #[test]
    fn a_window_names_a_project_as_a_word() {
        assert!(names_project("isle — Terminal", "isle"));
        assert!(names_project("C:\\code\\isle", "isle"));
        assert!(!names_project("WhatsApp", "app"));
        assert!(!names_project("isle-site", "isle"));
        assert!(!names_project("anything", ""));
    }
}

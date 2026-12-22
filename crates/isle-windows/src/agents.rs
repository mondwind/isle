// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 zickrian

use std::path::{Path, PathBuf};

use isle_core::agents::hooks::{self, Spec};
pub use isle_core::agents::words::*;
use isle_core::agents::{Event, Request};
use serde::{Deserialize, Serialize};

/// An AI whose hooks Isle puts in (Settings' "AI Agents").
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Agent {
    Claude,
    Codex,
}

impl Agent {
    pub const ALL: [Agent; 2] = [Agent::Claude, Agent::Codex];

    /// As Settings and the hooks name it.
    pub fn id(self) -> &'static str {
        match self {
            Agent::Claude => "claude",
            Agent::Codex => "codex",
        }
    }

    /// What the island calls it (AGENT_APPS in alerts.js).
    pub fn name(self) -> &'static str {
        app(self.id())
    }

    /// Settings' row for it (agentsFound in prefs.js).
    pub fn row(self) -> (&'static str, &'static str) {
        match self {
            Agent::Claude => (
                "Claude Code",
                "Allow, deny or always allow, and when it is done",
            ),
            Agent::Codex => (
                "Codex",
                "Allow or deny, and when it is done · in Codex, type /hooks once and allow Isle",
            ),
        }
    }

    /// Which of its hooks are Isle's: the same events and mark as isled's.
    pub fn spec(self) -> &'static Spec {
        match self {
            Agent::Claude => &hooks::CLAUDE,
            Agent::Codex => &hooks::CODEX,
        }
    }

    /// Where it keeps its settings: `%CLAUDE_CONFIG_DIR%` or `%CODEX_HOME%`, else `.claude` or `.codex` in the
    /// user's folder (as Claude Code's and Codex's documentation have it on Windows).
    pub fn home(self, env: impl Fn(&str) -> Option<String>, profile: &Path) -> PathBuf {
        let (variable, folder) = match self {
            Agent::Claude => ("CLAUDE_CONFIG_DIR", ".claude"),
            Agent::Codex => ("CODEX_HOME", ".codex"),
        };
        env(variable)
            .filter(|dir| !dir.is_empty())
            .map_or_else(|| profile.join(folder), PathBuf::from)
    }

    /// The file its hooks go in: Claude Code's settings.json, Codex's hooks.json.
    pub fn hooks_file(self, home: &Path) -> PathBuf {
        home.join(match self {
            Agent::Claude => "settings.json",
            Agent::Codex => "hooks.json",
        })
    }

    /// Its program's names on Windows: the native one, and npm's shim.
    fn programs(self) -> [&'static str; 2] {
        match self {
            Agent::Claude => ["claude.exe", "claude.cmd"],
            Agent::Codex => ["codex.exe", "codex.cmd"],
        }
    }

    /// Whether it is on this computer: its program in one of `dirs`, or its settings' folder made by its first run
    /// (an editor's extension runs the same hooks without a program on the PATH).
    pub fn found(self, dirs: &[PathBuf], home: &Path) -> bool {
        home.is_dir()
            || dirs
                .iter()
                .any(|dir| self.programs().iter().any(|name| dir.join(name).is_file()))
    }

    /// The hook it runs, for Isle at `exe` (`short`, its 8.3 name if it has one): Claude Code runs a program as it is
    /// with its arguments (no shell, so a folder with a space needs no quoting).
    pub fn hook(self, exe: &str, short: Option<&str>) -> (String, &'static [&'static str]) {
        match self {
            Agent::Claude => (exe.to_owned(), &["--agent-hook", "claude"]),
            Agent::Codex => (command_line(exe, short, "codex"), &[]),
        }
    }
}

/// `exe --agent-hook <ai>` for a Windows shell: as it is when nothing in it needs quoting, else by its 8.3 name
/// when that has nothing to quote (the user's folder with a space in it), else in double quotes (read by cmd.exe).
pub fn command_line(exe: &str, short: Option<&str>, ai: &str) -> String {
    let plain = |path: &str| {
        !path.is_empty()
            && path
                .chars()
                .all(|c| c.is_alphanumeric() || "\\:._-~".contains(c))
    };
    match [Some(exe), short]
        .into_iter()
        .flatten()
        .find(|path| plain(path))
    {
        Some(path) => format!("{path} --agent-hook {ai}"),
        None => format!("\"{exe}\" --agent-hook {ai}"),
    }
}

/// The folders Claude Code and Codex install their programs in, with those on the PATH.
pub fn program_dirs(
    path: Option<&str>,
    profile: &Path,
    roaming: Option<&Path>,
    local: Option<&Path>,
) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = path
        .map(|path| {
            path.split(';')
                .map(str::trim)
                .filter(|dir| !dir.is_empty())
                .map(PathBuf::from)
                .collect()
        })
        .unwrap_or_default();
    // Claude Code's own installer, and npm's global programs (not on the PATH Isle started with, if installed since).
    dirs.push(profile.join(".local").join("bin"));
    if let Some(roaming) = roaming {
        dirs.push(roaming.join("npm"));
    }
    // Codex's own installer (its install.ps1).
    if let Some(local) = local {
        dirs.push(
            local
                .join("Programs")
                .join("OpenAI")
                .join("Codex")
                .join("bin"),
        );
    }
    dirs
}

/// What a hook says to the running Isle, as one line of JSON.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Said {
    /// Something to show: it needs the user, or it is done.
    Report(Event),
    /// A permission to answer: the answer comes back as an `Answer`.
    Decide(Request),
}

/// The island's answer to a `Decide`: "allow", "always", "deny", or "" (the AI asks in its terminal).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Answer {
    pub answer: String,
}

/// The most a line on the pipe may be: a request is a few hundred characters, its folder at most a thousand.
pub const MAX_LINE: usize = 64 * 1024;

/// The answers the island gives.
pub const ANSWERS: [&str; 4] = ["allow", "always", "deny", ""];

/// `value` as a line for the pipe.
pub fn line<T: Serialize>(value: &T) -> Vec<u8> {
    let mut bytes = serde_json::to_vec(value).unwrap_or_default();
    bytes.push(b'\n');
    bytes
}

/// The pipe of the island of this user (`sid`) in this session: only they can open it.
pub fn pipe_name(sid: &str, session: u32) -> String {
    format!(r"\\.\pipe\isle-agents-{sid}-{session}")
}

// The island's words, as alerts.js has them.

/// The AI's colour, each its own (`usage::accent`, the plans' colours on the Usage page); Claude's for anything
/// unknown, as its icon.
pub fn agent_tone(provider: &str) -> [f64; 3] {
    match provider {
        "codex" | "agy" => crate::usage::accent(provider),
        _ => crate::usage::accent("claude"),
    }
}

/// Whether the island asks `provider`'s permissions; else each goes back at once, and the AI asks or decides itself.
pub fn asks_here(settings: &crate::settings::Settings, provider: &str) -> bool {
    match provider {
        "codex" => settings.agent_alerts_codex && settings.agent_asks_codex,
        _ => settings.agent_alerts_claude,
    }
}

/// How an AI's hooks file stood (when it was last written, and its length; none while there is no such file): a hook
/// refused is tried again once this changes, the user having fixed the file.
pub type Stamp = Option<(Option<std::time::SystemTime>, u64)>;

pub fn stamp(file: &Path) -> Stamp {
    std::fs::metadata(file)
        .ok()
        .map(|file| (file.modified().ok(), file.len()))
}

/// Whether an AI's hook is put in or taken out as Isle hears of the AIs anew (`_syncAgents`, `_hookNewAgents`): at the
/// first word (`was_found` none), as its switch (`on`) says, a hook left behind going when it is off; after.
pub fn hook_now(
    was_found: Option<bool>,
    found: bool,
    hooked: bool,
    on: bool,
    refused: bool,
) -> bool {
    match was_found {
        None => (found || hooked) && hooked != on,
        Some(was) => on && found && !hooked && (!was || refused),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_refused_hook_waits_for_its_file_to_change() {
        let dir = std::env::temp_dir().join(format!("isle-windows-stamp-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("settings.json");
        let missing = stamp(&file);
        std::fs::write(&file, "{\"model\": \"opus\",}").unwrap();
        let refused = stamp(&file);
        assert_ne!(refused, missing);
        // Isle's own try that failed (its file beside it made and gone), or the AI's other files: not a fix.
        std::fs::write(dir.join("settings.json.isle-tmp"), "{}").unwrap();
        std::fs::remove_file(dir.join("settings.json.isle-tmp")).unwrap();
        std::fs::write(dir.join("history.jsonl"), "{}").unwrap();
        assert_eq!(stamp(&file), refused);
        // The user's fix.
        std::fs::write(&file, "{\"model\": \"opus\"}").unwrap();
        assert_ne!(stamp(&file), refused);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn codex_s_cards_have_a_switch_of_their_own() {
        use crate::settings::Settings;
        let asks = |settings: &Settings| ["claude", "codex"].map(|ai| asks_here(settings, ai));
        let on = Settings::default();
        assert_eq!(asks(&on), [true, true]);
        let off = Settings {
            agent_asks_codex: false,
            ..on.clone()
        };
        assert_eq!(asks(&off), [true, false]);
        // With Codex's alerts off, its cards are too, whatever theirs says.
        let quiet = Settings {
            agent_alerts_codex: false,
            ..on
        };
        assert_eq!(asks(&quiet), [true, false]);
    }

    #[test]
    fn a_refused_hook_is_tried_again_and_one_taken_out_by_hand_stays_out() {
        // At first, as the switch says.
        assert!(hook_now(None, true, false, true, false));
        assert!(hook_now(None, false, true, false, false));
        assert!(!hook_now(None, true, true, true, false));
        // Just installed, its switch on.
        assert!(hook_now(Some(false), true, false, true, false));
        // Taken out by hand: left out; refused: tried again; its switch off: never.
        assert!(!hook_now(Some(true), true, false, true, false));
        assert!(hook_now(Some(true), true, false, true, true));
        assert!(!hook_now(Some(true), true, false, false, true));
    }

    #[test]
    fn hooks_run_isle_as_each_ai_runs_them() {
        let exe = r"C:\Users\A B\AppData\Local\Programs\Isle\isle.exe";
        let (command, args) = Agent::Claude.hook(exe, None);
        assert_eq!(
            (command.as_str(), args),
            (exe, &["--agent-hook", "claude"][..])
        );
        let short = r"C:\Users\AB~1\AppData\Local\Programs\Isle\isle.exe";
        assert_eq!(
            Agent::Codex.hook(exe, Some(short)).0,
            format!("{short} --agent-hook codex")
        );
        assert_eq!(
            Agent::Codex.hook(exe, None).0,
            format!("\"{exe}\" --agent-hook codex")
        );
        let plain = r"C:\Users\ana\AppData\Local\Programs\Isle\isle.exe";
        assert_eq!(
            Agent::Codex.hook(plain, Some(short)).0,
            format!("{plain} --agent-hook codex")
        );
        // Isle's mark, as isled's: the same hooks are Isle's on either system.
        let entry = serde_json::json!({"command": command, "args": args});
        assert!(hooks::is_ours(&entry, Agent::Claude.spec()));
        let codex = serde_json::json!({"command": Agent::Codex.hook(exe, None).0});
        assert!(hooks::is_ours(&codex, Agent::Codex.spec()));
        assert_eq!(hooks::program(&codex), exe);
    }

    #[test]
    fn settings_are_where_each_ai_keeps_them() {
        let profile = Path::new(r"C:\Users\ana");
        let none = |_: &str| None;
        assert_eq!(
            Agent::Claude.hooks_file(&Agent::Claude.home(none, profile)),
            profile.join(".claude").join("settings.json")
        );
        assert_eq!(
            Agent::Codex.hooks_file(&Agent::Codex.home(none, profile)),
            profile.join(".codex").join("hooks.json")
        );
        let moved = |name: &str| (name == "CODEX_HOME").then(|| r"D:\codex".to_owned());
        assert_eq!(
            Agent::Codex.home(moved, profile),
            PathBuf::from(r"D:\codex")
        );
        let empty = |_: &str| Some(String::new());
        assert_eq!(Agent::Claude.home(empty, profile), profile.join(".claude"));
    }

    #[test]
    fn an_ai_is_found_by_its_program_or_its_folder() {
        let dir = std::env::temp_dir().join(format!("isle-windows-agents-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let bin = dir.join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        let dirs = program_dirs(Some(&format!("{};;", bin.display())), &dir, None, None);
        assert!(!Agent::Claude.found(&dirs, &dir.join(".claude")));
        std::fs::write(bin.join("claude.cmd"), "").unwrap();
        assert!(Agent::Claude.found(&dirs, &dir.join(".claude")));
        assert!(!Agent::Codex.found(&dirs, &dir.join(".codex")));
        std::fs::create_dir_all(dir.join(".codex")).unwrap();
        assert!(Agent::Codex.found(&dirs, &dir.join(".codex")));
        assert_eq!(dirs.len(), 2);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn lines_on_the_pipe_read_back() {
        let said = Said::Decide(Request {
            provider: "claude".into(),
            tool: "Bash".into(),
            input: "npm test".into(),
            ..Request::default()
        });
        let bytes = line(&said);
        assert_eq!(bytes.last(), Some(&b'\n'));
        assert!(bytes.starts_with(br#"{"decide":{"#));
        assert_eq!(serde_json::from_slice::<Said>(&bytes).unwrap(), said);
        let answer: Answer = serde_json::from_str(r#"{"answer": "deny"}"#).unwrap();
        assert!(ANSWERS.contains(&answer.answer.as_str()));
        assert_eq!(
            pipe_name("S-1-5-21-1", 2),
            r"\\.\pipe\isle-agents-S-1-5-21-1-2"
        );
    }

    #[test]
    fn each_ai_has_its_colour() {
        // Antigravity in its own mark and colour, never Claude's or the sparkle.
        assert_eq!(agent_tone("agy"), crate::usage::accent("agy"));
        assert_eq!(agent_tone("someone"), crate::usage::accent("claude"));
    }
}

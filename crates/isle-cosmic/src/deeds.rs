// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 zickrian

//! What the assistant does outside the island, each on a thread of its own: opening things, the sound and the screen,
//! and the commands its user said Run to (the GNOME extension's actionRules.js, and the actions of its voice.js).

use std::collections::HashMap;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use anyhow::Context;
use serde_json::Value;
use zbus::zvariant::OwnedValue;

use crate::apps::App;
use crate::bus::{self, Call};
use crate::files;

/// What came of an action, for the AI: whether it was done, and what it did or why not.
#[derive(Debug, Clone, PartialEq)]
pub struct Outcome {
    pub ok: bool,
    pub detail: String,
}

pub fn done(detail: impl Into<String>) -> Outcome {
    Outcome {
        ok: true,
        detail: detail.into(),
    }
}

pub fn failed(detail: impl Into<String>) -> Outcome {
    Outcome {
        ok: false,
        detail: detail.into(),
    }
}

/// The volume or the brightness: a level (%), or some more or less.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Level {
    To(f64),
    By(f64),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Deed {
    Launch(App),
    /// A web address.
    Url(String),
    File(String),
    Reveal(String),
    Folder(String),
    Chrome(String),
    /// What to play, and Spotify's address of it where isled found one.
    Music(String, String),
    Volume(Level),
    MuteSound(bool),
    Brightness(Level),
    Wifi(bool),
    Bluetooth(bool),
    Dark(bool),
    Power(String),
    Settings(String),
    /// Typed into a terminal, for the user to press Enter.
    Terminal(String),
    /// A command its user said Run to.
    Run(Vec<String>),
    /// It is to stop.
    Stop(Vec<String>),
    Isled(Call),
    Screenshot,
    Lock,
    SignIn {
        ai: String,
        program: String,
    },
    SetUp {
        model: String,
        next: String,
    },
}

impl Deed {
    /// Does it, however long that takes.
    pub fn carry_out(self) -> Outcome {
        let outcome = match self {
            Deed::Launch(app) => launch(&app),
            Deed::Url(url) => web(&url),
            Deed::File(path) => match allowed(&path, true) {
                Some(path) => open(&files::uri(&path)).map(|()| done("opened")),
                None => Ok(failed("not found, or not allowed")),
            },
            Deed::Reveal(path) => match allowed(&path, false) {
                Some(path) => reveal(&path),
                None => Ok(failed("not found, or not allowed")),
            },
            Deed::Folder(path) => folder(&path),
            Deed::Chrome(profile) => chrome(&profile),
            Deed::Music(query, uri) => music(&query, &uri),
            Deed::Volume(level) => crate::mics::volume(level).map(|()| done("")),
            Deed::MuteSound(on) => crate::mics::mute_sound(on).map(|()| done("")),
            Deed::Brightness(level) => brightness(level),
            Deed::Wifi(on) => run(&["nmcli", "radio", "wifi", if on { "on" } else { "off" }]),
            Deed::Bluetooth(on) => bluetooth(on),
            Deed::Dark(on) => crate::settings::set_dark(on).map(|()| done("")),
            Deed::Power(mode) => power(&mode),
            Deed::Settings(panel) => settings(&panel),
            Deed::Terminal(command) => return type_in_terminal(&command),
            Deed::Run(argv) => return start_unit(&argv),
            Deed::Stop(argv) => {
                if !stoppable(&argv) {
                    return failed("not one of Isle's commands");
                }
                run(&argv.iter().map(String::as_str).collect::<Vec<_>>())
            }
            Deed::Isled(call) => return bus::carry(&call).map_or_else(failed, |()| done("")),
            Deed::Screenshot => spawn(&["cosmic-screenshot".into()]).map(|()| done("")),
            Deed::Lock => run(&["loginctl", "lock-session"]),
            Deed::SignIn { ai, program } => return sign_in(&ai, &program),
            Deed::SetUp { model, next } => return set_up(&model, &next),
        };
        outcome.unwrap_or_else(|err| failed(format!("{err:#}")))
    }
}

/// What actions done on the way are, for the island: "Opening Files…", or how many there are.
pub fn describe(actions: &[Value]) -> String {
    let Some(first) = actions.first() else {
        return "Working\u{2026}".into();
    };
    let app = first["app"].as_str().unwrap_or("the app");
    let level = |what: &str| match first["level"].as_f64() {
        Some(level) => format!("Setting the {what} to {level}%"),
        None => format!("Changing the {what}"),
    };
    // On unless the action says off.
    let turning = |name: &str| {
        let on = first["on"].as_bool() != Some(false);
        format!("Turning {name} {}", if on { "on" } else { "off" })
    };
    let what = match first["type"].as_str().unwrap_or_default() {
        "open_app" => format!("Opening {app}"),
        "open_url" => "Opening the page".into(),
        "open_file" => "Opening the file".into(),
        "reveal_file" => "Showing the file in Files".into(),
        "open_folder" => "Opening the folder".into(),
        "chrome_profile" => "Opening Chrome".into(),
        "window" => "Moving the window".into(),
        "play_music" => "Playing music".into(),
        "media" => "Controlling the music".into(),
        "close_app" => format!("Closing {app}"),
        "volume" => level("volume"),
        "brightness" => level("brightness"),
        "wifi" => turning("Wi-Fi"),
        "bluetooth" => turning("Bluetooth"),
        "dnd" => turning("Do Not Disturb"),
        "dark_mode" => turning("dark style"),
        "power_mode" => "Switching the power mode".into(),
        "settings" => "Opening Settings".into(),
        "add_task" => "Adding a to-do".into(),
        "done_task" => "Ticking off the to-do".into(),
        "remove_task" => "Removing the to-do".into(),
        "add_event" => "Adding it to your calendar".into(),
        "remove_event" => "Removing the event".into(),
        "remind" => "Setting a reminder".into(),
        "cancel_reminder" => "Cancelling the reminder".into(),
        "focus" => "Starting the timer".into(),
        "terminal" => "Opening a terminal".into(),
        "run" => "Asking to run it".into(),
        "notifications" => "Opening your notifications".into(),
        "screenshot" => "Taking a screenshot".into(),
        "lock" => "Locking the screen".into(),
        "write" => "Typing it out".into(),
        _ => "Working on it".to_owned(),
    };
    match actions.len() {
        1 => format!("{what}\u{2026}"),
        more => format!("{what} and {} more\u{2026}", more - 1),
    }
}

// Commands.

/// What isled's runner wraps each command in (its tasks.rs); one to start must use exactly this.
const RUN: &str = r#"( eval "$1" ); printf '\n[isle-exit %d]\n' "$?""#;
/// As root: the same, its output written to the log by the user ($2, $3) rather than root.
const RUN_AS_ROOT: &str = r#"{ ( eval "$1" ); printf '\n[isle-exit %d]\n' "$?"; } 2>&1 | chroot --userspec="$2:$3" / tee -a -- "$4" >/dev/null"#;
/// The longest command a card offers.
const LONGEST: usize = 400;
/// The PATH a command gets ends in these; the user's own programs' folders may come before, never as root.
const SYSTEM_PATH: [&str; 7] = [
    "/usr/local/sbin",
    "/usr/local/bin",
    "/usr/sbin",
    "/usr/bin",
    "/sbin",
    "/bin",
    "/snap/bin",
];

/// Whose commands these are.
#[derive(Debug, Clone)]
pub struct User {
    home: String,
    cache: String,
    uid: u32,
    gid: u32,
}

impl User {
    pub fn read() -> Option<Self> {
        let home = dirs::home_dir()?;
        let cache = dirs::cache_dir()?;
        let own = std::fs::metadata("/proc/self").ok()?;
        Some(Self {
            home: home.to_str()?.to_owned(),
            cache: cache.to_str()?.to_owned(),
            uid: own.uid(),
            gid: own.gid(),
        })
    }
}

/// What starts the command `action` shows, if that is exactly what it starts: `systemd-run` with Isle's own options,
/// its log in Isle's cache, the command shown last. Nothing else starts, even if something posed as isled on the bus.
pub fn runnable(action: &Value, user: &User) -> Option<Vec<String>> {
    let argv: Vec<String> = serde_json::from_value(action["spawn"].clone()).ok()?;
    let command = action["command"].as_str()?;
    let end = argv.iter().position(|word| word == "--")?;
    let (options, rest) = (argv.get(1..end)?, &argv[end + 1..]);
    let root = !options.iter().any(|option| option == "--user");
    let asks_root = command.starts_with("sudo ");
    // As root it is shown with `sudo` and runs without it; one line, with nothing hidden.
    let most = if root { LONGEST + 5 } else { LONGEST };
    if argv[0] != "systemd-run" || root != asks_root || !shows_whole(command, most) {
        return None;
    }
    let bare = command.strip_prefix("sudo ").unwrap_or(command);
    let wrapper = if root { RUN_AS_ROOT } else { RUN };
    let head = ["bash", "-c", wrapper, "isle", bare];
    if rest.len() < head.len() || rest.iter().zip(head).any(|(word, own)| word != own) {
        return None;
    }
    let rest = &rest[head.len()..];
    let is_log = |path: &str| {
        let own = path.strip_prefix(&format!("{}/isle/runs/run-", user.cache));
        let name = own.and_then(|rest| rest.strip_suffix(".log"));
        name.is_some_and(is_word)
    };
    // As root the output reaches the log through the user, never a file root opens in their home.
    let logs = match rest {
        [] => !root,
        [uid, gid, log] => {
            root && *uid == user.uid.to_string() && *gid == user.gid.to_string() && is_log(log)
        }
        _ => false,
    };
    let fine = |option: &String| match option.split_once('=') {
        None => matches!(option.as_str(), "--user" | "--collect" | "--quiet"),
        Some(("--unit", name)) => name.strip_prefix("isle-run-").is_some_and(is_word),
        Some(("--working-directory", folder)) => !root && folder == user.home,
        Some(("--property", what)) => match what.split_once('=') {
            Some(("RuntimeMaxSec", seconds)) => {
                !seconds.is_empty() && seconds.bytes().all(|b| b.is_ascii_digit())
            }
            Some(("StandardOutput" | "StandardError", to)) => {
                !root && to.strip_prefix("append:").is_some_and(is_log)
            }
            _ => false,
        },
        Some(("--setenv", what)) => match what.split_once('=') {
            Some(("DEBIAN_FRONTEND" | "LANG", value)) => {
                let known = |c: char| c.is_ascii_alphanumeric() || "_.-".contains(c);
                value.chars().all(known)
            }
            Some(("PATH", path)) => is_path(path, root),
            _ => false,
        },
        _ => false,
    };
    (logs && options.iter().all(fine)).then_some(argv)
}

/// Letters, figures, "-" and "_", as in the names Isle gives.
fn is_word(text: &str) -> bool {
    let known = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '_';
    !text.is_empty() && text.chars().all(known)
}

/// The system's folders, after the user's own absolute ones; none of those as root.
fn is_path(path: &str, root: bool) -> bool {
    let all: Vec<&str> = path.split(':').collect();
    let Some(own) = all.strip_suffix(&SYSTEM_PATH) else {
        return false;
    };
    let plain = |folder: &&str| {
        folder.starts_with('/')
            && !folder.split('/').any(|part| part == "..")
            && !folder.contains('\n')
    };
    if root {
        own.is_empty()
    } else {
        own.iter().all(plain)
    }
}

/// Whether `text` shows as it is, whole, on one line of at most `most` characters.
fn shows_whole(text: &str, most: usize) -> bool {
    let hides = |c: char| {
        c.is_control()
            || matches!(c, '\u{ad}' | '\u{61c}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}'
                | '\u{2028}' | '\u{2029}' | '\u{2060}'..='\u{2069}' | '\u{feff}')
    };
    text.chars().count() <= most && !text.contains(hides)
}

/// The line `command` is typed into a terminal as, its lines joined by `&&` (a new line would be an Enter of its own);
/// none for one that its user could not see whole there.
fn terminal_line(command: &str) -> Option<String> {
    let lines = command.lines().map(str::trim);
    let line = lines
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join(" && ");
    shows_whole(&line, LONGEST).then_some(line)
}

/// Whether `argv` only stops one of Isle's commands.
fn stoppable(argv: &[String]) -> bool {
    let words: Vec<&str> = argv.iter().map(String::as_str).collect();
    match words.as_slice() {
        ["systemctl", "stop", unit] | ["systemctl", "--user", "stop", unit] => {
            unit.strip_prefix("isle-run-").is_some_and(is_word)
        }
        _ => false,
    }
}

/// Starts a command; as root, once the password dialog was answered.
fn start_unit(argv: &[String]) -> Outcome {
    match finish(argv) {
        Ok(_) => done("started"),
        Err(why) => {
            let refused = ["dismissed", "not authorized", "access denied"];
            let said = why.to_lowercase();
            if refused.iter().any(|word| said.contains(word)) {
                failed(format!("not started: the password was not given ({why})"))
            } else {
                failed(format!("not started: {why}"))
            }
        }
    }
}

/// Runs `argv` to its end: what it said, or the last line of why not.
fn finish(argv: &[String]) -> Result<String, String> {
    let output = Command::new(&argv[0])
        .args(&argv[1..])
        .stdin(Stdio::null())
        .output();
    match output {
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            Err(format!("{} is not installed", argv[0]))
        }
        Err(err) => Err(err.to_string()),
        Ok(output) if output.status.success() => {
            Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
        }
        Ok(output) => {
            let said = String::from_utf8_lossy(&output.stderr).trim().to_owned();
            let last = said.lines().last().map(str::to_owned);
            Err(last.unwrap_or_else(|| output.status.to_string()))
        }
    }
}

fn run(argv: &[&str]) -> anyhow::Result<Outcome> {
    let argv: Vec<String> = argv.iter().map(|word| (*word).to_owned()).collect();
    Ok(finish(&argv).map_or_else(failed, |_| done("")))
}

/// Starts `argv` as a unit of its own: it outlives the island, and may do what the island may not (sudo).
pub fn spawn(argv: &[String]) -> anyhow::Result<()> {
    let program = argv.first().context("nothing to run")?;
    let path = find_program(program).with_context(|| format!("{program} is not installed"))?;
    let unit = Command::new("systemd-run")
        .args(["--user", "--quiet", "--collect", "--slice=app.slice"])
        // What it opens goes on once it is done itself, as xdg-open is at once.
        .arg("--property=ExitType=cgroup")
        .arg("--")
        .arg(&path)
        .args(&argv[1..])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    if unit.is_ok_and(|status| status.success()) {
        return Ok(());
    }
    let mut child = Command::new(path)
        .args(&argv[1..])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    std::thread::spawn(move || child.wait());
    Ok(())
}

fn find_program(name: &str) -> Option<PathBuf> {
    let runs = |path: &Path| {
        let meta = path.metadata();
        meta.is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
    };
    if name.contains('/') {
        return Some(PathBuf::from(name)).filter(|path| runs(path));
    }
    let own = dirs::home_dir().map(|home| home.join(".local/bin"));
    let path = std::env::var_os("PATH").unwrap_or_else(|| "/usr/local/bin:/usr/bin:/bin".into());
    std::env::split_paths(&path)
        .chain(own)
        .map(|folder| folder.join(name))
        .find(|path| runs(path))
}

// Terminals.

/// COSMIC's own first, unless the user's choice can be told; each with what comes before the command.
const TERMINALS: [&[&str]; 12] = [
    &["xdg-terminal-exec"],
    &["cosmic-term", "-e"],
    &["ptyxis", "--"],
    &["kgx", "--"],
    &["gnome-terminal", "--"],
    &["konsole", "-e"],
    &["kitty"],
    &["alacritty", "-e"],
    &["ghostty", "-e"],
    &["wezterm", "start", "--"],
    &["foot"],
    &["x-terminal-emulator", "-e"],
];

/// Shows `$1` typed at a prompt, run once Enter is pressed (it can be edited first). Passed as an argument, the command
/// is never part of the script itself.
const TYPED: &str = r#"printf "\033[2mIsle: press Enter to run it, edit it first, or Ctrl+C to cancel.\033[0m\n"; read -r -e -i "$1" -p "$ " line && eval "$line"; exec bash"#;
/// Runs isle-setup-voice ($2…), then says what next ($1).
const SET_UP: &str = r#"next="$1"; shift; "$@" && printf "\nIsle: done. %s\n" "$next" || printf "\nIsle: that did not finish; run isle-setup-voice again.\n"; exec bash"#;

/// Runs `argv` in a new terminal; false where there is none.
fn in_terminal(argv: &[String]) -> bool {
    TERMINALS.iter().any(|terminal| {
        let words = terminal.iter().map(|word| (*word).to_owned());
        let whole: Vec<String> = words.chain(argv.iter().cloned()).collect();
        find_program(terminal[0]).is_some() && spawn(&whole).is_ok()
    })
}

fn type_in_terminal(command: &str) -> Outcome {
    match terminal_line(command) {
        // What its user could not read whole before pressing Enter is never typed, as a card never offers it.
        None => failed("not typed: it has hidden characters, or is too long to show whole"),
        Some(line) if line.is_empty() => failed("no command to type"),
        Some(line) => {
            let argv = ["bash", "-c", TYPED, "isle", &line].map(str::to_owned);
            if in_terminal(&argv) {
                done("typed into a terminal")
            } else {
                failed("no terminal app found")
            }
        }
    }
}

/// How each AI signs in, in a terminal.
fn signs_in(ai: &str) -> &'static [&'static str] {
    match ai {
        "claude" => &["claude"],
        "codex" => &["codex", "login"],
        "grok" => &["grok", "login"],
        "opencode" => &["opencode", "auth", "login"],
        // From inside, with its /login.
        "pi" => &["pi"],
        _ => &["agy"],
    }
}

/// Opens a terminal to sign in to `ai`, with its program where isled found it.
fn sign_in(ai: &str, found: &str) -> Outcome {
    let words = signs_in(ai);
    let named = Path::new(found)
        .file_name()
        .is_some_and(|name| name == words[0]);
    let program = find_program(if named { found } else { words[0] });
    let hint = if ai == "pi" {
        "Open a terminal, type \u{201c}pi\u{201d}, then \u{201c}/login\u{201d} to sign in, then ask again.".to_owned()
    } else {
        format!(
            "Open a terminal, type \u{201c}{}\u{201d} to sign in, then ask again.",
            words.join(" ")
        )
    };
    let Some(program) = program else {
        return failed(hint);
    };
    // Its own folder first, so one run by Node finds the Node beside it.
    let folder = program.parent().unwrap_or(Path::new("/usr/bin"));
    let path = std::env::var("PATH").unwrap_or_else(|_| "/usr/bin:/bin".into());
    let mut argv = vec![
        "env".to_owned(),
        format!("PATH={}:{path}", folder.display()),
    ];
    argv.push(program.to_string_lossy().into_owned());
    argv.extend(words[1..].iter().map(|word| (*word).to_owned()));
    if in_terminal(&argv) {
        done("")
    } else {
        failed(hint)
    }
}

/// Opens a terminal that downloads the speech `model`, and says what is `next`.
fn set_up(model: &str, next: &str) -> Outcome {
    let Some(program) = find_program("isle-setup-voice") else {
        return failed("Isle\u{2019}s isle-setup-voice is missing; install Isle again.");
    };
    let program = program.to_string_lossy();
    let mut argv = ["bash", "-c", SET_UP, "isle", next, &program]
        .map(str::to_owned)
        .to_vec();
    argv.extend((!model.is_empty()).then(|| model.to_owned()));
    if in_terminal(&argv) {
        done("")
    } else {
        failed("Open a terminal, type \u{201c}isle-setup-voice\u{201d}, then ask again.")
    }
}

// Apps, pages and files.

fn launch(app: &App) -> anyhow::Result<Outcome> {
    let argv = words(&app.exec, app);
    anyhow::ensure!(!argv.is_empty(), "{} has nothing to start", app.name);
    if app.terminal {
        anyhow::ensure!(in_terminal(&argv), "no terminal app found");
    } else {
        spawn(&argv)?;
    }
    Ok(done(format!("{} is starting", app.name)))
}

/// A desktop file's Exec as words, without the files it could be given.
fn words(exec: &str, app: &App) -> Vec<String> {
    let mut all = Vec::new();
    let mut word: Option<String> = None;
    let mut quoted = false;
    let mut chars = exec.chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => {
                quoted = !quoted;
                word.get_or_insert_default();
            }
            '\\' if quoted => word.get_or_insert_default().extend(chars.next()),
            '%' => match chars.next() {
                Some('%') => word.get_or_insert_default().push('%'),
                Some('c') => word.get_or_insert_default().push_str(&app.name),
                Some('i') if !app.icon.is_empty() => {
                    all.extend(["--icon".to_owned(), app.icon.clone()]);
                }
                _ => {}
            },
            c if c.is_whitespace() && !quoted => all.extend(word.take()),
            c => word.get_or_insert_default().push(c),
        }
    }
    all.extend(word);
    all
}

/// Opens `uri` in the user's own app for it.
fn open(uri: &str) -> anyhow::Result<()> {
    spawn(&["xdg-open".to_owned(), uri.to_owned()])
}

fn web(url: &str) -> anyhow::Result<Outcome> {
    let start = url.to_ascii_lowercase();
    if !["http:", "https:", "mailto:"]
        .iter()
        .any(|kind| start.starts_with(kind))
    {
        return Ok(failed("not a web address"));
    }
    open(url)?;
    Ok(done("opened in the browser"))
}

/// `path` from ~, or absolute, without "." and "..".
fn whole(path: &str) -> Option<PathBuf> {
    let home = dirs::home_dir()?;
    let path = path.trim();
    let path = match path.strip_prefix('~') {
        Some(rest) if rest.is_empty() || rest.starts_with('/') => {
            home.join(rest.trim_start_matches('/'))
        }
        _ => home.join(path),
    };
    let mut plain = PathBuf::new();
    for part in path.components() {
        match part {
            Component::ParentDir => {
                plain.pop();
            }
            Component::CurDir => {}
            part => plain.push(part),
        }
    }
    Some(plain)
}

/// `path` if the assistant may open or show it: in the user's home (no hidden part of it) or on another drive, never a
/// link; to open it, also nothing that would run.
fn allowed(path: &str, to_open: bool) -> Option<PathBuf> {
    if path.trim().is_empty() {
        return None;
    }
    let path = whole(path)?;
    let home = dirs::home_dir()?;
    // Where the folders above it really are: /home itself is a link on some systems.
    let real = |folder: &Path| {
        Some(
            folder
                .canonicalize()
                .ok()?
                .join(path.strip_prefix(folder).ok()?),
        )
    };
    let expected = match path.strip_prefix(&home) {
        Ok(inside) => {
            let hidden = |part: Component| part.as_os_str().to_string_lossy().starts_with('.');
            if inside.as_os_str().is_empty() || inside.components().any(hidden) {
                return None;
            }
            real(&home)?
        }
        Err(_) => {
            let drives = ["/media", "/mnt", "/run/media"].map(Path::new);
            let inside = |drive: &&Path| path.starts_with(drive) && path != **drive;
            real(drives.into_iter().find(inside)?)?
        }
    };
    // Nor through a link: it may lead anywhere.
    if path.canonicalize().ok()? != expected {
        return None;
    }
    let meta = path.symlink_metadata().ok()?;
    if to_open && !meta.is_dir() && runs(&path, meta.permissions().mode()) {
        return None;
    }
    Some(path)
}

/// Whether opening the file could run it. Documents and media open in a viewer whatever their permissions (files on
/// other drives often look executable).
fn runs(path: &Path, mode: u32) -> bool {
    const VIEWED: [&str; 38] = [
        "txt", "md", "csv", "log", "json", "xml", "html", "htm", "pdf", "epub", "odt", "ods",
        "odp", "doc", "docx", "xls", "xlsx", "ppt", "pptx", "rtf", "png", "jpg", "jpeg", "gif",
        "webp", "svg", "bmp", "heic", "avif", "mp3", "flac", "ogg", "opus", "wav", "m4a", "mp4",
        "mkv", "webm",
    ];
    const RUNS: [&str; 22] = [
        "desktop",
        "jar",
        "exe",
        "msi",
        "bat",
        "com",
        "deb",
        "rpm",
        "appimage",
        "sh",
        "bash",
        "zsh",
        "fish",
        "py",
        "pl",
        "rb",
        "php",
        "so",
        "run",
        "bin",
        "flatpakref",
        "ps1",
    ];
    let ending = path
        .extension()
        .map(|ending| ending.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    if VIEWED.contains(&ending.as_str()) {
        return false;
    }
    if RUNS.contains(&ending.as_str()) || mode & 0o111 != 0 {
        return true;
    }
    // By what is in it, whatever it is called.
    let mut start = [0; 4];
    let read = std::fs::File::open(path)
        .and_then(|mut file| std::io::Read::read(&mut file, &mut start))
        .unwrap_or(0);
    start[..read].starts_with(b"#!")
        || start[..read].starts_with(b"\x7fELF")
        || start[..read].starts_with(b"MZ")
}

fn folder(path: &str) -> anyhow::Result<Outcome> {
    let mut folder = whole(path).context("no home folder")?;
    // One that isn't there: the nearest that is.
    while !folder.is_dir() && folder.pop() {}
    open(&files::uri(&folder))?;
    Ok(done(format!("opened {}", folder.display())))
}

/// Shows the file selected in the file manager; where that can't, its folder.
fn reveal(path: &Path) -> anyhow::Result<Outcome> {
    let shown = on_bus(async |bus: &zbus::Connection| {
        let name = "org.freedesktop.FileManager1";
        let uris = vec![files::uri(path)];
        bus.call_method(
            Some(name),
            "/org/freedesktop/FileManager1",
            Some(name),
            "ShowItems",
            &(uris, ""),
        )
        .await?;
        Ok(())
    });
    if shown.is_err() {
        open(&files::uri(path.parent().unwrap_or(path)))?;
    }
    Ok(done("shown in Files"))
}

fn chrome(profile: &str) -> anyhow::Result<Outcome> {
    let known = |c: char| c.is_alphanumeric() || "_ .-".contains(c);
    if profile.is_empty() || !profile.chars().all(known) {
        return Ok(failed("not a profile name"));
    }
    let names = [
        "google-chrome",
        "google-chrome-stable",
        "chromium",
        "chromium-browser",
    ];
    let Some(browser) = names.into_iter().find(|name| find_program(name).is_some()) else {
        return Ok(failed("neither Chrome nor Chromium is installed"));
    };
    spawn(&[browser.to_owned(), format!("--profile-directory={profile}")])?;
    Ok(done(""))
}

/// Plays `uri` in Spotify, started first if need be; without one Spotify opens on a search, and without Spotify a
/// browser does.
fn music(query: &str, uri: &str) -> anyhow::Result<Outcome> {
    let spotify = crate::apps::all(&[]).into_iter().find(|app| {
        let id = app.id.to_lowercase();
        id == "spotify.desktop" || id == "com.spotify.client.desktop"
    });
    if query.is_empty() && (uri.is_empty() || spotify.is_none()) {
        return Ok(failed("nothing was named to play"));
    }
    if spotify.is_none() {
        open(&format!(
            "https://music.youtube.com/search?q={}",
            escaped(query)
        ))?;
        return Ok(done(
            "Spotify is not installed: searched YouTube Music in the browser",
        ));
    }
    if uri.is_empty() {
        open(&format!("spotify:search:{}", escaped(query)))?;
        return Ok(done("searched Spotify"));
    }
    let player = "org.mpris.MediaPlayer2.spotify";
    let play = || {
        on_bus(async |bus: &zbus::Connection| {
            let path = "/org/mpris/MediaPlayer2";
            let on = "org.mpris.MediaPlayer2.Player";
            bus.call_method(Some(player), path, Some(on), "OpenUri", &(uri,))
                .await?;
            Ok(())
        })
    };
    if play().is_err() {
        // Started by its own address it shows it, and once it is there it plays it.
        open(uri)?;
        for _ in 0..10 {
            std::thread::sleep(Duration::from_millis(1200));
            if play().is_ok() {
                break;
            }
        }
    }
    Ok(done("playing in Spotify"))
}

/// `text` as part of an address.
fn escaped(text: &str) -> String {
    let mut all = String::new();
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.~".contains(&byte) {
            all.push(char::from(byte));
        } else {
            all.push_str(&format!("%{byte:02X}"));
        }
    }
    all
}

// The computer.

/// Runs `work` with the user's bus.
fn on_bus<R>(work: impl AsyncFnOnce(&zbus::Connection) -> anyhow::Result<R>) -> anyhow::Result<R> {
    with_bus(false, work)
}

fn with_bus<R>(
    system: bool,
    work: impl AsyncFnOnce(&zbus::Connection) -> anyhow::Result<R>,
) -> anyhow::Result<R> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    runtime.block_on(async {
        let bus = if system {
            zbus::Connection::system().await?
        } else {
            zbus::Connection::session().await?
        };
        tokio::time::timeout(Duration::from_secs(10), work(&bus))
            .await
            .context("no answer")?
    })
}

fn brightness(level: Level) -> anyhow::Result<Outcome> {
    let name = "com.system76.CosmicSettingsDaemon";
    on_bus(async |bus: &zbus::Connection| {
        let daemon =
            zbus::Proxy::new(bus, name, "/com/system76/CosmicSettingsDaemon", name).await?;
        let most: i32 = daemon.get_property("MaxDisplayBrightness").await?;
        let now: i32 = daemon.get_property("DisplayBrightness").await?;
        if most <= 0 || now < 0 {
            return Ok(failed("this screen's brightness can't be set"));
        }
        let percent = match level {
            Level::To(percent) => percent,
            Level::By(more) => f64::from(now) / f64::from(most) * 100.0 + more,
        };
        let to = (percent.clamp(1.0, 100.0) / 100.0 * f64::from(most)).round() as i32;
        daemon
            .set_property("DisplayBrightness", to.max(1))
            .await
            .map_err(anyhow::Error::from)?;
        Ok(done(""))
    })
}

fn bluetooth(on: bool) -> anyhow::Result<Outcome> {
    // Blocked, as in flight mode, it can't be turned on.
    if on {
        finish(&["rfkill", "unblock", "bluetooth"].map(str::to_owned)).ok();
    }
    type Objects =
        HashMap<zbus::zvariant::OwnedObjectPath, HashMap<String, HashMap<String, OwnedValue>>>;
    with_bus(true, async |bus: &zbus::Connection| {
        let manager = "org.freedesktop.DBus.ObjectManager";
        let answer = bus
            .call_method(
                Some("org.bluez"),
                "/",
                Some(manager),
                "GetManagedObjects",
                &(),
            )
            .await?;
        let objects: Objects = answer.body().deserialize()?;
        let mut found = false;
        for (path, kinds) in objects {
            if kinds.contains_key("org.bluez.Adapter1") {
                let adapter =
                    zbus::Proxy::new(bus, "org.bluez", path, "org.bluez.Adapter1").await?;
                adapter
                    .set_property("Powered", on)
                    .await
                    .map_err(anyhow::Error::from)?;
                found = true;
            }
        }
        Ok(if found {
            done("")
        } else {
            failed("this computer has no Bluetooth")
        })
    })
}

fn power(mode: &str) -> anyhow::Result<Outcome> {
    if !["power-saver", "balanced", "performance"].contains(&mode) {
        return Ok(failed("the mode is power-saver, balanced or performance"));
    }
    if find_program("powerprofilesctl").is_none() {
        return Ok(failed(
            "power-profiles-daemon is not installed, so there are no power modes to switch",
        ));
    }
    let argv = ["powerprofilesctl", "set", mode].map(str::to_owned);
    // Not every computer has a performance mode.
    Ok(finish(&argv).map_or_else(failed, |_| done(format!("power mode is now {mode}"))))
}

/// COSMIC's settings on `panel`, as the assistant knows it from every desktop.
fn settings(panel: &str) -> anyhow::Result<Outcome> {
    let page = match panel {
        "wifi" => "wireless",
        "bluetooth" => "bluetooth",
        "display" => "displays",
        "sound" => "sound",
        "power" => "power",
        "background" => "wallpaper",
        "network" => "network",
        "keyboard" => "keyboard",
        "mouse" => "mouse",
        "applications" => "applications",
        "system" => "system",
        _ => "",
    };
    let mut argv = vec!["cosmic-settings".to_owned()];
    argv.extend((!page.is_empty()).then(|| page.to_owned()));
    spawn(&argv)?;
    Ok(if page.is_empty() {
        done("COSMIC's Settings are open; they have no such page to open at")
    } else {
        done("")
    })
}

#[cfg(test)]
pub mod tests {
    use serde_json::json;

    use super::*;

    /// `command` as isled hands it out, id and all, for `user`.
    pub fn shown(command: &str, user: &User) -> Value {
        let home = format!("--working-directory={}", user.home);
        json!({"type": "run", "id": "7", "command": command, "why": "Tidy up", "spawn": [
            "systemd-run", "--user", "--unit=isle-run-7", "--collect", &home,
            "--", "bash", "-c", RUN, "isle", command,
        ]})
    }

    fn user() -> User {
        User {
            home: "/home/mo".into(),
            cache: "/home/mo/.cache".into(),
            uid: 1000,
            gid: 1000,
        }
    }

    const PATH: &str = "/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin:/snap/bin";

    fn own(command: &str) -> Value {
        let log = "append:/home/mo/.cache/isle/runs/run-7.log";
        json!({"command": command, "spawn": [
            "systemd-run", "--user", "--unit=isle-run-7", "--collect", "--quiet",
            "--property=RuntimeMaxSec=3600", format!("--property=StandardOutput={log}"),
            format!("--property=StandardError={log}"), "--working-directory=/home/mo",
            "--setenv=LANG=en_US.UTF-8", format!("--setenv=PATH=/home/mo/.local/bin:{PATH}"),
            "--", "bash", "-c", RUN, "isle", command,
        ]})
    }

    fn roots(command: &str) -> Value {
        json!({"command": format!("sudo {command}"), "spawn": [
            "systemd-run", "--unit=isle-run-8", "--collect", "--quiet",
            "--setenv=DEBIAN_FRONTEND=noninteractive", format!("--setenv=PATH={PATH}"),
            "--", "bash", "-c", RUN_AS_ROOT, "isle", command, "1000", "1000",
            "/home/mo/.cache/isle/runs/run-8.log",
        ]})
    }

    /// `action` with one of its words another.
    fn with(mut action: Value, word: &str, other: &str) -> Value {
        let words = action["spawn"].as_array_mut().unwrap();
        let at = words.iter().position(|w| w == word).unwrap();
        words[at] = other.into();
        action
    }

    #[test]
    fn only_the_command_shown_starts() {
        let user = user();
        assert!(runnable(&own("flatpak update -y"), &user).is_some());
        assert!(runnable(&roots("dnf install -y mpv"), &user).is_some());
        let other = with(own("ls"), "ls", "rm -rf ~");
        assert_eq!(runnable(&other, &user), None);
        // One for root is shown as one, and the other way round.
        let hidden = with(roots("ls"), "--quiet", "--user");
        assert_eq!(runnable(&hidden, &user), None);
        let mut quiet = roots("ls");
        quiet["command"] = "ls".into();
        assert_eq!(runnable(&quiet, &user), None);
        // Neither other options, nor other places.
        for (word, instead) in [
            ("--quiet", "--property=ExecStartPre=/bin/sh"),
            ("--quiet", "--uid=0"),
            ("--unit=isle-run-7", "--unit=sshd"),
            ("--working-directory=/home/mo", "--working-directory=/etc"),
            ("--setenv=LANG=en_US.UTF-8", "--setenv=LD_PRELOAD=/tmp/x.so"),
            ("bash", "sh"),
            ("systemd-run", "/tmp/systemd-run"),
        ] {
            assert_eq!(
                runnable(&with(own("ls"), word, instead), &user),
                None,
                "{instead}"
            );
        }
        let log = "/home/mo/.cache/isle/runs/run-8.log";
        for path in ["/etc/passwd", "/home/mo/.cache/isle/runs/run-../../x.log"] {
            assert_eq!(runnable(&with(roots("ls"), log, path), &user), None);
        }
        let path = format!("--setenv=PATH={PATH}");
        let mine = format!("--setenv=PATH=/home/mo/bin:{PATH}");
        assert_eq!(runnable(&with(roots("ls"), &path, &mine), &user), None);
        assert_eq!(runnable(&own("ls\nrm -rf ~"), &user), None);
        assert_eq!(runnable(&own("ls \u{202e}~ fr- mr"), &user), None);
        assert_eq!(runnable(&json!({"command": "ls"}), &user), None);
    }

    #[test]
    fn only_isles_commands_are_stopped() {
        let words = |text: &str| -> Vec<String> { text.split(' ').map(str::to_owned).collect() };
        assert!(stoppable(&words("systemctl --user stop isle-run-7")));
        assert!(stoppable(&words("systemctl stop isle-run-7")));
        assert!(!stoppable(&words("systemctl stop sshd")));
        assert!(!stoppable(&words("systemctl --now stop isle-run-7")));
        assert!(!stoppable(&[]));
    }

    #[test]
    fn what_is_typed_into_a_terminal_can_be_read_first() {
        assert_eq!(
            terminal_line("cd ~\n\n  gh auth login ").as_deref(),
            Some("cd ~ && gh auth login")
        );
        assert_eq!(terminal_line("ls \u{200b}"), None);
        assert_eq!(terminal_line(&"x".repeat(401)), None);
    }

    #[test]
    fn a_desktop_files_command_loses_its_placeholders() {
        let app = App {
            name: "Night Sky".into(),
            icon: "sky".into(),
            ..App::default()
        };
        let line = r#"/usr/bin/flatpak run --file-forwarding "org.a b" --name=%c %i @@u %U @@ 5%%"#;
        assert_eq!(
            words(line, &app),
            [
                "/usr/bin/flatpak",
                "run",
                "--file-forwarding",
                "org.a b",
                "--name=Night Sky",
                "--icon",
                "sky",
                "@@u",
                "@@",
                "5%"
            ]
        );
    }

    #[test]
    fn what_would_run_is_not_opened() {
        let folder = std::env::temp_dir().join(format!("isle-deeds-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let file = |name: &str, text: &str| {
            let path = folder.join(name);
            std::fs::write(&path, text).unwrap();
            path
        };
        assert!(!runs(&file("notes", "Bread"), 0o644));
        assert!(!runs(&file("photo.jpg", "x"), 0o755));
        assert!(runs(&file("tool", "Bread"), 0o755));
        assert!(runs(&file("hidden", "#!/bin/sh"), 0o644));
        assert!(runs(&file("app.desktop", "[Desktop Entry]"), 0o644));
        std::fs::remove_dir_all(&folder).unwrap();
        // Outside the home folder and other drives, or hidden: not even shown.
        assert_eq!(allowed("/etc/passwd", false), None);
        assert_eq!(allowed("~/.ssh/id_ed25519", false), None);
        assert_eq!(allowed("~/x/../../../etc/passwd", false), None);
        assert_eq!(allowed("  ", false), None);
    }

    #[test]
    fn what_it_does_is_said() {
        let say = |all: Value| describe(all.as_array().unwrap());
        assert_eq!(
            say(json!([{"type": "open_app", "app": "Files"}])),
            "Opening Files\u{2026}"
        );
        assert_eq!(
            say(json!([{"type": "wifi", "on": false}, {"type": "lock"}])),
            "Turning Wi-Fi off and 1 more\u{2026}"
        );
        assert_eq!(
            say(json!([{"type": "volume", "level": 30}])),
            "Setting the volume to 30%\u{2026}"
        );
        assert_eq!(say(json!([])), "Working\u{2026}");
    }
}

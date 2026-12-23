// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 zickrian

//! `isle-cosmic --setup` and `--undo`: makes room for the island in the user's COSMIC, and puts all of it back. COSMIC
//! follows its settings' files, so either shows at once. Nothing outside the user's home folder changes.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::Context;
use ron::value::RawValue;
use serde::{Deserialize, Deserializer, Serialize};

use crate::focus::Claim;
use crate::settings::{NOTIFICATIONS, Notices, cosmic, cosmic_folders};

const PANEL: &str = "com.system76.CosmicPanel.Panel";
const CLOCK: &str = "com.system76.CosmicAppletTime";
const SHORTCUTS: &str = "com.system76.CosmicSettings.Shortcuts";
const CENTER: &str = "plugins_center";
const WINGS: &str = "plugins_wings";
const SHOWN: &str = "max_notifications";
const CUSTOM: &str = "custom";

/// Sets Isle up, or says that it is.
pub fn setup() -> anyhow::Result<()> {
    let desk = Desk::of_user()?;
    let done = desk.setup()?;
    if done.is_empty() {
        println!("Isle was set up already; COSMIC's settings stay as they are.");
    }
    for line in done {
        println!("- {line}");
    }
    let on = systemctl(&["daemon-reload"])
        && systemctl(&["enable", "--quiet", "isled.service", "isle-cosmic.service"]);
    if on && systemctl(&["--quiet", "is-active", "cosmic-session.target"]) {
        // Started by name: D-Bus may not have noticed yet that it could start isled itself.
        let served = systemctl(&["start", "isled.service"]);
        systemctl(&["restart", "isle-cosmic.service"]);
        println!("Isle is at the top of your screen.");
        if !served {
            println!("But its service didn't start. This says why: systemctl --user status isled");
        }
    } else if on {
        println!("Isle comes with your next COSMIC session.");
    } else {
        println!(
            "Isle could not be turned on here. In a COSMIC session, run: \
             systemctl --user enable --now isled isle-cosmic"
        );
    }
    println!("To put COSMIC back as it was: isle-cosmic --undo");
    Ok(())
}

/// Turns the island off and puts COSMIC's settings back.
pub fn undo() -> anyhow::Result<()> {
    systemctl(&["disable", "--now", "--quiet", "isle-cosmic.service"]);
    // Do Not Disturb, turned on for a focus session, would stay.
    if let (Some(false), _) = Claim::load().step(None, Notices::load().do_not_disturb) {
        Notices::set_quiet(false)?;
    }
    Claim::None.save();
    let done = Desk::of_user()?.undo()?;
    if done.is_empty() {
        println!("Isle had changed nothing in COSMIC's settings.");
    }
    for line in done {
        println!("- {line}");
    }
    println!("Isle is off. To have it again: isle-cosmic --setup");
    Ok(())
}

/// Starts the island for this session, as it is after setting it up.
pub fn start() -> anyhow::Result<()> {
    anyhow::ensure!(
        systemctl(&["start", "isle-cosmic.service"]),
        "the island isn't running, and could not be started: run isle-cosmic --setup"
    );
    Ok(())
}

/// What isled says for a bug report.
pub fn report() -> String {
    let beside = std::env::current_exe().ok().and_then(|exe| {
        let isled = exe.parent()?.join("isled");
        isled.exists().then_some(isled)
    });
    let isled = beside.unwrap_or_else(|| "isled".into());
    let said = match Command::new(isled).arg("--report").output() {
        Ok(output) => String::from_utf8_lossy(&output.stdout).into_owned(),
        Err(err) => format!("isled could not be asked: {err}\n"),
    };
    format!("Isle on COSMIC {}\n\n{said}", env!("CARGO_PKG_VERSION"))
}

fn systemctl(what: &[&str]) -> bool {
    Command::new("systemctl")
        .arg("--user")
        .args(what)
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

/// A setting of COSMIC's that Isle changed: what the user's file held (none: there was none), and what Isle wrote.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Change {
    of: String,
    name: String,
    before: Option<String>,
    after: String,
}

/// The user's COSMIC.
struct Desk {
    /// Where the user's own settings are, then the system's.
    folders: Vec<PathBuf>,
    /// What Isle changed is kept here until it is undone.
    kept: PathBuf,
    /// What the shortcut runs.
    opens: String,
}

impl Desk {
    fn of_user() -> anyhow::Result<Self> {
        let program = std::env::current_exe().context("where is isle-cosmic?")?;
        Ok(Self {
            folders: cosmic_folders(),
            kept: dirs::data_dir()
                .context("no home folder")?
                .join("isle/cosmic-setup.json"),
            opens: opens(&program),
        })
    }

    /// What was changed, in words; nothing where Isle was set up before: what the user made of it since is theirs.
    fn setup(&self) -> anyhow::Result<Vec<String>> {
        if self.kept.exists() {
            return self.catch_up();
        }
        let mut said = Vec::new();
        let mut changes = Vec::new();
        let mut change = |of: &str, name: &str, after: String| {
            changes.push(Change {
                of: of.into(),
                name: name.into(),
                before: std::fs::read_to_string(self.file(of, name)).ok(),
                after,
            });
        };
        if let Some(center) = self.center()
            && center.iter().any(|applet| applet == CLOCK)
        {
            let rest: Vec<_> = center.iter().filter(|applet| *applet != CLOCK).collect();
            change(PANEL, CENTER, ron::to_string(&Some(rest))?);
            said.push("COSMIC's clock left the middle of the panel: the island has one.".into());
        }
        if cosmic(&self.folders, NOTIFICATIONS, SHOWN).is_none_or(|most| most.trim() != "0") {
            change(NOTIFICATIONS, SHOWN, "0".into());
            said.push(
                "Notifications pop up in the island; COSMIC's panel still lists them.".into(),
            );
        }
        match self.with_shortcuts() {
            Ok((custom, given)) => {
                for keys in &KEYS {
                    said.push(if given.contains(&keys.name) {
                        format!("{} {}.", keys.name, keys.does)
                    } else {
                        format!(
                            "{} is taken, so it does not do it: {}. One of your shortcuts can run: {}",
                            keys.name,
                            keys.does,
                            self.runs(keys)
                        )
                    });
                }
                if !given.is_empty() {
                    change(SHORTCUTS, CUSTOM, custom);
                }
            }
            Err(err) => said.push(format!(
                "Your shortcuts could not be read ({err:#}), so none was added."
            )),
        }
        // Kept first: whatever stops this half-way can be undone.
        write(&self.kept, &serde_json::to_string_pretty(&changes)?)?;
        for change in &changes {
            write(&self.file(&change.of, &change.name), &change.after)?;
        }
        Ok(said)
    }

    /// Set up by an Isle before the assistant: its shortcut is added, once.
    fn catch_up(&self) -> anyhow::Result<Vec<String>> {
        let mut changes = self.changes()?;
        let custom = changes.iter().position(|change| change.name == CUSTOM);
        let talks = &KEYS[1];
        if custom.is_some_and(|at| changes[at].after.contains(talks.page)) {
            return Ok(Vec::new());
        }
        // Not where it is taken, or the shortcuts can't be read: each update looks again.
        let Ok(Some(with)) = self.with_shortcut(talks) else {
            return Ok(Vec::new());
        };
        let file = self.file(SHORTCUTS, CUSTOM);
        let now = std::fs::read_to_string(&file).ok();
        match custom {
            Some(at) if now.as_deref() == Some(changes[at].after.as_str()) => {
                changes[at].after.clone_from(&with);
            }
            at => {
                // The user made more of it since: that is what comes back.
                if let Some(at) = at {
                    changes.remove(at);
                }
                let before = now.map(|now| self.without(&now).unwrap_or(now));
                changes.push(Change {
                    of: SHORTCUTS.into(),
                    name: CUSTOM.into(),
                    before,
                    after: with.clone(),
                });
            }
        }
        write(&self.kept, &serde_json::to_string_pretty(&changes)?)?;
        write(&file, &with)?;
        Ok(vec![format!("{} {}.", talks.name, talks.does)])
    }

    /// What Isle changed.
    fn changes(&self) -> anyhow::Result<Vec<Change>> {
        let text = std::fs::read_to_string(&self.kept)?;
        serde_json::from_str(&text)
            .with_context(|| format!("{} can't be read", self.kept.display()))
    }

    /// Puts back what Isle changed. A setting the user changed since keeps their change, without Isle's part in it.
    fn undo(&self) -> anyhow::Result<Vec<String>> {
        if !self.kept.exists() {
            return Ok(Vec::new());
        }
        let changes = self.changes()?;
        let mut said = Vec::new();
        for change in changes {
            let file = self.file(&change.of, &change.name);
            let now = std::fs::read_to_string(&file).ok();
            if now.as_deref().map(str::trim) == Some(change.after.trim()) {
                match &change.before {
                    Some(before) => write(&file, before)?,
                    None => std::fs::remove_file(&file)?,
                }
            } else {
                match change.name.as_str() {
                    CENTER if !self.has_clock() => {
                        let mut center = self.center().unwrap_or_default();
                        center.insert(0, CLOCK.into());
                        write(&file, &ron::to_string(&Some(center))?)?;
                    }
                    CUSTOM => {
                        if let Some(rest) = now.as_deref().and_then(|text| self.without(text)) {
                            write(&file, &rest)?;
                        }
                    }
                    _ => continue,
                }
            }
            said.push(
                match change.name.as_str() {
                    CENTER => "COSMIC's clock is back in the panel.",
                    SHOWN => "COSMIC shows notifications again.",
                    _ => "Isle's shortcuts are gone.",
                }
                .into(),
            );
        }
        std::fs::remove_file(&self.kept)?;
        Ok(said)
    }

    fn file(&self, of: &str, name: &str) -> PathBuf {
        self.folders[0].join(of).join("v1").join(name)
    }

    /// The applets in the middle of the panel, where it is at the top of the screen.
    fn center(&self) -> Option<Vec<String>> {
        let anchor = cosmic(&self.folders, PANEL, "anchor");
        if anchor.is_some_and(|anchor| anchor.trim() != "Top") {
            return None;
        }
        ron::from_str::<Option<Vec<String>>>(&cosmic(&self.folders, PANEL, CENTER)?).ok()?
    }

    /// Whether the clock is in the panel, wherever; so too where that can't be told.
    fn has_clock(&self) -> bool {
        [CENTER, WINGS].iter().any(|name| {
            cosmic(&self.folders, PANEL, name).is_some_and(|applets| applets.contains(CLOCK))
        })
    }

    /// The user's shortcuts with Isle's, and which of those are free.
    fn with_shortcuts(&self) -> anyhow::Result<(String, Vec<&'static str>)> {
        let mut custom = self.shortcuts(CUSTOM)?;
        let own = self.shortcuts("defaults")?;
        let mut given = Vec::new();
        for keys in &KEYS {
            if !custom.taken(keys) && !own.taken(keys) {
                custom.add(keys, &self.runs(keys))?;
                given.push(keys.name);
            }
        }
        Ok((custom.text(), given))
    }

    /// The user's shortcuts with this one; none where its keys do something already.
    fn with_shortcut(&self, keys: &Own) -> anyhow::Result<Option<String>> {
        let mut custom = self.shortcuts(CUSTOM)?;
        if custom.taken(keys) || self.shortcuts("defaults")?.taken(keys) {
            return Ok(None);
        }
        custom.add(keys, &self.runs(keys))?;
        Ok(Some(custom.text()))
    }

    fn runs(&self, keys: &Own) -> String {
        format!("{} {}", self.opens, keys.page).trim().to_owned()
    }

    fn shortcuts(&self, name: &str) -> anyhow::Result<Shortcuts> {
        match cosmic(&self.folders, SHORTCUTS, name) {
            Some(text) if !text.trim().is_empty() => Ok(ron::from_str(&text)?),
            _ => Ok(Shortcuts::default()),
        }
    }

    /// The shortcuts in `text` without Isle's; none where there is none of Isle's.
    fn without(&self, text: &str) -> Option<String> {
        let mut custom: Shortcuts = ron::from_str(text).ok()?;
        let before = custom.0.len();
        custom.0.retain(|_, action| {
            !matches!(ron::from_str(action), Ok(Action::Spawn(command)) if KEYS.iter().any(|keys| command == self.runs(keys)))
        });
        (custom.0.len() < before).then(|| custom.text())
    }
}

/// What a shell runs to open the island. The whole path: COSMIC may not look in the user's own `bin`.
fn opens(program: &Path) -> String {
    let path = program.to_string_lossy();
    let plain = |c: char| c.is_ascii_alphanumeric() || "/._-+".contains(c);
    if program.starts_with("/usr/bin") {
        "isle-cosmic --open".into()
    } else if path.chars().all(plain) {
        format!("{path} --open")
    } else {
        format!("'{}' --open", path.replace('\'', r"'\''"))
    }
}

/// Written whole or not at all, beside COSMIC's settings and not among them until it is.
fn write(file: &Path, text: &str) -> anyhow::Result<()> {
    let inside = file.parent().context("no folder")?;
    std::fs::create_dir_all(inside)?;
    let beside = inside.parent().unwrap_or(inside);
    let new = beside.join(format!(".isle-{}", std::process::id()));
    std::fs::write(&new, text)
        .and_then(|()| std::fs::rename(&new, file))
        .with_context(|| format!("could not write {}", file.display()))
}

/// COSMIC's shortcuts as they are written, each key and what it does: Isle knows few of them and changes none.
#[derive(Debug, Default)]
struct Shortcuts(BTreeMap<String, String>);

impl<'de> Deserialize<'de> for Shortcuts {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Pairs;
        impl<'de> serde::de::Visitor<'de> for Pairs {
            type Value = Shortcuts;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("a map of shortcuts")
            }
            fn visit_map<M: serde::de::MapAccess<'de>>(
                self,
                mut map: M,
            ) -> Result<Shortcuts, M::Error> {
                let mut all = Shortcuts::default();
                while let Some((keys, action)) = map.next_entry::<&RawValue, &RawValue>()? {
                    let text = |raw: &RawValue| raw.get_ron().trim().to_owned();
                    all.0.insert(text(keys), text(action));
                }
                Ok(all)
            }
        }
        deserializer.deserialize_map(Pairs)
    }
}

/// One of Isle's shortcuts: its keys, what it opens, and what it does in words.
struct Own {
    name: &'static str,
    modifiers: &'static [Modifier],
    key: &'static str,
    page: &'static str,
    title: &'static str,
    does: &'static str,
}

/// COSMIC has GNOME's Super+I for its windows.
const KEYS: [Own; 2] = [
    Own {
        name: "Super+N",
        modifiers: &[Modifier::Super],
        key: "n",
        page: "",
        title: "Isle",
        does: "opens the island",
    },
    Own {
        name: TALKS,
        modifiers: &[Modifier::Super, Modifier::Shift],
        key: "n",
        page: "assistant",
        title: "Isle's assistant",
        does: "opens Isle's assistant",
    },
];

/// The assistant's shortcut.
pub const TALKS: &str = "Super+Shift+N";

/// The keys of a shortcut, as far as Isle asks.
#[derive(Deserialize)]
struct Keys {
    #[serde(default)]
    modifiers: Vec<Modifier>,
    #[serde(default)]
    key: String,
}

#[derive(Debug, Clone, Copy, Deserialize, PartialEq)]
enum Modifier {
    Ctrl,
    Alt,
    Shift,
    Super,
}

#[derive(Deserialize)]
enum Action {
    Spawn(String),
}

impl Shortcuts {
    /// Whether these keys do something already.
    fn taken(&self, own: &Own) -> bool {
        self.0.keys().any(|keys| {
            ron::from_str::<Keys>(keys).is_ok_and(|keys| {
                keys.modifiers.len() == own.modifiers.len()
                    && own
                        .modifiers
                        .iter()
                        .all(|held| keys.modifiers.contains(held))
                    && keys.key.eq_ignore_ascii_case(own.key)
            })
        })
    }

    fn add(&mut self, own: &Own, runs: &str) -> anyhow::Result<()> {
        let held: Vec<String> = own.modifiers.iter().map(|m| format!("{m:?}")).collect();
        let keys = format!(
            "(modifiers: [{}], key: {:?}, description: Some({:?}))",
            held.join(", "),
            own.key,
            own.title
        );
        self.0
            .insert(keys, format!("Spawn({})", ron::to_string(runs)?));
        Ok(())
    }

    fn text(&self) -> String {
        let mut text = String::from("{\n");
        for (keys, action) in &self.0 {
            text.push_str(&format!("    {keys}: {action},\n"));
        }
        text + "}"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DEFAULT: &str = r#"Some(["com.system76.CosmicAppletTime"])"#;

    /// A user's COSMIC as it comes, in a folder of its own.
    struct Home(PathBuf, Desk);

    impl Home {
        fn new(name: &str) -> Self {
            let root =
                std::env::temp_dir().join(format!("isle-cosmic-{name}-{}", std::process::id()));
            let desk = Desk {
                folders: vec![root.join("user"), root.join("system")],
                kept: root.join("isle/cosmic-setup.json"),
                opens: "isle-cosmic --open".into(),
            };
            let home = Self(root, desk);
            home.put("system", PANEL, CENTER, DEFAULT);
            home.put("system", PANEL, "anchor", "Top");
            home.put(
                "system",
                SHORTCUTS,
                "defaults",
                r#"{ (modifiers: [Super], key: "q"): Close, (modifiers: [Super]): System(Launcher), }"#,
            );
            home
        }

        fn put(&self, whose: &str, of: &str, name: &str, text: &str) {
            let folder = self.0.join(whose).join(of).join("v1");
            std::fs::create_dir_all(&folder).unwrap();
            std::fs::write(folder.join(name), text).unwrap();
        }

        fn user(&self, of: &str, name: &str) -> Option<String> {
            std::fs::read_to_string(self.1.file(of, name)).ok()
        }
    }

    impl Drop for Home {
        fn drop(&mut self) {
            std::fs::remove_dir_all(&self.0).ok();
        }
    }

    #[test]
    fn it_makes_room_and_leaves_no_trace() {
        let home = Home::new("vanilla");
        assert_eq!(home.1.setup().unwrap().len(), 4);
        assert_eq!(home.user(PANEL, CENTER).unwrap(), "Some([])");
        assert_eq!(home.user(NOTIFICATIONS, SHOWN).unwrap(), "0");
        let custom = home.user(SHORTCUTS, CUSTOM).unwrap();
        assert!(
            custom.contains(r#"Spawn("isle-cosmic --open")"#)
                && custom.contains(r#"Spawn("isle-cosmic --open assistant")"#),
            "{custom}"
        );
        // An update doesn't do it over: the user may want their clock back.
        home.put("user", PANEL, CENTER, DEFAULT);
        assert_eq!(home.1.setup().unwrap().len(), 0);
        assert_eq!(home.user(PANEL, CENTER).unwrap(), DEFAULT);
        home.put("user", PANEL, CENTER, "Some([])");

        assert_eq!(home.1.undo().unwrap().len(), 3);
        for (of, name) in [(PANEL, CENTER), (NOTIFICATIONS, SHOWN), (SHORTCUTS, CUSTOM)] {
            assert_eq!(home.user(of, name), None, "{name}");
        }
        assert_eq!(home.1.undo().unwrap().len(), 0);
    }

    #[test]
    fn what_the_user_has_is_kept() {
        let home = Home::new("own");
        let center = r#"Some(["a.b.Weather", "com.system76.CosmicAppletTime"])"#;
        let custom = r#"{
    // Mine.
    (modifiers: [Super, Shift], key: "n"): Spawn("notes {} // now"),
    (modifiers: [], key: "XF86Tools", description: Some("Tools")): System(HomeFolder),
}"#;
        home.put("user", PANEL, CENTER, center);
        home.put("user", SHORTCUTS, CUSTOM, custom);
        home.1.setup().unwrap();
        assert_eq!(
            home.user(PANEL, CENTER).unwrap(),
            r#"Some(["a.b.Weather"])"#
        );
        let with = home.user(SHORTCUTS, CUSTOM).unwrap();
        let all: Shortcuts = ron::from_str(&with).unwrap();
        assert!(all.taken(&KEYS[0]) && all.0.len() == 3, "{with}");
        // Super+Shift+N was theirs already.
        assert!(!with.contains("assistant"), "{with}");
        // COSMIC's Settings wrote it anew with one more, and an applet came: only Isle's part goes.
        home.put(
            "user",
            SHORTCUTS,
            CUSTOM,
            &with
                .replace("}\n", "")
                .replace("\n}", "\n (modifiers:[Alt],key:\"z\"):Close}"),
        );
        home.put("user", PANEL, CENTER, r#"Some(["a.b.Weather","a.b.Tea"])"#);
        home.1.undo().unwrap();
        let left: Shortcuts = ron::from_str(&home.user(SHORTCUTS, CUSTOM).unwrap()).unwrap();
        assert!(!left.taken(&KEYS[0]) && left.0.len() == 3, "{left:?}");
        let center = home.user(PANEL, CENTER).unwrap();
        assert_eq!(
            center,
            format!(r#"Some(["{CLOCK}","a.b.Weather","a.b.Tea"])"#)
        );
    }

    #[test]
    fn untouched_since_everything_is_as_it_was() {
        let home = Home::new("exact");
        let custom = "{\n  // Mine.\n  (modifiers: [Super], key: \"b\"): Spawn(\"firefox\"),\n}\n";
        home.put("user", SHORTCUTS, CUSTOM, custom);
        home.put("user", NOTIFICATIONS, SHOWN, "5");
        home.1.setup().unwrap();
        home.1.undo().unwrap();
        assert_eq!(home.user(SHORTCUTS, CUSTOM).unwrap(), custom);
        assert_eq!(home.user(NOTIFICATIONS, SHOWN).unwrap(), "5");
    }

    #[test]
    fn an_update_adds_the_assistants_shortcut_once() {
        let home = Home::new("update");
        let with = |keys: &[&Own]| {
            let mut all = Shortcuts::default();
            for own in keys {
                all.add(own, &home.1.runs(own)).unwrap();
            }
            all.text()
        };
        let old = with(&[&KEYS[0]]);
        let changes = [Change {
            of: SHORTCUTS.into(),
            name: CUSTOM.into(),
            before: None,
            after: old.clone(),
        }];
        write(&home.1.kept, &serde_json::to_string(&changes).unwrap()).unwrap();
        home.put("user", SHORTCUTS, CUSTOM, &old);
        assert_eq!(home.1.setup().unwrap().len(), 1);
        assert_eq!(
            home.user(SHORTCUTS, CUSTOM).unwrap(),
            with(&[&KEYS[0], &KEYS[1]])
        );
        // Taken out by hand, it stays out.
        home.put("user", SHORTCUTS, CUSTOM, &old);
        assert_eq!(home.1.setup().unwrap().len(), 0);
        assert_eq!(home.user(SHORTCUTS, CUSTOM).unwrap(), old);
        home.put("user", SHORTCUTS, CUSTOM, &with(&[&KEYS[0], &KEYS[1]]));
        home.1.undo().unwrap();
        assert_eq!(home.user(SHORTCUTS, CUSTOM), None);
    }

    #[test]
    fn a_taken_shortcut_and_a_panel_elsewhere_are_left_alone() {
        let home = Home::new("taken");
        let custom = r#"{(modifiers: [Super], key: "N"): Spawn("notes"), (modifiers: [Shift, Super], key: "n"): Close}"#;
        home.put("user", SHORTCUTS, CUSTOM, custom);
        home.put("user", PANEL, "anchor", "Bottom");
        home.1.setup().unwrap();
        assert_eq!(home.user(SHORTCUTS, CUSTOM).unwrap(), custom);
        assert_eq!(home.user(PANEL, CENTER), None);
        // Shortcuts that can't be read are no reason to write over them.
        let home = Home::new("broken");
        home.put("user", SHORTCUTS, CUSTOM, "{(modifiers");
        home.1.setup().unwrap();
        assert_eq!(home.user(SHORTCUTS, CUSTOM).unwrap(), "{(modifiers");
    }

    #[test]
    fn the_shortcut_finds_the_program() {
        assert_eq!(
            opens(Path::new("/usr/bin/isle-cosmic")),
            "isle-cosmic --open"
        );
        assert_eq!(
            opens(Path::new("/home/mo/.local/bin/isle-cosmic")),
            "/home/mo/.local/bin/isle-cosmic --open"
        );
        assert_eq!(
            opens(Path::new("/home/mo's/isle-cosmic")),
            r"'/home/mo'\''s/isle-cosmic' --open"
        );
    }
}

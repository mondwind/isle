// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 zickrian

//! The call under way: found by who holds the microphone, then its window (GNOME's `call.js`; the rules themselves are
//! `isle_core::call`'s).

use isle_core::call::{
    self, Follow, RECHECK_MS, Step, Tracker, Verdict, browser_family, is_call_app, is_engine_name,
    is_recorder,
};

use std::sync::Arc;

use tiny_skia::Pixmap;

use crate::apps;
use crate::mics::{Mics, Recording};

/// Apps that open the microphone only to show its level, and Isle's own.
const NEVER: [&str; 5] = [
    "org.gnome.VolumeControl",
    "org.PulseAudio.pavucontrol",
    "com.system76.CosmicSettings",
    "cosmic-settings",
    "io.github.zickrian.isle",
];

/// Another app's window.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Win {
    pub id: isize,
    pub app: String,
    pub title: String,
    pub front: bool,
}

#[derive(Debug, Default)]
pub struct Calls {
    tracker: Tracker,
    follow: Follow,
    mics: Mics,
    /// Every window, the one used last first.
    windows: Vec<Win>,
    /// When the call's window is looked at again.
    recheck: Option<i64>,
    /// Its window, and that window's app: its id and its name.
    app: (Option<isize>, String, String),
    /// What its window looks like now, while it is to be seen.
    pub picture: Option<Arc<Pixmap>>,
}

impl Calls {
    pub fn on(&self) -> bool {
        self.tracker.active
    }

    /// Every window, the one used last first.
    pub fn all(&self) -> &[Win] {
        &self.windows
    }

    pub fn muted(&self) -> bool {
        self.mics.muted
    }

    /// How long it has lasted (ms).
    pub fn lasts(&self, now: i64) -> i64 {
        (now - self.tracker.since).max(0)
    }

    pub fn window(&self) -> Option<&Win> {
        let id = self.follow.window.filter(|_| self.on())?;
        self.windows.iter().find(|window| window.id == id)
    }

    fn recording(&self) -> Option<&Recording> {
        let key = self.tracker.stream.as_ref()?;
        (self.mics.recordings.iter()).find(|recording| recording.index.to_string() == *key)
    }

    /// The app it is in; empty for one unknown.
    pub fn app(&self) -> &str {
        let window = Some(self.app.2.as_str()).filter(|name| !name.is_empty());
        // A window without a desktop file has only its id for a name.
        let installed = window.filter(|_| !self.app.1.starts_with("window:"));
        let recording = (self.recording())
            .map(|recording| recording.name.as_str())
            .filter(|name| !name.is_empty() && !is_engine_name(name));
        installed.or(recording).or(window).unwrap_or_default()
    }

    /// The name of its app's desktop file.
    pub fn app_id(&self) -> &str {
        &self.app.1
    }

    /// Its window may be another now.
    fn found(&mut self) {
        let window = self.window().map(|window| (window.id, window.app.clone()));
        if window.as_ref().map(|(id, _)| *id) != self.app.0 {
            self.picture = None;
            self.app = match window {
                Some((id, app)) => {
                    let (app, name) = apps::known(&app);
                    (Some(id), app, name)
                }
                None => Default::default(),
            };
        }
    }

    /// The call's service ("Google Meet") once its window named one, else its app.
    pub fn name(&self) -> String {
        if let Some(service) = self.follow.service {
            return service.into();
        }
        match self.app() {
            "" => "Call".into(),
            app => app.into(),
        }
    }

    /// Whether the microphone is in use beside the call: by any app without one, or by another.
    pub fn others(&self) -> bool {
        let call = self.recording();
        let same = |one: &Recording| {
            call.is_some_and(|call| one.index == call.index || shared(&one.names, &call.names))
        };
        self.candidates().any(|recording| !same(recording))
    }

    fn candidates(&self) -> impl Iterator<Item = &Recording> {
        let never = |name: &String| NEVER.iter().any(|app| name.eq_ignore_ascii_case(app));
        (self.mics.recordings.iter()).filter(move |recording| !recording.names.iter().any(never))
    }

    pub fn heard(&mut self, mics: Mics) {
        self.mics = mics;
    }

    /// It is being muted, or not: shown before the sound server says so.
    pub fn mute(&mut self, on: bool) {
        self.mics.muted = on;
    }

    /// The windows as they are now.
    pub fn windows(&mut self, windows: Vec<Win>, now: i64) {
        let before = std::mem::replace(&mut self.windows, windows);
        if !self.on() {
            return;
        }
        for old in &before {
            if self.windows.iter().any(|window| window.id == old.id) {
                continue;
            }
            if self.follow.window == Some(old.id) {
                let theirs = self.theirs();
                self.follow.closed(&theirs, now);
            } else {
                self.follow.forget(old.id);
            }
        }
        for window in &self.windows {
            let was = before.iter().find(|old| old.id == window.id);
            if was.is_none_or(|old| old.title != window.title)
                && self.follow.retitled(window.id, &window.title, now)
            {
                self.recheck.get_or_insert(now + RECHECK_MS);
            }
        }
        // Its app's first window came.
        if self.follow.window.is_none() {
            self.place(now);
        }
        self.found();
    }

    /// The windows the call could be in: its app's, or its browser's.
    fn theirs(&self) -> Vec<call::Window> {
        self.recording()
            .map(|recording| self.windows_of(recording))
            .unwrap_or_default()
    }

    fn windows_of(&self, recording: &Recording) -> Vec<call::Window> {
        let family = family(recording);
        (self.windows.iter())
            .filter(|window| match family {
                Some(family) => window.app.to_lowercase().contains(family),
                None => is_of(window, recording),
            })
            .map(|window| call::Window {
                id: window.id,
                title: window.title.clone(),
                focused: window.front,
            })
            .collect()
    }

    fn verdict(&self, recording: &Recording) -> Verdict {
        let app = |window: &&Win| is_of(window, recording);
        let window = self.windows.iter().find(app);
        if is_engine_name(&recording.name)
            || recording.names.iter().any(|name| is_call_app(name))
            || window.is_some_and(|window| is_call_app(&window.app))
        {
            return Verdict::Call;
        }
        if family(recording).is_none() {
            return Verdict::No;
        }
        // In front as the microphone opened, not since.
        let key = recording.index.to_string();
        let held_in = self.tracker.holder(&key).map(|holder| holder.held_in);
        let mut windows = self.windows_of(recording);
        for window in &mut windows {
            window.focused = Some(window.id) == held_in;
        }
        if call::web_call_shown(&windows) {
            Verdict::Call
        } else {
            Verdict::Maybe
        }
    }

    /// Looks at the microphone and the windows; whether the call began or ended.
    pub fn step(&mut self, now: i64, enabled: bool) -> Option<bool> {
        let could: Vec<&Recording> = self
            .candidates()
            .filter(|recording| !recording.names.iter().any(|name| is_recorder(name)))
            .collect();
        let keys: Vec<String> = could.iter().map(|r| r.index.to_string()).collect();
        let front = self.windows.iter().find(|window| window.front);
        self.tracker.hold(&keys, now, front.map_or(0, |w| w.id));
        let verdicts: Vec<(String, Verdict)> = (self.candidates())
            .filter(|recording| keys.contains(&recording.index.to_string()))
            .map(|recording| (recording.index.to_string(), self.verdict(recording)))
            .collect();
        match self.tracker.step(&verdicts, now, enabled) {
            Step::Began => {
                self.follow = Follow::begin(self.tracker.since);
                self.place(now);
                Some(true)
            }
            Step::Ended => {
                self.follow = Follow::default();
                self.recheck = None;
                self.found();
                Some(false)
            }
            Step::Kept if self.recheck.is_some_and(|at| at <= now) => {
                self.recheck = None;
                self.place(now);
                None
            }
            _ => None,
        }
    }

    fn place(&mut self, now: i64) {
        let windows = self.theirs();
        let window = self.follow.choose(&windows, None, now);
        let title = (windows.iter()).find(|of| Some(of.id) == window);
        let title = title.map(|of| of.title.clone()).unwrap_or_default();
        self.follow.set(window, &title);
        self.found();
    }

    /// When to look again though nothing changed (ms since 1970).
    pub fn deadline(&self) -> Option<i64> {
        self.tracker
            .deadline()
            .into_iter()
            .chain(self.recheck)
            .min()
    }
}

fn family(recording: &Recording) -> Option<&'static str> {
    recording.names.iter().find_map(|name| browser_family(name))
}

/// Whether one of these names is one of those.
fn shared(names: &[String], those: &[String]) -> bool {
    let one = |name: &String| those.iter().any(|other| other.eq_ignore_ascii_case(name));
    names.iter().any(one)
}

/// Whether `window` is of the app that records: "Google Chrome", "google-chrome", "org.telegram.desktop"…
fn is_of(window: &Win, recording: &Recording) -> bool {
    let app = window.app.to_lowercase();
    let last = app.rsplit('.').next().unwrap_or(&app);
    recording.names.iter().any(|name| {
        let name = name.to_lowercase();
        let name = name.trim_end_matches(".desktop");
        app == name
            || (last.len() >= 4 && name.contains(last))
            || (name.len() >= 4 && app.contains(name))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn recording(index: u32, names: &[&str]) -> Recording {
        Recording {
            index,
            names: names.iter().map(|name| (*name).to_owned()).collect(),
            name: names[0].into(),
        }
    }

    fn mics(recordings: Vec<Recording>) -> Mics {
        Mics {
            recordings,
            muted: false,
        }
    }

    fn win(id: isize, app: &str, title: &str, front: bool) -> Win {
        Win {
            id,
            app: app.into(),
            title: title.into(),
            front,
        }
    }

    #[test]
    fn an_app_made_for_calls_is_in_one_once_it_holds_on() {
        let mut calls = Calls::default();
        calls.windows(vec![win(1, "org.telegram.desktop", "Ada", true)], 0);
        calls.heard(mics(vec![recording(7, &["Telegram Desktop"])]));
        assert_eq!(calls.step(0, true), None);
        assert_eq!(calls.deadline(), Some(2000));
        assert_eq!(calls.step(2000, true), Some(true));
        assert_eq!(calls.window().map(|w| w.id), Some(1));
        assert_eq!(calls.lasts(65_000), 65_000);
        assert!(!calls.others());
        // The microphone reopened on another device is the same call.
        calls.heard(mics(Vec::new()));
        assert_eq!(calls.step(10_000, true), None);
        calls.heard(mics(vec![recording(9, &["Telegram Desktop"])]));
        assert_eq!(calls.step(11_000, true), None);
        assert!(calls.on());
        calls.heard(mics(vec![recording(12, &["Dictation"])]));
        assert!(calls.others());
        calls.step(20_000, true);
        assert_eq!(calls.step(24_000, true), Some(false));
        assert!(!calls.on() && calls.window().is_none());
    }

    #[test]
    fn a_browser_calls_only_on_a_call_s_page() {
        let mut calls = Calls::default();
        let firefox = |title: &str, front| win(1, "org.mozilla.firefox", title, front);
        calls.windows(vec![firefox("Search \u{2014} Firefox", true)], 0);
        calls.heard(mics(vec![recording(3, &["Firefox"])]));
        calls.step(0, true);
        assert_eq!(calls.step(2000, true), None);
        assert!(!calls.on());
        // Its page comes a moment later.
        calls.windows(
            vec![firefox("Meet \u{2013} kgm-mwyq-mge \u{2014} Firefox", true)],
            3000,
        );
        assert_eq!(calls.step(5000, true), Some(true));
        assert_eq!(calls.name(), "Google Meet");
        // Another tab in front: still Meet's.
        calls.windows(vec![firefox("Mail \u{2014} Firefox", true)], 9000);
        assert_eq!(calls.name(), "Google Meet");
        // Turned off, it is over at once.
        assert_eq!(calls.step(9500, false), Some(false));
    }

    #[test]
    fn what_only_listens_is_no_call() {
        let mut calls = Calls::default();
        calls.heard(mics(vec![
            recording(1, &["OBS Studio"]),
            recording(
                2,
                &["PulseAudio Volume Control", "org.PulseAudio.pavucontrol"],
            ),
            recording(3, &["Dictation"]),
        ]));
        calls.step(0, true);
        assert_eq!(calls.step(3000, true), None);
        assert_eq!(calls.deadline(), None);
        // Yet the microphone is in use.
        assert!(calls.others());
        // Discord's own name for its recording.
        calls.heard(mics(vec![recording(4, &["WEBRTC VoiceEngine", "Discord"])]));
        calls.windows(vec![win(5, "discord", "#general", false)], 3000);
        calls.step(4000, true);
        assert_eq!(calls.step(6000, true), Some(true));
        assert_eq!(calls.window().map(|w| w.id), Some(5));
    }
}

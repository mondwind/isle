// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 zickrian

//! The apps: what each is called and looks like, and how long each was in front. isled keeps the times; the island,
//! which sees the windows, takes them.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use tiny_skia::Pixmap;

use crate::bus::Stretch;
use crate::canvas::Rgb;
use crate::pictures;

/// The times go to isled this often, with a wake there is anyway.
const REPORT_EVERY: Duration = Duration::from_secs(60);
/// More than isled takes in one report.
const MOST: usize = 1000;

/// An app as its desktop file describes it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct App {
    /// Its desktop file's name.
    pub id: String,
    pub name: String,
    pub icon: String,
    /// What starts it, as its desktop file has it.
    pub exec: String,
    /// It runs in a terminal.
    pub terminal: bool,
    /// It is not to be listed.
    pub hidden: bool,
}

/// The app whose windows are called `id`; none without a desktop file.
pub fn find(id: &str) -> Option<App> {
    find_in(&folders(), id)
}

/// Every app that shows among COSMIC's own, by name, but those in `but`.
pub fn all(but: &[String]) -> Vec<App> {
    all_in(&folders(), but)
}

fn all_in(folders: &[PathBuf], but: &[String]) -> Vec<App> {
    let mut seen = std::collections::HashSet::new();
    let mut apps: Vec<App> = folders
        .iter()
        .filter_map(|folder| std::fs::read_dir(folder).ok())
        .flatten()
        .flatten()
        .filter(|file| file.path().extension().is_some_and(|end| end == "desktop"))
        // The user's own file of a name stands for the system's.
        .filter(|file| seen.insert(file.file_name()))
        .filter_map(|file| read(&file.path()))
        .filter(|app| !app.hidden && !but.contains(&app.id))
        .collect();
    apps.sort_by_key(|app| app.name.to_lowercase());
    apps
}

/// What isled knows the app by whose windows are called `window`, and its name.
pub fn known(window: &str) -> (String, String) {
    match find(window) {
        Some(app) => (app.id, app.name),
        None => (format!("window:{window}"), window.to_owned()),
    }
}

fn folders() -> Vec<PathBuf> {
    let system = std::env::var_os("XDG_DATA_DIRS")
        .filter(|dirs| !dirs.is_empty())
        .unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    dirs::data_dir()
        .into_iter()
        .chain(std::env::split_paths(&system))
        .map(|data| data.join("applications"))
        .collect()
}

fn find_in(folders: &[PathBuf], id: &str) -> Option<App> {
    let id = id.strip_suffix(".desktop").unwrap_or(id);
    if id.is_empty() || id.contains('/') {
        return None;
    }
    let names = [
        format!("{id}.desktop"),
        format!("{}.desktop", id.to_lowercase()),
    ];
    folders
        .iter()
        .flat_map(|folder| names.iter().map(move |name| folder.join(name)))
        .find_map(|path| read(&path))
}

fn read(path: &Path) -> Option<App> {
    let text = std::fs::read_to_string(path).ok()?;
    let mut app = App {
        id: path.file_name()?.to_string_lossy().into_owned(),
        ..App::default()
    };
    let lines = text.lines().map(str::trim);
    let entry = lines
        .skip_while(|line| *line != "[Desktop Entry]")
        .skip(1)
        .take_while(|line| !line.starts_with('['));
    for line in entry {
        match line.split_once('=') {
            Some(("Name", name)) => app.name = name.trim().into(),
            Some(("Icon", icon)) => app.icon = icon.trim().into(),
            Some(("Exec", exec)) => app.exec = exec.trim().into(),
            Some(("Terminal", on)) => app.terminal = on.trim() == "true",
            Some(("NoDisplay" | "Hidden", on)) => app.hidden |= on.trim() == "true",
            _ => {}
        }
    }
    (!app.name.is_empty()).then_some(app)
}

/// What an app's row is drawn with: its icon, and the colour that is mostly in it.
#[derive(Debug, Clone, Default)]
pub struct Looks {
    /// None for one that is not installed.
    pub name: String,
    pub icon: Option<Arc<Pixmap>>,
    pub ink: Option<Rgb>,
}

pub fn looks(id: &str) -> Looks {
    let app = find(id);
    let icon = app.as_ref().and_then(|app| {
        if app.icon.starts_with('/') {
            pictures::from_file(Path::new(&app.icon))
        } else {
            pictures::of_icon(&app.icon)
        }
    });
    Looks {
        name: app.map(|app| app.name).unwrap_or_default(),
        ink: icon.as_ref().and_then(ink),
        icon: icon.map(Arc::new),
    }
}

/// The mean of an icon's coloured pixels, each counted by how vivid it is, lifted to read on black; none for a grey one
/// (appsRules.js's `iconColor`).
fn ink(icon: &Pixmap) -> Option<Rgb> {
    let (mut sum, mut weight) = ([0.0f32; 3], 0.0f32);
    for pixel in icon.pixels() {
        let pixel = pixel.demultiply();
        let rgb = [pixel.red(), pixel.green(), pixel.blue()];
        let most = rgb[0].max(rgb[1]).max(rgb[2]);
        let vivid = most - rgb[0].min(rgb[1]).min(rgb[2]);
        if pixel.alpha() < 128 || vivid < 40 || most < 60 {
            continue;
        }
        for (sum, channel) in sum.iter_mut().zip(rgb) {
            *sum += f32::from(channel) * f32::from(vivid);
        }
        weight += f32::from(vivid);
    }
    if weight == 0.0 {
        return None;
    }
    let mean = sum.map(|sum| sum / weight);
    let lift = (200.0 / mean[0].max(mean[1]).max(mean[2])).max(1.0);
    Some(mean.map(|channel| (channel * lift).min(255.0) / 255.0))
}

/// Times the app in front, while that is wanted and someone is at the computer.
#[derive(Debug, Default)]
pub struct Timing {
    on: bool,
    away: bool,
    /// The app in front: its id and its name.
    front: Option<(String, String)>,
    /// Since when it is timed: by the clock that stands still in sleep, and by the calendar's.
    since: Option<(Instant, i64)>,
    done: Vec<Stretch>,
    told: Option<Instant>,
}

impl Timing {
    /// Runs or stops with what is wanted, who is there and what is in front.
    fn follow(&mut self, now: Instant, now_ms: i64) {
        self.cut(now);
        self.since = (self.on && !self.away && self.front.is_some()).then_some((now, now_ms));
    }

    /// The stretch so far is done.
    fn cut(&mut self, now: Instant) {
        if let (Some((since, start_ms)), Some((id, name))) = (self.since.take(), &self.front) {
            let ms = now.saturating_duration_since(since).as_millis() as i64;
            if ms > 0 && self.done.len() < MOST {
                self.done.push((id.clone(), name.clone(), start_ms, ms));
            }
        }
    }

    pub fn set(&mut self, on: bool, now: Instant, now_ms: i64) {
        if self.on != on {
            self.cut(now);
            self.on = on;
            self.told = Some(now);
            self.follow(now, now_ms);
        }
    }

    pub fn away(&mut self, away: bool, now: Instant, now_ms: i64) {
        if self.away != away {
            self.cut(now);
            self.away = away;
            self.follow(now, now_ms);
        }
    }

    pub fn front(&mut self, front: Option<(String, String)>, now: Instant, now_ms: i64) {
        if self.front != front {
            self.cut(now);
            self.front = front;
            self.follow(now, now_ms);
        }
    }

    /// What isled is still to be told, `all` of it or once there is a minute's worth.
    pub fn report(&mut self, all: bool, now: Instant, now_ms: i64) -> Vec<Stretch> {
        let due = self
            .told
            .is_none_or(|told| now.saturating_duration_since(told) >= REPORT_EVERY);
        if !all && !due {
            return Vec::new();
        }
        self.follow(now, now_ms);
        self.told = Some(now);
        std::mem::take(&mut self.done)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_app_is_found_by_its_window_s_name() {
        let folder = std::env::temp_dir().join(format!("isle-apps-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(
            folder.join("org.x.Files.desktop"),
            "[Desktop Entry]\nName=Files\nName[de]=Dateien\nIcon=files\n[Desktop Action new]\nName=New\n",
        )
        .unwrap();
        let folders = [folder.clone()];
        let app = find_in(&folders, "org.x.Files").unwrap();
        assert_eq!((app.name.as_str(), app.icon.as_str()), ("Files", "files"));
        assert_eq!(find_in(&folders, "../org.x.Files"), None);
        assert_eq!(find_in(&folders, "other"), None);
        std::fs::write(
            folder.join("b.desktop"),
            "[Desktop Entry]\nName=Helper\nNoDisplay=true\n",
        )
        .unwrap();
        std::fs::write(folder.join("c.desktop"), "[Desktop Entry]\nName=Atlas\n").unwrap();
        let names = |but: &[String]| -> Vec<String> {
            all_in(&folders, but)
                .into_iter()
                .map(|app| app.name)
                .collect()
        };
        assert_eq!(names(&[]), ["Atlas", "Files"]);
        assert_eq!(names(&["c.desktop".into()]), ["Files"]);
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn only_the_app_in_front_of_someone_is_timed() {
        let start = Instant::now();
        let at = |s: u64| (start + Duration::from_secs(s), 1000 * s as i64);
        let app = |id: &str| Some((id.to_owned(), id.to_uppercase()));
        let mut timing = Timing::default();
        let with = |f: &mut dyn FnMut(Instant, i64), s| f(at(s).0, at(s).1);
        // Off, nothing is.
        with(&mut |now, ms| timing.front(app("a"), now, ms), 0);
        with(&mut |now, ms| timing.set(true, now, ms), 10);
        with(&mut |now, ms| timing.front(app("b"), now, ms), 15);
        with(&mut |now, ms| timing.away(true, now, ms), 20);
        with(&mut |now, ms| timing.front(app("a"), now, ms), 30);
        with(&mut |now, ms| timing.away(false, now, ms), 40);
        assert!(timing.report(false, at(50).0, at(50).1).is_empty());
        let told = timing.report(false, at(70).0, at(70).1);
        let short: Vec<_> = told
            .iter()
            .map(|(id, _, from, ms)| (id.as_str(), *from, *ms))
            .collect();
        assert_eq!(
            short,
            [
                ("a", 10_000, 5000),
                ("b", 15_000, 5000),
                ("a", 40_000, 30_000)
            ]
        );
        let told = timing.report(true, at(71).0, at(71).1);
        assert_eq!(told[0].3, 1000);
        with(&mut |now, ms| timing.front(None, now, ms), 72);
        with(&mut |now, ms| timing.set(false, now, ms), 90);
        assert_eq!(timing.report(true, at(99).0, at(99).1).len(), 1);
    }

    #[test]
    fn a_grey_icon_has_no_colour() {
        let mut icon = Pixmap::new(2, 2).unwrap();
        icon.fill(tiny_skia::Color::from_rgba8(120, 120, 120, 255));
        assert_eq!(ink(&icon), None);
        icon.fill(tiny_skia::Color::from_rgba8(100, 20, 20, 255));
        let ink = ink(&icon).unwrap();
        assert!(
            (ink[0] - 200.0 / 255.0).abs() < 0.01 && ink[1] < 0.2,
            "{ink:?}"
        );
    }
}

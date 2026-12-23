// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 zickrian

//! Isle's Settings: what its window shows and does. The window itself is `window::dialog`.

use std::collections::HashMap;
use std::path::PathBuf;

use isle_core::bot;
use serde::Deserialize;
use serde_json::{Map, Value, json};
use tiny_skia::Pixmap;

use crate::apps;
use crate::bus::Body;
use crate::canvas::{Art, Canvas, RED, Rect, Rgb, Style, Target, WHITE, figures, style};
use crate::island::Key;
use crate::model::Catalog;
use crate::pages::Page;
use crate::settings::{Notices, Settings, Theme as Look, cosmic, cosmic_folders};

pub const SIZE: (u32, u32) = (800, 620);
pub const LEAST: (u32, u32) = (620, 420);

const SIDE: f32 = 196.0;
/// The settings are never wider than this.
const COLUMN: f32 = 620.0;
const MARGIN: f32 = 28.0;
const PAD: f32 = 16.0;
const TITLE: Style = style(13.5, 500);
const NOTE: Style = style(12.0, 400);

/// COSMIC's own colours, as the user has them.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Theme {
    back: Rgb,
    side: Rgb,
    card: Rgb,
    control: Rgb,
    ink: Rgb,
    accent: Rgb,
    on_accent: Rgb,
}

#[derive(Deserialize)]
struct Colour {
    red: f32,
    green: f32,
    blue: f32,
}

impl Colour {
    fn rgb(&self) -> Rgb {
        [self.red, self.green, self.blue].map(|v| v.clamp(0.0, 1.0))
    }
}

/// A part of COSMIC's theme; the rest of its file is left alone.
#[derive(Deserialize)]
struct Shade {
    base: Colour,
    on: Colour,
    component: Option<Component>,
}

#[derive(Deserialize)]
struct Component {
    base: Colour,
    hover: Colour,
}

impl Theme {
    pub fn load() -> Self {
        Self::read(&cosmic_folders())
    }

    fn read(folders: &[PathBuf]) -> Self {
        let dark = cosmic(folders, "com.system76.CosmicTheme.Mode", "is_dark")
            .is_none_or(|dark| dark.trim() != "false");
        let mut theme = if dark { DARK } else { LIGHT };
        let of = if dark {
            "com.system76.CosmicTheme.Dark"
        } else {
            "com.system76.CosmicTheme.Light"
        };
        let options = ron::Options::default()
            .with_default_extension(ron::extensions::Extensions::IMPLICIT_SOME);
        let shade =
            |name: &str| -> Option<Shade> { options.from_str(&cosmic(folders, of, name)?).ok() };
        if let Some(back) = shade("background") {
            (theme.back, theme.ink) = (back.base.rgb(), back.on.rgb());
            if let Some(part) = back.component {
                (theme.card, theme.control) = (part.base.rgb(), part.hover.rgb());
            }
        }
        if let Some(side) = shade("primary") {
            theme.side = side.base.rgb();
        }
        if let Some(accent) = shade("accent") {
            (theme.accent, theme.on_accent) = (accent.base.rgb(), accent.on.rgb());
        }
        theme
    }
}

/// As COSMIC comes.
const DARK: Theme = Theme {
    back: [0.106, 0.106, 0.106],
    side: [0.153, 0.153, 0.153],
    card: [0.182, 0.182, 0.182],
    control: [0.264, 0.264, 0.264],
    ink: [0.908, 0.908, 0.908],
    accent: [0.388, 0.816, 0.875],
    on_accent: [0.0, 0.0, 0.0],
};
const LIGHT: Theme = Theme {
    back: [0.843, 0.843, 0.843],
    side: [0.894, 0.894, 0.894],
    card: [0.961, 0.961, 0.961],
    control: [0.843, 0.843, 0.843],
    ink: [0.078, 0.078, 0.078],
    accent: [0.0, 0.322, 0.353],
    on_accent: [1.0, 1.0, 1.0],
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Section {
    Island,
    Pages,
    Alerts,
    Music,
    Shelf,
    Usage,
    Assistant,
    About,
}

impl Section {
    const ALL: [Section; 8] = [
        Section::Island,
        Section::Pages,
        Section::Alerts,
        Section::Music,
        Section::Shelf,
        Section::Usage,
        Section::Assistant,
        Section::About,
    ];

    fn name(self) -> &'static str {
        match self {
            Section::Island => "Island",
            Section::Pages => "Pages",
            Section::Alerts => "Alerts",
            Section::Music => "Music",
            Section::Shelf => "Shelf",
            Section::Usage => "AI Usage",
            Section::Assistant => "Assistant",
            Section::About => "About",
        }
    }

    fn icon(self) -> &'static str {
        match self {
            Section::Island => "display-symbolic",
            Section::Pages => "apps",
            Section::Alerts => "bell",
            Section::Music => "music",
            Section::Shelf => "shelf",
            Section::Usage => "gauge",
            Section::Assistant => "sparkle-symbolic",
            Section::About => "info-symbolic",
        }
    }

    fn beside(self, by: isize) -> Self {
        let at = Self::ALL.iter().position(|s| *s == self).unwrap_or(0);
        Self::ALL[at.saturating_add_signed(by).min(Self::ALL.len() - 1)]
    }
}

/// What the window can't do by itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Job {
    ClearCopies,
    ClearApps,
    ClearChat,
    Reset,
    Report,
    Shortcuts,
    Site,
}

impl Job {
    /// It can't be taken back, so it is asked twice.
    fn sure(self) -> bool {
        matches!(
            self,
            Job::ClearCopies | Job::ClearApps | Job::ClearChat | Job::Reset
        )
    }
}

#[derive(Debug, Clone, PartialEq)]
enum Act {
    Go(Section),
    /// A setting's new value.
    Set(&'static str, Value),
    /// Whether a setting's list has this.
    Has(&'static str, String, bool),
    /// A tab, one place on (or back).
    Move(Page, bool),
    /// The island shows notifications, or COSMIC.
    Notices(bool),
    /// The apps to pick one from, or back.
    Pick(bool),
    Do(Job),
}

/// What the window asks for, once a press or a key has been seen to.
#[derive(Debug, Clone, PartialEq)]
pub enum Ask {
    /// The settings were written.
    Changed,
    Notices(bool),
    Call(&'static str, &'static str, Body),
    Do(Job),
    Close,
}

/// What is at a row's right, or what pressing the row does.
#[derive(Debug, Clone, PartialEq)]
enum What {
    Switch(bool, Act),
    Choice(Vec<(String, Act)>, usize),
    Number(String, Option<Act>, Option<Act>),
    Button(&'static str, Act),
    /// A tab: up, down, and whether it shows.
    Tab(Option<Act>, Option<Act>, bool, Act),
    Words(String),
}

struct Row {
    icon: Option<&'static str>,
    title: String,
    note: String,
    what: What,
    /// Off while what it belongs to is.
    on: bool,
}

fn row(title: impl Into<String>, note: impl Into<String>, what: What) -> Row {
    Row {
        icon: None,
        title: title.into(),
        note: note.into(),
        what,
        on: true,
    }
}

impl Row {
    fn when(mut self, on: bool) -> Self {
        self.on = on;
        self
    }

    fn with(mut self, icon: &'static str) -> Self {
        self.icon = Some(icon);
        self
    }

    /// What Enter does.
    fn act(&self) -> Option<Act> {
        match &self.what {
            _ if !self.on => None,
            What::Switch(_, act) | What::Button(_, act) | What::Tab(_, _, _, act) => {
                Some(act.clone())
            }
            What::Choice(all, at) => Some(all[(at + 1) % all.len()].1.clone()),
            What::Number(..) | What::Words(_) => None,
        }
    }

    /// What Left or Right does.
    fn turn(&self, right: bool) -> Option<Act> {
        match &self.what {
            _ if !self.on => None,
            What::Choice(all, at) => {
                let to = at.checked_add_signed(if right { 1 } else { -1 })?;
                Some(all.get(to)?.1.clone())
            }
            What::Number(_, less, more) => if right { more } else { less }.clone(),
            What::Tab(up, down, ..) => if right { down } else { up }.clone(),
            _ => None,
        }
    }
}

struct Group {
    title: &'static str,
    note: &'static str,
    rows: Vec<Row>,
}

/// Where the keyboard is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Focus {
    Sections,
    Row(usize),
}

pub struct Prefs {
    path: PathBuf,
    /// The file as it is, what Isle doesn't know in it too.
    file: Map<String, Value>,
    settings: Settings,
    notices: bool,
    theme: Theme,
    section: Section,
    focus: Focus,
    /// The keyboard was used last, so where it is shows.
    keys: bool,
    scroll: f32,
    /// How far it can.
    beyond: f32,
    /// Pressed once, and it can't be taken back.
    sure: Option<Job>,
    picking: Option<Vec<apps::App>>,
    said: Option<Job>,
    /// The AIs signed in, as isled last found them.
    pub models: HashMap<String, Catalog>,
    /// Whether COSMIC blurs what is behind a window, for the glass.
    pub blurs: bool,
    pointer: Option<(f32, f32)>,
    targets: Vec<Target<Act>>,
    /// The rows as last drawn: top and bottom, before scrolling.
    drawn: Vec<(f32, f32)>,
    room: f32,
    art: Option<Art>,
}

impl Prefs {
    pub fn new(path: PathBuf) -> Self {
        let mut prefs = Self {
            path,
            file: Map::new(),
            settings: Settings::default(),
            notices: false,
            theme: Theme::load(),
            section: Section::Island,
            focus: Focus::Sections,
            keys: false,
            scroll: 0.0,
            beyond: 0.0,
            sure: None,
            picking: None,
            said: None,
            models: HashMap::new(),
            blurs: true,
            pointer: None,
            targets: Vec::new(),
            drawn: Vec::new(),
            room: 0.0,
            art: None,
        };
        prefs.read();
        prefs
    }

    /// The settings, the theme and who shows notifications, as they are now.
    pub fn read(&mut self) {
        self.file = std::fs::read_to_string(&self.path)
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default();
        self.settings = Settings::load(&self.path);
        self.notices = Notices::load().isle;
        self.theme = Theme::load();
    }

    /// `key` is `value` from now on; one as Isle comes is left out of the file, so it follows Isle's own.
    fn write(&mut self, key: &str, value: Value) -> std::io::Result<()> {
        let own = json!(Settings::default());
        if own.get(key) == Some(&value) {
            self.file.remove(key);
        } else {
            self.file.insert(key.to_owned(), value);
        }
        self.save()
    }

    fn save(&mut self) -> std::io::Result<()> {
        if let Some(folder) = self.path.parent() {
            std::fs::create_dir_all(folder)?;
        }
        // A file with a mistake in it was not read: it is kept aside rather than written over.
        let old = std::fs::read_to_string(&self.path).unwrap_or_default();
        if !old.trim().is_empty() && serde_json::from_str::<Map<String, Value>>(&old).is_err() {
            std::fs::rename(&self.path, self.path.with_extension("json.old"))?;
        }
        let new = self.path.with_extension("json.new");
        std::fs::write(&new, serde_json::to_string_pretty(&self.file)? + "\n")?;
        std::fs::rename(&new, &self.path)?;
        self.settings = Settings::load(&self.path);
        Ok(())
    }

    fn groups(&self) -> Vec<Group> {
        if let Some(apps) = &self.picking {
            return vec![self.pick(apps)];
        }
        match self.section {
            Section::Island => self.island(),
            Section::Pages => self.pages(),
            Section::Alerts => self.alerts(),
            Section::Music => self.music(),
            Section::Shelf => self.shelf(),
            Section::Usage => self.usage(),
            Section::Assistant => self.assistant(),
            Section::About => self.about(),
        }
    }

    fn value(&self, key: &str) -> Value {
        json!(self.settings)
            .get_mut(key)
            .map(Value::take)
            .unwrap_or_default()
    }

    fn switch(&self, key: &'static str, title: &str, note: &str) -> Row {
        let on = self.value(key) == json!(true);
        row(title, note, What::Switch(on, Act::Set(key, json!(!on))))
    }

    fn choice(&self, key: &'static str, title: &str, note: &str, all: &[(&str, &str)]) -> Row {
        let now = self.value(key);
        let at = all.iter().position(|(_, id)| now == json!(id));
        let all = all
            .iter()
            .map(|(name, id)| ((*name).to_owned(), Act::Set(key, json!(id))))
            .collect();
        row(title, note, What::Choice(all, at.unwrap_or(0)))
    }

    #[allow(clippy::too_many_arguments)]
    fn number(
        &self,
        key: &'static str,
        title: &str,
        note: &str,
        least: u64,
        most: u64,
        step: u64,
        words: impl Fn(u64) -> String,
    ) -> Row {
        let now = self.value(key).as_u64().unwrap_or(least);
        let to = |v: u64| Act::Set(key, json!(v));
        let less = (now > least).then(|| to(now.saturating_sub(step).max(least)));
        let more = (now < most).then(|| to((now + step).min(most)));
        row(title, note, What::Number(words(now), less, more))
    }

    fn job(&self, job: Job, title: &str, note: &str, does: &'static str) -> Row {
        let words = match job {
            _ if self.sure == Some(job) => "Sure?",
            _ if self.said == Some(job) => "Done",
            _ => does,
        };
        row(title, note, What::Button(words, Act::Do(job)))
    }

    fn island(&self) -> Vec<Group> {
        let set = &self.settings;
        let twelve = set.clock_format != crate::settings::ClockFormat::TwentyFour;
        let hover = set.open_on == crate::settings::OpenOn::Hover;
        vec![
            Group {
                title: "Look",
                note: "",
                rows: vec![
                    self.choice(
                        "island-shape",
                        "Shape",
                        "Joined to the top of the screen, or floating free",
                        &[("Notch", "notch"), ("Pill", "pill")],
                    ),
                    self.choice(
                        "island-theme",
                        "Look",
                        if self.blurs {
                            "Black, or glass that shows what is behind it, blurred"
                        } else {
                            "Glass needs a newer COSMIC, one that blurs what is behind windows"
                        },
                        &[("Black", "black"), ("Glass", "glass")],
                    )
                    .when(self.blurs),
                    self.number(
                        "glass-tint",
                        "Glass",
                        "From clear to dark",
                        0,
                        100,
                        20,
                        |n| match n {
                            0 => "Clear".into(),
                            100 => "Dark".into(),
                            n => format!("{n} %"),
                        },
                    )
                    .when(self.blurs && set.island_theme == Look::Glass),
                    self.switch(
                        "icon-only-tabs",
                        "Icon-only tabs",
                        "Tabs show their icons only, for a clean, simple island",
                    ),
                ],
            },
            Group {
                title: "Clock",
                note: "",
                rows: vec![
                    self.choice(
                        "clock-format",
                        "Time format",
                        "12- or 24-hour, wherever Isle shows the time",
                        &[("As COSMIC", "system"), ("24-hour", "24h"), ("12-hour", "12h")],
                    ),
                    self.choice(
                        "clock-seconds",
                        "Seconds",
                        "Whether the clock shows seconds",
                        &[("As COSMIC", "system"), ("Show", "show"), ("Hide", "hide")],
                    ),
                    self.switch(
                        "clock-meridiem",
                        "Show AM/PM",
                        "Beside a 12-hour clock",
                    )
                    .when(twelve),
                    self.switch(
                        "island-clock",
                        "Clock in the island",
                        "Turn off for an empty island; the open island still shows the time",
                    ),
                    self.switch(
                        "clock-date",
                        "Show the date",
                        "The day beside the time on the closed island, as \u{201c}Fri 6\u{201d}",
                    )
                    .when(set.island_clock),
                    self.switch(
                        "compact-song-title",
                        "Song title instead of the clock",
                        "On the closed island, the title and artist take the clock\u{2019}s place while music plays",
                    ),
                ],
            },
            Group {
                title: "Behaviour",
                note: "",
                rows: vec![
                    self.switch(
                        "privacy-indicators",
                        "Privacy indicators",
                        "Dots while the camera or the microphone is in use",
                    ),
                    self.choice(
                        "open-on",
                        "Open",
                        "How the closed island opens",
                        &[("On hover", "hover"), ("On click", "click")],
                    ),
                    self.number(
                        "hover-delay",
                        "Rest before opening",
                        "How long the pointer rests on the island first",
                        60,
                        1000,
                        20,
                        |ms| format!("{ms} ms"),
                    )
                    .when(hover),
                    self.number(
                        "island-motion-ms",
                        "Open and close speed",
                        "How long the island takes to open and close",
                        250,
                        1000,
                        50,
                        |ms| format!("{ms} ms"),
                    )
                    .when(!set.reduce_motion),
                    self.switch(
                        "reduce-motion",
                        "Reduce motion",
                        "No springs, fades or slides",
                    ),
                    self.switch(
                        "hover-tabs",
                        "Switch tabs on hover",
                        "Rest the pointer on a tab to turn to its page",
                    ),
                    self.choice(
                        "auto-hide",
                        "Auto-hide",
                        "Out of sight, up into the screen\u{2019}s edge; the pointer there brings it back",
                        &[("Off", "off"), ("Always", "always"), ("Beside windows", "windows")],
                    ),
                    self.number(
                        "auto-hide-delay",
                        "Hide after",
                        "How long the island stays once the pointer has left it",
                        1,
                        60,
                        1,
                        |s| format!("{s} s"),
                    )
                    .when(set.auto_hide != crate::settings::AutoHide::Off),
                    self.choice(
                        "island-monitor",
                        "Display",
                        "With more than one display, where the island is",
                        &[
                            ("As COSMIC\u{2019}s panel", "primary"),
                            ("In use", "active"),
                            ("All", "all"),
                        ],
                    ),
                    row(
                        "Shortcuts",
                        "Super+N opens the island. Add your own in COSMIC, with isle-cosmic --open timer, say",
                        What::Button("Open", Act::Do(Job::Shortcuts)),
                    ),
                ],
            },
        ]
    }

    fn pages(&self) -> Vec<Group> {
        let set = &self.settings;
        let order = Page::order(set);
        let system = |row: Row| row.when(set.system_enabled);
        let last = order.len() - 1;
        let tabs = order.iter().enumerate().map(|(i, page)| {
            let (on, act) = match page {
                Page::Devices => (set.devices_page, "devices-page"),
                Page::Apps => (set.app_usage, "app-usage"),
                Page::System => (set.system_enabled, "system-enabled"),
                _ => (!set.hidden_pages.iter().any(|id| id == page.id()), ""),
            };
            let act = if act.is_empty() {
                Act::Has("hidden-pages", page.id().into(), on)
            } else {
                Act::Set(act, json!(!on))
            };
            let note = match page {
                Page::Devices => "Bluetooth devices and their batteries",
                Page::Apps => "Times the app in front, on this computer only",
                Page::Usage => "Shows once an AI is signed in",
                Page::System => "Live CPU, GPU, memory and network usage",
                _ => "",
            };
            let up = (i > 0).then(|| Act::Move(*page, false));
            let down = (i < last).then(|| Act::Move(*page, true));
            row(page.name(), note, What::Tab(up, down, on, act)).with(page.icon(false))
        });
        let cards = [
            ("music", "Music", "music"),
            ("notifications", "Notifications", "bell"),
            ("timer", "Timer", "timer"),
            ("reminders", "Reminders", "tasks"),
            ("calendar", "Calendar", "calendar"),
            ("apps", "Apps", "apps"),
            ("devices", "Devices", "headphones"),
            ("usage", "AI Usage", "gauge"),
            ("system", "System", "display-symbolic"),
        ]
        .map(|(id, name, icon)| {
            let on = set.home_cards.iter().any(|card| card == id);
            let act = Act::Has("home-cards", id.into(), !on);
            row(name, "", What::Switch(on, act)).with(icon)
        });
        vec![
            Group {
                title: "Tabs",
                note: "The open island\u{2019}s tabs, top here is left there. Use the arrows to reorder them and the \
                       switches to hide the ones you don\u{2019}t use.",
                rows: tabs.collect(),
            },
            Group {
                title: "Home",
                note: "What Home shows. Pick fewer for a cleaner island.",
                rows: cards.into(),
            },
            Group {
                title: "Apps",
                note: "",
                rows: vec![self.job(
                    Job::ClearApps,
                    "Clear app usage",
                    "Forget every day recorded so far",
                    "Clear",
                )],
            },
            Group {
                title: "System",
                note: "Read only while the page, or its card on Home, shows.",
                rows: vec![
                    system(self.switch(
                        "system-cpu",
                        "CPU",
                        "Combined use across all processors, and their temperature",
                    )),
                    system(self.switch(
                        "system-memory",
                        "Memory",
                        "Used and total RAM, and its share",
                    )),
                    system(self.switch(
                        "system-gpu",
                        "GPU",
                        "Use as AMD, Intel or NVIDIA graphics report it",
                    )),
                    system(self.switch("system-network", "Network", "Download and upload speeds")),
                    system(self.switch(
                        "system-network-graph",
                        "Graphs",
                        "Each card\u{2019}s last minute as a small graph",
                    )),
                    system(self.number(
                        "system-interval",
                        "Refresh interval",
                        "Between samples",
                        1,
                        10,
                        1,
                        |n| format!("{n} s"),
                    )),
                ],
            },
        ]
    }

    fn alerts(&self) -> Vec<Group> {
        let set = &self.settings;
        vec![
            Group {
                title: "Notifications",
                note: "",
                rows: vec![
                    row(
                        "Notifications in the island",
                        "Off, COSMIC pops them up itself; its panel lists them either way",
                        What::Switch(self.notices, Act::Notices(!self.notices)),
                    ),
                    self.number(
                        "notification-seconds",
                        "Show for",
                        "How long an app\u{2019}s notification stays; the pointer on it holds it",
                        4,
                        8,
                        1,
                        |s| format!("{s} seconds"),
                    )
                    .when(self.notices),
                    self.switch(
                        "alerts-over-fullscreen",
                        "Over full-screen apps",
                        "Off, what there is to say waits until the film or the game is over",
                    ),
                ],
            },
            Group {
                title: "System",
                note: "",
                rows: vec![
                    self.switch(
                        "replace-osd",
                        "Volume and brightness",
                        "COSMIC\u{2019}s own indicator shows as well: it can\u{2019}t be turned off",
                    ),
                    self.switch("alert-power", "Power", "Charging, and a battery that runs low"),
                    self.switch("alert-network", "Network", "When the connection goes and comes back"),
                    self.switch("alert-bluetooth", "Bluetooth", "Devices as they connect and leave"),
                    self.switch(
                        "alert-bluetooth-battery",
                        "Bluetooth batteries",
                        "When a device\u{2019}s battery runs low",
                    ),
                ],
            },
            Group {
                title: "Calls",
                note: "Found by which app holds the microphone. Nothing is recorded.",
                rows: vec![
                    self.switch(
                        "call-activity",
                        "Show calls",
                        "Their length, mute and a way back, in the island",
                    ),
                    self.switch(
                        "call-preview",
                        "Preview",
                        "The call\u{2019}s window, live on the Call page",
                    )
                    .when(set.call_activity),
                ],
            },
            Group {
                title: "Calendar and Timer",
                note: "",
                rows: vec![
                    self.switch("event-alerts", "Events", "Before an event of yours, and as it starts"),
                    self.number(
                        "event-alert-minutes",
                        "Before an event",
                        "How long ahead it is said",
                        0,
                        60,
                        5,
                        |m| {
                            if m == 0 {
                                "Not ahead".into()
                            } else {
                                format!("{m} min")
                            }
                        },
                    )
                    .when(set.event_alerts),
                    self.switch(
                        "chimes",
                        "Sounds",
                        "As the timer ends and a reminder comes",
                    ),
                    self.switch(
                        "focus-dnd",
                        "Do Not Disturb while you focus",
                        "On as a focus session starts, and off again as it ends",
                    ),
                ],
            },
        ]
    }

    fn music(&self) -> Vec<Group> {
        vec![Group {
            title: "Music",
            note: "",
            rows: vec![
                self.switch(
                    "track-peek",
                    "New songs",
                    "Briefly show the song when it changes",
                ),
                self.switch("album-covers", "Covers", "Show songs\u{2019} covers"),
                self.switch(
                    "lyrics-online",
                    "Synced lyrics",
                    "Looked up at LRCLIB by the song\u{2019}s title, artist and length",
                ),
                self.switch(
                    "lyrics-netease",
                    "Also look on NetEase",
                    "For songs LRCLIB has no lyrics for, at music.163.com",
                )
                .when(self.settings.lyrics_online),
            ],
        }]
    }

    fn shelf(&self) -> Vec<Group> {
        let ignored = self.settings.clipboard_ignored_apps.iter().map(|id| {
            let name = apps::find(id)
                .map_or_else(|| id.trim_end_matches(".desktop").into(), |app| app.name);
            let act = Act::Has("clipboard-ignored-apps", id.clone(), false);
            row(name, "", What::Button("Remove", act))
        });
        let add = row(
            "Add an app",
            "",
            What::Button("Add\u{2026}", Act::Pick(true)),
        );
        vec![
            Group {
                title: "Clipboard",
                note: "Everything stays on this computer.",
                rows: vec![
                    self.switch(
                        "clipboard-history",
                        "Clipboard history",
                        "Keeps what you copy, for the Shelf",
                    ),
                    self.job(
                        Job::ClearCopies,
                        "Clear history",
                        "Pinned items are kept",
                        "Clear",
                    ),
                ],
            },
            Group {
                title: "Never Keep Copies From",
                note: "What a password manager marks as secret is never kept, whatever is here.",
                rows: ignored.chain([add]).collect(),
            },
        ]
    }

    fn pick(&self, apps: &[apps::App]) -> Group {
        let rows = apps.iter().map(|app| {
            let act = Act::Has("clipboard-ignored-apps", app.id.clone(), true);
            row(app.name.clone(), "", What::Button("Add", act))
        });
        let back = row(
            "Every app on this computer",
            "",
            What::Button("Back", Act::Pick(false)),
        );
        Group {
            title: "Add an App",
            note: "",
            rows: [back].into_iter().chain(rows).collect(),
        }
    }

    fn usage(&self) -> Vec<Group> {
        let on = self.settings.usage_enabled;
        let percent = |v: u64| format!("{v} %");
        let plan =
            |key, title: &str, note: &str, icon| self.switch(key, title, note).with(icon).when(on);
        vec![
            Group {
                title: "AI plan usage",
                note: "How much of your AI plans is used, asked of each AI\u{2019}s own service with its sign-in here.",
                rows: vec![
                    self.switch("usage-enabled", "Show AI usage", ""),
                    plan(
                        "usage-claude",
                        "Claude",
                        "Signed in with Claude Code",
                        "claude",
                    ),
                    plan("usage-codex", "ChatGPT", "Signed in with Codex", "openai"),
                    plan("usage-grok", "Grok", "Signed in with Grok", "grok"),
                    plan(
                        "usage-agy",
                        "Antigravity",
                        "Read with agy when the Usage page opens, at most every 30 minutes",
                        "agy",
                    ),
                    plan(
                        "usage-opencode",
                        "OpenCode",
                        "With an OpenCode Go plan",
                        "opencode",
                    ),
                    plan(
                        "usage-qwen",
                        "Qwen Code",
                        "With an Alibaba Cloud plan, read with the Bailian CLI (bl)",
                        "qwen",
                    ),
                ],
            },
            Group {
                title: "AI agents",
                note: "Answer your coding agents from the island when they ask, and know when they are done. Off, Isle takes itself out of that agent\u{2019}s settings again.",
                rows: vec![
                    self.switch("agent-alerts-claude", "Claude Code", "")
                        .with("claude"),
                    self.switch("agent-alerts-codex", "Codex", "")
                        .with("openai"),
                    self.switch(
                        "agent-asks-codex",
                        "Codex permission cards",
                        "Off, Codex asks or approves by itself",
                    )
                    .when(self.settings.agent_alerts_codex),
                ],
            },
            Group {
                title: "Warnings",
                note: "",
                rows: vec![
                    self.number(
                        "usage-warn",
                        "Warn at",
                        "This share of a limit",
                        50,
                        99,
                        5,
                        percent,
                    )
                    .when(on),
                    self.number(
                        "usage-critical",
                        "Warn again at",
                        "Nearly used up",
                        50,
                        100,
                        5,
                        percent,
                    )
                    .when(on),
                ],
            },
        ]
    }

    fn assistant(&self) -> Vec<Group> {
        let set = &self.settings;
        let on = set.voice_assistant;
        let look = |key, title: &str, note: &str, all: Vec<(&str, &str)>| {
            self.choice(key, title, note, &all).when(on)
        };
        let shapes = bot::shapes();
        let shapes = shapes
            .iter()
            .map(|shape| (shape.label.as_str(), shape.id.as_str()));
        let colors = bot::COLORS.iter().map(|color| (color.label, color.id));
        let natural = [("Natural", bot::NATURAL)];
        let mut rows = vec![
            self.switch(
                "voice-assistant",
                "AI assistant",
                "The \u{2726} in the open island and its shortcut. Off, Isle never asks an AI",
            ),
            self.choice(
                "voice-provider",
                "AI",
                "Answers with your own sign-in; Isle runs its actions",
                &[
                    ("Automatic", "auto"),
                    ("Claude", "claude"),
                    ("Codex", "codex"),
                    ("Grok", "grok"),
                    ("OpenCode", "opencode"),
                    ("Pi", "pi"),
                    ("Antigravity", "agy"),
                ],
            )
            .when(on),
        ];
        rows.extend(self.ai_models().map(|row| row.when(on)));
        vec![
            Group {
                title: "Assistant",
                note: "Press Super+Shift+N and speak, or click the \u{2726} and type. Speech is recognised on this computer; the request goes to the AI you pick, with your own sign-in and plan.",
                rows,
            },
            Group {
                title: "Speech",
                note: "",
                rows: vec![
                    self.choice(
                        "voice-speech-model",
                        "Speech recognition",
                        "Bigger is more accurate, and slower; downloaded once",
                        &[
                            ("Tiny (44 MB)", "tiny"),
                            ("Base (82 MB)", "base"),
                            ("Small (265 MB)", "small"),
                            ("Medium (823 MB)", "medium"),
                        ],
                    )
                    .when(on),
                    self.choice(
                        "voice-language",
                        "Language",
                        "The language you speak",
                        &[
                            ("Any (detected)", ""),
                            ("English", "en"),
                            ("German", "de"),
                            ("French", "fr"),
                            ("Spanish", "es"),
                            ("Italian", "it"),
                            ("Portuguese", "pt"),
                            ("Dutch", "nl"),
                            ("Polish", "pl"),
                            ("Japanese", "ja"),
                            ("Indonesian", "id"),
                            ("Indonesian or English", "id,en"),
                        ],
                    )
                    .when(on),
                ],
            },
            Group {
                title: "Privacy",
                note: "",
                rows: vec![
                    self.choice(
                        "voice-keep-chat",
                        "Keep the conversation",
                        "Never more than a day; then it is deleted, with the AI\u{2019}s copy",
                        &[
                            ("Until midnight", "day"),
                            ("2 quiet hours", "idle-2h"),
                            ("30 quiet minutes", "idle-30m"),
                        ],
                    )
                    .when(on),
                    self.job(
                        Job::ClearChat,
                        "Clear the conversation now",
                        "Deletes it here and the AI\u{2019}s copy of it",
                        "Clear",
                    )
                    .when(on),
                    self.switch(
                        "voice-use-selection",
                        "Use selected text",
                        "Send the text you have selected, so the AI can work on it; never from terminals or password managers",
                    )
                    .when(on),
                    self.switch(
                        "voice-read-notifications",
                        "Read notifications",
                        "Let the AI read your recent notifications when you ask about them",
                    )
                    .when(on),
                ],
            },
            Group {
                title: "Look",
                note: "",
                rows: vec![
                    look("bot-shape", "Shape", "", shapes.collect()),
                    look(
                        "bot-color",
                        "Colour",
                        "Natural: the shape\u{2019}s own colours, where it has some",
                        natural.into_iter().chain(colors).collect(),
                    ),
                    look(
                        "bot-glow",
                        "Glow",
                        "The light along the island\u{2019}s edge",
                        vec![("Match", "match"), ("Classic", "classic")],
                    ),
                ],
            },
        ]
    }

    /// The model of the AI picked: those its plan allows, once isled asked.
    fn ai_models(&self) -> Option<Row> {
        let (key, name) = match self.settings.voice_provider.as_str() {
            "claude" => ("voice-claude-model", "Claude"),
            "codex" => ("voice-codex-model", "Codex"),
            "grok" => ("voice-grok-model", "Grok"),
            "opencode" => ("voice-opencode-model", "OpenCode"),
            "pi" => ("voice-pi-model", "Pi"),
            "agy" => ("voice-agy-model", "Antigravity"),
            _ => return None,
        };
        let catalog = self.models.get(self.settings.voice_provider.as_str());
        let own = catalog.and_then(|catalog| catalog.default_name.as_deref());
        let own = match own {
            Some(own) => format!("Default ({own})"),
            None => format!("{name}\u{2019}s default"),
        };
        let mut all = vec![(own, String::new())];
        for model in catalog.map(|catalog| &catalog.models).into_iter().flatten() {
            all.push((model.name.clone(), model.id.clone()));
        }
        let now = self.value(key).as_str().unwrap_or_default().to_owned();
        // One picked that isn't on the plan now comes back once it is.
        if all.iter().all(|(_, id)| *id != now) {
            all.push((now.clone(), now.clone()));
        }
        let at = all.iter().position(|(_, id)| *id == now).unwrap_or(0);
        let all = all.into_iter();
        let all = all.map(|(name, id)| (name, Act::Set(key, json!(id))));
        let plan = catalog.and_then(|catalog| catalog.plan.clone());
        let note = match plan.filter(|plan| !plan.is_empty()) {
            Some(plan) => format!("On your {plan} plan"),
            None => "Shows what your plan allows once Isle asked".into(),
        };
        Some(row("Model", note, What::Choice(all.collect(), at)))
    }

    fn about(&self) -> Vec<Group> {
        vec![
            Group {
                title: "Isle",
                note: "",
                rows: vec![
                    row(
                        "Version",
                        "The island on COSMIC",
                        What::Words(env!("CARGO_PKG_VERSION").into()),
                    ),
                    row(
                        "Website",
                        "Features, installing and updating",
                        What::Button("Open", Act::Do(Job::Site)),
                    ),
                    self.job(
                        Job::Report,
                        "Copy a bug report",
                        "What\u{2019}s installed, what works, and recent activity, ready to paste into a report",
                        "Copy",
                    ),
                ],
            },
            Group {
                title: "Settings",
                note: "",
                rows: vec![self.job(
                    Job::Reset,
                    "Reset all settings",
                    "Back to how Isle came; your data stays",
                    "Reset",
                )],
            },
        ]
    }

    pub fn point(&mut self, at: Option<(f32, f32)>) {
        self.pointer = at;
    }

    pub fn pointed(&self) -> bool {
        self.pointer.is_some()
    }

    /// Whether the pointer is on something to press.
    pub fn over(&self) -> bool {
        self.hit().is_some()
    }

    fn hit(&self) -> Option<&Act> {
        let at = self.pointer?;
        let mut targets = self.targets.iter().rev();
        Some(&targets.find(|target| target.rect.contains(at))?.action)
    }

    pub fn press(&mut self) -> Option<Ask> {
        self.keys = false;
        let act = self.hit().cloned();
        if !matches!(act, Some(Act::Do(_))) {
            self.sure = None;
        }
        self.act(act?)
    }

    pub fn scroll(&mut self, by: f32) {
        self.scroll = (self.scroll + by).clamp(0.0, self.beyond.max(0.0));
    }

    pub fn key(&mut self, key: &Key) -> Option<Ask> {
        self.keys = true;
        let rows: Vec<Row> = self.groups().into_iter().flat_map(|g| g.rows).collect();
        let at = match self.focus {
            Focus::Sections => None,
            Focus::Row(at) => Some(at.min(rows.len().saturating_sub(1))),
        };
        let mut to = |focus| {
            self.focus = focus;
            self.sure = None;
        };
        match (key, at) {
            (Key::Escape, _) if self.picking.is_some() => return self.act(Act::Pick(false)),
            (Key::Escape, _) => return Some(Ask::Close),
            (Key::Tab(n), _) => {
                return Section::ALL.get(*n).and_then(|s| self.act(Act::Go(*s)));
            }
            (Key::Up, None) => return self.act(Act::Go(self.section.beside(-1))),
            (Key::Down, None) => return self.act(Act::Go(self.section.beside(1))),
            (Key::Page(true) | Key::Right { .. } | Key::Enter, None) => to(Focus::Row(0)),
            (Key::Page(false), None) => to(Focus::Row(rows.len().saturating_sub(1))),
            (Key::Page(true) | Key::Down, Some(at)) if at + 1 < rows.len() => {
                to(Focus::Row(at + 1));
            }
            (Key::Page(true), Some(_)) => to(Focus::Sections),
            (Key::Page(false) | Key::Up, Some(at)) => match at.checked_sub(1) {
                Some(at) => to(Focus::Row(at)),
                None => to(Focus::Sections),
            },
            (Key::Left { .. } | Key::Right { .. }, Some(at)) => {
                let right = matches!(key, Key::Right { .. });
                let act = rows.get(at)?.turn(right)?;
                // The keyboard goes with a tab it moves.
                if let Act::Move(..) = act {
                    to(Focus::Row(at.saturating_add_signed(if right {
                        1
                    } else {
                        -1
                    })));
                }
                let asks = self.act(act);
                self.reveal();
                return asks;
            }
            (Key::Enter, Some(at)) => return self.act(rows.get(at)?.act()?),
            (Key::Typed(text), Some(at)) if text == " " => {
                return self.act(rows.get(at)?.act()?);
            }
            _ => {}
        }
        self.reveal();
        None
    }

    /// Scrolls to the row the keyboard is on.
    fn reveal(&mut self) {
        let Focus::Row(at) = self.focus else { return };
        let Some((top, bottom)) = self.drawn.get(at) else {
            return;
        };
        // The first with its group's title.
        let top = if at == 0 { 0.0 } else { top - 12.0 };
        self.scroll = self
            .scroll
            .min(top)
            .max(bottom + 12.0 - self.room)
            .clamp(0.0, self.beyond.max(0.0));
    }

    fn act(&mut self, act: Act) -> Option<Ask> {
        self.said = None;
        let written = match act {
            Act::Go(section) => {
                if section != self.section || self.picking.is_some() {
                    self.section = section;
                    self.picking = None;
                    self.scroll = 0.0;
                }
                self.focus = Focus::Sections;
                self.sure = None;
                let asks = section == Section::Assistant && self.settings.voice_assistant;
                return asks.then_some(Ask::Call("Assistant1", "RefreshModels", Body::None));
            }
            Act::Pick(on) => {
                self.picking = on.then(|| apps::all(&self.settings.clipboard_ignored_apps));
                self.scroll = 0.0;
                self.focus = Focus::Row(0);
                return None;
            }
            Act::Notices(isle) => {
                self.notices = isle;
                return Some(Ask::Notices(isle));
            }
            Act::Do(job) if job.sure() && self.sure != Some(job) => {
                self.sure = Some(job);
                return None;
            }
            Act::Do(Job::Reset) => {
                self.file.clear();
                (self.sure, self.said) = (None, Some(Job::Reset));
                self.save()
            }
            Act::Do(job) => {
                (self.sure, self.said) = (None, Some(job));
                return Some(match job {
                    Job::ClearCopies => Ask::Call("Clipboard1", "Clear", Body::None),
                    Job::ClearApps => Ask::Call("AppUsage1", "Clear", Body::None),
                    Job::ClearChat => Ask::Call("Assistant1", "ClearChat", Body::None),
                    job => Ask::Do(job),
                });
            }
            Act::Set(key, value) => self.write(key, value),
            Act::Has(key, item, wanted) => {
                let now = self.value(key);
                let mut all: Vec<String> = serde_json::from_value(now).unwrap_or_default();
                all.retain(|one| *one != item);
                if wanted {
                    all.push(item);
                }
                self.picking = None;
                self.write(key, json!(all))
            }
            Act::Move(page, on) => {
                let mut order = Page::order(&self.settings);
                let from = order.iter().position(|p| *p == page)?;
                let to = from.checked_add_signed(if on { 1 } else { -1 })?;
                if to >= order.len() {
                    return None;
                }
                order.swap(from, to);
                let order: Vec<_> = if order == Page::ALL {
                    Vec::new()
                } else {
                    order.iter().map(|page| page.id()).collect()
                };
                self.write("page-order", json!(order))
            }
        };
        match written {
            Ok(()) => Some(Ask::Changed),
            Err(err) => {
                log::warn!("could not write {}: {err}", self.path.display());
                None
            }
        }
    }

    /// The window's picture, `size` (logical px) at `scale`.
    pub fn draw(&mut self, size: (u32, u32), scale: f32) -> Option<Pixmap> {
        let (wide, tall) = (size.0 as f32, size.1 as f32);
        let mut layer = Pixmap::new((wide * scale).round() as u32, (tall * scale).round() as u32)?;
        let theme = self.theme;
        let mut art = self.art.take().unwrap_or_else(Art::new);
        let mut targets = std::mem::take(&mut self.targets);
        targets.clear();
        let groups = self.groups();
        let mut c = Canvas {
            layer: &mut layer,
            art: &mut art,
            scale,
            pointer: self.pointer,
            targets: &mut targets,
            shift: (0.0, 0.0),
            alpha: 1.0,
            clip: None,
            glass: false,
            caret: None,
        };
        c.fill(Rect::new(0.0, 0.0, wide, tall), 0.0, theme.back, 1.0);
        self.draw_sections(&mut c, tall);

        let area = Rect::new(SIDE, 0.0, wide - SIDE, tall);
        c.clip = Some(area);
        c.shift.1 = -self.scroll;
        let width = (area.w - 2.0 * MARGIN).min(COLUMN);
        let x = (area.x + (area.w - width) / 2.0).round();
        let mut y = 26.0;
        c.text(
            self.section.name(),
            style(24.0, 600),
            x,
            y + 14.0,
            theme.ink,
            1.0,
        );
        y += 46.0;
        let mut drawn = Vec::new();
        for group in &groups {
            y = self.draw_group(&mut c, group, Rect::new(x, y, width, 0.0), &mut drawn);
            y += 22.0;
        }
        self.drawn = drawn;
        self.room = tall;
        self.beyond = (y - tall).max(0.0);
        if self.beyond > 0.0 {
            // How far down it is.
            c.shift.1 = 0.0;
            let bar = (tall * tall / (tall + self.beyond)).max(30.0);
            let at = (tall - bar - 8.0) * (self.scroll / self.beyond).min(1.0) + 4.0;
            c.fill(Rect::new(wide - 8.0, at, 4.0, bar), 2.0, theme.ink, 0.3);
        }
        self.art = Some(art);
        self.targets = targets;
        // There may be less than before.
        if self.scroll > self.beyond {
            self.scroll = self.beyond;
            return self.draw(size, scale);
        }
        Some(layer)
    }

    fn draw_sections(&self, c: &mut Canvas<Act>, tall: f32) {
        let theme = self.theme;
        c.fill(Rect::new(0.0, 0.0, SIDE, tall), 0.0, theme.side, 1.0);
        for (i, section) in Section::ALL.into_iter().enumerate() {
            let rect = Rect::new(10.0, 14.0 + i as f32 * 42.0, SIDE - 20.0, 38.0);
            let lit = c.target(rect, Act::Go(section));
            let on = section == self.section;
            if on || lit {
                c.fill(rect, 10.0, theme.ink, if on { 0.12 } else { 0.06 });
            }
            if on && self.keys && self.focus == Focus::Sections {
                c.outline(rect, 10.0, 2.0, theme.accent, 1.0);
            }
            let ink = if on { theme.accent } else { theme.ink };
            c.icon(section.icon(), rect.x + 20.0, rect.cy(), 16.0, ink, 1.0);
            let set = style(13.5, if on { 600 } else { 500 });
            c.text(section.name(), set, rect.x + 40.0, rect.cy(), ink, 1.0);
        }
    }

    /// A card of rows under its title, from `at`; where it ends.
    fn draw_group(
        &self,
        c: &mut Canvas<Act>,
        group: &Group,
        at: Rect,
        drawn: &mut Vec<(f32, f32)>,
    ) -> f32 {
        let theme = self.theme;
        let mut y = at.y;
        c.text(group.title, style(14.0, 600), at.x, y + 8.0, theme.ink, 1.0);
        y += 24.0;
        if !group.note.is_empty() {
            y += c.paragraph(group.note, NOTE, at.x, y, at.w, 4, theme.ink, 0.7) + 6.0;
        }
        let mut talls = Vec::new();
        for row in &group.rows {
            let room = words_room(c, row, at.w);
            let note = if row.note.is_empty() {
                0.0
            } else {
                c.height(&row.note, NOTE, room, 3) + 3.0
            };
            talls.push((17.0 + note + 24.0).max(48.0));
        }
        let card = Rect::new(at.x, y, at.w, talls.iter().sum());
        c.fill(card, 12.0, theme.card, 1.0);
        for (i, (row, tall)) in group.rows.iter().zip(talls).enumerate() {
            let rect = Rect::new(at.x, y, at.w, tall);
            if i > 0 {
                let line = Rect::new(rect.x + PAD, rect.y, rect.w - 2.0 * PAD, 1.0);
                c.fill(line, 0.0, theme.ink, 0.1);
            }
            self.draw_row(c, row, rect, drawn.len());
            drawn.push((rect.y, rect.bottom()));
            y += tall;
        }
        y
    }

    fn draw_row(&self, c: &mut Canvas<Act>, row: &Row, rect: Rect, index: usize) {
        let theme = self.theme;
        let alpha = if row.on { 1.0 } else { 0.4 };
        // The whole row presses a switch.
        if let What::Switch(_, act) = &row.what
            && row.on
            && c.target(rect, act.clone())
        {
            c.fill(rect.inset(2.0), 10.0, theme.ink, 0.04);
        }
        if self.keys && self.focus == Focus::Row(index) {
            c.outline(rect.inset(2.0), 10.0, 2.0, theme.accent, 1.0);
        }
        let mut x = rect.x + PAD;
        if let Some(icon) = row.icon {
            c.icon(icon, x + 9.0, rect.cy(), 18.0, theme.ink, alpha);
            x += 32.0;
        }
        let room = words_room(c, row, rect.w);
        if row.note.is_empty() {
            c.fitted(&row.title, TITLE, x, rect.cy(), room, theme.ink, alpha);
        } else {
            c.fitted(&row.title, TITLE, x, rect.y + 20.5, room, theme.ink, alpha);
            c.paragraph(
                &row.note,
                NOTE,
                x,
                rect.y + 32.0,
                room,
                3,
                theme.ink,
                0.65 * alpha,
            );
        }
        self.draw_control(c, row, rect.right() - PAD, rect.cy(), alpha);
    }

    fn draw_control(&self, c: &mut Canvas<Act>, row: &Row, right: f32, cy: f32, alpha: f32) {
        let theme = self.theme;
        match &row.what {
            What::Switch(on, _) => self.toggle(c, *on, right, cy, alpha),
            What::Words(words) => {
                c.ending(words, figures(13.0, 500), right, cy, theme.ink, 0.8);
            }
            What::Button(words, act) => {
                let wide = c.measure(words, style(13.0, 600)) + 32.0;
                let rect = Rect::new(right - wide, cy - 15.0, wide, 30.0);
                let sure = matches!(act, Act::Do(job) if self.sure == Some(*job));
                let lit = row.on && c.target(rect, act.clone());
                let (fill, ink) = if sure {
                    (RED, WHITE)
                } else {
                    (theme.control, theme.ink)
                };
                c.fill(rect, 15.0, fill, alpha);
                if lit {
                    c.fill(rect, 15.0, theme.ink, 0.1);
                }
                c.centred(words, style(13.0, 600), rect.cx(), cy, ink, alpha);
            }
            What::Choice(all, at) if stepped(c, all) => {
                let to = |by: isize| Some(all.get(at.checked_add_signed(by)?)?.1.clone());
                let wide = control(c, &row.what);
                self.round(
                    c,
                    "chevron-right-symbolic",
                    right - 15.0,
                    cy,
                    &to(1),
                    row.on,
                    alpha,
                );
                let left = right - wide + 15.0;
                self.round(c, "chevron-left-symbolic", left, cy, &to(-1), row.on, alpha);
                let (name, room) = (&all[*at].0, wide - 72.0);
                let long = c.measure(name, style(13.0, 600)).min(room);
                let x = right - (wide + long) / 2.0;
                c.fitted(name, style(13.0, 600), x, cy, room, theme.ink, alpha);
            }
            What::Choice(all, at) => {
                let wide = control(c, &row.what);
                let whole = Rect::new(right - wide, cy - 15.0, wide, 30.0);
                c.fill(whole, 15.0, theme.control, alpha);
                let mut x = whole.x;
                for (i, (name, act)) in all.iter().enumerate() {
                    let wide = c.measure(name, style(12.5, 600)) + 24.0;
                    let rect = Rect::new(x, whole.y, wide, whole.h);
                    let lit = row.on && c.target(rect, act.clone());
                    let ink = if i == *at {
                        c.fill(rect, 15.0, theme.accent, alpha);
                        theme.on_accent
                    } else {
                        if lit {
                            c.fill(rect, 15.0, theme.ink, 0.1);
                        }
                        theme.ink
                    };
                    c.centred(name, style(12.5, 600), rect.cx(), cy, ink, alpha);
                    x += wide;
                }
            }
            What::Number(words, less, more) => {
                let more_at = right - 15.0;
                let wide = control(c, &row.what);
                let less_at = right - wide + 15.0;
                self.round(c, "plus-symbolic", more_at, cy, more, row.on, alpha);
                self.round(c, "minus-symbolic", less_at, cy, less, row.on, alpha);
                let middle = (less_at + more_at) / 2.0;
                c.centred(words, figures(13.0, 600), middle, cy, theme.ink, alpha);
            }
            What::Tab(up, down, on, act) => {
                let rect = Rect::new(right - 44.0, cy - 14.0, 44.0, 28.0);
                c.target(rect, act.clone());
                self.toggle(c, *on, right, cy, alpha);
                let at = right - 44.0 - 28.0;
                self.round(c, "chevron-down-symbolic", at, cy, down, true, alpha);
                self.round(c, "chevron-up-symbolic", at - 36.0, cy, up, true, alpha);
            }
        }
    }

    fn toggle(&self, c: &mut Canvas<Act>, on: bool, right: f32, cy: f32, alpha: f32) {
        let theme = self.theme;
        let rect = Rect::new(right - 44.0, cy - 12.0, 44.0, 24.0);
        if on {
            c.fill(rect, 12.0, theme.accent, alpha);
            c.dot(rect.right() - 12.0, cy, 18.0, theme.on_accent, alpha);
        } else {
            c.fill(rect, 12.0, theme.ink, 0.3 * alpha);
            c.dot(rect.x + 12.0, cy, 18.0, theme.card, alpha);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn round(
        &self,
        c: &mut Canvas<Act>,
        icon: &'static str,
        cx: f32,
        cy: f32,
        act: &Option<Act>,
        on: bool,
        alpha: f32,
    ) {
        let theme = self.theme;
        let rect = Rect::round(cx, cy, 30.0, 30.0);
        let act = act.as_ref().filter(|_| on);
        let lit = act.is_some_and(|act| c.target(rect, act.clone()));
        let alpha = if act.is_some() { alpha } else { 0.4 * alpha };
        c.fill(rect, 15.0, theme.control, alpha);
        if lit {
            c.fill(rect, 15.0, theme.ink, 0.1);
        }
        c.icon(icon, cx, cy, 14.0, theme.ink, alpha);
    }
}

/// How wide these are, all beside each other.
fn beside(c: &mut Canvas<Act>, all: &[(String, Act)]) -> f32 {
    let names = all
        .iter()
        .map(|(name, _)| c.measure(name, style(12.5, 600)) + 24.0);
    names.sum()
}

/// Whether they are too many for that: one shows, with the ones before and after it a press away.
fn stepped(c: &mut Canvas<Act>, all: &[(String, Act)]) -> bool {
    beside(c, all) > 320.0
}

/// How wide what is at a row's right is.
fn control(c: &mut Canvas<Act>, what: &What) -> f32 {
    match what {
        What::Switch(..) => 44.0,
        What::Words(words) => c.measure(words, figures(13.0, 500)),
        What::Button(words, _) => c.measure(words, style(13.0, 600)) + 32.0,
        What::Choice(all, _) if stepped(c, all) => {
            let names = all
                .iter()
                .map(|(name, _)| c.measure(name, style(13.0, 600)));
            names.fold(0.0, f32::max).min(180.0) + 76.0
        }
        What::Choice(all, _) => beside(c, all),
        What::Number(..) => 30.0 + 88.0 + 30.0,
        What::Tab(..) => 44.0 + 13.0 + 66.0,
    }
}

/// How wide a row's words may be.
fn words_room(c: &mut Canvas<Act>, row: &Row, wide: f32) -> f32 {
    let icon = if row.icon.is_some() { 32.0 } else { 0.0 };
    wide - 2.0 * PAD - icon - control(c, &row.what) - 20.0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn prefs(name: &str) -> Prefs {
        let folder = std::env::temp_dir().join(format!("isle-prefs-{name}-{}", std::process::id()));
        std::fs::remove_dir_all(&folder).ok();
        let mut prefs = Prefs::new(folder.join("cosmic.json"));
        prefs.theme = DARK;
        prefs
    }

    fn picture(prefs: &mut Prefs, name: &str) {
        let picture = prefs.draw(SIZE, 1.0).unwrap();
        if let Some(folder) = std::env::var_os("ISLE_PICTURES") {
            let path = PathBuf::from(folder).join(format!("prefs-{name}.png"));
            picture.save_png(path).unwrap();
        }
    }

    fn acts(what: &What) -> Vec<&Act> {
        match what {
            What::Switch(_, act) | What::Button(_, act) => vec![act],
            What::Choice(all, _) => all.iter().map(|(_, act)| act).collect(),
            What::Number(_, less, more) => less.iter().chain(more).collect(),
            What::Tab(up, down, _, act) => up.iter().chain(down).chain([act]).collect(),
            What::Words(_) => Vec::new(),
        }
    }

    #[test]
    fn every_row_sets_a_setting_there_is() {
        let mut prefs = prefs("rows");
        let own = json!(Settings::default());
        for section in Section::ALL {
            prefs.section = section;
            for row in prefs.groups().iter().flat_map(|group| &group.rows) {
                for act in acts(&row.what) {
                    let (key, value) = match act {
                        Act::Set(key, value) => (key, value.clone()),
                        Act::Has(key, item, _) => (key, json!([item])),
                        _ => continue,
                    };
                    assert!(own.get(key).is_some(), "{key}");
                    let one = json!({*key: value});
                    let set: Settings = serde_json::from_value(one).expect(key);
                    // Read back as it was written.
                    assert_eq!(json!(set)[key], value, "{key}");
                }
            }
            for light in [false, true] {
                prefs.theme = if light { LIGHT } else { DARK };
                let name = format!("{}{}", section.name(), if light { "-light" } else { "" });
                picture(&mut prefs, &name);
                prefs.scroll = 400.0;
                picture(&mut prefs, &format!("{name}-below"));
                prefs.scroll = 0.0;
            }
        }
    }

    #[test]
    fn only_what_differs_is_written() {
        let mut prefs = prefs("write");
        let path = prefs.path.clone();
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, r#"{"of-another": 1, "open-on": "click"}"#).unwrap();
        prefs.read();
        let pill = Act::Set("island-shape", json!("pill"));
        assert_eq!(prefs.act(pill), Some(Ask::Changed));
        prefs.act(Act::Set("open-on", json!("hover")));
        let file: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(file, json!({"of-another": 1, "island-shape": "pill"}));
        // One with a mistake in it is kept.
        std::fs::write(&path, "{oops").unwrap();
        prefs.read();
        prefs.act(Act::Has("hidden-pages", "timer".into(), true));
        assert_eq!(prefs.settings.hidden_pages, ["timer"]);
        let old = std::fs::read_to_string(path.with_extension("json.old")).unwrap();
        assert_eq!(old, "{oops");
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn the_keyboard_reaches_everything() {
        let mut prefs = prefs("keys");
        picture(&mut prefs, "keys-0");
        let (left, right) = (
            Key::Left {
                word: false,
                extend: false,
            },
            Key::Right {
                word: false,
                extend: false,
            },
        );
        // Shape: a pill, and back.
        prefs.key(&Key::Page(true));
        assert_eq!(prefs.focus, Focus::Row(0));
        assert_eq!(prefs.key(&right), Some(Ask::Changed));
        assert_eq!(prefs.settings.island_shape, crate::settings::Shape::Pill);
        assert_eq!(prefs.key(&right), None);
        assert_eq!(prefs.key(&left), Some(Ask::Changed));
        // The last row scrolls into sight.
        prefs.key(&Key::Up);
        prefs.key(&Key::Page(false));
        assert!(prefs.scroll > 0.0);
        picture(&mut prefs, "keys-1");
        // The Pages: Music goes below Notifications, and the keyboard with it.
        prefs.key(&Key::Tab(1));
        picture(&mut prefs, "keys-2");
        prefs.key(&Key::Enter);
        prefs.key(&Key::Down);
        prefs.key(&right);
        assert_eq!(Page::order(&prefs.settings)[2], Page::Music);
        assert_eq!(prefs.focus, Focus::Row(2));
        prefs.key(&left);
        assert!(prefs.settings.page_order.is_empty());
        assert_eq!(prefs.key(&Key::Escape), Some(Ask::Close));
        std::fs::remove_dir_all(prefs.path.parent().unwrap()).unwrap();
    }

    #[test]
    fn what_can_t_be_taken_back_is_asked_twice() {
        let mut prefs = prefs("sure");
        let clear = || Act::Do(Job::ClearCopies);
        assert_eq!(prefs.act(clear()), None);
        prefs.act(Act::Go(Section::Shelf));
        assert_eq!(prefs.act(clear()), None);
        picture(&mut prefs, "sure");
        assert!(matches!(prefs.act(clear()), Some(Ask::Call(..))));
    }

    #[test]
    fn the_colours_are_cosmic_s() {
        let folder = std::env::temp_dir().join(format!("isle-theme-{}", std::process::id()));
        let dark = folder.join("com.system76.CosmicTheme.Dark/v1");
        std::fs::create_dir_all(&dark).unwrap();
        assert_eq!(Theme::read(std::slice::from_ref(&folder)), DARK);
        std::fs::write(
            dark.join("accent"),
            "(base: (red: 1.0, green: 0.5, blue: 0.0, alpha: 1.0), hover: (red: 0.0, green: 0.0, blue: 0.0, \
             alpha: 1.0), on: (red: 0.1, green: 0.1, blue: 0.1, alpha: 1.0))",
        )
        .unwrap();
        let theme = Theme::read(std::slice::from_ref(&folder));
        assert_eq!(theme.accent, [1.0, 0.5, 0.0]);
        assert_eq!(theme.back, DARK.back);
        std::fs::remove_dir_all(&folder).unwrap();
    }
}

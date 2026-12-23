// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 zickrian

use std::path::{Path, PathBuf};

use anyhow::Context;
use isle_core::clock::Hours;
use isle_core::motion::{MOTION_LEAST_MS, MOTION_MOST_MS, MOTION_MS};
use serde::{Deserialize, Serialize};

/// Joined to the screen's top with its shoulders, or floating free.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Shape {
    #[default]
    Notch,
    Pill,
}

/// Black, or see-through with what is behind it blurred. GNOME's two other glasses are that one here.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
    #[default]
    Black,
    #[serde(alias = "clear", alias = "crystal")]
    Glass,
}

/// 12- or 24-hour, or as COSMIC's own clock.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ClockFormat {
    #[default]
    #[serde(rename = "system")]
    System,
    #[serde(rename = "12h")]
    Twelve,
    #[serde(rename = "24h")]
    TwentyFour,
}

/// Whether the clock shows seconds: as COSMIC's own, always, or never.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Seconds {
    #[default]
    System,
    Show,
    Hide,
}

/// What opens the island.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum OpenOn {
    #[default]
    Hover,
    Click,
}

/// When the closed island goes out of sight, up into the screen's edge.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AutoHide {
    #[default]
    Off,
    /// While the pointer is elsewhere.
    Always,
    /// While a window reaches up to it.
    Windows,
}

/// Which displays the island is on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Monitor {
    /// Where COSMIC's panel is: COSMIC knows no main display.
    #[default]
    Primary,
    /// The one in use as it opens.
    Active,
    All,
}

/// The displays the island is on, by COSMIC's names for them.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub enum Places {
    All,
    Active,
    Name(String),
}

impl Places {
    fn read(monitor: Monitor, folders: &[PathBuf]) -> Self {
        match monitor {
            Monitor::All => Self::All,
            Monitor::Active => Self::Active,
            Monitor::Primary => cosmic(folders, "com.system76.CosmicPanel.Panel", "output")
                .and_then(|value| ron::from_str(&value).ok())
                // As COSMIC comes.
                .unwrap_or(Self::All),
        }
    }
}

/// `~/.config/isle/cosmic.json`: the GNOME extension's settings by the same names and defaults, those COSMIC's island
/// has. One left out, or a file that isn't there, is its default; a key Isle doesn't know is left alone.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct Settings {
    pub island_shape: Shape,
    pub island_theme: Theme,
    /// How dark the glass is (%).
    pub glass_tint: u32,
    pub island_monitor: Monitor,
    pub open_on: OpenOn,
    /// How long the pointer rests on the island before it opens (ms).
    pub hover_delay: u64,
    pub island_motion_ms: u32,
    /// No springs, fades or slides.
    pub reduce_motion: bool,
    pub clock_date: bool,
    pub clock_format: ClockFormat,
    pub clock_meridiem: bool,
    pub clock_seconds: Seconds,
    /// The clock on the closed island.
    pub island_clock: bool,
    /// The song in the clock's place while music plays.
    pub compact_song_title: bool,
    /// The open island's tab shows no name.
    pub icon_only_tabs: bool,
    /// The pointer resting on a tab turns to its page.
    pub hover_tabs: bool,
    pub auto_hide: AutoHide,
    /// How long it stays before it hides, in seconds.
    pub auto_hide_delay: u32,
    /// Do Not Disturb during focus sessions.
    pub focus_dnd: bool,
    /// What there is to say shows over a fullscreen app too.
    pub alerts_over_fullscreen: bool,
    pub lyrics_online: bool,
    pub lyrics_netease: bool,
    pub album_covers: bool,
    pub track_peek: bool,
    /// A sound as the timer ends and a reminder comes.
    pub chimes: bool,
    /// The volume and the brightness as they change.
    pub replace_osd: bool,
    /// How long an app's notification stays, in seconds.
    pub notification_seconds: u32,
    pub alert_power: bool,
    pub alert_network: bool,
    pub alert_bluetooth: bool,
    pub alert_bluetooth_battery: bool,
    /// Finds calls by who holds the microphone.
    pub call_activity: bool,
    /// The call's window, live on its page.
    pub call_preview: bool,
    /// Dots while the camera or the microphone is in use.
    pub privacy_indicators: bool,
    pub event_alerts: bool,
    pub event_alert_minutes: u32,
    pub devices_page: bool,
    /// Times the app in front, for the Apps page.
    pub app_usage: bool,
    /// The System page, its cards, their graphs, and the seconds between samples.
    pub system_enabled: bool,
    pub system_cpu: bool,
    pub system_gpu: bool,
    pub system_memory: bool,
    pub system_network: bool,
    pub system_network_graph: bool,
    pub system_interval: u64,
    /// How much of the user's AI plans is used, asked of each AI's own service with the sign-in it has here.
    pub usage_enabled: bool,
    pub usage_claude: bool,
    pub usage_codex: bool,
    pub usage_grok: bool,
    pub usage_agy: bool,
    pub usage_opencode: bool,
    pub usage_qwen: bool,
    /// From these shares (%) a limit warns, and is nearly used up.
    pub usage_warn: u32,
    pub usage_critical: u32,
    /// Claude Code and Codex on the island: what they wait for, and when they are done.
    pub agent_alerts_claude: bool,
    pub agent_alerts_codex: bool,
    /// Codex's permissions are asked on the island; else Codex asks, or approves, by itself.
    pub agent_asks_codex: bool,
    /// The assistant, and which AI it is ("auto", "claude"…), each AI with its own model ("": its default).
    pub voice_assistant: bool,
    pub voice_provider: String,
    pub voice_agy_model: String,
    pub voice_claude_model: String,
    pub voice_codex_model: String,
    pub voice_grok_model: String,
    pub voice_opencode_model: String,
    pub voice_pi_model: String,
    /// The model that turns speech into text here, and the language spoken ("": any).
    pub voice_speech_model: String,
    pub voice_language: String,
    /// How long the conversation is kept: "day", "idle-2h" or "idle-30m".
    pub voice_keep_chat: String,
    /// What the AI may be told of besides: the text selected as it opens, the notifications.
    pub voice_use_selection: bool,
    pub voice_read_notifications: bool,
    /// How the assistant looks: one of Isle's shapes, its colour and the light it gives.
    pub bot_shape: String,
    pub bot_color: String,
    pub bot_glow: String,
    pub hidden_pages: Vec<String>,
    /// The tabs' order; empty for Isle's own.
    pub page_order: Vec<String>,
    /// Keeps what was copied, for the Shelf.
    pub clipboard_history: bool,
    /// The apps (by their desktop files) whose copies it leaves out.
    pub clipboard_ignored_apps: Vec<String>,
    /// The pages with a card on Home.
    pub home_cards: Vec<String>,
}

/// Known password managers.
const IGNORED: [&str; 7] = [
    "org.keepassxc.KeePassXC.desktop",
    "com.bitwarden.desktop.desktop",
    "bitwarden.desktop",
    "1password.desktop",
    "org.gnome.World.Secrets.desktop",
    "org.gnome.seahorse.Application.desktop",
    "proton-pass.desktop",
];

impl Default for Settings {
    fn default() -> Self {
        Self {
            island_shape: Shape::Notch,
            island_theme: Theme::Black,
            glass_tint: 0,
            island_monitor: Monitor::Primary,
            open_on: OpenOn::Hover,
            hover_delay: 120,
            island_motion_ms: MOTION_MS,
            reduce_motion: false,
            clock_date: false,
            clock_format: ClockFormat::System,
            clock_meridiem: true,
            clock_seconds: Seconds::System,
            island_clock: true,
            compact_song_title: false,
            icon_only_tabs: false,
            hover_tabs: false,
            auto_hide: AutoHide::Off,
            auto_hide_delay: 3,
            focus_dnd: true,
            alerts_over_fullscreen: false,
            lyrics_online: true,
            lyrics_netease: false,
            album_covers: true,
            track_peek: true,
            chimes: true,
            replace_osd: true,
            notification_seconds: 4,
            alert_power: true,
            alert_network: true,
            alert_bluetooth: true,
            alert_bluetooth_battery: true,
            call_activity: true,
            call_preview: true,
            privacy_indicators: true,
            event_alerts: true,
            event_alert_minutes: 5,
            devices_page: false,
            app_usage: false,
            system_enabled: false,
            system_cpu: true,
            system_gpu: true,
            system_memory: true,
            system_network: true,
            system_network_graph: true,
            system_interval: 2,
            usage_enabled: true,
            usage_claude: true,
            usage_codex: true,
            usage_grok: true,
            usage_agy: false,
            usage_opencode: true,
            usage_qwen: true,
            usage_warn: 80,
            usage_critical: 95,
            agent_alerts_claude: true,
            agent_alerts_codex: true,
            agent_asks_codex: true,
            voice_assistant: true,
            voice_provider: "auto".into(),
            voice_agy_model: "gemini-3.8-flash-low".into(),
            voice_claude_model: "sonnet".into(),
            voice_codex_model: String::new(),
            voice_grok_model: String::new(),
            voice_opencode_model: String::new(),
            voice_pi_model: String::new(),
            voice_speech_model: "small".into(),
            voice_language: String::new(),
            voice_keep_chat: "day".into(),
            voice_use_selection: false,
            voice_read_notifications: false,
            bot_shape: "circle".into(),
            bot_color: "cloud".into(),
            bot_glow: "match".into(),
            hidden_pages: Vec::new(),
            page_order: Vec::new(),
            clipboard_history: true,
            clipboard_ignored_apps: IGNORED.map(String::from).to_vec(),
            home_cards: ["notifications", "timer", "reminders", "calendar"]
                .map(String::from)
                .to_vec(),
        }
    }
}

impl Settings {
    pub fn path() -> Option<PathBuf> {
        Some(dirs::config_dir()?.join("isle/cosmic.json"))
    }

    /// The file's settings; one that can't be read is said in the log and leaves the defaults.
    pub fn load(path: &Path) -> Self {
        let text = match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Self::default(),
            Err(err) => {
                log::warn!("could not read {}: {err}", path.display());
                return Self::default();
            }
        };
        match serde_json::from_str::<Self>(&text) {
            Ok(settings) => settings.kept(),
            Err(err) => {
                log::warn!(
                    "{} has a mistake, so Isle's defaults are used: {err}",
                    path.display()
                );
                Self::default()
            }
        }
    }

    pub fn places(&self) -> Places {
        Places::read(self.island_monitor, &cosmic_folders())
    }

    /// Every number within what the GNOME extension's settings allow.
    fn kept(mut self) -> Self {
        self.hover_delay = self.hover_delay.clamp(60, 1000);
        self.auto_hide_delay = self.auto_hide_delay.clamp(1, 60);
        self.island_motion_ms = self.island_motion_ms.clamp(MOTION_LEAST_MS, MOTION_MOST_MS);
        self.event_alert_minutes = self.event_alert_minutes.min(60);
        self.usage_warn = self.usage_warn.clamp(50, 99);
        self.usage_critical = self.usage_critical.clamp(50, 100);
        self.notification_seconds = self.notification_seconds.clamp(4, 8);
        self
    }

    /// How the island's clocks are written, `cosmic` being COSMIC's own clock's.
    pub fn hours(&self, cosmic: CosmicClock) -> Hours {
        let twelve = match self.clock_format {
            ClockFormat::System => !cosmic.military,
            ClockFormat::Twelve => true,
            ClockFormat::TwentyFour => false,
        };
        Hours {
            twelve,
            meridiem: twelve && self.clock_meridiem,
            seconds: match self.clock_seconds {
                Seconds::System => cosmic.seconds,
                Seconds::Show => true,
                Seconds::Hide => false,
            },
        }
    }
}

/// Where COSMIC's settings are: the user's, then the system's own.
pub fn cosmic_folders() -> Vec<PathBuf> {
    let user = dirs::config_dir().map(|dir| dir.join("cosmic"));
    let system = std::env::var("XDG_DATA_DIRS")
        .ok()
        .filter(|dirs| !dirs.is_empty())
        .unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    let system = std::env::split_paths(&system).map(|dir| dir.join("cosmic"));
    user.into_iter().chain(system).collect()
}

/// COSMIC keeps each setting in a file of its own, its value as RON writes it.
pub fn cosmic(folders: &[PathBuf], of: &str, name: &str) -> Option<String> {
    let file = |folder: &PathBuf| folder.join(of).join("v1").join(name);
    folders
        .iter()
        .find_map(|folder| std::fs::read_to_string(file(folder)).ok())
}

/// The icon theme chosen in COSMIC's settings.
pub fn icon_theme() -> Option<String> {
    let value = cosmic(&cosmic_folders(), "com.system76.CosmicTk", "icon_theme")?;
    ron::from_str(&value).ok()
}

pub const NOTIFICATIONS: &str = "com.system76.CosmicNotifications";

/// Who shows the apps' notifications, by COSMIC's own settings for them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Notices {
    /// COSMIC shows none (`max_notifications` is 0), so the island does.
    pub isle: bool,
    pub do_not_disturb: bool,
}

impl Notices {
    pub fn load() -> Self {
        Self::read(&cosmic_folders())
    }

    fn read(folders: &[PathBuf]) -> Self {
        let value = |name: &str| cosmic(folders, NOTIFICATIONS, name);
        Self {
            isle: value("max_notifications").is_some_and(|most| most.trim() == "0"),
            do_not_disturb: value("do_not_disturb").is_some_and(|on| on.trim() == "true"),
        }
    }

    /// Has the island show them, or COSMIC again, as many at once as it comes with. COSMIC follows the file, and keeps
    /// its list of them either way.
    pub fn choose(isle: bool) -> anyhow::Result<()> {
        Self::write("max_notifications", if isle { "0" } else { "3" })
    }

    /// COSMIC's Do Not Disturb, on or off.
    pub fn set_quiet(on: bool) -> anyhow::Result<()> {
        Self::write("do_not_disturb", if on { "true" } else { "false" })
    }

    fn write(name: &str, value: &str) -> anyhow::Result<()> {
        write_cosmic(NOTIFICATIONS, name, value)
    }
}

fn write_cosmic(of: &str, name: &str, value: &str) -> anyhow::Result<()> {
    let cosmic = dirs::config_dir().context("no home folder")?.join("cosmic");
    let folder = cosmic.join(of).join("v1");
    std::fs::create_dir_all(&folder)?;
    // Whole or not at all: COSMIC reads it as it changes. Beside the settings, not among them.
    let new = cosmic.join(format!(".isle-{}", std::process::id()));
    std::fs::write(&new, value)?;
    std::fs::rename(&new, folder.join(name))?;
    Ok(())
}

/// COSMIC's dark style, or its light one.
pub fn set_dark(on: bool) -> anyhow::Result<()> {
    let value = if on { "true" } else { "false" };
    write_cosmic("com.system76.CosmicTheme.Mode", "is_dark", value)
}

/// What COSMIC's clock in the panel is set to (Settings → Time & Language).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CosmicClock {
    pub military: bool,
    pub seconds: bool,
    /// 0 for Sunday.
    pub first_weekday: u32,
}

impl CosmicClock {
    /// From COSMIC's settings: the user's, else the system's, else as COSMIC comes.
    pub fn load() -> Self {
        Self::read(&cosmic_folders())
    }

    fn read(folders: &[PathBuf]) -> Self {
        let value = |name: &str| cosmic(folders, "com.system76.CosmicAppletTime", name);
        let on = |name: &str| value(name).is_some_and(|text| text.trim() == "true");
        Self {
            military: on("military_time"),
            seconds: on("show_seconds"),
            // COSMIC counts from Monday, and comes with Sunday (6).
            first_weekday: value("first_day_of_week")
                .and_then(|text| text.trim().parse::<u32>().ok())
                .map_or(0, |day| (day + 1) % 7),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_may_say_only_what_differs() {
        let settings: Settings =
            serde_json::from_str(r#"{"island-shape": "pill", "glass-tint": 40}"#).unwrap();
        assert_eq!(settings.island_shape, Shape::Pill);
        assert_eq!(settings.hover_delay, 120);
    }

    #[test]
    fn the_island_is_where_the_panel_is() {
        let dir = std::env::temp_dir().join(format!("isle-cosmic-panel-{}", std::process::id()));
        let panel = dir.join("com.system76.CosmicPanel.Panel/v1");
        std::fs::create_dir_all(&panel).unwrap();
        let read = |monitor| Places::read(monitor, std::slice::from_ref(&dir));
        assert_eq!(read(Monitor::Primary), Places::All);
        std::fs::write(panel.join("output"), r#"Name("DP-1")"#).unwrap();
        assert_eq!(read(Monitor::Primary), Places::Name("DP-1".into()));
        assert_eq!(read(Monitor::All), Places::All);
        std::fs::write(panel.join("output"), "Active").unwrap();
        assert_eq!(read(Monitor::Primary), Places::Active);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn numbers_stay_within_their_limits() {
        let settings = Settings {
            hover_delay: 0,
            island_motion_ms: 1,
            event_alert_minutes: 900,
            ..Settings::default()
        }
        .kept();
        assert_eq!(settings.hover_delay, 60);
        assert_eq!(settings.island_motion_ms, MOTION_LEAST_MS);
        assert_eq!(settings.event_alert_minutes, 60);
    }

    #[test]
    fn the_island_shows_notifications_where_cosmic_shows_none() {
        let dir = std::env::temp_dir().join(format!("isle-cosmic-notices-{}", std::process::id()));
        let folder = dir.join(NOTIFICATIONS).join("v1");
        std::fs::create_dir_all(&folder).unwrap();
        let read = || Notices::read(std::slice::from_ref(&dir));
        assert_eq!(read(), Notices::default());
        std::fs::write(folder.join("max_notifications"), "3").unwrap();
        assert!(!read().isle);
        std::fs::write(folder.join("max_notifications"), "0\n").unwrap();
        std::fs::write(folder.join("do_not_disturb"), "true").unwrap();
        assert!(read().isle && read().do_not_disturb);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_clock_is_cosmic_s_unless_told_otherwise() {
        let dir = std::env::temp_dir().join(format!("isle-cosmic-clock-{}", std::process::id()));
        let time = dir.join("com.system76.CosmicAppletTime/v1");
        std::fs::create_dir_all(&time).unwrap();
        std::fs::write(time.join("military_time"), "true").unwrap();
        std::fs::write(time.join("first_day_of_week"), "0").unwrap();
        let cosmic = CosmicClock::read(std::slice::from_ref(&dir));
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(
            cosmic,
            CosmicClock {
                military: true,
                seconds: false,
                first_weekday: 1
            }
        );
        let mut settings = Settings::default();
        assert!(!settings.hours(cosmic).twelve);
        settings.clock_format = ClockFormat::Twelve;
        assert!(settings.hours(cosmic).twelve && settings.hours(cosmic).meridiem);
        // Nothing set anywhere: as COSMIC comes.
        assert_eq!(CosmicClock::read(&[]).first_weekday, 0);
    }
}

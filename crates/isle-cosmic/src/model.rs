// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 zickrian

//! What isled says, as `docs/dbus-api.md` describes it. Nothing here is worked out by the island: it only reads.

use std::collections::HashMap;

use crate::calls::Calls;
use isle_core::lrc::LyricLine;
use isle_core::pomodoro::{PomodoroConfig, PomodoroView};
use isle_core::todo::TodoItem;
use serde::Deserialize;
use serde::de::DeserializeOwned;

/// `Media1.NowPlaying`.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct NowPlaying {
    pub available: bool,
    pub identity: String,
    pub status: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub art_path: Option<String>,
    pub length_us: i64,
    pub position_us: i64,
    pub sampled_at_ms: i64,
    pub rate: f64,
    pub can_go_next: bool,
    pub can_go_previous: bool,
    pub can_play_pause: bool,
    pub can_seek: bool,
    pub resting: bool,
}

impl NowPlaying {
    pub fn playing(&self) -> bool {
        self.available && self.status == "Playing"
    }

    /// Whether the closed island shows it: until its player closes, a browser's until it is over.
    pub fn shows(&self) -> bool {
        self.available && !self.resting && !self.title.is_empty()
    }

    /// Where the song is at `now_ms` (µs), counted on from isled's last sample while it plays.
    pub fn position_at(&self, now_ms: i64) -> i64 {
        let gone = if self.playing() {
            ((now_ms - self.sampled_at_ms).max(0) as f64 * 1000.0 * self.rate) as i64
        } else {
            0
        };
        let at = self.position_us.saturating_add(gone).max(0);
        if self.length_us > 0 {
            at.min(self.length_us)
        } else {
            at
        }
    }

    /// The artist, and the album or the app it plays in.
    pub fn subtitle(&self) -> String {
        let from = if self.album.is_empty() {
            &self.identity
        } else {
            &self.album
        };
        match (self.artist.is_empty(), from.is_empty()) {
            (false, false) => format!("{} \u{2014} {from}", self.artist),
            (false, true) => self.artist.clone(),
            _ => from.clone(),
        }
    }
}

/// `Media1.Lyrics`.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Lyrics {
    pub status: String,
    pub lines: Vec<LyricLine>,
}

impl Lyrics {
    /// The line being sung at `ms`; none before the first.
    pub fn line_at(&self, ms: i64) -> Option<usize> {
        self.lines
            .partition_point(|line| line.time_ms <= ms)
            .checked_sub(1)
    }

    /// How long from `ms` until the next line starts.
    pub fn until_next(&self, ms: i64) -> Option<i64> {
        let next = self.lines.partition_point(|line| line.time_ms <= ms);
        self.lines.get(next).map(|line| line.time_ms - ms)
    }
}

/// `Calendar1.Events`: Isle's own.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Event {
    pub id: u64,
    pub title: String,
    /// `YYYY-MM-DD`.
    pub date: String,
    /// `HH:MM`; none: all day.
    pub start: Option<String>,
    pub end: Option<String>,
}

/// `Reminders1.Items`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Reminder {
    pub id: u64,
    pub text: String,
    pub due_ms: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Battery {
    pub percent: f64,
    pub plugged: bool,
    pub charging: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Device {
    pub path: String,
    pub name: String,
    pub icon: String,
    pub battery: Option<f64>,
}

/// `System1.State`.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct System {
    pub battery: Option<Battery>,
    pub bluetooth: Vec<Device>,
    /// Any app has the camera on.
    pub camera_in_use: bool,
}

/// `System1.Event`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SystemEvent {
    Power {
        plugged: bool,
        percent: f64,
    },
    BatteryLow {
        percent: f64,
    },
    BatteryFull,
    Network {
        connected: bool,
    },
    Bluetooth {
        connected: bool,
        device: Device,
    },
    BluetoothLow {
        device: Device,
    },
    /// One a newer isled sends.
    #[serde(other)]
    Unknown,
}

/// A limit of an AI plan.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Limit {
    pub label: String,
    pub percent: f64,
    /// 0 when unknown.
    pub resets_at_ms: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Plan {
    pub id: String,
    pub name: String,
    pub plan: String,
    pub windows: Vec<Limit>,
    pub updated_ms: i64,
    /// Why the numbers may be old.
    pub note: String,
    /// Why there are none.
    pub empty: String,
}

/// `Usage1.Usage`.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Usage {
    pub providers: Vec<Plan>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct AppTime {
    pub id: String,
    pub name: String,
    pub ms: i64,
}

/// What `AppUsage1.GetStats` answers.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct AppTimes {
    pub today: Vec<AppTime>,
    pub week: Vec<AppTime>,
    pub month: Vec<AppTime>,
}

/// A copy in the history (`Clipboard1.Items`).
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Clip {
    pub id: u64,
    /// "text", "link", "image" or "files".
    pub kind: String,
    pub preview: String,
    pub uris: Vec<String>,
    pub image: Option<String>,
    pub thumb: Option<String>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub app_id: String,
    pub at_ms: i64,
    pub pinned: bool,
}

/// A file on the shelf (`Shelf1.Items`).
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Parked {
    pub uri: String,
    pub name: String,
}

/// A phone that asks to connect, or is in.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Phone {
    pub id: String,
    pub device: String,
    pub address: String,
    /// The four digits its page shows.
    pub code: String,
    pub here: bool,
}

/// Sharing the shelf with a phone (`Share1.State`).
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Share {
    pub active: bool,
    /// Why the last one ended.
    pub ended: Option<String>,
    pub session: u64,
    pub network: String,
    /// The command that lets phones through the firewall, where it may keep them out.
    pub firewall: Option<String>,
    pub asking: Vec<Phone>,
    pub phones: Vec<Phone>,
}

/// The way in for a phone (`Share1.Code`): the address, and rows of 0 and 1.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Code {
    pub url: String,
    pub qr: Vec<String>,
}

/// An AI coding agent, as isled finds it here.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Agent {
    pub found: bool,
    pub hooked: bool,
    /// When its config last changed (ms since 1970).
    pub edited_ms: i64,
}

/// Where a request to the assistant is.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Stage {
    #[default]
    Idle,
    Listening,
    Transcribing,
    Thinking,
    /// The island carries out actions, and tells isled what came of them.
    Acting,
    Reply,
    Error,
    /// A request is being typed: only the island knows.
    #[serde(skip)]
    Typing,
}

impl Stage {
    /// A request is being worked on.
    pub fn works(self) -> bool {
        matches!(self, Self::Transcribing | Self::Thinking | Self::Acting)
    }

    pub fn answered(self) -> bool {
        matches!(self, Self::Reply | Self::Error)
    }
}

/// How a command the assistant asked for goes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    /// For Run or Deny.
    #[default]
    Waiting,
    Running,
    Done,
    Failed,
    Denied,
    Stopped,
}

impl Status {
    pub fn live(self) -> bool {
        matches!(self, Self::Waiting | Self::Running)
    }
}

/// A command the assistant asked for.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Task {
    pub id: String,
    pub command: String,
    pub why: String,
    pub detail: String,
    pub risks: Vec<String>,
    pub status: Status,
    pub output: String,
    pub seconds: f64,
    /// What stops it.
    pub stop: Vec<String>,
}

/// `Assistant1.State`.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Assistant {
    pub phase: Stage,
    pub heard: String,
    pub reply: String,
    pub actions: Vec<serde_json::Value>,
    pub error: String,
    pub hint: String,
    /// Signing in to `provider` (its program at `program`) would mend it.
    pub sign_in: bool,
    pub provider: String,
    pub program: String,
    /// Downloading the speech `model` would.
    pub set_up: bool,
    pub model: String,
    /// The reply asks something back.
    pub listen: bool,
    pub heard_nothing: bool,
    pub activity: String,
    pub draft: String,
    pub card: Option<Task>,
    /// Counts the replies, and the batches of actions on the way.
    pub turn: u64,
    pub step: u64,
}

/// A line of the conversation (`Assistant1.History`).
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Line {
    pub role: isle_core::panel::Role,
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub spoken: bool,
    #[serde(default)]
    pub thumbs: Vec<std::path::PathBuf>,
    #[serde(default)]
    pub command: String,
    #[serde(default)]
    pub status: Option<Status>,
    #[serde(default)]
    pub at: i64,
}

/// `Assistant1.Models`, of one AI.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Catalog {
    pub plan: Option<String>,
    pub default_name: Option<String>,
    pub models: Vec<Choice>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Choice {
    pub id: String,
    pub name: String,
}

/// All of it.
#[derive(Debug, Default)]
pub struct Model {
    /// Whether isled is there.
    pub service: bool,
    /// The call under way, which the island finds itself.
    pub call: Calls,
    pub playing: NowPlaying,
    pub lyrics: Lyrics,
    pub timer: Option<PomodoroView>,
    pub timer_config: PomodoroConfig,
    pub todo: Vec<TodoItem>,
    pub events: Vec<Event>,
    pub reminders: Vec<Reminder>,
    pub system: System,
    pub usage: Usage,
    pub assistant: Assistant,
    pub chat: Vec<Line>,
    /// Each AI signed in, its plan and the models that allows.
    pub models: HashMap<String, Catalog>,
    /// The AIs that take Isle's hook.
    pub agents: HashMap<String, Agent>,
    pub apps: AppTimes,
    /// The computer's own use, which the island reads itself.
    pub board: crate::monitor::Board,
    pub clips: Vec<Clip>,
    pub shelf: Vec<Parked>,
    pub share: Share,
    pub code: Code,
}

impl Model {
    /// Takes in property `name` of isled's `interface` (its last part), as JSON; whether anything changed. One that
    /// can't be read is said in the log and leaves what was there.
    pub fn take(&mut self, interface: &str, name: &str, json: &str) -> bool {
        match (interface, name) {
            ("Media1", "NowPlaying") => read(json, &mut self.playing),
            ("Media1", "Lyrics") => read(json, &mut self.lyrics),
            ("Pomodoro1", "State") => read(json, &mut self.timer),
            ("Pomodoro1", "Config") => read(json, &mut self.timer_config),
            ("Todo1", "Items") => read(json, &mut self.todo),
            ("Calendar1", "Events") => read(json, &mut self.events),
            ("Reminders1", "Items") => read(json, &mut self.reminders),
            ("Agents1", "Agents") => read(json, &mut self.agents),
            ("Assistant1", "State") => read(json, &mut self.assistant),
            ("Assistant1", "Models") => read(json, &mut self.models),
            ("Assistant1", "History") => read(json, &mut self.chat),
            ("System1", "State") => read(json, &mut self.system),
            ("Clipboard1", "Items") => read(json, &mut self.clips),
            ("Shelf1", "Items") => read(json, &mut self.shelf),
            ("Share1", "State") => read(json, &mut self.share),
            ("Share1", "Code") => read(json, &mut self.code),
            ("Usage1", "Usage") => read(json, &mut self.usage),
            ("AppUsage1", "GetStats") => read(json, &mut self.apps),
            _ => false,
        }
    }
}

fn read<T: DeserializeOwned + PartialEq>(json: &str, into: &mut T) -> bool {
    match serde_json::from_str::<T>(json) {
        Ok(new) if new != *into => {
            *into = new;
            true
        }
        Ok(_) => false,
        Err(err) => {
            log::warn!("isled said something Isle can't read: {err}");
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn song() -> NowPlaying {
        NowPlaying {
            available: true,
            status: "Playing".into(),
            title: "Song".into(),
            length_us: 200_000_000,
            position_us: 10_000_000,
            sampled_at_ms: 1000,
            rate: 1.0,
            ..NowPlaying::default()
        }
    }

    #[test]
    fn the_song_moves_on_from_its_last_sample() {
        let mut song = song();
        assert_eq!(song.position_at(3000), 12_000_000);
        // A clock set back never takes the song back, and it stops at its end.
        assert_eq!(song.position_at(0), 10_000_000);
        assert_eq!(song.position_at(10_000_000), 200_000_000);
        song.status = "Paused".into();
        assert_eq!(song.position_at(3000), 10_000_000);
    }

    #[test]
    fn the_line_sung_is_the_last_one_started() {
        let line = |time_ms| LyricLine {
            time_ms,
            text: String::new(),
        };
        let lyrics = Lyrics {
            status: "synced".into(),
            lines: vec![line(1000), line(2000)],
        };
        assert_eq!(lyrics.line_at(500), None);
        assert_eq!(lyrics.line_at(1000), Some(0));
        assert_eq!(lyrics.line_at(9000), Some(1));
        assert_eq!(lyrics.until_next(1500), Some(500));
        assert_eq!(lyrics.until_next(2000), None);
    }

    #[test]
    fn isled_s_words_are_read_and_a_mistake_changes_nothing() {
        let mut model = Model::default();
        // As isled sends them, with keys the island has no use for.
        assert!(model.take(
            "Pomodoro1",
            "State",
            r#"{"phase":"focus","running":true,"ends_at_ms":5,"started_at_ms":1,"remaining_ms":4,
               "duration_ms":9,"completed_sessions":0,"sessions_before_long_break":4,
               "today_sessions":1,"today_focus_ms":7}"#
        ));
        assert!(model.timer.as_ref().unwrap().running);
        assert!(model.take(
            "System1",
            "State",
            r#"{"battery":null,"network":{"connected":true,"connection":"wifi","name":"x"},
               "bluetooth":[{"path":"/a","name":"Buds","icon":"audio-headset","battery":70}],
               "camera_in_use":false}"#
        ));
        assert_eq!(model.system.bluetooth[0].battery, Some(70.0));
        assert!(!model.take("System1", "State", "{"));
        assert_eq!(model.system.bluetooth.len(), 1);
    }

    #[test]
    fn an_event_of_a_newer_isled_is_no_mistake() {
        let event: SystemEvent = serde_json::from_str(r#"{"kind":"thunder","loud":true}"#).unwrap();
        assert_eq!(event, SystemEvent::Unknown);
        let event: SystemEvent =
            serde_json::from_str(r#"{"kind":"power","plugged":true,"percent":76}"#).unwrap();
        assert_eq!(
            event,
            SystemEvent::Power {
                plugged: true,
                percent: 76.0
            }
        );
    }
}

// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 zickrian

//! The assistant on the island: when it listens, is typed to, works on, answers and closes (the GNOME extension's
//! `_onVoiceKey` to `_onAssistantLost`). `talk` draws it, `acts` does what it is told.

use std::time::{Duration, Instant};

use isle_core::bot::{Bot, palette_for};
use isle_core::panel;

use super::acts::{self, Acts};
use super::{HEIGHT, Island, Now, View, WIDTH, Want};
use crate::alerts::{self, Kind};
use crate::apps::{self, App};
use crate::bus::Body;
use crate::clipboard::{Put, is_terminal};
use crate::deeds::{self, Deed};
use crate::model::{Assistant, Stage, Status};
use crate::pages::Field;
use crate::settings::Settings;
use crate::setup::TALKS;
use crate::talk::{COPIED, LIGHT_EVERY, Press, Talk};

/// Not listening yet after this long, it says so.
const MIC_WAITS: Duration = Duration::from_millis(400);
/// It asked something back: it listens again after this long, so many times in a row.
const LISTENS_AFTER: Duration = Duration::from_millis(900);
const LISTENS_MOST: u8 = 2;
/// The pointer left an answer it rested on.
const LEFT_AFTER: Duration = Duration::from_millis(1200);
/// Closed as it listened, what was said last may still become a request within this.
const LAST_WORDS: Duration = Duration::from_secs(3);
/// Buttons that run something take no press this soon after they show.
const ARMED_AFTER: Duration = Duration::from_millis(500);
const ANSWERED: Duration = Duration::from_millis(850);
/// As much selected text goes to the AI (characters).
const SELECTION: usize = 3999;
/// isled names GNOME's shortcut.
const GNOMES: &str = "Super+I";
const AGAIN: &str = "Press Super+Shift+N to ask again.";
const NEVER: Duration = Duration::from_secs(8);

/// What the AI is told of what is open: so many windows, their titles cut to so many characters; and the newest
/// notifications.
const WINDOWS: usize = 20;
const TITLE: usize = 80;
const NOTES: usize = 10;
const NOTE: usize = 300;

/// Those whose stopping may leave the system half changed.
const INSTALLS: [&str; 9] = [
    "apt",
    "apt-get",
    "dpkg",
    "dnf",
    "rpm-ostree",
    "pacman",
    "zypper",
    "flatpak",
    "snap",
];

pub struct Voice {
    pub talk: Talk,
    /// It works on with the island closed.
    background: bool,
    /// isled's first word of it came; the answer and the step it stood at were seen to.
    seen: bool,
    turn: u64,
    step: u64,
    /// The requests sent, for their failures.
    count: u64,
    /// On show for the pointer alone.
    by_hover: bool,
    /// How often it listened again by itself.
    again: u8,
    closes: Option<Instant>,
    listens: Option<Instant>,
    types: Option<Instant>,
    mic_waits: Option<Instant>,
    undoes: Option<Instant>,
    /// The chat before is to come back, and opens as it does.
    back: bool,
    left_listening: Option<Instant>,
    /// When its card, or its alert, came: too early a press does nothing.
    card_at: Option<(String, Instant)>,
    /// The window in front as it opened.
    target: Option<isize>,
    /// A request, until the text selected is there: its method and its words.
    asks: Option<(&'static str, Option<String>)>,
    apps: Vec<App>,
}

/// The living bot as `settings` have it look.
fn living(settings: &Settings) -> Bot {
    let palette = palette_for(&settings.bot_color, &settings.bot_glow, &settings.bot_shape);
    Bot::new(&settings.bot_shape, palette)
}

impl Voice {
    pub fn new(settings: &Settings, now: Instant) -> Self {
        Self {
            talk: Talk::new(living(settings), now),
            background: false,
            seen: false,
            turn: 0,
            step: 0,
            count: 0,
            by_hover: false,
            again: 0,
            closes: None,
            listens: None,
            types: None,
            mic_waits: None,
            undoes: None,
            back: false,
            left_listening: None,
            card_at: None,
            target: None,
            asks: None,
            apps: Vec::new(),
        }
    }
}

fn cut(text: &str, most: usize) -> String {
    text.chars().take(most).collect()
}

impl Island {
    pub(super) fn voice_apps(&self) -> &[App] {
        &self.voice.apps
    }

    pub(super) fn voice_target(&self) -> Option<isize> {
        self.voice.target
    }

    /// It works with the island closed.
    pub(super) fn voice_works(&self) -> bool {
        self.voice.background && self.model.assistant.phase.works()
    }

    /// Whether it has, or asks for, the keyboard.
    pub(super) fn voice_types(&self) -> bool {
        let talk = &self.voice.talk;
        let again = self.voice.types.is_some() || self.voice.listens.is_some();
        !self.voice.by_hover && (!talk.stage.answered() || again)
    }

    // What it is told.

    /// What the AI may know of what is open and set, as JSON.
    fn context(&self, selection: &str, now: &Now) -> String {
        let set = &self.settings;
        let hides_notes = set.hidden_pages.iter().any(|page| page == "notifications");
        let names =
            |apps: &[App]| -> Vec<String> { apps.iter().map(|app| app.name.clone()).collect() };
        // The list of apps only matters to the first request.
        let first = self.model.chat.is_empty();
        let running: Vec<App> = self.running().into_iter().map(|(_, app)| app).collect();
        let windows: Vec<_> = (self.model.call.all().iter())
            .filter(|win| !win.title.is_empty())
            .take(WINDOWS)
            .map(|win| {
                let app = apps::known(&win.app).1;
                serde_json::json!({ "app": app, "title": cut(&win.title, TITLE) })
            })
            .collect();
        let notes = set.voice_read_notifications.then(|| {
            let newest = self.kept.iter().rev().take(NOTES);
            let told = newest.map(|kept| {
                let at = jiff::Timestamp::from_millisecond(kept.at_ms).unwrap_or_default();
                let at = at.to_zoned_datetime(now.wall.time_zone().clone());
                serde_json::json!({
                    "app": kept.note.apps.first(),
                    "title": cut(&kept.note.title, NOTE),
                    "body": cut(&kept.note.body, NOTE),
                    "time": at.strftime("%H:%M").to_string(),
                })
            });
            told.collect::<Vec<_>>()
        });
        serde_json::json!({
            "desktop": "COSMIC",
            "apps": if first { names(&self.voice.apps) } else { Vec::new() },
            "running": names(&running),
            "windows": windows,
            "actions": acts::types(hides_notes),
            "provider": set.voice_provider,
            "agy_model": set.voice_agy_model,
            "claude_model": set.voice_claude_model,
            "codex_model": set.voice_codex_model,
            "grok_model": set.voice_grok_model,
            "opencode_model": set.voice_opencode_model,
            "pi_model": set.voice_pi_model,
            "whisper_model": set.voice_speech_model,
            "language": set.voice_language,
            "keep_chat": set.voice_keep_chat,
            "notifications": notes,
            "selection": selection,
        })
        .to_string()
    }

    /// Sent with the text selected, if that may go to the AI: allowed, and neither from a terminal (tokens, commands)
    /// nor from an app kept out of the clipboard history.
    fn request(&mut self, method: &'static str, words: Option<String>, now: &Now) {
        let target = self
            .voice
            .target
            .filter(|_| self.settings.voice_use_selection);
        let win = (self.model.call.all().iter())
            .find(|win| Some(win.id) == target)
            .filter(|win| {
                let ignored = &self.settings.clipboard_ignored_apps;
                !is_terminal(&win.app) && !ignored.contains(&win.app)
            });
        if let Some(win) = win {
            self.wants.push(Want::Selected(win.id));
            self.voice.asks = Some((method, words));
        } else {
            self.voice.asks = None;
            self.send_request(method, words, "", now);
        }
    }

    pub(super) fn selected(&mut self, text: &str, now: &Now) {
        if let Some((method, words)) = self.voice.asks.take() {
            let text = text.trim();
            let mut selection = cut(text, SELECTION);
            if selection.len() < text.len() {
                selection.push('\u{2026}');
            }
            self.send_request(method, words, &selection, now);
        }
    }

    fn send_request(
        &mut self,
        method: &'static str,
        words: Option<String>,
        selection: &str,
        now: &Now,
    ) {
        self.voice.count += 1;
        let body = Body::Request {
            count: self.voice.count,
            words,
            context: self.context(selection, now),
            pictures: Vec::new(),
        };
        self.call("Assistant1", method, body);
    }

    // Opening and closing.

    /// Its shortcut was pressed.
    pub(super) fn voice_key(&mut self, now: &Now) {
        // Under a fullscreen window it would listen unseen.
        if self.covered || !self.settings.voice_assistant {
            return;
        }
        if self.view() != View::Voice {
            // One at work shows how far it is; another waits until it is done.
            if self.voice_works() {
                self.reopen_voice(false, now);
            } else {
                self.open_voice(false, now);
            }
        } else if self.model.assistant.phase == Stage::Listening {
            self.call("Assistant1", "Stop", Body::None);
        } else if self.voice.talk.stage.answered() || self.voice.talk.stage == Stage::Typing {
            self.voice.again = 0;
            self.listen(false, now);
        }
    }

    /// Opened from the keyboard it listens; with the mouse it is ready to type (`types`), an ongoing conversation over
    /// it.
    pub(super) fn open_voice(&mut self, types: bool, now: &Now) {
        if !self.settings.voice_assistant {
            return;
        }
        self.drop_after();
        self.show_voice(false, now);
        self.voice.background = false;
        self.voice.turn = self.model.assistant.turn;
        self.voice.step = self.model.assistant.step;
        self.voice.again = 0;
        self.voice.talk.chat = false;
        self.voice.talk.state = Assistant::default();
        self.voice.apps = apps::all(&[]);
        if types {
            self.start_typing("");
            self.voice.talk.chat = !self.model.chat.is_empty();
            self.request("Warm", None, now);
        } else {
            self.listen(true, now);
        }
    }

    /// It takes the island's place on the screen.
    fn show_voice(&mut self, by_hover: bool, now: &Now) {
        if self.view() == View::Open {
            self.close(now);
        }
        // Its own alerts were seen by that; another waits its turn.
        self.waiting
            .retain(|alert| !matches!(alert.kind, Kind::Reply | Kind::Task(_)));
        if let Some(shown) = self.alert.take() {
            let own = matches!(shown.alert.kind, Kind::Reply | Kind::Task(_));
            if !own && !shown.alert.passes() && shown.answered.is_none() {
                self.waiting.push_front(shown.alert);
            }
        }
        self.opens = None;
        self.closes = None;
        self.song = None;
        self.held = false;
        self.ui.focus = None;
        let front = self.model.call.all().iter().find(|win| win.front);
        self.voice.target = front.map(|win| win.id);
        self.voice.by_hover = by_hover;
        self.voice.closes = None;
        self.voice.listens = None;
        self.voice.types = None;
        self.voice.talk.copied = None;
        self.voice.talk.helps = None;
        self.view = View::Voice;
        self.opened = now.steady;
        self.voice.talk.light.restart(now.steady);
        self.watch();
    }

    /// Again as it is: at work, or with the answer it came to.
    pub(super) fn reopen_voice(&mut self, by_hover: bool, now: &Now) {
        let mut state = self.model.assistant.clone();
        state.hint = state.hint.replace(GNOMES, TALKS);
        if !state.phase.works() && !state.phase.answered() {
            return self.open_voice(true, now);
        }
        self.show_voice(by_hover, now);
        self.voice.background = false;
        self.voice.talk.follow_up = None;
        self.voice.talk.greeting = false;
        self.voice.talk.chat = false;
        self.take_state(state, now);
        if self.voice.talk.stage.answered() {
            let long = Duration::from_millis(panel::READ_MS.2.into());
            self.voice.closes = Some(now.steady + long);
        }
    }

    pub(super) fn close_voice(&mut self, now: &Now) {
        if self.view() != View::Voice {
            return;
        }
        let stage = self.voice.talk.stage;
        self.voice.background = stage.works();
        // What it was asked goes on, what it was only about to hear doesn't.
        if self
            .voice
            .asks
            .as_ref()
            .is_some_and(|(_, words)| words.is_none())
        {
            self.voice.asks = None;
        }
        self.voice.left_listening = (stage == Stage::Listening).then_some(now.steady);
        self.call("Assistant1", "End", Body::None);
        let voice = &mut self.voice;
        (voice.closes, voice.listens, voice.types) = (None, None, None);
        voice.mic_waits = None;
        voice.by_hover = false;
        voice.talk.stage = if stage.works() { stage } else { Stage::Idle };
        self.ui.ask.clear();
        self.ui.focus = None;
        self.focused = false;
        self.held = false;
        self.closes = None;
        self.view = View::Closed;
        // A command that waits is asked about from here on.
        if let Some(ask) = &self.acts.ask
            && ask.answer.is_none()
            && let Some(card) = self.model.assistant.card.clone()
            && card.id == ask.id
        {
            self.say(alerts::of_task(&card), now);
        }
        self.next_alert(now);
    }

    fn listen(&mut self, greets: bool, now: &Now) {
        let talk = &mut self.voice.talk;
        talk.follow_up = (!greets)
            .then(|| panel::plain(&talk.state.reply))
            .filter(|reply| !reply.trim().is_empty());
        talk.greeting = greets;
        talk.waits = false;
        talk.stage = Stage::Listening;
        talk.state = Assistant::default();
        talk.steps.clear();
        self.voice.by_hover = false;
        self.voice.closes = None;
        self.voice.listens = None;
        self.voice.types = None;
        self.voice.mic_waits = Some(now.steady + MIC_WAITS);
        self.ui.focus = None;
        self.request("Listen", None, now);
    }

    fn start_typing(&mut self, first: &str) {
        if self.voice.talk.stage == Stage::Listening && self.view() == View::Voice {
            self.call("Assistant1", "Cancel", Body::None);
        }
        let voice = &mut self.voice;
        voice.by_hover = false;
        (voice.closes, voice.listens, voice.types) = (None, None, None);
        voice.mic_waits = None;
        voice.talk.stage = Stage::Typing;
        voice.talk.follow_up = None;
        voice.talk.greeting = false;
        self.ui.ask.set_text(first);
        self.ui.ask.end(false);
        self.ui.focus = Some(Field::Ask);
    }

    fn send(&mut self, words: &str, now: &Now) {
        let words = words.trim();
        if words.is_empty() {
            return;
        }
        self.ui.ask.clear();
        self.ui.focus = None;
        self.voice.again = 0;
        let talk = &mut self.voice.talk;
        talk.stage = Stage::Thinking;
        talk.state = Assistant {
            phase: Stage::Thinking,
            heard: words.to_owned(),
            ..Assistant::default()
        };
        talk.begin(now.steady);
        self.request("Ask", Some(words.to_owned()), now);
    }

    // What isled says of it.

    /// isled came or went.
    pub(super) fn voice_anew(&mut self, now: &Now) {
        self.voice.seen = false;
        self.acts = Acts::default();
        let lost = !self.model.service;
        let waits = |stage: Stage| stage.works() || stage == Stage::Listening;
        if self.view() == View::Voice && lost && waits(self.voice.talk.stage) {
            self.voice_fails("Isle restarted".into(), AGAIN, now);
        } else if self.voice.background && lost {
            self.voice.background = false;
            let state = Assistant {
                phase: Stage::Error,
                error: "Isle restarted".into(),
                hint: AGAIN.into(),
                ..Assistant::default()
            };
            self.say(alerts::of_reply(&state), now);
        }
    }

    fn voice_fails(&mut self, why: String, hint: &str, now: &Now) {
        let talk = &mut self.voice.talk;
        talk.stage = Stage::Error;
        talk.state = Assistant {
            phase: Stage::Error,
            error: why,
            hint: hint.into(),
            ..Assistant::default()
        };
        self.voice.mic_waits = None;
        let long = Duration::from_millis(panel::ERROR_MS.into());
        self.voice.closes = Some(now.steady + long);
    }

    /// A request could not be made.
    pub(super) fn unasked(&mut self, count: u64, why: String, now: &Now) {
        if count == self.voice.count
            && self.view() == View::Voice
            && matches!(self.voice.talk.stage, Stage::Listening | Stage::Thinking)
        {
            self.voice_fails(why, AGAIN, now);
        }
    }

    pub(super) fn voice_heard(&mut self, level: f64) {
        self.voice.talk.light.heard = level.clamp(0.0, 1.0);
        self.mic_ready();
    }

    fn mic_ready(&mut self) {
        self.voice.mic_waits = None;
        self.voice.talk.waits = false;
    }

    /// The conversation is another.
    pub(super) fn chat_changed(&mut self) {
        let talk = &mut self.voice.talk;
        talk.scroll.0 = 0.0;
        if self.model.chat.is_empty() {
            talk.chat = false;
        } else if std::mem::take(&mut self.voice.back) {
            talk.undo = false;
            talk.chat = self.view == View::Voice;
            self.voice.undoes = None;
        }
    }

    pub(super) fn assistant_said(&mut self, now: &Now) {
        let mut state = self.model.assistant.clone();
        state.hint = state.hint.replace(GNOMES, TALKS);
        let open = self.view() == View::Voice;
        if !std::mem::replace(&mut self.voice.seen, true) {
            // The island started over as it worked: what it was doing is not done twice.
            self.voice.turn = state.turn;
            self.voice.step = state.step;
            if !open && state.phase.works() {
                self.voice.background = true;
                if state.phase == Stage::Acting {
                    let detail = "Isle was restarted while this ran; it may not have happened";
                    let told = |action: &serde_json::Value| serde_json::json!({ "type": action["type"], "ok": false, "detail": detail });
                    let results: Vec<_> = state.actions.iter().map(told).collect();
                    let results = serde_json::Value::from(results).to_string();
                    let body = Body::Results(state.step, results);
                    self.call("Assistant1", "Results", body);
                }
            }
        }
        // Closed as the last words were heard: they are a request like one closed while at work.
        let recent = |at: Instant| now.steady.saturating_duration_since(at) < LAST_WORDS;
        if !open
            && state.phase.works()
            && self
                .voice
                .left_listening
                .take_if(|at| recent(*at))
                .is_some()
        {
            self.voice.background = true;
        }
        let ours = open || self.voice.background;
        if ours && state.phase == Stage::Acting && state.step != self.voice.step {
            self.voice.step = state.step;
            self.run_actions(Some(state.step), state.actions.clone(), now);
        }
        if self.view() != View::Voice {
            return self.answered_unseen(state, now);
        }
        match state.phase {
            Stage::Idle => return,
            Stage::Listening => self.mic_ready(),
            _ => {}
        }
        // As one types, the listening that stopped may still report.
        let stopped = matches!(state.phase, Stage::Listening | Stage::Transcribing)
            || (state.phase == Stage::Error && state.heard_nothing);
        if self.voice.talk.stage == Stage::Typing {
            if !stopped {
                // Its command's card goes on under the field.
                self.voice.talk.state.card = state.card;
            }
            return;
        }
        // Nothing said back: that is an answer too.
        if state.phase == Stage::Error && state.heard_nothing && self.voice.talk.follow_up.is_some()
        {
            return self.close_voice(now);
        }
        let turn = state.turn;
        let (phase, listens) = (state.phase, state.listen);
        let actions = state.actions.clone();
        let read = panel::Report {
            phase: if phase == Stage::Error {
                panel::Phase::Error
            } else {
                panel::Phase::Reply
            },
            reply: state.reply.clone(),
            sign_in: state.sign_in || state.set_up,
            acted: !actions.is_empty(),
            ..panel::Report::default()
        };
        let reads = Duration::from_millis(panel::close_after(&read).into());
        self.take_state(state, now);
        if phase == Stage::Reply && turn != self.voice.turn {
            self.voice.turn = turn;
            if self.voice.talk.chat && !listens {
                let soon = Duration::from_millis(panel::TYPE_AGAIN_MS.into());
                self.voice.types = Some(now.steady + soon);
            } else if listens && self.voice.again < LISTENS_MOST {
                self.voice.again += 1;
                self.voice.listens = Some(now.steady + LISTENS_AFTER);
            } else {
                self.voice.closes = Some(now.steady + reads);
            }
            self.run_actions(None, actions, now);
        } else if phase == Stage::Error {
            self.voice.closes = Some(now.steady + reads);
        }
    }

    /// The panel shows what isled says.
    fn take_state(&mut self, state: Assistant, now: &Now) {
        let asks = (self.acts.ask.as_ref()).is_some_and(|ask| ask.answer.is_none());
        let talk = &mut self.voice.talk;
        let (before, stage) = (talk.stage, state.phase);
        if stage.works() {
            if !before.works() {
                talk.begin(now.steady);
            }
            let step = if stage == Stage::Acting {
                deeds::describe(&state.actions)
            } else {
                let plain = panel::plain(&state.activity);
                plain.split_whitespace().collect::<Vec<_>>().join(" ")
            };
            if !step.is_empty() && talk.steps.last() != Some(&step) {
                talk.steps.push(step);
                talk.step_at = now.steady;
            }
            talk.streamed |= !state.draft.trim().is_empty();
        } else if stage == Stage::Reply && before.works() {
            talk.light.boost = panel::REPLY_BOOST;
        }
        let status = |state: &Assistant| {
            state
                .card
                .as_ref()
                .map(|card| (card.id.clone(), card.status))
        };
        if status(&state) != status(&talk.state) {
            talk.sure = false;
            talk.step_at = now.steady;
        }
        talk.asks = asks;
        talk.stage = stage;
        talk.state = state;
    }

    /// It came to its answer with the island closed.
    fn answered_unseen(&mut self, state: Assistant, now: &Now) {
        if !self.voice.background {
            return;
        }
        match state.phase {
            Stage::Reply if state.turn != self.voice.turn => {
                self.voice.turn = state.turn;
                self.run_actions(None, state.actions.clone(), now);
            }
            Stage::Error => {}
            _ => return,
        }
        self.voice.background = false;
        if state.phase == Stage::Error && state.heard_nothing {
            return;
        }
        self.say(alerts::of_reply(&state), now);
    }

    // The commands it asks for.

    pub(super) fn asked_to_run(&mut self, action: &serde_json::Value, now: &Now) {
        let id = action["id"].as_str().unwrap_or_default().to_owned();
        self.voice.card_at = Some((id.clone(), now.steady));
        self.voice.talk.asks = true;
        if self.view() == View::Voice {
            // Enter and Escape answer it.
            self.voice.by_hover = false;
            return;
        }
        // isled's card may come after this, the action has the same words.
        let card = (self.model.assistant.card.clone())
            .filter(|card| card.id == id)
            .or_else(|| serde_json::from_value(action.clone()).ok());
        if let Some(card) = card {
            self.say(alerts::of_task(&card), now);
        }
    }

    pub(super) fn forget_ask(&mut self, id: &str, now: &Now) {
        self.voice.talk.asks = false;
        self.take_back(&Kind::Task(id.to_owned()), now);
    }

    /// Run or Deny.
    pub(super) fn decide(&mut self, yes: bool, now: &Now) {
        let fresh = |at: Instant| now.steady.saturating_duration_since(at) < ARMED_AFTER;
        if self
            .voice
            .card_at
            .as_ref()
            .is_some_and(|(_, at)| fresh(*at))
        {
            return;
        }
        if let Some(shown) = &mut self.alert
            && matches!(shown.alert.kind, Kind::Task(_))
        {
            if fresh(shown.since) || shown.answered.is_some() {
                return;
            }
            shown.answered = Some((yes, if yes { "Running" } else { "Denied" }, now.steady));
            shown.until = Some(now.steady + ANSWERED);
        }
        if let Some(ask) = &mut self.acts.ask {
            ask.answer = Some(yes);
        }
        self.voice.talk.asks = false;
        self.go_on(now);
    }

    /// Whether Run or Deny is asked for on the panel.
    fn card_waits(&self) -> bool {
        let card = self.voice.talk.card();
        card.is_some_and(|card| card.status == Status::Waiting)
    }

    // What is pressed.

    pub(super) fn talked(&mut self, press: Press, now: &Now) {
        match press {
            Press::Open if self.voice_works() => self.reopen_voice(false, now),
            Press::Open => self.open_voice(true, now),
            Press::Mic => {
                self.voice.again = 0;
                self.listen(false, now);
            }
            Press::Type => {
                self.voice.talk.chat = !self.model.chat.is_empty();
                self.start_typing("");
            }
            Press::Send => {
                let words = self.ui.ask.text().to_owned();
                self.send(&words, now);
            }
            Press::Stop => {
                self.call("Assistant1", "Cancel", Body::None);
                self.start_typing("");
            }
            Press::Idea(index) => {
                if let Some((_, words, at_once)) = panel::IDEAS.get(index) {
                    if *at_once {
                        self.send(words, now);
                    } else {
                        self.start_typing(words);
                    }
                }
            }
            Press::Run(yes) => self.decide(yes, now),
            Press::StopTask => {
                let Some(card) = self.voice.talk.state.card.clone() else {
                    return;
                };
                let mut words = card.command.split_whitespace();
                let risky = words.any(|word| INSTALLS.contains(&word));
                if risky && !self.voice.talk.sure {
                    self.voice.talk.sure = true;
                    return;
                }
                self.wants.push(Want::Do(0, Deed::Stop(card.stop)));
            }
            Press::SignIn => {
                let state = &self.voice.talk.state;
                let deed = Deed::SignIn {
                    ai: state.provider.clone(),
                    program: state.program.clone(),
                };
                self.help(deed, now);
            }
            Press::SetUp => {
                let deed = Deed::SetUp {
                    model: self.voice.talk.state.model.clone(),
                    next: format!("Press {TALKS} and speak."),
                };
                self.help(deed, now);
            }
            Press::Chat => {
                let talk = &mut self.voice.talk;
                talk.chat = !talk.chat && !self.model.chat.is_empty();
                talk.scroll.0 = 0.0;
                if talk.chat && talk.stage.answered() {
                    self.start_typing("");
                }
            }
            Press::New => {
                self.voice.back = false;
                self.call("Assistant1", "NewChat", Body::None);
                self.voice.talk.undo = true;
                self.voice.talk.chat = false;
                let long = Duration::from_millis(panel::UNDO_MS.into());
                self.voice.undoes = Some(now.steady + long);
                self.start_typing("");
            }
            Press::Undo => {
                self.voice.back = true;
                self.call("Assistant1", "UndoNewChat", Body::None);
            }
            Press::Copy(words, line) => {
                let words = panel::plain(&words);
                self.wants.push(Want::Put(Put::Text(words)));
                self.voice.talk.copied = Some((line, now.steady));
            }
        }
    }

    /// A terminal opens to put right what is missing; the island gets out of its way.
    fn help(&mut self, deed: Deed, now: &Now) {
        self.voice.closes = Some(now.steady + NEVER);
        self.voice.talk.helps = Some("A terminal opens; follow it there, then ask again.".into());
        self.wants.push(Want::Do(0, deed));
    }

    /// A command's alert was put away: nobody said Run.
    pub(super) fn deny_unseen(&mut self) {
        if let Some(ask) = &mut self.acts.ask {
            ask.answer.get_or_insert(false);
        }
    }

    pub(super) fn voice_stays(&mut self) {
        self.voice.by_hover = false;
    }

    /// The wheel, over the conversation.
    pub(super) fn voice_scrolls(&mut self, by: f32) {
        let (at, most) = self.voice.talk.scroll;
        self.voice.talk.scroll.0 = (at - by).clamp(0.0, most);
    }

    pub(super) fn voice_typed(&mut self, key: super::Key, now: &Now) {
        use super::Key;
        let stage = self.voice.talk.stage;
        match key {
            Key::Escape if self.card_waits() => self.decide(false, now),
            Key::Enter if self.card_waits() && self.ui.ask.text().is_empty() => {
                self.decide(true, now);
            }
            Key::Escape => self.close_voice(now),
            Key::Enter if stage == Stage::Typing => self.talked(Press::Send, now),
            Key::Enter if stage == Stage::Listening => {
                self.call("Assistant1", "Stop", Body::None);
            }
            Key::Up => self.voice_scrolls(-40.0),
            Key::Down => self.voice_scrolls(40.0),
            Key::Typed(text) if stage == Stage::Listening || stage.answered() => {
                self.start_typing(&text);
            }
            key if stage == Stage::Typing => {
                self.voice.talk.light.heard = panel::KEY_LEVEL;
                super::edited(&mut self.ui.ask, key);
            }
            _ => {}
        }
    }

    /// The pointer left it.
    pub(super) fn voice_left(&mut self, now: &Now) {
        let voice = &mut self.voice;
        if voice.by_hover {
            self.close_voice(now);
        } else if voice.talk.stage.answered() && voice.closes.is_some() {
            voice.closes = voice.closes.max(Some(now.steady + LEFT_AFTER));
        }
    }

    // Time.

    pub(super) fn tick_voice(&mut self, now: &Now) {
        self.tick_acts(now);
        let due = |at: Option<Instant>| at.is_some_and(|at| at <= now.steady);
        if due(self.voice.mic_waits) {
            self.voice.mic_waits = None;
            self.voice.talk.waits = self.voice.talk.stage == Stage::Listening;
        }
        if due(self.voice.undoes) {
            self.voice.undoes = None;
            self.voice.back = false;
            self.voice.talk.undo = false;
        }
        if (self.voice.talk.copied).is_some_and(|(_, at)| at + COPIED <= now.steady) {
            self.voice.talk.copied = None;
        }
        if self.view() != View::Voice {
            return;
        }
        if due(self.voice.types) {
            self.start_typing("");
        }
        if due(self.voice.listens) {
            self.listen(false, now);
        }
        if due(self.voice.closes) {
            // Not while it is being read, nor out of the conversation.
            if self.pointer.is_some() || self.voice.talk.chat {
                self.voice.closes = Some(now.steady + LEFT_AFTER);
            } else {
                self.close_voice(now);
            }
        }
    }

    pub(super) fn voice_due(&self) -> Option<Instant> {
        let voice = &self.voice;
        let copied = voice.talk.copied.map(|(_, at)| at + COPIED);
        let own = [voice.mic_waits, voice.undoes, copied, self.acts_due()];
        let open = self.view == View::Voice;
        let shown = [voice.types, voice.listens, voice.closes];
        let shown = shown.into_iter().filter(|_| open);
        own.into_iter().chain(shown).flatten().min()
    }

    /// When it moves next.
    pub(super) fn voice_moves(&self, view: View, now: &Now) -> Option<Instant> {
        if view == View::Voice {
            if !self.settings.reduce_motion {
                return Some(now.steady + LIGHT_EVERY);
            }
            let counts = self.voice.talk.stage.works();
            return counts.then(|| now.steady + Duration::from_secs(1));
        }
        let small = view == View::Closed && self.voice_works() && !self.settings.reduce_motion;
        small.then(|| now.steady + 2 * LIGHT_EVERY)
    }

    /// The light and the face go on to now.
    pub(super) fn move_voice(&mut self, now: &Now) {
        let form = self.voice.talk.form();
        let look = self.pointer.map(|(x, y)| {
            let face = (WIDTH / 2.0 - 260.0, HEIGHT / 8.0);
            let far = |by: f32, most: f32| f64::from((by / most).clamp(-1.0, 1.0));
            (far(x - face.0, 260.0), far(y - face.1, 180.0))
        });
        let stage = self.voice.talk.stage;
        self.voice.talk.light.step(stage, form, look, now.steady);
    }

    /// The assistant may look otherwise, or be off.
    pub(super) fn voice_set(&mut self, before: &Settings, now: &Now) {
        let look = |set: &Settings| {
            (
                set.bot_shape.clone(),
                set.bot_color.clone(),
                set.bot_glow.clone(),
            )
        };
        if look(before) != look(&self.settings) {
            self.voice.talk.light.bot = living(&self.settings);
        }
        if before.voice_assistant && !self.settings.voice_assistant {
            self.call("Assistant1", "Cancel", Body::None);
            self.voice.talk.stage = Stage::Idle;
            self.close_voice(now);
            self.voice.background = false;
        }
    }
}

impl Talk {
    /// Work on a request begins.
    fn begin(&mut self, now: Instant) {
        self.steps.clear();
        self.streamed = false;
        self.working_at = now;
        self.step_at = now;
        self.scroll.0 = 0.0;
        self.helps = None;
    }
}

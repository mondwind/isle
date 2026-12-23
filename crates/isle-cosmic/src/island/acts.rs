// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 zickrian

//! The actions of the assistant's answers, one after the other: each waits for the one before, and what each did goes
//! back to the AI (the GNOME extension's `runActions`).

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use isle_core::agents::words::names_project;
use serde_json::Value;

use super::{Island, Now, View, Want};
use crate::apps::{self, App};
use crate::bus::{Body, Call};
use crate::calls::Win;
use crate::deeds::{self, Deed, Level, Outcome, done, failed};
use crate::pages::Page;
use crate::windows::Move;

/// An app that starts has this long to show its window, one that closes to be gone, and a player to be there.
const OPENS_IN: Duration = Duration::from_secs(5);
const CLOSES_IN: Duration = Duration::from_secs(3);
const PLAYS_IN: Duration = Duration::from_secs(12);
/// A command waits this long for Run or Deny.
pub(super) const DECIDE_IN: Duration = Duration::from_secs(600);
/// What is done once the island is closed waits until it is.
const CLOSED_AFTER: Duration = Duration::from_millis(450);
/// The answer is read a moment before the notifications take its place.
const NOTES_AFTER: Duration = Duration::from_millis(1200);

/// The actions of one answer, or of one step on the way to it.
struct Batch {
    /// Whose results isled waits for; none for an answer's own.
    step: Option<u64>,
    left: VecDeque<Value>,
    results: Vec<Value>,
    /// The action under way, by its type, and what it waits for.
    under_way: Option<(String, Wait)>,
    /// An app started here: what controls the music waits for it.
    launched: Option<App>,
}

enum Wait {
    /// Work done outside the island, by its number.
    Deed(u64),
    /// That work starts an app.
    Launch(u64, App),
    Opened(App, Instant),
    Closed(App, Instant),
    /// Run or Deny.
    Decision,
    Player(App, Call, Instant),
}

enum Begun {
    Over(Outcome),
    Waits(Wait),
}

/// A command that waits for its user.
pub(super) struct Ask {
    pub id: String,
    pub argv: Vec<String>,
    pub until: Instant,
    pub answer: Option<bool>,
}

#[derive(Default)]
pub struct Acts {
    batches: Vec<Batch>,
    /// How many deeds there were.
    count: u64,
    done: Vec<(u64, Outcome)>,
    pub(super) ask: Option<Ask>,
    /// What waits for the island to be closed, and when that is long enough ago.
    after: Vec<After>,
    after_at: Option<Instant>,
    /// When the notifications open.
    notes: Option<Instant>,
}

enum After {
    Deed(Deed),
    /// Into the window its user asked from.
    Write(String),
}

/// What the assistant can do here.
pub(super) fn types(hides_notes: bool) -> Vec<&'static str> {
    let all = [
        "open_url",
        "open_app",
        "media",
        "focus",
        "add_task",
        "done_task",
        "remove_task",
        "add_event",
        "remove_event",
        "remind",
        "cancel_reminder",
        "volume",
        "brightness",
        "wifi",
        "bluetooth",
        "dnd",
        "dark_mode",
        "power_mode",
        "settings",
        "notifications",
        "play_music",
        "window",
        "open_file",
        "reveal_file",
        "open_folder",
        "chrome_profile",
        "close_app",
        "terminal",
        "run",
        "screenshot",
        "lock",
        "write",
    ];
    let known = |name: &&str| !(hides_notes && *name == "notifications");
    all.into_iter().filter(known).collect()
}

/// The app its user means by `name`: called that, else with that in its name, else in its desktop file's.
fn named<'a>(all: impl Iterator<Item = &'a App> + Clone, name: &str) -> Option<&'a App> {
    let name = name.trim().to_lowercase();
    if name.is_empty() {
        return None;
    }
    let called = |app: &&App| app.name.to_lowercase();
    (all.clone().find(|app| called(app) == name))
        .or_else(|| all.clone().find(|app| called(app).contains(&name)))
        .or_else(|| {
            all.clone()
                .find(|app| app.id.to_lowercase().contains(&name))
        })
}

/// The window its user means by `title`: that, else a word in it, else any part.
fn titled<'a>(all: &'a [Win], title: &str) -> Option<&'a Win> {
    let wanted = title.trim().to_lowercase();
    if wanted.is_empty() {
        return None;
    }
    let of = |win: &Win| win.title.to_lowercase();
    (all.iter().find(|win| of(win) == wanted))
        .or_else(|| all.iter().find(|win| names_project(&of(win), &wanted)))
        .or_else(|| all.iter().find(|win| of(win).contains(&wanted)))
}

fn text<'a>(action: &'a Value, name: &str) -> &'a str {
    action[name].as_str().unwrap_or_default()
}

/// The level it asks for, if it names one.
fn level(action: &Value) -> Option<Level> {
    match (action["level"].as_f64(), text(action, "command")) {
        (Some(level), _) => Some(Level::To(level)),
        (None, "up") => Some(Level::By(10.0)),
        (None, "down") => Some(Level::By(-10.0)),
        _ => None,
    }
}

fn isled(interface: &'static str, method: &'static str, body: Body) -> Deed {
    Deed::Isled(Call {
        interface,
        method,
        body,
    })
}

impl Island {
    /// The apps that are open, each by one of its windows.
    pub(super) fn running(&self) -> Vec<(isize, App)> {
        let mut all: Vec<(isize, App)> = Vec::new();
        for win in self.model.call.all() {
            let (id, name) = apps::known(&win.app);
            if all.iter().all(|(_, app)| app.id != id) {
                let app = App {
                    id,
                    name,
                    ..App::default()
                };
                all.push((win.id, app));
            }
        }
        all
    }

    fn open_as(&self, app: &App) -> Option<isize> {
        let open = self.running().into_iter();
        open.filter(|(_, other)| other.id == app.id)
            .map(|(window, _)| window)
            .next()
    }

    pub(super) fn run_actions(&mut self, step: Option<u64>, actions: Vec<Value>, now: &Now) {
        if actions.is_empty() && step.is_none() {
            return;
        }
        self.acts.batches.push(Batch {
            step,
            left: actions.into(),
            results: Vec::new(),
            under_way: None,
            launched: None,
        });
        self.go_on(now);
    }

    /// Work done outside the island is over.
    pub(super) fn did(&mut self, id: u64, outcome: Outcome, now: &Now) {
        self.acts.done.push((id, outcome));
        self.go_on(now);
    }

    /// Each batch goes on as far as it can.
    pub(super) fn go_on(&mut self, now: &Now) {
        for mut batch in std::mem::take(&mut self.acts.batches) {
            if self.follow(&mut batch, now) {
                self.acts.batches.push(batch);
            } else if let Some(step) = batch.step {
                let results = Value::from(batch.results).to_string();
                self.call("Assistant1", "Results", Body::Results(step, results));
            }
        }
        if self.acts.batches.is_empty() {
            self.acts.done.clear();
        }
        self.after_closing(now);
    }

    /// Whether `batch` waits for something.
    fn follow(&mut self, batch: &mut Batch, now: &Now) -> bool {
        loop {
            if let Some((name, wait)) = batch.under_way.take() {
                match self.waited(wait, now) {
                    Begun::Waits(wait) => {
                        batch.under_way = Some((name, wait));
                        return true;
                    }
                    Begun::Over(outcome) => batch.keep(&name, outcome),
                }
            }
            let Some(action) = batch.left.pop_front() else {
                return false;
            };
            let name = text(&action, "type").to_owned();
            match self.begin(&name, &action, batch, now) {
                Begun::Waits(wait) => batch.under_way = Some((name, wait)),
                Begun::Over(outcome) => batch.keep(&name, outcome),
            }
        }
    }

    fn deed(&mut self, deed: Deed) -> u64 {
        self.acts.count += 1;
        self.wants.push(Want::Do(self.acts.count, deed));
        self.acts.count
    }

    fn waited(&mut self, wait: Wait, now: &Now) -> Begun {
        let over = |until: Instant| until <= now.steady;
        match wait {
            Wait::Deed(id) => match self.taken(id) {
                Some(outcome) => Begun::Over(outcome),
                None => Begun::Waits(Wait::Deed(id)),
            },
            Wait::Launch(id, app) => match self.taken(id) {
                Some(outcome) if outcome.ok => {
                    self.waited(Wait::Opened(app, now.steady + OPENS_IN), now)
                }
                Some(outcome) => Begun::Over(outcome),
                None => Begun::Waits(Wait::Launch(id, app)),
            },
            Wait::Opened(app, until) => {
                if self.open_as(&app).is_some() {
                    Begun::Over(done(format!("{} is open", app.name)))
                } else if over(until) {
                    Begun::Over(done(format!("{} is starting", app.name)))
                } else {
                    Begun::Waits(Wait::Opened(app, until))
                }
            }
            Wait::Closed(app, until) => {
                if self.open_as(&app).is_none() {
                    Begun::Over(done(format!("{} closed", app.name)))
                } else if over(until) {
                    let name = &app.name;
                    Begun::Over(failed(format!(
                        "{name} is still open; it may be asking to save"
                    )))
                } else {
                    Begun::Waits(Wait::Closed(app, until))
                }
            }
            Wait::Decision => {
                let Some(ask) = self.acts.ask.take() else {
                    return Begun::Over(failed("denied"));
                };
                match ask.answer {
                    Some(true) => Begun::Waits(Wait::Deed(self.deed(Deed::Run(ask.argv)))),
                    Some(false) => Begun::Over(failed("denied")),
                    None if over(ask.until) => {
                        self.forget_ask(&ask.id, now);
                        Begun::Over(failed("no answer in time"))
                    }
                    None => {
                        self.acts.ask = Some(ask);
                        Begun::Waits(Wait::Decision)
                    }
                }
            }
            Wait::Player(app, call, until) => {
                let song = &self.model.playing;
                let same = song.identity.eq_ignore_ascii_case(&app.name);
                if song.available && same {
                    Begun::Waits(Wait::Deed(self.deed(Deed::Isled(call))))
                } else if over(until) {
                    let name = &app.name;
                    Begun::Over(failed(format!("{name} did not start playing in time")))
                } else {
                    Begun::Waits(Wait::Player(app, call, until))
                }
            }
        }
    }

    fn taken(&mut self, id: u64) -> Option<Outcome> {
        let at = self.acts.done.iter().position(|(done, _)| *done == id)?;
        Some(self.acts.done.swap_remove(at).1)
    }

    fn begin(&mut self, name: &str, action: &Value, batch: &mut Batch, now: &Now) -> Begun {
        let on = action["on"].as_bool() != Some(false);
        let id = action["id"].as_u64();
        let own = |name: &str| text(action, name).to_owned();
        let deed = match name {
            "open_url" => Deed::Url(own("url")),
            "open_app" => {
                let name = text(action, "app");
                let Some(app) = named(self.voice_apps().iter(), name).cloned() else {
                    return Begun::Over(failed(format!("no app called {name}")));
                };
                if let Some(window) = self.open_as(&app) {
                    self.wants.push(Want::Make(window, Move::Focus));
                    return Begun::Over(done(format!("{} is open", app.name)));
                }
                batch.launched = Some(app.clone());
                let deed = self.deed(Deed::Launch(app.clone()));
                return Begun::Waits(Wait::Launch(deed, app));
            }
            "media" => {
                let method = match text(action, "command") {
                    "play_pause" => "PlayPause",
                    "next" => "Next",
                    "previous" => "Previous",
                    _ => return Begun::Over(failed("not a media command")),
                };
                if let Some(app) = batch.launched.clone() {
                    let call = Call {
                        interface: "Media1",
                        method,
                        body: Body::None,
                    };
                    return self.waited(Wait::Player(app, call, now.steady + PLAYS_IN), now);
                }
                isled("Media1", method, Body::None)
            }
            "focus" => {
                let stops = text(action, "command") == "stop";
                let method = if stops { "Stop" } else { "Start" };
                isled("Pomodoro1", method, Body::None)
            }
            "add_task" if text(action, "text").is_empty() => {
                return Begun::Over(failed("a to-do needs its words"));
            }
            "add_task" => isled("Todo1", "Add", Body::Text(own("text"))),
            "add_event" if text(action, "date").is_empty() || text(action, "text").is_empty() => {
                return Begun::Over(failed("an event needs its date and its words"));
            }
            "add_event" => isled("Calendar1", "Add", Body::Texts(own("date"), own("text"))),
            "done_task" | "remove_task" | "cancel_reminder" | "remove_event" => {
                let Some(id) = id else {
                    return Begun::Over(failed("it needs its id"));
                };
                match name {
                    "done_task" => isled("Todo1", "SetDone", Body::IdFlag(id, true)),
                    "remove_task" => isled("Todo1", "Remove", Body::Id(id)),
                    "cancel_reminder" => isled("Reminders1", "Dismiss", Body::Id(id)),
                    _ => isled("Calendar1", "Remove", Body::Id(id)),
                }
            }
            "remind" => {
                let minutes = action["minutes"].as_f64().unwrap_or_default();
                let words = own("text");
                if words.is_empty() || minutes <= 0.0 {
                    return Begun::Over(failed("a reminder needs its minutes and its words"));
                }
                let ms = (minutes * 60_000.0).round() as u64;
                isled("Reminders1", "Add", Body::IdText(ms, words))
            }
            "volume" => match (level(action), text(action, "command")) {
                (Some(level), _) => Deed::Volume(level),
                (None, "mute") => Deed::MuteSound(true),
                (None, "unmute") => Deed::MuteSound(false),
                _ => return Begun::Over(failed("not a volume command")),
            },
            "brightness" => match level(action) {
                Some(level) => Deed::Brightness(level),
                None => return Begun::Over(failed("not a brightness command")),
            },
            "wifi" => Deed::Wifi(on),
            "bluetooth" => Deed::Bluetooth(on),
            "dark_mode" => Deed::Dark(on),
            "power_mode" => Deed::Power(own("mode")),
            "settings" => Deed::Settings(own("panel")),
            "dnd" => {
                (self.disturb)(on);
                self.ui.quiet = on;
                return Begun::Over(done(""));
            }
            "notifications" => {
                self.acts.notes = Some(now.steady + NOTES_AFTER);
                return Begun::Over(done(""));
            }
            "play_music" => Deed::Music(own("query"), own("uri")),
            "open_file" => Deed::File(own("path")),
            "reveal_file" => Deed::Reveal(own("path")),
            "open_folder" => Deed::Folder(own("path")),
            "chrome_profile" => Deed::Chrome(own("profile")),
            "terminal" => Deed::Terminal(own("command")),
            "window" => return Begun::Over(self.move_window(action)),
            "close_app" => {
                let name = text(action, "app");
                let open = self.running();
                let Some(app) = named(open.iter().map(|(_, app)| app), name).cloned() else {
                    return Begun::Over(failed(format!("{name} is not open")));
                };
                let all = self.model.call.all().iter();
                let windows = all.filter(|win| apps::known(&win.app).0 == app.id);
                let closes = windows.map(|win| Want::Make(win.id, Move::Close));
                self.wants.extend(closes.collect::<Vec<_>>());
                return Begun::Waits(Wait::Closed(app, now.steady + CLOSES_IN));
            }
            "run" => return self.asks_to_run(action, now),
            "screenshot" => {
                return Begun::Over(self.once_closed(After::Deed(Deed::Screenshot), now));
            }
            "lock" => return Begun::Over(self.once_closed(After::Deed(Deed::Lock), now)),
            "write" => {
                let words = own("text");
                if words.is_empty() {
                    return Begun::Over(failed("nothing to write"));
                }
                return Begun::Over(self.once_closed(After::Write(words), now));
            }
            other => return Begun::Over(failed(format!("Isle has no action {other} here"))),
        };
        Begun::Waits(Wait::Deed(self.deed(deed)))
    }

    fn move_window(&mut self, action: &Value) -> Outcome {
        let all = self.model.call.all();
        let (title, app) = (text(action, "title"), text(action, "app"));
        let window = if !title.is_empty() {
            titled(all, title).map(|win| win.id)
        } else if !app.is_empty() {
            let open = self.running();
            named(open.iter().map(|(_, app)| app), app).and_then(|app| self.open_as(app))
        } else {
            self.voice_target()
        };
        let Some(window) = all.iter().find(|win| Some(win.id) == window) else {
            return failed("no such window is open");
        };
        let command = text(action, "command");
        let Some(does) = Move::named(command) else {
            return failed(format!(
                "COSMIC lets no app place windows, so {command} can't be done here; Super+Y tiles them"
            ));
        };
        let (id, said) = (window.id, format!("{command}: {}", window.title));
        self.wants.push(Want::Make(id, does));
        done(said)
    }

    fn asks_to_run(&mut self, action: &Value, now: &Now) -> Begun {
        let argv = deeds::User::read().and_then(|user| deeds::runnable(action, &user));
        let Some(argv) = argv else {
            return Begun::Over(failed(
                "Isle refused to start it: it was not the command shown",
            ));
        };
        // One before it that still waits is denied: its batch finds no answer any more.
        if let Some(before) = self.acts.ask.take() {
            self.forget_ask(&before.id, now);
        }
        self.acts.ask = Some(Ask {
            id: text(action, "id").to_owned(),
            argv,
            until: now.steady + DECIDE_IN,
            answer: None,
        });
        self.asked_to_run(action, now);
        Begun::Waits(Wait::Decision)
    }

    fn once_closed(&mut self, after: After, now: &Now) -> Outcome {
        self.acts.after.push(after);
        self.acts.after_at = Some(now.steady + CLOSED_AFTER);
        if matches!(self.view(), View::Voice | View::Open) {
            self.close(now);
        }
        done("")
    }

    fn after_closing(&mut self, now: &Now) {
        if self.acts.after_at.is_none_or(|at| at > now.steady) {
            return;
        }
        self.acts.after_at = None;
        for after in std::mem::take(&mut self.acts.after) {
            match after {
                After::Deed(deed) => {
                    self.deed(deed);
                }
                After::Write(words) => {
                    let target = self.voice_target();
                    self.wants
                        .extend(target.map(|id| Want::Make(id, Move::Focus)));
                    self.wants
                        .push(Want::Put(crate::clipboard::Put::Text(words)));
                    self.wants.push(Want::Paste);
                }
            }
        }
    }

    pub(super) fn tick_acts(&mut self, now: &Now) {
        if self.acts.notes.is_some_and(|at| at <= now.steady) {
            self.acts.notes = None;
            self.open(Some(Page::Notifications), false, now);
        }
        if !self.acts.batches.is_empty() || self.acts.after_at.is_some() {
            self.go_on(now);
        }
    }

    /// What it did last no longer matters: another request begins.
    pub(super) fn drop_after(&mut self) {
        self.acts.after.clear();
        self.acts.after_at = None;
        self.acts.notes = None;
    }

    pub(super) fn acts_due(&self) -> Option<Instant> {
        let waits = self.acts.batches.iter().filter_map(|batch| {
            Some(match &batch.under_way.as_ref()?.1 {
                Wait::Opened(_, until) | Wait::Closed(_, until) | Wait::Player(.., until) => *until,
                Wait::Decision => self.acts.ask.as_ref()?.until,
                Wait::Deed(_) | Wait::Launch(..) => return None,
            })
        });
        let own = [self.acts.after_at, self.acts.notes];
        waits.chain(own.into_iter().flatten()).min()
    }
}

impl Batch {
    fn keep(&mut self, name: &str, outcome: Outcome) {
        let Outcome { ok, detail } = outcome;
        if !ok {
            // Not what was asked for: that may be private.
            log::info!("the assistant's {name} was not done");
        }
        self.results
            .push(serde_json::json!({ "type": name, "ok": ok, "detail": detail }));
    }
}

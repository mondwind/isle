// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 zickrian

//! Claude Code and Codex on the island: their permissions are answered here, and they say when they wait or are done
//! (the GNOME extension's `_onAgentAsking`, `_onAgentEvent` and `_syncAgents`).

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use isle_core::agents::words::names_project;
use isle_core::agents::{Event, Request};
use isle_core::bot::{Form, GESTURE_S, Gesture, Icon, palette_for};

use super::{Island, Now};
use crate::alerts::{self, Alert, Kind};
use crate::bus::Body;
use crate::calls::Win;
use crate::settings::Settings;

/// Those that take Isle's hook. Grok runs Claude's.
const HOOKED: [&str; 2] = ["claude", "codex"];
/// A permission said and asked for at once is asked for, not said: the ask may come this much later.
const SETTLE: Duration = Duration::from_millis(1500);
/// An ask this recent is what a permission said is about.
const RECENT: Duration = Duration::from_secs(60);
/// Buttons that answer take no press this soon after they show.
const ARMED_AFTER: Duration = Duration::from_millis(500);
/// How long the answer given is said.
const ANSWERED: Duration = Duration::from_millis(850);

#[derive(Default)]
pub struct Agents {
    /// Those isled found, as it last said; none before it did.
    found: Option<Vec<&'static str>>,
    /// Whose hook is being put in or taken out.
    hooking: HashSet<String>,
    /// Whose hook could not be: why, and its config as it stood (ms since 1970).
    refused: HashMap<String, (String, i64)>,
    /// What waits here for an answer.
    asks: Vec<Request>,
    /// Each session's last ask, by the AI and the session.
    asked: HashMap<(String, String), Instant>,
    /// Permissions said, until it is known that none is asked for.
    said: Vec<(Instant, Event)>,
}

/// Whether what `provider` says comes to the island.
fn alerts_on(settings: &Settings, provider: &str) -> bool {
    match provider {
        "codex" => settings.agent_alerts_codex,
        _ => settings.agent_alerts_claude,
    }
}

/// The assistant as `settings` have it look.
pub fn bot(settings: &Settings) -> Icon {
    let palette = palette_for(&settings.bot_color, &settings.bot_glow, &settings.bot_shape);
    Icon::new(&settings.bot_shape, palette)
}

/// The bot stands as `alert` has it, as that comes on show.
pub(super) fn pose_bot(bot: &mut Icon, alert: &Alert) {
    if let Some(asks) = alert.bot {
        bot.set_form(if asks { Form::Attentive } else { Form::Success });
    }
}

impl Island {
    /// isled came, or started over: what waited for an answer there is gone.
    pub(super) fn agents_anew(&mut self, now: &Now) {
        self.agents.found = None;
        self.agents.hooking.clear();
        for ask in std::mem::take(&mut self.agents.asks) {
            self.take_back(&Kind::Ask(ask.id), now);
        }
        if self.model.service {
            self.call("Agents1", "SetPresent", Body::Flag(true));
        }
    }

    /// isled told which AIs are there and which have the hook: each has it as its switch says.
    pub(super) fn sync_agents(&mut self) {
        let before = self.agents.found.take();
        let mut found = Vec::new();
        for ai in HOOKED {
            let state = self.model.agents.get(ai).cloned().unwrap_or_default();
            if state.found {
                found.push(ai);
            }
            let on = alerts_on(&self.settings, ai);
            let due = match &before {
                // A switch left on comes back after a reinstall, and one turned off meanwhile takes its hook out.
                None => (state.found || state.hooked) && state.hooked != on,
                // One taken out of the AI's config by hand stays out.
                Some(before) => {
                    let refused = self.agents.refused.get(ai);
                    let fixed = refused.is_some_and(|(_, edited)| *edited != state.edited_ms);
                    on && state.found && !state.hooked && (!before.contains(&ai) || fixed)
                }
            };
            if due {
                self.hook(ai);
            }
        }
        self.agents.found = Some(found);
    }

    /// Their switches may be others than `before`.
    pub(super) fn switch_agents(&mut self, before: &Settings, now: &Now) {
        for ai in HOOKED {
            let there = (self.model.agents.get(ai)).is_some_and(|ai| ai.found || ai.hooked);
            if there && alerts_on(before, ai) != alerts_on(&self.settings, ai) {
                self.agents.refused.remove(ai);
                self.hook(ai);
            }
        }
        if !self.settings.agent_asks_codex {
            self.pass(now, |ask, _| ask.provider == "codex");
        }
    }

    fn hook(&mut self, ai: &'static str) {
        // Two at once would race on the AI's config; the one after sees to the switch as it is then.
        if self.agents.hooking.insert(ai.into()) {
            let on = alerts_on(&self.settings, ai);
            self.call("Agents1", "SetHooked", Body::TextFlag(ai.into(), on));
        }
    }

    /// The hook of `ai` is in (`on`) or out, or why it isn't.
    pub(super) fn hooked(&mut self, ai: String, on: bool, done: Result<(), String>, now: &Now) {
        self.agents.hooking.remove(&ai);
        if alerts_on(&self.settings, &ai) != on {
            if let Some(ai) = HOOKED.into_iter().find(|other| *other == ai) {
                self.hook(ai);
            }
            return;
        }
        match done {
            Ok(()) => {
                self.agents.refused.remove(&ai);
                if on {
                    self.say(alerts::of_agent_connected(&ai), now);
                }
            }
            Err(why) if on => {
                let edited = self.model.agents.get(&ai).map_or(0, |ai| ai.edited_ms);
                let before = self
                    .agents
                    .refused
                    .insert(ai.clone(), (why.clone(), edited));
                if before.is_none_or(|(before, _)| before != why) {
                    self.say(alerts::of_agent_refused(&ai, why), now);
                }
            }
            Err(why) => log::warn!("{ai}'s hook could not be taken out: {why}"),
        }
    }

    /// The window an AI runs in: a terminal's or an editor's, told by the hook's parent processes and by its title
    /// naming the project. None when unsure, so nothing is held back by mistake.
    fn agent_window(&self, project: &str, pids: &[u32]) -> Option<&Win> {
        let all = self.model.call.all();
        let named = |win: &&Win| names_project(&win.title, project);
        // COSMIC doesn't tell a window's process, but its app's name is its program's.
        let programs: HashSet<String> = pids.iter().filter_map(|pid| program(*pid)).collect();
        let own = |win: &&Win| programs.contains(&plain(&win.app));
        let mine: Vec<&Win> = all.iter().filter(own).collect();
        match mine.as_slice() {
            [] => all.iter().find(named),
            [one] => Some(one),
            _ => mine.into_iter().find(named),
        }
    }

    fn agent_in_front(&self, project: &str, pids: &[u32]) -> bool {
        (self.agent_window(project, pids)).is_some_and(|window| window.front)
    }

    pub(super) fn agent_said(&mut self, event: Event, now: &Now) {
        if !alerts_on(&self.settings, &event.provider) || (self.quiet)() {
            return;
        }
        // One the island asks itself needs no second alert; one it couldn't (a long command) does.
        if event.kind == "permission" {
            self.agents.said.push((now.steady + SETTLE, event));
        } else {
            self.show_agent(event, now);
        }
    }

    fn show_agent(&mut self, event: Event, now: &Now) {
        let window = self.agent_window(&event.project, &event.pids);
        if window.is_some_and(|window| window.front) {
            return;
        }
        let window = window.map(|window| window.id);
        self.say(alerts::of_agent(&event, window), now);
    }

    /// An AI asks a permission: answered here, unless its user would not see it. Then it asks in its own terminal.
    pub(super) fn agent_asks(&mut self, request: Request, now: &Now) {
        let recent = |at: &mut Instant| now.steady.saturating_duration_since(*at) < RECENT;
        self.agents.asked.retain(|_, at| recent(at));
        let session = (request.provider.clone(), request.session.clone());
        self.agents.asked.insert(session, now.steady);
        let cards = request.provider != "codex" || self.settings.agent_asks_codex;
        if !alerts_on(&self.settings, &request.provider)
            || !cards
            || self.covered
            || (self.quiet)()
            || self.agent_in_front(&request.project, &request.pids)
        {
            return self.resolve(&request.id, "");
        }
        self.say(alerts::of_ask(&request), now);
        self.agents.asks.push(request);
    }

    fn resolve(&mut self, id: &str, answer: &str) {
        let body = Body::Texts(id.into(), answer.into());
        self.call("Agents1", "Resolve", body);
    }

    /// It was answered in the terminal.
    pub(super) fn withdrawn(&mut self, id: String, now: &Now) {
        self.agents.asks.retain(|ask| ask.id != id);
        self.take_back(&Kind::Ask(id), now);
    }

    /// The asks `matches` picks go back to their terminals.
    pub(super) fn pass(&mut self, now: &Now, matches: impl Fn(&Request, &Self) -> bool) {
        let passed: Vec<String> = (self.agents.asks.iter())
            .filter(|ask| matches(ask, self))
            .map(|ask| ask.id.clone())
            .collect();
        for id in passed {
            // Putting it away says so to isled, where it was on show; waiting, it is said here.
            self.take_back(&Kind::Ask(id.clone()), now);
            self.unanswered(&id);
        }
    }

    /// An ask was put away: its terminal asks instead.
    pub(super) fn unanswered(&mut self, id: &str) {
        let before = self.agents.asks.len();
        self.agents.asks.retain(|ask| ask.id != id);
        if self.agents.asks.len() < before {
            self.resolve(id, "");
        }
    }

    /// Its user went to the AI's own window: it asks there.
    pub(super) fn pass_to_window(&mut self, now: &Now) {
        if !self.agents.asks.is_empty() {
            self.pass(now, |ask, island| {
                island.agent_in_front(&ask.project, &ask.pids)
            });
        }
    }

    /// Allow, Always or Deny was pressed, on the alert on show.
    pub(super) fn answer(&mut self, answer: &'static str, now: &Now) {
        let Some(shown) = &mut self.alert else {
            return;
        };
        let fresh = now.steady.saturating_duration_since(shown.since) < ARMED_AFTER;
        if fresh || shown.answered.is_some() {
            return;
        }
        let Kind::Ask(id) = shown.alert.kind.clone() else {
            return;
        };
        let yes = answer != "deny";
        let words = match answer {
            "always" => "Always allowed here",
            "deny" => "Denied",
            _ => "Allowed",
        };
        shown.answered = Some((yes, words, now.steady));
        shown.until = Some(now.steady + ANSWERED);
        self.agents.asks.retain(|ask| ask.id != id);
        self.resolve(&id, answer);
        self.bot
            .set_form(if yes { Form::Success } else { Form::Attentive });
        if !self.settings.reduce_motion {
            let gesture = if yes { Gesture::Hop } else { Gesture::Shake };
            self.bot.play(Some(gesture), GESTURE_S);
            self.bot_since = Some(now.steady);
        }
    }

    pub(super) fn tick_agents(&mut self, now: &Now) {
        let (due, later) = std::mem::take(&mut self.agents.said)
            .into_iter()
            .partition(|(at, _)| *at <= now.steady);
        self.agents.said = later;
        let due: Vec<(Instant, Event)> = due;
        for (_, event) in due {
            let session = (event.provider.clone(), event.session.clone());
            let asked = self.agents.asked.get(&session);
            if !asked.is_some_and(|at| now.steady.saturating_duration_since(*at) < RECENT) {
                self.show_agent(event, now);
            }
        }
    }

    /// When the next permission said is to be shown.
    pub(super) fn agents_due(&self) -> Option<Instant> {
        self.agents.said.iter().map(|(at, _)| *at).min()
    }
}

/// The program process `pid` runs, plainly.
fn program(pid: u32) -> Option<String> {
    let name = std::fs::read_to_string(format!("/proc/{pid}/comm")).ok()?;
    Some(plain(name.trim())).filter(|name| name.len() > 2)
}

/// "com.system76.CosmicTerm" and "cosmic-term" are the same.
fn plain(name: &str) -> String {
    let last = name.rsplit('.').next().unwrap_or(name);
    let known = |c: &char| c.is_alphanumeric();
    last.chars()
        .filter(known)
        .flat_map(char::to_lowercase)
        .collect()
}

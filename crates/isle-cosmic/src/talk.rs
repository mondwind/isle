// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 zickrian

//! The assistant's panel: what it shows of a request, and how that is drawn (the GNOME extension's voice.js and
//! chat.js). `island::voice` has what it does.

use std::time::{Duration, Instant};

use isle_core::aura::{self, Motion};
use isle_core::bot::{Bot, Form};
use isle_core::edit::Edit;
use isle_core::panel::{self, Role};
use isle_core::shape::Outline;
use tiny_skia::{Pixmap, PremultipliedColorU8};

use crate::canvas::{GREEN, RED, Rect, Rgb, Style, WHITE, code, figures, style};
use crate::model::{Assistant, Line, Stage, Status, Task};
use crate::pages::{Action, Cx, Draw, Field, pill, round_button, typed};

/// What can be pressed on it.
#[derive(Debug, Clone, PartialEq)]
pub enum Press {
    /// The assistant opens, ready to type.
    Open,
    /// Listen, or send what was said.
    Mic,
    Type,
    Send,
    /// The request is to stop.
    Stop,
    Idea(usize),
    Run(bool),
    /// The command that runs is to stop.
    StopTask,
    SignIn,
    SetUp,
    Chat,
    New,
    Undo,
    /// These words go on the clipboard; which of the conversation's lines they are.
    Copy(String, usize),
}

const SIDE: f32 = panel::ROW_SIDE as f32;
const TOP: f32 = panel::ROW_TOP as f32;
const FOOT: f32 = panel::ROW_BOTTOM as f32;
const FACE: f32 = panel::FACE_SIZE as f32;
const BUTTON: f32 = panel::ACTION_SIZE as f32;
const SPACE: f32 = panel::ROW_SPACING as f32;
const NARROW: f32 = panel::LISTENING_WIDTH as f32;
const WIDE: f32 = panel::ANSWER_WIDTH as f32;
const LEAST: f32 = panel::MIN_HEIGHT as f32;
/// The panel is never taller, the conversation over it and all.
pub const TALLEST: f32 = panel::CHAT_MAX_HEIGHT as f32;
const CHAT_LEAST: f32 = panel::CHAT_MIN_HEIGHT as f32;
const FIELD: f32 = 40.0;
const CHAT_HEAD: f32 = 34.0;

const SMALL: Style = style(12.0, 400);
const MAIN: Style = style(15.0, 500);
const LONG: Style = style(14.0, 400);
const SAID: Style = style(13.0, 400);
/// The stylesheet's lighter red and orange, for words.
const PALE_RED: Rgb = [1.0, 0.412, 0.380];
const PALE_ORANGE: Rgb = [1.0, 0.702, 0.251];

/// The light moves this often: smooth, at half of what most displays ask for.
pub const LIGHT_EVERY: Duration = Duration::from_millis(33);
/// Its level with animations off.
const STILL: f64 = 0.2;
/// Copied is said this long.
pub const COPIED: Duration = Duration::from_millis(1200);

pub struct Talk {
    pub stage: Stage,
    /// What isled last said of the request on show.
    pub state: Assistant,
    /// The first of a conversation: it says so.
    pub greeting: bool,
    /// What it said last, as it listens for more.
    pub follow_up: Option<String>,
    /// The microphone isn't ready yet, after a moment.
    pub waits: bool,
    pub steps: Vec<String>,
    pub working_at: Instant,
    pub step_at: Instant,
    /// The answer came word by word.
    pub streamed: bool,
    pub chat: bool,
    /// A new chat was begun a moment ago.
    pub undo: bool,
    /// How far the conversation is scrolled up from its end (px), and the furthest it goes.
    pub scroll: (f32, f32),
    pub copied: Option<(usize, Instant)>,
    /// Whether the command that waits can be answered here.
    pub asks: bool,
    /// Stop was pressed on one that is better not stopped.
    pub sure: bool,
    /// The way in is being opened, or why it can't be.
    pub helps: Option<String>,
    pub light: Light,
}

/// What moves: the light along the edge, and the face.
pub struct Light {
    pub bot: Bot,
    since: Instant,
    last: f64,
    mic: f64,
    /// How loud it is.
    pub heard: f64,
    level: f64,
    pub boost: f64,
    flow: f64,
    work: f64,
}

impl Talk {
    pub fn new(bot: Bot, now: Instant) -> Self {
        Self {
            stage: Stage::Idle,
            state: Assistant::default(),
            greeting: false,
            follow_up: None,
            waits: false,
            steps: Vec::new(),
            working_at: now,
            step_at: now,
            streamed: false,
            chat: false,
            undo: false,
            scroll: (0.0, 0.0),
            copied: None,
            asks: false,
            sure: false,
            helps: None,
            light: Light {
                bot,
                since: now,
                last: 0.0,
                mic: 0.0,
                heard: 0.0,
                level: 0.0,
                boost: 0.0,
                flow: 0.0,
                work: 0.0,
            },
        }
    }

    /// The command to show: one that waits or runs, or that ended with this request.
    pub fn card(&self) -> Option<&Task> {
        let card = self.state.card.as_ref()?;
        let asked = matches!(
            self.stage,
            Stage::Listening | Stage::Transcribing | Stage::Typing
        );
        let shows = match card.status {
            Status::Waiting => self.asks,
            Status::Running => true,
            _ => !self.chat && !asked,
        };
        shows.then_some(card)
    }

    /// What the bot is to do.
    pub fn form(&self) -> Form {
        if let Some(card) = self.card().filter(|card| card.status.live()) {
            return match card.status {
                Status::Waiting => Form::Asking,
                _ => Form::Running,
            };
        }
        let searches = !self.state.activity.is_empty() && self.state.draft.is_empty();
        match self.stage {
            Stage::Idle | Stage::Listening => Form::Listening,
            Stage::Typing => Form::Typing,
            Stage::Acting => Form::Searching,
            Stage::Thinking if searches => Form::Searching,
            Stage::Thinking | Stage::Transcribing => Form::Thinking,
            Stage::Reply if !self.state.actions.is_empty() => Form::Success,
            Stage::Reply => Form::Reply,
            Stage::Error if self.state.heard_nothing => Form::Confused,
            Stage::Error => Form::Error,
        }
    }

    /// The main line, how it is set and how bright.
    fn main(&self) -> (String, Style, f32) {
        const DIM: f32 = 0.6;
        let state = &self.state;
        match self.stage {
            Stage::Listening | Stage::Idle if self.waits => {
                ("Getting ready\u{2026}".into(), MAIN, DIM)
            }
            Stage::Listening | Stage::Idle => {
                let greets = self.greeting && self.light.mic < 0.1;
                let words = if greets {
                    "How can I help?"
                } else {
                    "Listening\u{2026}"
                };
                (words.into(), MAIN, DIM)
            }
            Stage::Typing => (String::new(), MAIN, DIM),
            Stage::Transcribing => ("One moment\u{2026}".into(), MAIN, DIM),
            Stage::Thinking if !state.draft.trim().is_empty() => {
                (panel::clip(&state.draft), LONG.marked(), 0.92)
            }
            Stage::Thinking | Stage::Acting => {
                let step = self
                    .steps
                    .last()
                    .filter(|_| self.stage == Stage::Acting || !state.activity.is_empty());
                let words = step.map_or("Thinking\u{2026}", String::as_str);
                (words.into(), MAIN, DIM)
            }
            Stage::Reply => {
                let words = panel::clip(&state.reply);
                let long = self.streamed || words.chars().count() > panel::LONG_REPLY;
                if long {
                    (words, LONG.marked(), 0.92)
                } else {
                    (words, MAIN.marked(), 1.0)
                }
            }
            Stage::Error => {
                let words = if state.error.is_empty() {
                    "Something went wrong"
                } else {
                    &state.error
                };
                (words.into(), MAIN, 1.0)
            }
        }
    }

    fn width(&self) -> f32 {
        let short = matches!(self.stage, Stage::Listening | Stage::Transcribing)
            && self.follow_up.is_none()
            && !self.chat
            && !self.undo
            && self.card().is_none();
        if short { NARROW } else { WIDE }
    }

    /// How wide and how tall it is.
    pub fn size(&self, c: &mut Draw, cx: &Cx) -> (f32, f32) {
        let width = self.width();
        let row = self.row_height(c, cx, width);
        let chat = if self.chat {
            let lines = lines_height(c, cx, width);
            (CHAT_HEAD + lines).clamp(CHAT_LEAST, (TALLEST - row).max(CHAT_LEAST))
        } else {
            0.0
        };
        (width, (row + chat).min(TALLEST).ceil())
    }

    fn row_height(&self, c: &mut Draw, cx: &Cx, width: f32) -> f32 {
        let tall = self.row(c, cx, Rect::new(0.0, 0.0, self.room(width), 0.0), false);
        (tall + TOP + FOOT).max(LEAST)
    }

    /// The room for words in the row.
    fn room(&self, width: f32) -> f32 {
        let room = width - 2.0 * SIDE - FACE - SPACE;
        if self.stage == Stage::Typing {
            room
        } else {
            room - SPACE - BUTTON
        }
    }

    pub fn draw(&mut self, c: &mut Draw, cx: &mut Cx, area: Rect) {
        let row = self.row_height(c, cx, area.w);
        let top = area.bottom() - row;
        if self.chat {
            self.draw_chat(c, cx, Rect::new(area.x, area.y, area.w, top - area.y));
        }
        let room = self.room(area.w);
        let tall = self.row(c, cx, Rect::new(0.0, 0.0, room, 0.0), false);
        let inner = row - TOP - FOOT;
        // Beside a few lines the face is in the middle, beside more at their top.
        let face = if tall > FACE + 24.0 {
            0.0
        } else {
            (inner - FACE) / 2.0
        };
        let face = Rect::new(area.x + SIDE, top + TOP + face, FACE, FACE);
        crate::bots::draw(c, &self.light.bot, face);
        let words = Rect::new(
            face.right() + SPACE,
            top + TOP + (inner - tall) / 2.0,
            room,
            tall,
        );
        self.row(c, cx, words, true);
        if self.stage != Stage::Typing {
            let (icon, back, press) = match self.stage {
                stage if stage.works() => ("stop-symbolic", 0.14, Press::Stop),
                _ => ("edit-symbolic", 0.08, Press::Type),
            };
            let button = Rect::round(
                area.right() - SIDE - BUTTON / 2.0,
                face.cy(),
                BUTTON,
                BUTTON,
            );
            let lit = c.target(button, Action::Talk(press));
            let back = if lit { back + 0.08 } else { back };
            c.fill(button, BUTTON / 2.0, WHITE, back);
            c.icon(icon, button.cx(), button.cy(), 14.0, WHITE, 0.9);
        }
        if !self.chat && !cx.model.chat.is_empty() && area.w > NARROW {
            // The way to the conversation, over the button.
            let at = (area.right() - SIDE - BUTTON / 2.0, area.y + 9.0);
            if self.stage == Stage::Typing || tall > FACE + 24.0 {
                let press = Action::Talk(Press::Chat);
                round_button(c, "chevron-up-symbolic", at.0, at.1, 10.0, 0.5, true, press);
            }
        }
    }

    /// The words beside the face, from the top of `at`: drawn where they are to be (`draws`), else only laid out. How
    /// tall they are.
    fn row(&self, c: &mut Draw, cx: &Cx, at: Rect, draws: bool) -> f32 {
        let mut pen = Pen {
            x: at.x,
            y: at.y,
            w: at.w,
            draws,
        };
        if self.undo {
            pen.undo(c);
        }
        if self.stage == Stage::Typing {
            pen.field(c, cx, self);
            if let Some(card) = self.card() {
                pen.space(8.0);
                pen.card(c, self, card, cx);
            }
            return pen.y - at.y;
        }
        let over = match self.stage {
            Stage::Listening | Stage::Transcribing | Stage::Idle => {
                self.follow_up.clone().unwrap_or_default()
            }
            _ if self.state.heard.is_empty() || self.chat => String::new(),
            _ => format!("\u{201c}{}\u{201d}", self.state.heard),
        };
        if !over.is_empty() {
            pen.words(c, &over, SMALL, 1, WHITE, 0.5);
            pen.space(2.0);
        }
        let card = self.card();
        if let Some(card) = card.filter(|card| card.status.live()) {
            pen.card(c, self, card, cx);
            return pen.y - at.y;
        }
        let (main, set, alpha) = self.main();
        // In the conversation the answer is in the list already.
        let listed = self.chat && self.stage == Stage::Reply;
        let main = if listed { "Done".into() } else { main };
        let alpha = if listed { 0.5 } else { alpha };
        pen.words(c, &main, set, 8, WHITE, alpha);
        if self.stage.works() {
            self.steps_below(c, cx, &mut pen);
        }
        if self.stage == Stage::Error {
            let hint = self.helps.as_ref().unwrap_or(&self.state.hint);
            if !hint.is_empty() {
                pen.space(3.0);
                pen.words(c, hint, SMALL, 3, WHITE, 0.5);
            }
            let help = match () {
                () if self.state.sign_in => Some(("Sign in", Press::SignIn)),
                () if self.state.set_up => Some(("Set up", Press::SetUp)),
                () => None,
            };
            if let Some((words, press)) = help {
                pen.space(8.0);
                if draws {
                    pill(c, words, pen.x, pen.y + 14.0, true, Action::Talk(press));
                }
                pen.space(28.0);
            }
        }
        if let Some(card) = card {
            pen.space(8.0);
            pen.card(c, self, card, cx);
        }
        pen.y - at.y
    }

    /// The steps before the one under way, and how long it has been silent.
    fn steps_below(&self, c: &mut Draw, cx: &Cx, pen: &mut Pen) {
        let before = self.steps.len().saturating_sub(1);
        let first = before.saturating_sub(panel::MAX_DONE_STEPS);
        for (i, step) in self.steps[first..before].iter().enumerate() {
            pen.space(if i == 0 { 5.0 } else { 3.0 });
            if pen.draws {
                c.icon("check-symbolic", pen.x + 5.5, pen.y + 7.5, 11.0, WHITE, 0.5);
            }
            let (x, w) = (pen.x, pen.w);
            (pen.x, pen.w) = (x + 17.0, w - 17.0);
            pen.words(c, step, SMALL, 1, WHITE, 0.5);
            (pen.x, pen.w) = (x, w);
        }
        if let Some(silent) = self.silent(cx.now) {
            pen.space(4.0);
            let words = format!("Still working \u{b7} {}", panel::elapsed(silent));
            pen.words(c, &words, figures(12.0, 400), 1, WHITE, 0.46);
        }
    }

    /// For how long it has worked, once nothing new was heard for a while (s).
    pub fn silent(&self, now: Instant) -> Option<f64> {
        let since = |at: Instant| now.saturating_duration_since(at).as_secs_f64();
        let live = self.card().is_some_and(|card| card.status.live());
        let says = self.stage.works() && !live && since(self.step_at) > panel::STILL_WORKING_S;
        says.then(|| since(self.working_at))
    }

    // The conversation.

    fn draw_chat(&mut self, c: &mut Draw, cx: &Cx, area: Rect) {
        let cy = area.y + 20.0;
        c.text("Chat", style(12.0, 600), area.x + SIDE, cy, WHITE, 0.46);
        let mut x = area.right() - SIDE - 8.0;
        for (icon, press) in [
            ("chevron-down-symbolic", Press::Chat),
            ("plus-symbolic", Press::New),
        ] {
            round_button(c, icon, x, cy, 12.0, 0.6, true, Action::Talk(press));
            x -= 28.0;
        }
        let area = Rect::new(area.x, area.y + CHAT_HEAD, area.w, area.h - CHAT_HEAD);
        let tall = lines_height(c, cx, area.w);
        let most = (tall - area.h).max(0.0);
        self.scroll = (self.scroll.0.clamp(0.0, most), most);
        let from = most - self.scroll.0;
        crate::pages::list(c, area, from, tall, |c| {
            let top = Rect::new(area.x, area.y - from, area.w, 0.0);
            self.lines(c, cx, top);
        });
    }

    fn lines(&self, c: &mut Draw, cx: &Cx, at: Rect) {
        let mut y = at.y;
        let copied = |i: usize| self.copied.is_some_and(|(at, _)| at == i);
        for (i, line) in cx.model.chat.iter().enumerate() {
            y += before(&cx.model.chat, i);
            if gap(&cx.model.chat, i) {
                let time = crate::pages::clock_of(cx, line.at);
                c.centred(&time, figures(11.0, 500), at.cx(), y - 12.0, WHITE, 0.36);
            }
            let tall = line_height(c, line, at.w);
            match line.role {
                Role::User => {
                    let room = bubble(at.w) - 24.0;
                    let wide = widest(c, &line.text, SAID, room);
                    let words = line.text.as_str();
                    let box_ = Rect::new(at.right() - SIDE - wide - 24.0, y, wide + 24.0, tall);
                    c.fill(box_, 15.0, WHITE, 0.12);
                    c.paragraph(words, SAID, box_.x + 12.0, y + 7.0, room, 40, WHITE, 1.0);
                }
                Role::Assistant => {
                    let face = Rect::new(at.x + SIDE, y, 18.0, 18.0);
                    crate::bots::icon(c, cx.bot, face, true, None);
                    let x = face.right() + 10.0;
                    let room = at.right() - SIDE - 60.0 - x;
                    let own = Rect::new(x, y, room, tall);
                    c.target(own, Action::Talk(Press::Copy(line.text.clone(), i)));
                    c.paragraph(&line.text, SAID.marked(), x, y + 1.0, room, 60, WHITE, 0.9);
                    if copied(i) {
                        let right = at.right() - SIDE;
                        c.ending("Copied", style(11.0, 500), right, y + 9.0, GREEN, 1.0);
                    }
                }
                Role::Command => {
                    let x = at.x + SIDE + 28.0;
                    let room = at.right() - SIDE - 60.0 - x;
                    let own = Rect::new(x, y, room, tall);
                    let lit = c.target(own, Action::Talk(Press::Copy(line.command.clone(), i)));
                    c.fill(own, 8.0, WHITE, if lit { 0.09 } else { 0.06 });
                    let (words, ink, alpha) = if copied(i) {
                        ("Copied", GREEN, 1.0)
                    } else {
                        ended(line.status.unwrap_or_default())
                    };
                    let right = own.right() - 10.0;
                    let wide = c.ending(words, style(11.0, 500), right, y + 13.0, ink, alpha);
                    let room = room - wide - 32.0;
                    c.fitted(
                        &line.command,
                        code(11.0),
                        x + 10.0,
                        y + 13.0,
                        room,
                        WHITE,
                        0.8,
                    );
                }
            }
            y += tall;
        }
    }
}

/// How a command ended, in a word.
fn ended(status: Status) -> (&'static str, Rgb, f32) {
    match status {
        Status::Done => ("Done", GREEN, 1.0),
        Status::Failed => ("Failed", RED, 1.0),
        Status::Denied => ("Denied", WHITE, 0.5),
        Status::Stopped => ("Stopped", WHITE, 0.5),
        Status::Waiting | Status::Running => ("", WHITE, 0.5),
    }
}

fn bubble(width: f32) -> f32 {
    (width - 2.0 * SIDE - 40.0).min(panel::BUBBLE_MAX as f32)
}

/// How wide `text` is in `room`: all of that once it takes a second line.
fn widest(c: &mut Draw, text: &str, set: Style, room: f32) -> f32 {
    (c.measure(text, set) + 1.0).min(room)
}

/// Whether the time is said before the conversation's line `i`.
fn gap(chat: &[Line], i: usize) -> bool {
    let before = i.checked_sub(1).and_then(|i| chat.get(i));
    before.is_none_or(|before| chat[i].at - before.at > panel::TIME_GAP_MS)
}

/// The room over it.
fn before(chat: &[Line], i: usize) -> f32 {
    if gap(chat, i) { 24.0 } else { 9.0 }
}

fn line_height(c: &mut Draw, line: &Line, width: f32) -> f32 {
    match line.role {
        Role::User => c.height(&line.text, SAID, bubble(width) - 24.0, 40) + 14.0,
        Role::Assistant => {
            let room = width - 2.0 * SIDE - 28.0 - 60.0;
            (c.height(&line.text, SAID.marked(), room, 60) + 2.0).max(18.0)
        }
        Role::Command => 26.0,
    }
}

fn lines_height(c: &mut Draw, cx: &Cx, width: f32) -> f32 {
    let chat = &cx.model.chat;
    let lines: f32 = (chat.iter().enumerate())
        .map(|(i, line)| before(chat, i) + line_height(c, line, width))
        .sum();
    lines + 6.0
}

/// Where the row's next words go.
struct Pen {
    x: f32,
    y: f32,
    w: f32,
    draws: bool,
}

impl Pen {
    fn space(&mut self, by: f32) {
        self.y += by;
    }

    fn words(&mut self, c: &mut Draw, text: &str, set: Style, lines: usize, rgb: Rgb, alpha: f32) {
        self.y += if self.draws {
            c.paragraph(text, set, self.x, self.y, self.w, lines, rgb, alpha)
        } else {
            c.height(text, set, self.w, lines)
        };
    }

    fn undo(&mut self, c: &mut Draw) {
        if self.draws {
            let cy = self.y + 11.0;
            let wide = c.text("Started a new chat \u{b7} ", SMALL, self.x, cy, WHITE, 0.5);
            let set = style(12.0, 600);
            let own = Rect::new(self.x + wide, cy - 11.0, c.measure("Undo", set) + 8.0, 22.0);
            let lit = c.target(own, Action::Talk(Press::Undo));
            let alpha = if lit { 1.0 } else { 0.85 };
            c.text("Undo", set, self.x + wide, cy, WHITE, alpha);
        }
        self.space(26.0);
    }

    /// Where a request is typed, and what to try while there is nothing yet.
    fn field(&mut self, c: &mut Draw, cx: &Cx, talk: &Talk) {
        let edit: &Edit = &cx.ui.ask;
        let blank = edit.text().trim().is_empty();
        if self.draws {
            let own = Rect::new(self.x, self.y, self.w, FIELD);
            c.target(own, Action::Type(Field::Ask));
            c.fill(own, FIELD / 2.0, WHITE, 0.09);
            let inner = Rect::new(own.x + 16.0, own.y, own.w - 16.0 - 46.0, own.h);
            let hint = if cx.model.chat.is_empty() || talk.undo {
                "Ask anything, or say what to do"
            } else {
                "Reply"
            };
            let set = style(14.0, 500);
            typed(c, edit, &cx.ui.composes, true, inner, set, hint);
            let button = Rect::round(own.right() - 20.0, own.cy(), 30.0, 30.0);
            let (icon, press) = if blank {
                ("mic-symbolic", Press::Mic)
            } else {
                ("send-symbolic", Press::Send)
            };
            let lit = c.target(button, Action::Talk(press));
            if blank {
                c.fill(button, 15.0, WHITE, if lit { 0.2 } else { 0.1 });
                c.icon(icon, button.cx(), button.cy(), 14.0, WHITE, 0.9);
            } else {
                c.fill(button, 15.0, WHITE, if lit { 0.86 } else { 1.0 });
                c.icon(icon, button.cx(), button.cy(), 14.0, [0.0; 3], 1.0);
            }
        }
        self.space(FIELD);
        if edit.text().is_empty() && cx.model.chat.is_empty() {
            self.space(8.0);
            if self.draws {
                let mut x = self.x;
                for (i, (words, ..)) in panel::IDEAS.iter().enumerate() {
                    let set = style(12.0, 600);
                    let own = Rect::new(x, self.y, c.measure(words, set) + 22.0, 26.0);
                    let lit = c.target(own, Action::Talk(Press::Idea(i)));
                    c.fill(own, 13.0, WHITE, if lit { 0.16 } else { 0.09 });
                    c.centred(words, set, own.cx(), own.cy(), WHITE, 0.85);
                    x = own.right() + 6.0;
                }
            }
            self.space(26.0);
        }
    }

    /// The command the assistant asked for.
    fn card(&mut self, c: &mut Draw, talk: &Talk, card: &Task, cx: &Cx) {
        let (title, mono) = (style(13.0, 600), code(12.0));
        if !card.status.live() {
            // It is over: a line, and how it went at its end.
            let row = Rect::new(self.x, self.y, self.w, 26.0);
            if self.draws {
                c.fill(row, 8.0, WHITE, 0.07);
                let (word, ink, alpha) = ended(card.status);
                let words = if card.status == Status::Done && card.seconds >= 1.0 {
                    format!("{word} \u{b7} {}", panel::elapsed(card.seconds))
                } else {
                    word.to_owned()
                };
                let right = row.right() - 10.0;
                let wide = c.ending(&words, figures(11.0, 500), right, row.cy(), ink, alpha);
                let room = row.w - wide - 32.0;
                c.fitted(
                    &card.command,
                    code(11.0),
                    row.x + 10.0,
                    row.cy(),
                    room,
                    WHITE,
                    0.8,
                );
            }
            return self.space(26.0);
        }
        let waits = card.status == Status::Waiting;
        self.words(c, &card.why, title, 2, WHITE, 1.0);
        let under = if waits {
            card.detail.clone()
        } else {
            format!("Running \u{b7} {}", panel::elapsed(talk.runs_for(cx.now)))
        };
        if !under.is_empty() {
            self.space(1.0);
            self.words(c, &under, figures(12.0, 400), 2, WHITE, 0.5);
        }
        self.space(8.0);
        let room = self.w - 24.0;
        let lines = c.height(&card.command, mono, room, 5);
        let said = last_lines(&card.output, 4);
        let output = if said.is_empty() {
            0.0
        } else {
            c.height(&said, code(11.0), room, 4) + 6.0
        };
        let tall = lines + output + 18.0;
        if self.draws {
            c.fill(Rect::new(self.x, self.y, self.w, tall), 10.0, WHITE, 0.07);
            let (x, y) = (self.x + 12.0, self.y + 9.0);
            c.paragraph(&card.command, mono, x, y, room, 5, WHITE, 0.95);
            if !said.is_empty() {
                c.paragraph(&said, code(11.0), x, y + lines + 6.0, room, 4, WHITE, 0.46);
            }
        }
        self.space(tall);
        for (risk, icon, words, ink) in [
            ("removes", "trash", "Removes files or apps", PALE_RED),
            (
                "internet",
                "link",
                "Runs a script from the web",
                PALE_ORANGE,
            ),
            ("root", "lock-symbolic", "Needs your password", PALE_ORANGE),
        ] {
            if waits && card.risks.iter().any(|own| own == risk) {
                self.space(6.0);
                if self.draws {
                    c.icon(icon, self.x + 7.0, self.y + 7.5, 12.0, ink, 1.0);
                    let set = style(12.0, 500);
                    c.text(words, set, self.x + 19.0, self.y + 7.5, ink, 1.0);
                }
                self.space(15.0);
            }
        }
        self.space(9.0);
        if self.draws {
            let cy = self.y + 14.0;
            let press = |press| Action::Talk(press);
            if waits {
                let x = self.x + pill(c, "Deny  esc", self.x, cy, false, press(Press::Run(false)));
                pill(
                    c,
                    "Run  \u{21a9}",
                    x + 8.0,
                    cy,
                    true,
                    press(Press::Run(true)),
                );
            } else {
                let words = if talk.sure { "Stop anyway" } else { "Stop" };
                let wide = pill(c, words, self.x, cy, false, press(Press::StopTask));
                if talk.sure {
                    let x = self.x + wide + 10.0;
                    c.text("May leave it half installed", SMALL, x, cy, WHITE, 0.5);
                }
            }
        }
        self.space(28.0);
    }
}

impl Talk {
    fn runs_for(&self, now: Instant) -> f64 {
        now.saturating_duration_since(self.step_at).as_secs_f64()
    }
}

/// The last `most` lines that say something.
fn last_lines(text: &str, most: usize) -> String {
    let lines: Vec<&str> = (text.lines().map(str::trim_end))
        .filter(|line| !line.is_empty())
        .collect();
    lines[lines.len().saturating_sub(most)..].join("\n")
}

impl Light {
    /// It begins again, as the panel opens.
    pub fn restart(&mut self, now: Instant) {
        self.bot.restart();
        self.since = now;
        self.last = 0.0;
        (self.mic, self.heard, self.level, self.boost) = (0.0, 0.0, 0.0, 0.0);
        self.work = 0.0;
    }

    /// On to `now`, `stage` being what the assistant does; `look`: where the pointer is from the face (-1 to 1).
    pub fn step(&mut self, stage: Stage, form: Form, look: Option<(f64, f64)>, now: Instant) {
        let time = now.saturating_duration_since(self.since).as_secs_f64();
        let dt = (time - self.last).clamp(0.0, 0.1);
        self.last = time;
        let towards =
            |v: &mut f64, to: f64, rate: f64| *v += (to - *v) * (1.0 - (-dt * rate).exp());
        self.heard *= (-dt * panel::MIC_FADE).exp();
        let rate = if self.heard > self.mic {
            panel::MIC_ATTACK
        } else {
            panel::MIC_RELEASE
        };
        towards(&mut self.mic, self.heard, rate);
        self.boost *= (-dt * 3.0).exp();
        let phase = match stage {
            Stage::Idle | Stage::Listening => panel::Phase::Listening,
            Stage::Typing => panel::Phase::Typing,
            Stage::Transcribing | Stage::Thinking => panel::Phase::Thinking,
            Stage::Acting => panel::Phase::Acting,
            Stage::Reply => panel::Phase::Reply,
            Stage::Error => panel::Phase::Error,
        };
        let level = panel::level_for(phase, time, self.mic) + 0.55 * self.boost;
        towards(&mut self.level, level.max(0.0), panel::LEVEL_RATE);
        let works = stage.works();
        self.flow += dt * if works { 1.6 } else { 1.0 };
        towards(&mut self.work, f64::from(u8::from(works)), 3.0);
        self.bot.set_form(form);
        let look = if stage == Stage::Typing {
            Some((0.2, 0.55))
        } else {
            look.filter(|_| !self.bot.looks_on_its_own())
        };
        self.bot.step(time, look, self.level);
    }

    /// Lights the edge of the island as `outline` has it, before anything is drawn on it. `still`: nothing moves.
    pub fn draw(
        &self,
        layer: &mut Pixmap,
        outline: &Outline,
        scale: f32,
        share: f32,
        still: bool,
        glass: bool,
    ) {
        let time = self.last;
        // Opening, it bursts up from the bottom, then settles round it.
        let bloom = if still {
            0.0
        } else if time < 0.18 {
            time / 0.18
        } else {
            (-(time - 0.18) * 4.0).exp()
        };
        let motion = Motion {
            time: if still { aura::ALERT_TIME } else { self.flow },
            level: if still { STILL } else { self.level },
            work: self.work,
            bloom,
        };
        let colors = self.bot.palette().glow;
        shine(layer, outline, scale, motion, &colors, share.into(), glass);
    }
}

/// The light along the sides and the bottom of `outline`, in `colors`, `strength` of it.
#[allow(clippy::too_many_arguments)]
fn shine(
    layer: &mut Pixmap,
    outline: &Outline,
    scale: f32,
    motion: Motion,
    colors: &[[f64; 3]],
    strength: f64,
    glass: bool,
) {
    let scale = f64::from(scale);
    let top = outline.pill.map_or(0.0, |(gap, _)| gap) * scale;
    let (left, right) = (outline.left * scale, outline.right * scale);
    let bottom = outline.bottom * scale;
    let radius = outline.radius * scale;
    if right - left < 2.0 || bottom - top < 2.0 {
        return;
    }
    let rim = aura::rim(bottom, top, motion, strength, scale, glass);
    let knee = aura::knee(motion.bloom);
    let first = left.floor().max(0.0) as usize;
    let last = (right.ceil() as usize).min(layer.width() as usize);
    // Each flow's colour in each column, as bright as it is there.
    let columns: Vec<[[f32; 3]; 3]> = {
        let flows = rim
            .flows
            .map(|flow| aura::stops(colors, &flow, rim.work, glass));
        let at = |stops: &[(f64, [f64; 4])], x: f64| {
            let place = x * aura::STOPS as f64;
            let from = (place.floor() as usize).min(aura::STOPS - 1);
            let mix = place - from as f64;
            let (a, b) = (stops[from].1, stops[from + 1].1);
            let part = |i: usize| a[i] + (b[i] - a[i]) * mix;
            [0, 1, 2].map(|i| (part(i) * part(3)) as f32)
        };
        (first..last)
            .map(|x| {
                let x = ((x as f64 + 0.5 - left) / (right - left)).clamp(0.0, 1.0);
                [0, 1, 2].map(|i| at(&flows[i], x))
            })
            .collect()
    };
    let half = rim.stroke / 2.0;
    let width = layer.width() as usize;
    let rows = top.floor().max(0.0) as usize..(bottom.ceil() as usize).min(layer.height() as usize);
    let pixels = layer.pixels_mut();
    for row in rows {
        let y = row as f64 + 0.5;
        let up = ((y - top) / (bottom - top)).clamp(0.0, 1.0);
        let mask = if up < aura::RISE_KNEE {
            knee * up / aura::RISE_KNEE
        } else {
            knee + (1.0 - knee) * (up - aura::RISE_KNEE) / (1.0 - aura::RISE_KNEE)
        };
        let haze = (1.0 - (bottom - y) / rim.rise.max(1.0)).clamp(0.0, 1.0);
        let haze = haze * haze;
        for (x, lights) in (first..last).zip(&columns) {
            let across = x as f64 + 0.5;
            // How deep inside the outline it is.
            let side = (across - left).min(right - across);
            let under = bottom - y;
            let deep = if side < radius && under < radius {
                radius - (radius - side).hypot(radius - under)
            } else {
                side.min(under)
            };
            let soft = (1.0 - (deep / half).clamp(0.0, 1.0)).powi(2) * rim.steps as f64;
            let line = (1.0 - (deep - rim.line / 2.0).abs() / (rim.line / 2.0)).clamp(0.0, 1.0);
            let parts = [soft, haze, line].map(|part| (part * mask) as f32);
            if parts.iter().all(|part| *part <= 0.002) {
                continue;
            }
            let sum = |i: usize| -> u8 {
                let all: f32 = (parts.iter().zip(lights))
                    .map(|(part, rgb)| part * rgb[i])
                    .sum();
                (all.min(1.0) * 255.0 + 0.5) as u8
            };
            let rgb = [0, 1, 2].map(sum);
            let most = rgb.into_iter().max().unwrap_or(0);
            // On the island's black light only adds.
            if let Some(px) = PremultipliedColorU8::from_rgba(rgb[0], rgb[1], rgb[2], most) {
                pixels[row * width + x] = px;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_last_lines_that_say_something_show() {
        assert_eq!(last_lines("a\n\nb\n c \n\n", 2), "b\n c");
        assert_eq!(last_lines("", 2), "");
    }

    #[test]
    fn the_light_is_strongest_at_the_bottom_and_none_at_the_top() {
        let mut layer = Pixmap::new(200, 100).unwrap();
        let outline = Outline {
            left: 20.0,
            right: 180.0,
            bottom: 90.0,
            radius: 20.0,
            shoulder: 10.0,
            pill: None,
            split: None,
        };
        let motion = Motion {
            time: 1.0,
            level: 0.5,
            work: 0.0,
            bloom: 0.0,
        };
        shine(
            &mut layer,
            &outline,
            1.0,
            motion,
            &[[1.0, 0.5, 0.2]; 3],
            1.0,
            false,
        );
        let bright = |x: usize, y: usize| layer.pixels()[y * 200 + x].alpha();
        assert!(bright(100, 88) > 80);
        assert!(bright(100, 88) > bright(100, 70));
        assert!(bright(100, 5) < 8);
        assert_eq!(bright(10, 80), 0);
        assert!(bright(100, 20) < bright(21, 60));
    }
}

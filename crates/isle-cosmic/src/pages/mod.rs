// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 zickrian

//! The open island's pages: what each shows, and what a press on it asks for. They only draw; `island` answers.

pub mod apps;
pub mod calendar;
pub mod call;
pub mod devices;
pub mod home;
pub mod music;
pub mod notifications;
pub mod reminders;
pub mod shelf;
pub mod system;
pub mod timer;
pub mod usage;

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;

use isle_core::clock::{self, Hours, Moment};
use isle_core::edit::Edit;
use jiff::civil::Date;
use jiff::tz::TimeZone;
use tiny_skia::Pixmap;

use crate::apps::Looks;
use crate::bus::{Body, Call};
use crate::canvas::{BLUE, CARD, Canvas, GREY, GREY_LIT, Rect, Rgb, Style, WHITE, style};
use crate::model::Model;
use crate::notes::Kept;
use crate::settings::Settings;

/// In the order of their tabs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Page {
    /// Only during a call.
    Call,
    Home,
    Music,
    Notifications,
    Timer,
    Reminders,
    Shelf,
    Calendar,
    Apps,
    Devices,
    Usage,
    System,
}

impl Page {
    /// Those that are always there.
    pub const ALL: [Page; 11] = [
        Page::Home,
        Page::Music,
        Page::Notifications,
        Page::Timer,
        Page::Reminders,
        Page::Shelf,
        Page::Calendar,
        Page::Apps,
        Page::Devices,
        Page::Usage,
        Page::System,
    ];

    /// The GNOME extension's name for it, in settings and in `--open`.
    pub fn id(self) -> &'static str {
        match self {
            Page::Call => "call",
            Page::Home => "home",
            Page::Music => "music",
            Page::Notifications => "notifications",
            Page::Timer => "timer",
            Page::Reminders => "todo",
            Page::Shelf => "shelf",
            Page::Calendar => "calendar",
            Page::Apps => "apps",
            Page::Devices => "devices",
            Page::Usage => "usage",
            Page::System => "system",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        // "reminders" is what the page is called on screen.
        let id = if id == "reminders" { "todo" } else { id };
        Self::ALL.into_iter().find(|page| page.id() == id)
    }

    pub fn name(self) -> &'static str {
        match self {
            Page::Call => "Call",
            Page::Home => "Home",
            Page::Music => "Music",
            Page::Notifications => "Notifications",
            Page::Timer => "Timer",
            Page::Reminders => "Reminders",
            Page::Shelf => "Shelf",
            Page::Calendar => "Calendar",
            Page::Apps => "Apps",
            Page::Devices => "Devices",
            Page::Usage => "Usage",
            Page::System => "System",
        }
    }

    /// Its icon, and filled in while it is the page on show.
    pub fn icon(self, on: bool) -> &'static str {
        match (self, on) {
            (Page::Call, false) => "phone",
            (Page::Call, true) => "phone-fill",
            (Page::Home, false) => "home",
            (Page::Home, true) => "home-fill",
            (Page::Music, false) => "music",
            (Page::Music, true) => "music-fill",
            (Page::Notifications, false) => "bell",
            (Page::Notifications, true) => "bell-fill",
            (Page::Timer, false) => "timer",
            (Page::Timer, true) => "timer-fill",
            (Page::Reminders, false) => "tasks",
            (Page::Reminders, true) => "tasks-fill",
            (Page::Calendar, false) => "calendar",
            (Page::Calendar, true) => "calendar-fill",
            (Page::Shelf, false) => "shelf",
            (Page::Shelf, true) => "shelf-fill",
            (Page::Apps, false) => "apps",
            (Page::Apps, true) => "apps-fill",
            (Page::Usage, false) => "gauge",
            (Page::Usage, true) => "gauge-fill",
            (Page::System, _) => "display-symbolic",
            (Page::Devices, false) => "headphones",
            (Page::Devices, true) => "headphones-fill",
        }
    }

    /// Every page in the tabs' order: one the setting leaves out comes after the page it follows by itself.
    pub fn order(settings: &Settings) -> Vec<Page> {
        let mut order: Vec<Page> = Vec::new();
        for page in (settings.page_order.iter()).filter_map(|id| Self::from_id(id)) {
            if !order.contains(&page) {
                order.push(page);
            }
        }
        for (i, page) in Self::ALL.iter().enumerate() {
            if !order.contains(page) {
                let before = Self::ALL[..i].iter().rev();
                let at = before
                    .filter_map(|other| order.iter().position(|p| p == other))
                    .next();
                order.insert(at.map_or(0, |at| at + 1), *page);
            }
        }
        order
    }

    /// The pages with a tab; the AI plans' once there is one.
    pub fn shown(settings: &Settings, model: &Model) -> Vec<Page> {
        let mut pages: Vec<Page> = Self::order(settings)
            .into_iter()
            .filter(|page| match page {
                Page::Devices => settings.devices_page,
                Page::Apps => settings.app_usage,
                Page::System => settings.system_enabled,
                Page::Usage => !usage::plans(&model.usage.providers, settings).is_empty(),
                _ => true,
            })
            .filter(|page| !settings.hidden_pages.iter().any(|id| id == page.id()))
            .collect();
        if pages.is_empty() {
            pages.push(Page::Home);
        }
        if model.call.on() {
            pages.insert(0, Page::Call);
        }
        pages
    }
}

/// The page called `name` in `--open`, and which part of the shelf.
pub fn place(name: &str) -> Option<(Page, Option<shelf::Tab>)> {
    match name {
        "clipboard" => Some((Page::Shelf, Some(shelf::Tab::Clipboard))),
        "files" => Some((Page::Shelf, Some(shelf::Tab::Files))),
        _ => Some((Page::from_id(name)?, None)),
    }
}

/// Where words are typed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Field {
    Task,
    Event,
    /// In the clipboard's history.
    Search,
    /// To the assistant.
    Ask,
}

/// What a press asks for.
#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    Show(Page),
    /// The call's window comes to the front.
    OpenCall,
    /// The microphone, muted or not.
    Mute(bool),
    Call(Call),
    /// Move the song to where the track was pressed, the track going from the first to the second (px).
    Seek(f32, f32),
    /// The lyrics beside the player, or not.
    Lyrics,
    /// Isle's settings.
    Settings,
    Tick(u64, bool),
    Type(Field),
    Enter(Field),
    Day(Date),
    Month(i32),
    Today,
    /// The app a notification is from comes to the front.
    OpenNote(u32),
    Dismiss(u32),
    /// The answer to what an AI agent asks: allow, always or deny.
    Answer(&'static str),
    /// This window comes to the front.
    Window(isize),
    /// The alert goes.
    Done,
    DismissAll,
    /// Do Not Disturb, on or off.
    Quiet(bool),
    Period(apps::Period),
    Plan(usize),
    Tab(shelf::Tab),
    /// Only copies of this kind.
    Kind(Option<&'static str>),
    /// This copy goes back on the clipboard.
    Clip(u64),
    /// It goes to the reminders, or onto the shelf.
    ClipGive(u64),
    ClearClips,
    /// A file on the shelf: pressed it is copied, pulled away it is dragged out.
    File(String),
    SaveFile(String),
    OpenFile(String),
    /// The way in for a phone, or through the firewall, to the clipboard.
    CopyLink,
    /// To the assistant, or on its panel.
    Talk(crate::talk::Press),
}

pub fn call(interface: &'static str, method: &'static str, body: Body) -> Action {
    Action::Call(Call {
        interface,
        method,
        body,
    })
}

/// What the open island remembers of its own.
#[derive(Debug)]
pub struct Ui {
    pub page: Page,
    pub lyrics: bool,
    pub focus: Option<Field>,
    pub task: Edit,
    pub event: Edit,
    pub ask: Edit,
    /// What an input method is still composing in the field typed in.
    pub composes: String,
    /// The day chosen in the calendar; none: today.
    pub day: Option<Date>,
    /// The month on show, by its first day; none: the chosen day's.
    pub month: Option<Date>,
    /// How far each page's list is scrolled (px), and the furthest it goes.
    pub scroll: HashMap<Page, (f32, f32)>,
    /// Reminders ticked a moment ago: they linger, struck through, before they go.
    pub ticked: HashMap<u64, Instant>,
    /// Whether Do Not Disturb was on as the island last looked.
    pub quiet: bool,
    pub period: apps::Period,
    /// Which AI plan is on show.
    pub plan: usize,
    pub tab: shelf::Tab,
    pub kind: Option<&'static str>,
    pub search: Edit,
    pub searching: bool,
    /// The copies isled found the words searched for in.
    pub found: Vec<u64>,
    /// The card chosen by keyboard, and whether it is still to come into view.
    pub chosen: Option<usize>,
    pub follow: bool,
    /// A file is being dragged over the island.
    pub dropping: bool,
    pub flash: Option<(shelf::Flash, Instant)>,
}

impl Default for Ui {
    fn default() -> Self {
        Self {
            page: Page::Home,
            lyrics: false,
            focus: None,
            task: Edit::new(TITLE_MOST),
            event: Edit::new(TITLE_MOST),
            ask: Edit::new(ASK_MOST),
            composes: String::new(),
            day: None,
            month: None,
            scroll: HashMap::new(),
            ticked: HashMap::new(),
            quiet: false,
            period: apps::Period::Today,
            plan: 0,
            tab: shelf::Tab::Clipboard,
            kind: None,
            search: Edit::new(TITLE_MOST),
            searching: false,
            found: Vec::new(),
            chosen: None,
            follow: false,
            dropping: false,
            flash: None,
        }
    }
}

/// isled takes no longer title.
const TITLE_MOST: usize = 200;
const ASK_MOST: usize = 4000;

impl Ui {
    pub fn field(&mut self, field: Field) -> &mut Edit {
        match field {
            Field::Task => &mut self.task,
            Field::Event => &mut self.event,
            Field::Search => &mut self.search,
            Field::Ask => &mut self.ask,
        }
    }

    /// Whether `flash` is being said.
    pub fn flash(&self, flash: &shelf::Flash) -> bool {
        self.flash.as_ref().is_some_and(|(said, _)| said == flash)
    }

    pub fn selected(&self, today: Date) -> Date {
        self.day.unwrap_or(today)
    }

    /// `page`'s list is `tall` in `room`: how far it is scrolled, never past its end.
    pub fn hold_scroll(&mut self, page: Page, tall: f32, room: f32) -> f32 {
        let most = (tall - room).max(0.0);
        let (at, end) = self.scroll.entry(page).or_default();
        *end = most;
        *at = at.clamp(0.0, most);
        *at
    }
}

/// Everything a page draws from.
pub struct Cx<'a> {
    pub model: &'a Model,
    pub settings: &'a Settings,
    pub ui: &'a mut Ui,
    pub hours: Hours,
    /// 0 for Sunday.
    pub first_weekday: u32,
    pub now: Instant,
    pub now_ms: i64,
    pub at: Moment,
    pub today: Date,
    pub tz: &'a TimeZone,
    /// The notifications, the newest last.
    pub kept: &'a [Kept],
    /// The assistant, still, for alerts.
    pub bot: &'a isle_core::bot::Icon,
    /// The timed apps' icons and colours.
    pub looks: &'a HashMap<String, Looks>,
    /// What the shelf's files look like, by address; none while it is being found out.
    pub previews: &'a HashMap<String, Option<Arc<Pixmap>>>,
}

/// The time of day at `ms` since 1970, as the user's clock has it.
pub fn clock_of(cx: &Cx, ms: i64) -> String {
    let at = jiff::Timestamp::from_millisecond(ms).unwrap_or_default();
    let at = at.to_zoned_datetime(cx.tz.clone());
    cx.hhmm(&at.strftime("%H:%M").to_string())
}

impl Cx<'_> {
    /// `HH:MM` as the user's clock has it, always with its AM or PM.
    pub fn hhmm(&self, text: &str) -> String {
        let mut parts = text.split(':').map(|part| part.parse::<u32>().ok());
        let (Some(Some(hour)), Some(Some(minute))) = (parts.next(), parts.next()) else {
            return text.to_owned();
        };
        let at = Moment {
            hour,
            minute,
            ..self.at
        };
        match clock::time(at, self.hours.twelve) {
            (time, "") => time,
            (time, half) => format!("{time} {half}"),
        }
    }
}

pub type Draw<'a> = Canvas<'a, Action>;

/// The page's middle when it has nothing: an icon and a line or two.
pub fn empty(c: &mut Draw, area: Rect, icon: &'static str, title: &str, hint: &str) {
    let (cx, cy) = (area.cx(), area.cy());
    c.icon(icon, cx, cy - 26.0, 24.0, WHITE, 0.35);
    c.centred(title, style(14.0, 600), cx, cy + 4.0, WHITE, 0.85);
    if !hint.is_empty() {
        c.centred(hint, style(12.0, 400), cx, cy + 23.0, WHITE, 0.5);
    }
}

/// A round button with an icon, nothing behind it until the pointer comes.
#[allow(clippy::too_many_arguments)]
pub fn round_button(
    c: &mut Draw,
    icon: &'static str,
    cx: f32,
    cy: f32,
    size: f32,
    alpha: f32,
    on: bool,
    action: Action,
) {
    let side = size + 14.0;
    let rect = Rect::round(cx, cy, side, side);
    if !on {
        c.icon(icon, cx, cy, size, WHITE, alpha * 0.35);
        return;
    }
    let lit = c.target(rect, action);
    if lit {
        c.fill(rect, side / 2.0, WHITE, 0.12);
    }
    c.icon(icon, cx, cy, size, WHITE, if lit { 1.0 } else { alpha });
}

/// A grey pill with words, or a white one for the page's main action; how wide it is.
pub fn pill(c: &mut Draw, words: &str, x: f32, cy: f32, main: bool, action: Action) -> f32 {
    let set = style(12.0, 600);
    let width = c.measure(words, set) + 26.0;
    let rect = Rect::new(x, cy - 14.0, width, 28.0);
    let lit = c.target(rect, action);
    let (back, ink, alpha): (Rgb, Rgb, f32) = match (main, lit) {
        (true, false) => (WHITE, [0.0; 3], 1.0),
        (true, true) => (WHITE, [0.0; 3], 0.86),
        (false, false) => (GREY, WHITE, 1.0),
        (false, true) => (GREY_LIT, WHITE, 1.0),
    };
    c.fill(rect, 14.0, back, alpha);
    c.centred(words, set, rect.cx(), cy, ink, 1.0);
    width
}

/// A field to type in, its caret and what is selected while it has the keyboard, `hint` while it is empty.
pub fn field(c: &mut Draw, cx: &mut Cx, which: Field, rect: Rect, hint: &str) {
    field_plain(c, cx, which, rect, hint);
    let some = !cx.ui.field(which).text().trim().is_empty();
    round_button(
        c,
        "plus-symbolic",
        rect.right() - 16.0,
        rect.cy(),
        12.0,
        0.8,
        some,
        Action::Enter(which),
    );
}

/// The same without a button.
pub fn field_plain(c: &mut Draw, cx: &mut Cx, which: Field, rect: Rect, hint: &str) {
    let on = cx.ui.focus == Some(which);
    let lit = c.target(rect, Action::Type(which));
    c.fill(rect, 10.0, if lit || on { GREY } else { CARD }, 1.0);
    let inner = Rect::new(rect.x + 10.0, rect.y, rect.w - 40.0, rect.h);
    let composes = if on {
        cx.ui.composes.clone()
    } else {
        String::new()
    };
    let edit = cx.ui.field(which);
    typed(c, edit, &composes, on, inner, style(13.0, 400), hint);
}

/// The words of `edit` in `inner`, its caret and what is selected while it has the keyboard (`on`); what an input
/// method `composes` stands underlined at the caret.
pub fn typed(
    c: &mut Draw,
    edit: &Edit,
    composes: &str,
    on: bool,
    inner: Rect,
    set: Style,
    hint: &str,
) {
    let rect = inner;
    let mut text = edit.text().to_owned();
    let start = c.measure(&text[..edit.caret()], set);
    text.insert_str(edit.caret(), composes);
    let caret = c.measure(&text[..edit.caret() + composes.len()], set);
    // A longer line slides so its caret stays in sight.
    let slid = if on {
        (caret + 2.0 - inner.w).max(0.0)
    } else {
        0.0
    };
    let before = c.clip;
    let moved = Rect::new(inner.x + c.shift.0, inner.y + c.shift.1, inner.w, inner.h);
    c.clip = Some(before.map_or(moved, |clip| moved.within(&clip)));
    let x = inner.x - slid;
    if on && edit.has_selection() && composes.is_empty() {
        let range = edit.selection();
        let from = c.measure(&text[..range.start], set);
        let to = c.measure(&text[..range.end], set);
        c.fill(
            Rect::new(x + from, rect.cy() - 9.0, to - from, 18.0),
            0.0,
            BLUE,
            0.6,
        );
    }
    if text.is_empty() {
        c.text(
            hint,
            set,
            inner.x + if on { 3.0 } else { 0.0 },
            rect.cy(),
            WHITE,
            0.42,
        );
    } else {
        c.text(&text, set, x, rect.cy(), WHITE, 1.0);
    }
    if !composes.is_empty() {
        let under = Rect::new(x + start, rect.cy() + 8.5, caret - start, 1.0);
        c.fill(under, 0.0, WHITE, 0.7);
    }
    if on {
        let (dx, dy) = c.shift;
        c.caret = Some(Rect::new(x + caret + dx, rect.cy() - 8.0 + dy, 1.5, 16.0));
        c.fill(
            Rect::new(x + caret, rect.cy() - 8.0, 1.5, 16.0),
            0.0,
            WHITE,
            1.0,
        );
    }
    c.clip = before;
}

/// A row of cards `long` px long scrolled sideways by `at` in `area`, fading out where it goes on.
pub fn sideways(c: &mut Draw, area: Rect, at: f32, long: f32, cards: impl FnOnce(&mut Draw)) {
    let view = Rect::new(area.x + c.shift.0, area.y + c.shift.1, area.w, area.h);
    let before = c.clip.replace(view);
    cards(c);
    c.clip = before;
    c.fade_sides(view, 14.0, at > 0.5, long - area.w - at > 0.5);
}

/// A list `tall` px long scrolled by `at` in `area`: drawn by `rows`, fading out where it goes on.
pub fn list(c: &mut Draw, area: Rect, at: f32, tall: f32, rows: impl FnOnce(&mut Draw)) {
    let view = Rect::new(area.x + c.shift.0, area.y + c.shift.1, area.w, area.h);
    let before = c.clip.replace(view);
    rows(c);
    c.clip = before;
    c.fade_edges(view, 14.0, at > 0.5, tall - area.h - at > 0.5);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_page_is_found_by_its_name() {
        for page in Page::ALL {
            assert_eq!(Page::from_id(page.id()), Some(page));
            assert!(crate::icons::svg(page.icon(true)).is_some());
            assert!(crate::icons::svg(page.icon(false)).is_some());
        }
        assert_eq!(Page::from_id("reminders"), Some(Page::Reminders));
        assert_eq!(Page::from_id("odd"), None);
        assert_eq!(place("clipboard").unwrap().0, Page::Shelf);
    }

    #[test]
    fn one_page_is_always_left() {
        let mut settings = Settings::default();
        let model = Model::default();
        for page in [Page::Devices, Page::Apps, Page::Usage, Page::System] {
            assert!(!Page::shown(&settings, &model).contains(&page));
        }
        settings.page_order = ["timer", "nonsense", "home", "timer"]
            .map(String::from)
            .into();
        let order = Page::order(&settings);
        assert_eq!(order[..3], [Page::Timer, Page::Reminders, Page::Shelf]);
        assert_eq!(order.len(), Page::ALL.len());
        settings.hidden_pages = Page::ALL.iter().map(|page| page.id().to_owned()).collect();
        assert_eq!(Page::shown(&settings, &model), [Page::Home]);
    }
}

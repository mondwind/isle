// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 zickrian

//! The island itself: closed, saying something, or open; what it does with what isled says and what is pressed; and
//! its picture. It knows nothing of Wayland: `window` hands it input and shows what it draws.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;
use std::time::{Duration, Instant};

use isle_core::clock::{self, Moment};
use isle_core::edit::Edit;
use isle_core::motion::{Curve, Ease, Views, paced};
use isle_core::pomodoro::Phase;
use isle_core::shape::{Outline, Step};
use isle_core::spring::{Spring, frame_step, gentle};
use isle_core::{motion, timer};
use jiff::ZonedDateTime;
use tiny_skia::{
    FillRule, GradientStop, LinearGradient, Mask, Paint, PathBuilder, Pixmap, SpreadMode, Stroke,
    Transform,
};

use crate::alerts::{self, Alert, Kind, Moving};
use crate::apps::{self, Looks, Timing};
use crate::bus::{Body, Call, Said};
use crate::calls::Win;
use crate::canvas::{Art, Canvas, GREEN, ORANGE, RED, Rect, Target, WHITE, figures, style};
use crate::clipboard::{History, Put};
use crate::deeds::Deed;
use crate::files;
use crate::focus::{self, Claim};
use crate::model::{Code, Model, Share, SystemEvent};
use crate::monitor::{self, Wanted};
use crate::notes::{self, Kept, Rank};
use crate::pages::shelf::{Flash, Tab};
use crate::pages::{self, Action, Cx, Draw, Field, Page, Ui, calendar, home, reminders};
use crate::settings::{AutoHide, CosmicClock, Notices, OpenOn, Settings, Shape, Theme};
use crate::talk::{Press, Talk};
use crate::windows::Move;

mod acts;
mod agents;
mod voice;

/// The window, always this large: the island grows in it, so nothing is laid out by COSMIC while it moves.
pub const WIDTH: f32 = 920.0;
pub const HEIGHT: f32 = 432.0;

/// The closed notch, and the pill (the GNOME extension's in its top bar).
const NOTCH: Look = Look::new(30.0, 10.0, 7.0, 0.0);
const PILL: Look = Look::new(28.0, 14.0, 0.0, 3.0);
const NOTCH_LEAST: f32 = 116.0;
const PILL_LEAST: f32 = 88.0;
const NOTCH_ALERT: Look = Look::new(alerts::HEIGHT, 18.0, 13.0, 0.0);
const PILL_ALERT: Look = Look::new(alerts::HEIGHT, 25.0, 0.0, 8.0);
/// Pressed twice within this long, a file opens.
const TWICE: Duration = Duration::from_millis(400);
/// A file pulled this far from where it was pressed (px) is dragged out.
const PULL: f32 = 6.0;
/// The shelf stays this long once files were dropped on it.
const ADDED_FOR: Duration = Duration::from_millis(1600);
/// How far fingers go for the next AI plan (px).
const SWIPE: f32 = 60.0;
const HEADER: f32 = 36.0;
/// A tab without its name.
const TAB: f32 = 36.0;
const PAGE: f32 = 150.0;
/// The gear at the header's right, and the room before it.
const GEAR: f32 = 27.0;
const INSET: f32 = 20.0;
const NOTCH_OPEN: Look = Look::new(HEADER + PAGE + INSET, 32.0, 22.0, 0.0);
const PILL_OPEN: Look = Look::new(HEADER + PAGE + INSET, 32.0, 0.0, 8.0);
const OPEN_WIDTH: f32 = 600.0;
const LYRICS_WIDTH: f32 = 720.0;

/// A sign beside the clock (the cover, the bars, the timer's ring), and the room between them.
const SIGN: f32 = 18.0;
const SIGN_GAP: f32 = 14.0;
const UNSEEN: f32 = 6.0;
const CALL_PILL: crate::canvas::Style = figures(12.0, 700);
/// A privacy dot, and the room between two.
const DOT: f32 = 7.0;
const DOT_GAP: f32 = 4.0;
/// The room between two signs on one side.
const BESIDE: f32 = 6.0;
/// The time left and a call's length beside the clock.
const COUNT: crate::canvas::Style = figures(13.5, 700);
const VIOLET: crate::canvas::Rgb = [0.749, 0.353, 0.949];
const CLOCK: crate::canvas::Style = figures(16.0, 600);

/// The artist of the song in the clock's place, both together no wider than this.
const SONG_BY: crate::canvas::Style = figures(14.0, 400);
const SONG_MOST: f32 = 200.0;

/// The pointer rests this long on a tab to turn to it; not at once as the island opens.
const TAB_AFTER: Duration = Duration::from_millis(150);
const TAB_AFTER_OPEN: Duration = Duration::from_millis(400);
const CLOSE_AFTER: Duration = Duration::from_millis(300);
/// A page picked by hand is opened on again for this long.
const PICKED_FOR: Duration = Duration::from_secs(300);
/// An alert held under the pointer goes this long after it leaves.
const ALERT_AFTER: Duration = Duration::from_millis(1500);
/// A new song waits this long for its own cover.
const COVER_WAIT: Duration = Duration::from_millis(400);
/// The island goes up out of sight, and comes back.
const UP_TIME: Duration = Duration::from_millis(260);
const DOWN_TIME: Duration = Duration::from_millis(300);
const SLIDE: f32 = 48.0;
const SLIDE_TIME: Duration = Duration::from_millis(260);
/// The music's bars move this often: enough to dance, a third of what a display would ask for.
const BARS_EVERY: Duration = Duration::from_millis(42);
/// With an alarm to come the island looks at the clock this often, so one due as the computer slept is not missed.
const NAP: Duration = Duration::from_secs(30);

/// How the island stands: how tall, how round, its shoulders, and how far below the screen's top.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Look {
    height: f32,
    radius: f32,
    shoulder: f32,
    gap: f32,
}

impl Look {
    const fn new(height: f32, radius: f32, shoulder: f32, gap: f32) -> Self {
        Self {
            height,
            radius,
            shoulder,
            gap,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum View {
    Closed,
    Alert,
    Open,
    /// The assistant.
    Voice,
}

/// The time, by both clocks.
#[derive(Debug, Clone)]
pub struct Now {
    pub steady: Instant,
    pub wall: ZonedDateTime,
}

impl Now {
    pub fn read() -> Self {
        Self {
            steady: Instant::now(),
            wall: ZonedDateTime::now(),
        }
    }

    fn ms(&self) -> i64 {
        self.wall.timestamp().as_millisecond()
    }

    fn moment(&self) -> Moment {
        Moment {
            hour: self.wall.hour() as u32,
            minute: self.wall.minute() as u32,
            second: self.wall.second() as u32,
            weekday: self.wall.weekday().to_sunday_zero_offset() as u32,
            day: self.wall.day() as u32,
            month: self.wall.month() as u32,
        }
    }
}

/// How much of the keyboard the island asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Keyboard {
    /// None: the app in front keeps it.
    None,
    /// Once it is clicked.
    Click,
    /// Now: it was opened from the keyboard.
    Now,
}

/// A key the island knows.
#[derive(Debug, Clone, PartialEq)]
pub enum Key {
    Escape,
    Enter,
    Up,
    Down,
    /// The next page, or the one before.
    Page(bool),
    /// The first page and on.
    Tab(usize),
    Left {
        word: bool,
        extend: bool,
    },
    Right {
        word: bool,
        extend: bool,
    },
    Home {
        extend: bool,
    },
    End {
        extend: bool,
    },
    Backspace {
        word: bool,
    },
    Delete {
        word: bool,
    },
    All,
    Typed(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Button {
    Left,
    Middle,
    Right,
}

/// What the pointer is over, for its shape.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Over {
    Nothing,
    Button,
    Words,
}

/// When the island has to be drawn again.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Next {
    /// With the display's next frame: something moves.
    pub frame: bool,
    pub at: Option<Instant>,
}

/// An alert on show, and when it goes; while it is held it doesn't.
struct Shown {
    alert: Alert,
    until: Option<Instant>,
    /// What is left of it while it is held, or while nobody is there to see it.
    left: Duration,
    /// When it came.
    since: Instant,
    /// What was answered: yes or no, in words, and when.
    answered: Option<alerts::Answered>,
    width: f32,
    height: f32,
    /// The bar of one that has a level.
    moving: Option<Moving>,
}

struct Springs {
    width: Spring,
    height: Spring,
    radius: Spring,
    shoulder: Spring,
    gap: Spring,
    last: Option<Instant>,
}

impl Springs {
    fn new(width: f32, look: Look) -> Self {
        let spring = |value: f32| Spring::new(f64::from(value), gentle(motion::pace()));
        Self {
            width: spring(width),
            height: spring(look.height),
            radius: spring(look.radius),
            shoulder: spring(look.shoulder),
            gap: spring(look.gap),
            last: None,
        }
    }

    fn all(&mut self) -> [&mut Spring; 5] {
        [
            &mut self.width,
            &mut self.height,
            &mut self.radius,
            &mut self.shoulder,
            &mut self.gap,
        ]
    }

    /// On towards `width` and `look`; whether they still move. `still`: there at once.
    fn step(&mut self, width: f32, look: Look, now: Instant, still: bool) -> bool {
        let to = [width, look.height, look.radius, look.shoulder, look.gap];
        let dt = frame_step(
            self.last
                .map(|last| now.saturating_duration_since(last).as_secs_f64()),
        );
        let mut moves = false;
        for (spring, to) in self.all().into_iter().zip(to) {
            spring.set_pace(gentle(motion::pace()));
            if still {
                spring.reset(f64::from(to));
            } else {
                spring.set_target(f64::from(to));
                moves |= !spring.step(dt);
            }
        }
        self.last = moves.then_some(now);
        moves
    }
}

/// What is beside the closed island's clock.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Sign {
    Unseen,
    Phone,
    /// The phone and the call's length.
    PhoneTime,
    CallTime,
    Muted,
    Cover,
    Bars,
    Ring,
    TimeLeft,
    /// The assistant at work.
    Bot,
}

/// What the window is to do for the island.
#[derive(Debug, Clone, PartialEq)]
pub enum Want {
    /// Bring a window of the app that goes by one of these names to the front.
    Raise(Vec<String>),
    Put(Put),
    /// Paste into the window in front, once it has the keyboard again.
    Paste,
    /// Find out what this file looks like.
    Preview(String),
    Save(String),
    Open(String),
    /// Drag this file out, from where the pointer is pressed.
    Drag(String),
    Settings,
    /// Bring this window to the front.
    Show(isize),
    /// The microphone, muted or not.
    Mute(bool),
    /// A window is to do this.
    Make(isize, Move),
    /// Read how the computer is used; afresh, without rates yet.
    Sample(Wanted, bool),
    /// Read the text selected in this window.
    Selected(isize),
    /// Something outside the island, by its number.
    Do(u64, Deed),
}

/// The reading of the computer's use: only while it shows.
#[derive(Debug, Default)]
struct Samples {
    on: bool,
    /// The next is the first.
    anew: bool,
    asked: bool,
    next: Option<Instant>,
}

pub struct Island {
    pub model: Model,
    /// Whether the desktop blurs what is behind the island: without that there is no glass.
    pub blurs: bool,
    caret: Option<Rect>,
    settings: Settings,
    cosmic: CosmicClock,
    ui: Ui,
    art: Option<Art>,
    view: View,
    /// The page going as another comes: which, how far along, and whether the new one comes from the right.
    turning: Option<(Page, Ease, bool)>,
    alert: Option<Shown>,
    waiting: VecDeque<Alert>,
    /// The new song's alert, once its cover is there or it waited long enough for it.
    song: Option<Instant>,
    samples: Samples,
    /// Alarms up to here were said (ms since 1970).
    said_to: i64,
    reminded: HashSet<u64>,
    /// A phase that ended: its alert waits for isled's word of the next one.
    phase: Option<(String, String)>,
    pointer: Option<(f32, f32)>,
    /// It is out of sight; and the pointer that brings it back opens it only once it moves on it.
    tucked: bool,
    peeks: bool,
    claim: Claim,
    /// Keeps whose Do Not Disturb is.
    claims: fn(Claim),
    targets: Vec<Target<Action>>,
    /// When the pointer's rest opens the island, and when its leaving closes it.
    opens: Option<Instant>,
    closes: Option<Instant>,
    /// Opened from the keyboard: it stays until it is closed.
    held: bool,
    focused: bool,
    /// The track being dragged, from and to (px).
    seeking: Option<(f32, f32)>,
    picked: Option<(Page, Instant)>,
    /// Nobody has touched the computer for a while.
    idle: bool,
    /// A fullscreen window is over the island.
    covered: bool,
    /// Whether Do Not Disturb is on, asked as it matters: nothing has to be told as it changes.
    quiet: fn() -> bool,
    /// Turns it on or off.
    disturb: fn(bool),
    /// The notifications that came, the newest last; COSMIC's service has them too.
    kept: Vec<Kept>,
    /// The app in front, by its windows' name.
    app: String,
    timing: Timing,
    looks: HashMap<String, Looks>,
    /// How far fingers went towards the next AI plan.
    swiped: f32,
    /// What the open island's header takes (px).
    header: f32,
    agents: agents::Agents,
    voice: voice::Voice,
    acts: acts::Acts,
    /// How wide and tall the assistant's panel is.
    voice_size: (f32, f32),
    /// The assistant as alerts show it, and since when it moves.
    bot: isle_core::bot::Icon,
    bot_since: Option<Instant>,
    calls: Vec<Call>,
    wants: Vec<Want>,
    clips: History,
    /// The copy asked for is pasted too.
    pastes: bool,
    /// The file on the shelf under a press, and where it was pressed; and whether it is on its way out.
    pressing: Option<(String, (f32, f32))>,
    /// The tab the pointer rests on, and when that turns to it.
    resting: Option<(Page, Instant)>,
    opened: Instant,
    dragging: bool,
    /// The file pressed last, and when: pressed twice it opens.
    clicked: Option<(String, Instant)>,
    previews: HashMap<String, Option<Arc<Pixmap>>>,
    /// Files a phone sent while the alert for them shows.
    received: usize,
    chime: bool,
}

/// The glass's own colour (theme.js), and how thick it is at least and at most: thicker than GNOME's, whose blur holds
/// a light backdrop darker by itself. White words read on the least over a white page.
const SMOKE: [f32; 3] = [0.031, 0.039, 0.051];
const THIN: f32 = 0.6;
const THICK: f32 = 0.9;

/// The island as one display shows it: how far it has grown there, and its picture at that display's scale. What it
/// says is the same on each; only one of them, the island itself, opens.
pub struct Face {
    views: Views<View>,
    springs: Springs,
    pill: bool,
    /// How far it is up in the screen's edge, out of sight: 0 to 1, and in px.
    up: Ease,
    lift: f32,
    /// When it goes there.
    hides: Option<Instant>,
    /// A window reaches up to it.
    pub under: bool,
    /// It is over a fullscreen app, for what there is to say only.
    pub over: bool,
    layer: Option<Pixmap>,
    mask: Option<Mask>,
}

impl Face {
    pub fn new(settings: &Settings, now: &Now) -> Self {
        let pill = settings.island_shape == Shape::Pill;
        let (look, width) = if pill {
            (PILL, PILL_LEAST)
        } else {
            (NOTCH, NOTCH_LEAST)
        };
        Self {
            views: Views::new(View::Closed, now.steady),
            springs: Springs::new(width, look),
            pill,
            up: Ease::at_rest(0.0, now.steady),
            lift: 0.0,
            hides: None,
            under: false,
            over: false,
            layer: None,
            mask: None,
        }
    }

    /// Whether it is out of sight, or on its way there.
    pub fn tucked(&self) -> bool {
        self.up.to > 0.0
    }

    /// Whether it is all the way out of sight.
    pub fn away(&self, now: Instant) -> bool {
        self.tucked() && self.up.done(now)
    }

    /// Out of sight, or back.
    fn tuck(&mut self, up: bool, still: bool, now: Instant) {
        let to = if up { 1.0 } else { 0.0 };
        if self.up.to == to {
            return;
        }
        self.up = if still {
            Ease::at_rest(to, now)
        } else {
            let (length, curve) = if up {
                (UP_TIME, Curve::InQuad)
            } else {
                (DOWN_TIME, Curve::OutCubic)
            };
            self.up
                .towards(to, now, Duration::ZERO, paced(length), curve)
        };
    }

    /// From its own place to where it is, `scale` px each.
    fn place(&self, scale: f32) -> Transform {
        Transform::from_translate(0.0, -self.lift).post_scale(scale, scale)
    }

    /// The light glass catches along its edge, most from the upper left.
    fn shine(&self, layer: &mut Pixmap, scale: f32) {
        let outline = self.outline();
        let Some(path) = path(&outline) else { return };
        let (l, t, r, b) = outline.bounds();
        let point = |x: f64, y: f64| tiny_skia::Point::from_xy(x as f32, y as f32);
        let lit = |at: f32, alpha: f32| {
            let white = tiny_skia::Color::from_rgba(1.0, 1.0, 1.0, alpha);
            GradientStop::new(at, white.unwrap_or(tiny_skia::Color::TRANSPARENT))
        };
        let shader = LinearGradient::new(
            point(l, t),
            point(r, b),
            vec![lit(0.0, 0.42), lit(0.5, 0.12), lit(1.0, 0.26)],
            SpreadMode::Pad,
            Transform::identity(),
        );
        let Some(shader) = shader else { return };
        let paint = Paint {
            shader,
            anti_alias: true,
            ..Paint::default()
        };
        // Half of it lies outside, where nothing shows.
        let stroke = Stroke {
            width: 2.0,
            ..Stroke::default()
        };
        let at = self.place(scale);
        layer.stroke_path(&path, &paint, &stroke, at, None);
        // A notch has no edge at the screen's.
        if !self.pill {
            let row = layer.width() as usize * 4 * scale.ceil() as usize;
            layer.data_mut()[..row].fill(0);
        }
    }

    fn outline(&self) -> Outline {
        let s = &self.springs;
        let (middle, half) = (f64::from(WIDTH) / 2.0, s.width.value / 2.0);
        Outline {
            left: middle - half,
            right: middle + half,
            bottom: s.gap.value + s.height.value,
            radius: s.radius.value,
            shoulder: s.shoulder.value,
            pill: self.pill.then_some((s.gap.value, s.radius.value)),
            split: None,
        }
    }

    /// The parts of the window (`x, y, w, h`) that lie all inside the outline: glass has what is behind them blurred.
    pub fn whole(&self, scale: f32) -> Vec<[i32; 4]> {
        let mut all: Vec<[i32; 4]> = Vec::new();
        let Some(mask) = &self.mask else {
            return all;
        };
        let (wide, tall) = (mask.width() as usize, mask.height() as usize);
        for y in 0..HEIGHT as i32 {
            let row = ((y as f32 + 0.5) * scale) as usize;
            if row >= tall {
                break;
            }
            let row = &mask.data()[row * wide..][..wide];
            let (Some(first), Some(last)) = (
                row.iter().position(|cover| *cover > 250),
                row.iter().rposition(|cover| *cover > 250),
            ) else {
                continue;
            };
            let left = (first as f32 / scale).ceil() as i32;
            let right = ((last + 1) as f32 / scale).floor() as i32;
            match all.last_mut() {
                Some([x, top, w, h]) if (*x, *w) == (left, right - left) && *top + *h == y => {
                    *h += 1
                }
                _ if right > left => all.push([left, y, right - left, 1]),
                _ => {}
            }
        }
        all
    }

    /// The island as the display takes it: black in its outline, or `smoke` that thick, what was drawn on top, nothing
    /// round it. `into` is the window's pixels (`stride` bytes a row); only `part` of it (px) is written.
    pub fn put(&self, into: &mut [u8], stride: usize, part: [u32; 4], smoke: Option<f32>) {
        let (Some(layer), Some(mask)) = (&self.layer, &self.mask) else {
            return;
        };
        let width = layer.width() as usize;
        let [l, t, r, b] = part.map(|v| v as usize);
        let (r, b) = (r.min(width), b.min(layer.height() as usize));
        for y in t..b {
            let row = &mut into[y * stride..][..width * 4];
            let from = &layer.data()[y * width * 4..][..width * 4];
            let cover = &mask.data()[y * width..][..width];
            if let Some(smoke) = smoke {
                let of = |c: f32| (c.clamp(0.0, 1.0) * 255.0).round() as u8;
                for x in l..r {
                    let px = [0, 1, 2, 3].map(|i| f32::from(from[x * 4 + i]) / 255.0);
                    let share = f32::from(cover[x]) / 255.0;
                    let left = (1.0 - px[3]) * smoke;
                    let rgb = [0, 1, 2].map(|i| of((px[i] + SMOKE[i] * left) * share));
                    let whole = of((px[3] + left) * share);
                    row[x * 4..x * 4 + 4].copy_from_slice(&[rgb[2], rgb[1], rgb[0], whole]);
                }
                continue;
            }
            for x in l..r {
                let share = u32::from(cover[x]);
                let of = |c: u8| ((u32::from(c) * share + 127) / 255) as u8;
                let px = &from[x * 4..x * 4 + 4];
                // Little-endian ARGB: blue first.
                row[x * 4..x * 4 + 4].copy_from_slice(&[of(px[2]), of(px[1]), of(px[0]), cover[x]]);
            }
        }
    }
}

impl Island {
    pub fn new(settings: Settings, cosmic: CosmicClock, now: &Now) -> Self {
        motion::set_motion_time(settings.island_motion_ms);
        Self {
            model: Model::default(),
            blurs: false,
            caret: None,
            agents: agents::Agents::default(),
            voice: voice::Voice::new(&settings, now.steady),
            acts: acts::Acts::default(),
            voice_size: (NOTCH_LEAST, NOTCH_ALERT.height),
            bot: agents::bot(&settings),
            bot_since: None,
            settings,
            cosmic,
            ui: Ui::default(),
            art: Some(Art::new()),
            view: View::Closed,
            turning: None,
            alert: None,
            waiting: VecDeque::new(),
            song: None,
            samples: Samples::default(),
            said_to: now.ms(),
            reminded: HashSet::new(),
            phase: None,
            pointer: None,
            tucked: false,
            peeks: false,
            claim: Claim::load(),
            claims: Claim::save,
            targets: Vec::new(),
            opens: None,
            closes: None,
            held: false,
            focused: false,
            seeking: None,
            picked: None,
            idle: false,
            covered: false,
            quiet: || Notices::load().do_not_disturb,
            disturb: |on| {
                if let Err(err) = Notices::set_quiet(on) {
                    log::warn!("Do Not Disturb could not be changed: {err:#}");
                }
            },
            kept: Vec::new(),
            app: String::new(),
            timing: Timing::default(),
            looks: HashMap::new(),
            swiped: 0.0,
            header: 0.0,
            calls: Vec::new(),
            wants: Vec::new(),
            clips: History::default(),
            pastes: false,
            pressing: None,
            resting: None,
            opened: now.steady,
            dragging: false,
            clicked: None,
            previews: HashMap::new(),
            received: 0,
            chime: false,
        }
    }

    /// The settings as they are now.
    pub fn set(&mut self, settings: Settings, cosmic: CosmicClock, now: &Now) {
        if (&settings, cosmic) == (&self.settings, self.cosmic) {
            return;
        }
        motion::set_motion_time(settings.island_motion_ms);
        let before = std::mem::replace(&mut self.settings, settings);
        self.cosmic = cosmic;
        self.bot = agents::bot(&self.settings);
        self.voice_set(&before, now);
        if self.model.service {
            self.greet();
            self.focus_quiet();
            self.switch_agents(&before, now);
        }
    }

    /// What isled does is told by the settings.
    fn greet(&mut self) {
        let (online, netease) = (self.settings.lyrics_online, self.settings.lyrics_netease);
        self.call("Media1", "SetLyricsNetease", Body::Flag(netease));
        self.call("Media1", "SetLyrics", Body::Flag(online));
        let set = &self.settings;
        let plans = serde_json::json!({
            "enabled": set.usage_enabled,
            "claude": set.usage_claude,
            "codex": set.usage_codex,
            "grok": set.usage_grok,
            "agy": set.usage_agy,
            "opencode": set.usage_opencode,
            "qwen": set.usage_qwen,
            "assistant": set.voice_assistant,
            "warn": set.usage_warn,
            "critical": set.usage_critical,
        });
        self.call("Usage1", "SetConfig", Body::Text(plans.to_string()));
        self.watch();
    }

    /// What the pointer is over.
    pub fn over(&self) -> Over {
        let hit = self.pointer.and_then(|at| {
            self.targets
                .iter()
                .rev()
                .find(|target| target.rect.contains(at))
        });
        match hit.map(|target| &target.action) {
            Some(Action::Type(_)) => Over::Words,
            Some(_) => Over::Button,
            None => Over::Nothing,
        }
    }

    pub fn view(&self) -> View {
        self.view
    }

    #[cfg(test)]
    fn page(&self) -> Page {
        self.ui.page
    }

    /// The calls to make to isled.
    pub fn calls(&mut self) -> Vec<Call> {
        std::mem::take(&mut self.calls)
    }

    /// Whether to play the chime now.
    pub fn wants(&mut self) -> Vec<Want> {
        std::mem::take(&mut self.wants)
    }

    pub fn chimes(&mut self) -> bool {
        std::mem::take(&mut self.chime) && self.settings.chimes
    }

    /// Whether it is open with the keyboard in it: the pointer passing elsewhere doesn't take it away.
    pub fn kept(&self) -> bool {
        match self.view {
            View::Open => self.held || self.focused,
            View::Voice => self.voice_types(),
            _ => false,
        }
    }

    pub fn keyboard(&self) -> Keyboard {
        match self.view() {
            View::Open if self.held && !self.focused => Keyboard::Now,
            View::Open => Keyboard::Click,
            View::Voice if !self.voice_types() => Keyboard::None,
            View::Voice if self.focused => Keyboard::Click,
            View::Voice => Keyboard::Now,
            _ => Keyboard::None,
        }
    }

    fn call(&mut self, interface: &'static str, method: &'static str, body: Body) {
        self.calls.push(Call {
            interface,
            method,
            body,
        });
    }

    // What isled says.

    pub fn hear(&mut self, said: Said, now: &Now) {
        match said {
            // The window's own.
            Said::Settings | Said::Report(_) => {}
            Said::Mics(mics) => self.model.call.heard(mics),
            Said::Service(there) => {
                self.model = Model {
                    service: there,
                    call: std::mem::take(&mut self.model.call),
                    ..Model::default()
                };
                if there {
                    self.greet();
                }
                self.agents_anew(now);
                self.voice_anew(now);
            }
            Said::Property(interface, name, json) => {
                let before = (name == "NowPlaying").then(|| self.model.playing.clone());
                let share = self.model.share.clone();
                self.model.take(&interface, &name, &json);
                if let Some(before) = before {
                    self.new_song(&before, now);
                }
                match (interface.as_str(), name.as_str()) {
                    ("Pomodoro1", "State") => {
                        self.phase_over(now);
                        self.focus_quiet();
                    }
                    ("AppUsage1", "GetStats") => self.dress(),
                    ("Clipboard1", "Items") => {
                        self.dress();
                        self.search();
                    }
                    ("Shelf1", "Items") => self.restock(),
                    ("Agents1", "Agents") => self.sync_agents(),
                    ("Share1", "State") => self.shared(&share, now),
                    ("Assistant1", "State") => self.assistant_said(now),
                    ("Assistant1", "History") => self.chat_changed(),
                    _ => {}
                }
            }
            Said::PhaseFinished(finished, next) => {
                self.phase = Some((finished, next));
                self.phase_over(now);
            }
            Said::System(json) => match serde_json::from_str::<SystemEvent>(&json) {
                Ok(event) => {
                    if let Some(kind) = alerts::takes_back(&event) {
                        self.take_back(&kind, now);
                    }
                    if let Some(alert) = alerts::of_system(&event, &self.settings) {
                        self.say(alert, now);
                    }
                }
                Err(err) => log::warn!("isled sent an event Isle can't read: {err}"),
            },
            Said::Level(reading) => {
                if self.settings.replace_osd {
                    self.say(alerts::of_level(reading), now);
                }
            }
            Said::Note(note) => {
                // Read as it comes, where the list is on show; and COSMIC said what the island doesn't, but for Do Not
                // Disturb.
                let reads = self.view() == View::Open && self.ui.page == Page::Notifications;
                let told = !note.says && (note.rank == Rank::Low || !(self.quiet)());
                notes::keep(&mut self.kept, note.clone(), now.ms(), reads || told);
                if note.says && !reads {
                    self.say(alerts::of_note(note, &self.settings), now);
                }
            }
            Said::NoteGone(id) => {
                self.kept.retain(|kept| kept.note.id != id);
                self.note_gone(id, now);
            }
            Said::Limit(plan, limit, percent, resets) => {
                if self.settings.usage_enabled {
                    let when = with_cx(self, now, |_, cx| pages::usage::when(cx, resets));
                    let alert = alerts::of_limit(plan, &limit, percent, &when, &self.settings);
                    self.say(alert, now);
                }
            }
            Said::Agent(event) => self.agent_said(event, now),
            Said::Asking(request) => self.agent_asks(request, now),
            Said::Withdrawn(id) => self.withdrawn(id, now),
            Said::Hooked(ai, on, done) => self.hooked(ai, on, done, now),
            Said::Voice(level) => self.voice_heard(level),
            Said::Unasked(count, why) => self.unasked(count, why, now),
            Said::Sampled(sample) => {
                self.model.board.take(&sample);
                // The second comes soon: a rate needs two.
                if std::mem::take(&mut self.samples.asked) {
                    let gap = if std::mem::take(&mut self.samples.anew) {
                        monitor::FIRST_GAP
                    } else {
                        Duration::from_secs(self.settings.system_interval.clamp(1, 10))
                    };
                    self.samples.next = Some(now.steady + gap);
                }
            }
            Said::Selected(text) => self.selected(&text, now),
            Said::Did(id, outcome) => self.did(id, outcome, now),
            Said::Notice(text, good) => {
                let alert = alerts::of_assistant(text, "Isle Assistant".into(), good);
                self.say(alert, now);
            }
            Said::Switched(ai, plan, picked, used) => {
                let plan = if plan.is_empty() { ai } else { plan };
                let title = format!("{picked} isn\u{2019}t on your {plan}");
                let line = format!("{used} answers instead");
                self.say(alerts::of_assistant(title, line, false), now);
            }
            Said::Copied(copied) => {
                let app = if self.app.is_empty() {
                    String::new()
                } else {
                    apps::known(&self.app).0
                };
                let shelf = Page::Shelf.id();
                let keeps = self.settings.clipboard_history
                    && !self.settings.hidden_pages.iter().any(|page| page == shelf)
                    && !self.settings.clipboard_ignored_apps.contains(&app);
                // A window without a desktop file has no name to keep.
                let app = if app.starts_with("window:") {
                    String::new()
                } else {
                    app
                };
                if keeps {
                    let call = self.clips.take(copied, app, now.steady);
                    self.calls.extend(call);
                }
            }
            Said::Added(id) => self.clips.added(id),
            Said::Text(text) => self.put(Put::Text(text), now),
            Said::Found(words, ids) => {
                if words == self.ui.search.text().trim() {
                    self.ui.found = ids;
                }
            }
            Said::Preview(uri, picture) => {
                if let Some(preview) = self.previews.get_mut(&uri) {
                    *preview = picture;
                }
            }
            Said::Dropped(uris) => {
                self.ui.dropping = false;
                if !uris.is_empty() {
                    self.call("Shelf1", "Add", Body::Files(uris));
                    self.flash(Flash::Added, now);
                }
                if self.pointer.is_none() && !self.held {
                    self.closes = Some(now.steady + ADDED_FOR);
                }
            }
            Said::Received(name) => {
                let shows = |shown: &Shown| matches!(shown.alert.kind, Kind::Received(_));
                if !self.alert.as_ref().is_some_and(shows) {
                    self.received = 0;
                }
                self.received += 1;
                let sees = self.view() == View::Open && self.ui.page == Page::Shelf;
                if sees {
                    self.flash(Flash::Added, now);
                } else {
                    self.ui.tab = Tab::Files;
                    self.say(alerts::of_received(name, self.received), now);
                }
            }
            Said::Saved(done) => self.say(alerts::of_saved(done), now),
            Said::Toggle(name) if name == "assistant" => self.voice_key(now),
            Said::Toggle(name) => match pages::place(&name) {
                Some((page, tab)) => {
                    if let Some(tab) = tab {
                        // Another part of the shelf is another place.
                        if self.view() == View::Open && self.ui.tab != tab {
                            self.close(now);
                        }
                        self.ui.tab = tab;
                    }
                    self.toggle(Some(page), now);
                    if tab == Some(Tab::Clipboard) && self.view() == View::Open {
                        self.act(Action::Type(Field::Search), now);
                        self.ui.chosen = Some(0);
                    }
                }
                None => self.toggle(None, now),
            },
        }
        self.tick(now);
    }

    /// The timed apps' icons, each looked for once.
    fn dress(&mut self) {
        let times = &self.model.apps;
        let timed = times.today.iter().chain(&times.week).chain(&times.month);
        let copied = self.model.clips.iter().map(|clip| &clip.app_id);
        for id in timed.map(|app| &app.id).chain(copied) {
            if !id.is_empty() && !self.looks.contains_key(id) {
                self.looks.insert(id.clone(), apps::looks(id));
            }
        }
    }

    /// The shelf's files changed: what new ones look like is found out.
    fn restock(&mut self) {
        let shelf = &self.model.shelf;
        self.previews
            .retain(|uri, _| shelf.iter().any(|item| item.uri == *uri));
        for item in shelf {
            if !self.previews.contains_key(&item.uri) {
                self.previews.insert(item.uri.clone(), None);
                self.wants.push(Want::Preview(item.uri.clone()));
            }
        }
    }

    /// Sharing began, went on or ended.
    fn shared(&mut self, before: &Share, now: &Now) {
        let share = self.model.share.clone();
        for ask in &before.asking {
            if share.asking.iter().all(|other| other.id != ask.id) {
                self.take_back(&Kind::Phone(ask.id.clone()), now);
            }
        }
        if share.active && (share.session != before.session || !before.active) {
            self.call("Share1", "Code", Body::None);
        }
        if !share.active {
            self.model.code = Code::default();
            if self.ui.tab == Tab::Phone {
                self.ui.tab = Tab::Files;
            }
            if before.active && share.ended.as_deref() == Some("network") {
                self.say(alerts::of_network_gone(), now);
            }
        } else if !before.active && self.view() == View::Open && self.ui.page == Page::Shelf {
            self.ui.tab = Tab::Phone;
        }
        // Where the rows are on show they say it.
        let sees =
            self.view() == View::Open && self.ui.page == Page::Shelf && self.ui.tab == Tab::Phone;
        for ask in &share.asking {
            if !sees && before.asking.iter().all(|other| other.id != ask.id) {
                self.say(alerts::of_phone(ask), now);
            }
        }
    }

    fn flash(&mut self, flash: Flash, now: &Now) {
        self.ui.flash = Some((flash, now.steady));
    }

    // Copying and pasting.

    /// `put` goes on the clipboard, and into the window in front where that was asked for.
    fn put(&mut self, put: Put, now: &Now) {
        self.wants.push(Want::Put(put));
        if std::mem::take(&mut self.pastes) {
            self.close(now);
            self.wants.push(Want::Paste);
        }
    }

    fn clip(&mut self, id: u64, now: &Now) {
        let Some(clip) = self.model.clips.iter().find(|clip| clip.id == id) else {
            return;
        };
        match clip.kind.as_str() {
            "files" => self.put(Put::Files(clip.uris.clone()), now),
            "image" => {
                if let Some(path) = clip.image.clone() {
                    self.put(Put::Image(path.into()), now);
                }
            }
            _ => self.call("Clipboard1", "GetText", Body::Id(id)),
        }
        self.flash(Flash::Clip(id), now);
    }

    /// Text to the reminders; files and pictures onto the shelf.
    fn give(&mut self, id: u64, now: &Now) {
        let Some(clip) = self.model.clips.iter().find(|clip| clip.id == id) else {
            return;
        };
        let uris = match clip.kind.as_str() {
            "files" => clip.uris.clone(),
            "image" => {
                let image = clip.image.iter();
                image.map(|path| files::uri(path.as_ref())).collect()
            }
            _ => {
                let words: String = clip
                    .preview
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ");
                self.call("Todo1", "Add", Body::Text(words));
                return self.pick(Page::Reminders, now);
            }
        };
        self.call("Shelf1", "Add", Body::Files(uris));
        self.ui.tab = Tab::Files;
        self.flash(Flash::Added, now);
    }

    /// A file on the shelf was pressed and let go.
    fn file(&mut self, uri: String, now: &Now) {
        let twice = self.clicked.take().is_some_and(|(before, at)| {
            before == uri && now.steady.saturating_duration_since(at) < TWICE
        });
        if twice {
            self.wants.push(Want::Open(uri));
            return self.close(now);
        }
        // A picture as itself, so that a chat takes it for one.
        let put = match files::path(&uri).filter(|_| files::is_picture(&uri)) {
            Some(path) => Put::Image(path),
            None => Put::Files(vec![uri.clone()]),
        };
        self.put(put, now);
        self.flash(Flash::File(uri.clone()), now);
        self.clicked = Some((uri, now.steady));
    }

    // Files dragged in and out.

    /// Files are dragged over the island, or off it again; whether it takes them.
    pub fn drag(&mut self, over: bool, now: &Now) -> bool {
        if self.dragging {
            return false;
        }
        if over {
            if !Page::shown(&self.settings, &self.model).contains(&Page::Shelf) {
                return false;
            }
            self.ui.tab = Tab::Files;
            self.ui.dropping = true;
            self.closes = None;
            match self.view() {
                View::Open => self.pick(Page::Shelf, now),
                _ => self.open(Some(Page::Shelf), false, now),
            }
        } else if std::mem::take(&mut self.ui.dropping) && self.view() == View::Open && !self.held {
            self.closes = Some(now.steady + CLOSE_AFTER);
        }
        self.model.shelf.len() < pages::shelf::FILES
    }

    /// The file on its way out is where it was to go, or nowhere.
    pub fn dragged(&mut self, now: &Now) {
        self.dragging = false;
        if self.view() == View::Open && !self.held && self.pointer.is_none() {
            self.closes = Some(now.steady + CLOSE_AFTER);
        }
    }

    /// What the file looks like that is being dragged out.
    pub fn preview(&self, uri: &str) -> Option<Arc<Pixmap>> {
        self.previews.get(uri).cloned().flatten()
    }

    /// The other windows as they are now: a call's is among them.
    pub fn windows(&mut self, windows: Vec<Win>, now: &Now) {
        self.model.call.windows(windows, now.ms());
        self.pass_to_window(now);
        self.dress_call();
    }

    /// The window whose picture the Call page shows.
    pub fn watches(&self) -> Option<isize> {
        let sees = self.view() == View::Open && self.ui.page == Page::Call;
        let window = self.model.call.window().filter(|_| sees)?;
        self.settings.call_preview.then_some(window.id)
    }

    /// That window looks like this now; none: nothing can be seen of it.
    pub fn pictured(&mut self, picture: Option<Arc<Pixmap>>) {
        self.model.call.picture = picture;
    }

    fn dress_call(&mut self) {
        let app = self.model.call.app_id();
        if !app.is_empty() && !self.looks.contains_key(app) {
            self.looks.insert(app.to_owned(), apps::looks(app));
        }
    }

    /// A call began or ended?
    fn follow_call(&mut self, now: &Now) {
        match self.model.call.step(now.ms(), self.settings.call_activity) {
            // The island opens on it from now on.
            Some(true) => self.picked = None,
            Some(false) if self.ui.page == Page::Call => {
                let next = Page::shown(&self.settings, &self.model)[0];
                self.turn(next, now);
            }
            _ => {}
        }
        self.dress_call();
    }

    /// The app in front, by its windows' name.
    pub fn front(&mut self, app: Option<&str>, now: &Now) {
        let front = app.map(|id| {
            self.app = id.to_owned();
            apps::known(id)
        });
        self.timing.front(front, now.steady, now.ms());
    }

    /// Nobody has touched the computer for so long that no app is in use, or someone is back. A film keeps it from being
    /// so long.
    pub fn away(&mut self, away: bool, now: &Now) {
        self.timing.away(away, now.steady, now.ms());
    }

    /// Another song took over, not the first one heard of and not one still loading.
    fn new_song(&mut self, before: &crate::model::NowPlaying, now: &Now) {
        let song = &self.model.playing;
        let other = (&before.title, &before.artist) != (&song.title, &song.artist);
        if !self.settings.track_peek || self.view() == View::Open {
            self.song = None;
        } else if other && song.playing() && song.shows() && before.shows() {
            let wait = if song.art_path.is_some() && song.art_path != before.art_path {
                Duration::ZERO
            } else {
                COVER_WAIT
            };
            self.song = Some(now.steady + wait);
        } else if self.song.is_some() && song.art_path != before.art_path {
            self.song = Some(now.steady);
        }
    }

    /// The timer's alert says what comes next, which isled tells in its state: before the signal or right after it.
    fn phase_over(&mut self, now: &Now) {
        let Some((finished, next)) = &self.phase else {
            return;
        };
        let Some(view) = &self.model.timer else {
            return;
        };
        let in_it = serde_json::to_value(view.phase).is_ok_and(|phase| phase == next.as_str());
        if in_it && let Some(alert) = alerts::of_phase(finished, next, view) {
            self.phase = None;
            self.say(alert, now);
        }
    }

    /// Do Not Disturb as the focus session has it.
    fn focus_quiet(&mut self) {
        let Some(view) = &self.model.timer else {
            return;
        };
        let session = focus::session(view).filter(|_| self.settings.focus_dnd);
        if session.is_none() && self.claim == Claim::None {
            return;
        }
        let (does, claim) = self.claim.step(session, (self.quiet)());
        if claim != self.claim {
            self.claim = claim;
            (self.claims)(claim);
        }
        if let Some(on) = does {
            (self.disturb)(on);
            self.ui.quiet = on;
        }
    }

    // Alerts.

    /// Says `alert` now, or after those before it.
    fn say(&mut self, alert: Alert, now: &Now) {
        if alert.disturbs() && (self.quiet)() {
            return;
        }
        if alert.passes() && (self.covered || self.stands_open()) {
            return;
        }
        if let Some(shown) = self
            .alert
            .as_mut()
            .filter(|shown| shown.alert.kind == alert.kind)
        {
            self.chime |= alert.chime;
            agents::pose_bot(&mut self.bot, &alert);
            shown.left = alert.length;
            shown.until = shown.until.map(|_| now.steady + alert.length);
            // The volume turning into the brightness is a new one.
            let same = shown.alert.title == alert.title;
            shown.moving = alert.level.as_ref().map(|reading| {
                Moving::towards(reading, shown.moving.as_ref().filter(|_| same), now.steady)
            });
            shown.alert = alert;
            shown.width = 0.0;
            return;
        }
        self.waiting.retain(|waiting| waiting.kind != alert.kind);
        if alert.instant {
            // What it takes the place of comes again after it, but doesn't sound again.
            if let Some(mut shown) = self.alert.take().map(|shown| shown.alert)
                && !shown.passes()
            {
                shown.chime = false;
                self.waiting.push_front(shown);
            }
            self.waiting.push_front(alert);
        } else {
            self.waiting.push_back(alert);
            self.gather();
        }
        self.next_alert(now);
    }

    /// Many notifications waiting (a long film) come as one.
    fn gather(&mut self) {
        let ids = |alert: &Alert| match &alert.kind {
            Kind::Note(id) if !alert.instant => vec![*id],
            Kind::Notes(ids) => ids.clone(),
            _ => Vec::new(),
        };
        let mut all: Vec<u32> = self.waiting.iter().flat_map(ids).collect();
        let gathered = self
            .waiting
            .iter()
            .any(|alert| matches!(alert.kind, Kind::Notes(_)));
        if all.len() <= alerts::NOTES_WAITING && !gathered {
            return;
        }
        all.sort_unstable();
        all.dedup();
        self.waiting.retain(|alert| ids(alert).is_empty());
        if !all.is_empty() {
            self.waiting
                .push_back(alerts::of_notes(all, &self.settings));
        }
    }

    /// Open, on a page or on the assistant.
    fn stands_open(&self) -> bool {
        matches!(self.view(), View::Open | View::Voice)
    }

    fn next_alert(&mut self, now: &Now) {
        if self.stands_open() || self.alert.is_some() || self.covered {
            return;
        }
        let Some(alert) = self.waiting.pop_front() else {
            return;
        };
        self.chime |= alert.chime;
        agents::pose_bot(&mut self.bot, &alert);
        self.bot_since = None;
        let held = self.pointer.is_some() || (alert.sticky && self.idle);
        self.alert = Some(Shown {
            until: (!held).then(|| now.steady + alert.length),
            left: alert.length,
            since: now.steady,
            answered: None,
            width: 0.0,
            height: alerts::HEIGHT,
            moving: alert
                .level
                .as_ref()
                .map(|reading| Moving::towards(reading, None, now.steady)),
            alert,
        });
        self.view = View::Alert;
    }

    /// Whether the island is out of sight, under a fullscreen window. What would be said waits for it to be back, and
    /// what was on show starts over; a level is stale by then.
    /// Whether that is news.
    pub fn cover(&mut self, covered: bool, now: &Now) -> bool {
        if self.covered == covered {
            return false;
        }
        self.covered = covered;
        if !covered {
            if self.alert.is_some() {
                self.resume_alert(now);
            } else {
                self.next_alert(now);
            }
        } else {
            self.close_voice(now);
            // Nobody sees them here: their terminals ask.
            self.pass(now, |_, _| true);
        }
        if covered && let Some(shown) = &mut self.alert {
            if shown.alert.passes() {
                self.alert_over(now);
            } else {
                shown.until = None;
                shown.left = shown.alert.length;
            }
        }
        true
    }

    /// A notification that needs no showing any more.
    fn note_gone(&mut self, id: u32, now: &Now) {
        self.take_back(&Kind::Note(id), now);
        for alert in &mut self.waiting {
            if let Kind::Notes(ids) = &mut alert.kind {
                ids.retain(|waiting| *waiting != id);
                *alert = alerts::of_notes(std::mem::take(ids), &self.settings);
            }
        }
        self.waiting
            .retain(|alert| !matches!(&alert.kind, Kind::Notes(ids) if ids.is_empty()));
    }

    fn take_back(&mut self, kind: &Kind, now: &Now) {
        self.waiting.retain(|alert| alert.kind != *kind);
        if self
            .alert
            .as_ref()
            .is_some_and(|shown| shown.alert.kind == *kind)
        {
            self.alert_over(now);
        }
    }

    /// The alert on show goes; the next one comes, if any.
    fn alert_over(&mut self, now: &Now) {
        if let Some(shown) = self.alert.take() {
            self.saw(&shown.alert.kind);
            // Put away, a command is not to run.
            if matches!(shown.alert.kind, Kind::Task(_)) && shown.answered.is_none() {
                self.deny_unseen();
            }
            if let Kind::Ask(id) = &shown.alert.kind {
                self.unanswered(id);
            }
            self.calls.extend(shown.alert.seen);
        }
        self.opens = None;
        if self.view() == View::Alert {
            if self.waiting.is_empty() {
                self.view = View::Closed;
            } else {
                self.next_alert(now);
            }
        }
    }

    /// The notification an alert was of has been read.
    fn saw(&mut self, kind: &Kind) {
        for kept in &mut self.kept {
            kept.seen |= match kind {
                Kind::Note(id) => kept.note.id == *id,
                Kind::Notes(ids) => ids.contains(&kept.note.id),
                _ => false,
            };
        }
    }

    fn unseen(&self) -> bool {
        self.kept.iter().any(|kept| !kept.seen)
    }

    // Opening and closing.

    /// From the keyboard: opens on `page`, turns to it, or closes when it is there.
    fn toggle(&mut self, page: Option<Page>, now: &Now) {
        if self.view() == View::Open {
            match page {
                Some(page) if page != self.ui.page => self.turn(page, now),
                _ => self.close(now),
            }
            return;
        }
        self.open(page, true, now);
    }

    fn open(&mut self, page: Option<Page>, held: bool, now: &Now) {
        self.close_voice(now);
        let shown = Page::shown(&self.settings, &self.model);
        let alert = self.alert.take().map(|shown| {
            self.calls.extend(shown.alert.seen.clone());
            let page = shown.alert.page;
            if shown.alert.waits() && shown.answered.is_none() {
                self.waiting.push_front(shown.alert);
            }
            page
        });
        let picked = self
            .picked
            .filter(|(_, at)| now.steady.saturating_duration_since(*at) < PICKED_FOR)
            .map(|(page, _)| page);
        // A page asked for by name opens even without a tab.
        let page = page.unwrap_or_else(|| {
            let unseen = self.unseen().then_some(Page::Notifications);
            let call = Some(Page::Call);
            [alert, picked, call, unseen, Some(Page::Home)]
                .into_iter()
                .flatten()
                .chain(self.model.playing.shows().then_some(Page::Music))
                .find(|page| shown.contains(page))
                .unwrap_or(shown[0])
        });
        self.ui.page = page;
        self.ui.day = None;
        self.ui.month = None;
        self.turning = None;
        self.held = held;
        self.opens = None;
        self.closes = None;
        self.song = None;
        self.view = View::Open;
        self.opened = now.steady;
        self.watch();
        self.arrive(now);
    }

    pub fn close(&mut self, now: &Now) {
        self.close_voice(now);
        if self.view() != View::Open {
            return;
        }
        self.held = false;
        self.focused = false;
        self.closes = None;
        self.opens = None;
        self.resting = None;
        self.seeking = None;
        self.pressing = None;
        self.ui.focus = None;
        self.ui.search.clear();
        self.ui.found.clear();
        self.ui.searching = false;
        self.ui.kind = None;
        self.ui.chosen = None;
        self.ui.dropping = false;
        self.ui.scroll.remove(&Page::Shelf);
        self.view = View::Closed;
        self.watch();
        self.next_alert(now);
    }

    fn turn(&mut self, page: Page, now: &Now) {
        if page == self.ui.page {
            return;
        }
        let order = Page::order(&self.settings);
        let at = |page| order.iter().position(|p| *p == page);
        let forward = at(page) > at(self.ui.page);
        if !self.settings.reduce_motion {
            let ease = Ease::at_rest(0.0, now.steady).towards(
                1.0,
                now.steady,
                Duration::ZERO,
                paced(SLIDE_TIME),
                Curve::OutCubic,
            );
            self.turning = Some((self.ui.page, ease, forward));
        }
        self.ui.page = page;
        self.ui.focus = None;
        self.watch();
        self.arrive(now);
    }

    /// What the page on show needs fresh.
    fn arrive(&mut self, now: &Now) {
        self.ui.quiet = (self.quiet)();
        match self.ui.page {
            Page::Notifications => {
                let unread = |alert: &Alert| matches!(alert.kind, Kind::Note(_) | Kind::Notes(_));
                self.waiting.retain(|alert| !unread(alert));
                self.kept.iter_mut().for_each(|kept| kept.seen = true);
            }
            Page::Apps | Page::Home if self.settings.app_usage => {
                self.report(true, now);
                self.call("AppUsage1", "GetStats", Body::None);
            }
            Page::Usage => self.call("Usage1", "Refresh", Body::None),
            Page::Shelf => self.call("Shelf1", "Refresh", Body::None),
            _ => {}
        }
    }

    /// isled gets the apps' times: once a minute, or `all` there is now. Whether it got any.
    fn report(&mut self, all: bool, now: &Now) -> bool {
        let times = self.timing.report(all, now.steady, now.ms());
        let some = !times.is_empty();
        if some {
            self.call("AppUsage1", "Report", Body::Times(times));
        }
        some
    }

    fn pick(&mut self, page: Page, now: &Now) {
        self.picked = Some((page, now.steady));
        self.turn(page, now);
    }

    /// isled looks at the player every second only while the song's position is on show.
    fn watch(&mut self) {
        let on = self.view() == View::Open && self.ui.page == Page::Music;
        self.call("Media1", "SetWatching", Body::Flag(on));
    }

    // Input.

    /// The pointer moved in the window, or left it.
    pub fn point(&mut self, at: Option<(f32, f32)>, now: &Now) {
        let came = at.is_some() && self.pointer.is_none();
        let left = at.is_none() && self.pointer.is_some();
        self.pointer = at;
        if came {
            self.closes = None;
            self.peeks = self.tucked;
        }
        // Brought back from out of sight, it opens once the pointer moves on it.
        let stirs = self.peeks && !self.tucked && at.is_some();
        if stirs || left {
            self.peeks = false;
        }
        let rests = (came && !self.peeks) || stirs;
        if rests && !self.stands_open() && self.settings.open_on == OpenOn::Hover {
            let held = self.alert.as_ref().is_some_and(|s| s.alert.holds());
            if !held {
                self.opens = Some(now.steady + Duration::from_millis(self.settings.hover_delay));
            }
        }
        if came
            && let Some(shown) = &mut self.alert
            && let Some(until) = shown.until.take()
        {
            shown.left = until.saturating_duration_since(now.steady);
        }
        if left {
            self.opens = None;
            if self.view() == View::Voice {
                self.voice_left(now);
            }
            if self.view() == View::Open && !self.held && self.seeking.is_none() {
                self.closes = Some(now.steady + CLOSE_AFTER);
            }
            self.resume_alert(now);
        }
        self.rest_on_tab(now);
        if let (Some((uri, from)), Some(at)) = (&self.pressing, at)
            && (at.0 - from.0).hypot(at.1 - from.1) > PULL
        {
            self.wants.push(Want::Drag(uri.clone()));
            self.pressing = None;
            self.dragging = true;
        }
        if let (Some(track), Some((x, _))) = (self.seeking, at) {
            self.seek(track, x);
        }
    }

    /// The pointer resting on a tab turns to its page.
    fn rest_on_tab(&mut self, now: &Now) {
        let on = self.settings.hover_tabs && self.view() == View::Open && !self.dragging;
        let at = self.pointer.filter(|_| on);
        let page = at.and_then(|at| {
            let hit = (self.targets.iter().rev()).find(|target| target.rect.contains(at))?;
            match hit.action {
                Action::Show(page) if at.1 < HEADER && page != self.ui.page => Some(page),
                _ => None,
            }
        });
        if self.resting.map(|(page, _)| page) != page {
            // Not on its way in, past the tabs.
            let soon = (now.steady + TAB_AFTER).max(self.opened + paced(TAB_AFTER_OPEN));
            self.resting = page.map(|page| (page, soon));
        }
    }

    /// Nothing holds the alert any more: its time goes on.
    fn resume_alert(&mut self, now: &Now) {
        let (idle, pointed) = (self.idle, self.pointer.is_some());
        let covered = self.covered;
        if let Some(shown) = &mut self.alert
            && shown.until.is_none()
            && !pointed
            && !(shown.alert.sticky && idle)
            && !covered
        {
            let left = if shown.alert.sticky {
                shown.left
            } else {
                ALERT_AFTER
            };
            shown.until = Some(now.steady + left);
        }
    }

    /// The song goes to where the track was pressed; until isled says so, the island shows it there itself.
    fn seek(&mut self, (from, to): (f32, f32), x: f32) {
        let share = ((x - from) / (to - from).max(1.0)).clamp(0.0, 1.0);
        let song = &mut self.model.playing;
        song.position_us = (song.length_us as f64 * f64::from(share)) as i64;
        song.sampled_at_ms = ZonedDateTime::now().timestamp().as_millisecond();
    }

    pub fn press(&mut self, button: Button, now: &Now) {
        match (button, self.view()) {
            (Button::Middle, _) => self.call("Media1", "PlayPause", Body::None),
            (Button::Right, View::Alert) => self.alert_over(now),
            (Button::Right, _) if self.model.call.window().is_some() => {
                self.act(Action::OpenCall, now);
            }
            (Button::Right, _) => {
                if self.model.playing.available {
                    self.call("Media1", "Raise", Body::None);
                }
            }
            (Button::Left, view) => {
                let hit = self.pointer.and_then(|at| {
                    self.targets
                        .iter()
                        .rev()
                        .find(|target| target.rect.contains(at))
                        .map(|target| target.action.clone())
                });
                match (hit, view) {
                    (Some(action), _) => self.act(action, now),
                    (None, View::Open) => self.ui.focus = None,
                    // Read on, it stays.
                    (None, View::Voice) => self.voice_stays(),
                    (None, View::Closed) if self.voice_works() => self.reopen_voice(false, now),
                    (None, _) => match self.alert.as_ref().map(|shown| &shown.alert.kind) {
                        Some(Kind::Note(id)) => {
                            let id = *id;
                            self.alert_over(now);
                            self.act(Action::OpenNote(id), now);
                        }
                        // It is answered, not opened.
                        Some(Kind::Ask(_) | Kind::Task(_)) => {}
                        Some(Kind::Reply) => self.reopen_voice(false, now),
                        _ => self.open(None, false, now),
                    },
                }
            }
        }
        self.tick(now);
    }

    pub fn release(&mut self, now: &Now) {
        if let Some((uri, _)) = self.pressing.take() {
            self.file(uri, now);
        }
        if self.seeking.take().is_some() {
            let to = self.model.playing.position_us;
            self.call("Media1", "SetPosition", Body::Number(to));
            if self.pointer.is_none() && !self.held {
                self.closes = Some(now.steady + CLOSE_AFTER);
            }
        }
    }

    /// The wheel or two fingers, `by` px down.
    pub fn scroll(&mut self, by: f32, notch: bool, now: &Now) {
        if self.view() == View::Voice {
            return self.voice_scrolls(by);
        }
        if self.view() != View::Open {
            return;
        }
        let top = self.look(self.view).gap + HEADER;
        if self.pointer.is_some_and(|(_, y)| y < top) {
            // One page a click of the wheel; fingers would run through them all.
            if notch {
                self.step_page(by > 0.0, false, now);
            }
            return;
        }
        let page = self.ui.page;
        if page == Page::Usage {
            self.swiped = if notch {
                by.signum() * SWIPE
            } else {
                self.swiped + by
            };
            if self.swiped.abs() >= SWIPE {
                let last = pages::usage::plans(&self.model.usage.providers, &self.settings).len();
                let at = if self.swiped > 0.0 {
                    self.ui.plan + 1
                } else {
                    self.ui.plan.saturating_sub(1)
                };
                self.ui.plan = at.min(last.saturating_sub(1));
                self.swiped = 0.0;
            }
            return;
        }
        if let Some((at, most)) = self.ui.scroll.get_mut(&page) {
            *at = (*at + by).clamp(0.0, *most);
        }
    }

    fn step_page(&mut self, forward: bool, round: bool, now: &Now) {
        let shown = Page::shown(&self.settings, &self.model);
        let at = shown
            .iter()
            .position(|page| *page == self.ui.page)
            .unwrap_or(0);
        let to = match (forward, round) {
            (true, true) => (at + 1) % shown.len(),
            (false, true) => (at + shown.len() - 1) % shown.len(),
            (true, false) => (at + 1).min(shown.len() - 1),
            (false, false) => at.saturating_sub(1),
        };
        self.pick(shown[to], now);
    }

    fn act(&mut self, action: Action, now: &Now) {
        match action {
            Action::Show(page) => self.pick(page, now),
            // In a window of their own: the island gets out of its way.
            Action::Settings => {
                self.close(now);
                self.alert_over(now);
                self.wants.push(Want::Settings);
            }
            Action::OpenCall => {
                let window = self.model.call.window().map(|window| window.id);
                self.wants.extend(window.map(Want::Show));
                self.close(now);
            }
            Action::Mute(on) => {
                self.model.call.mute(on);
                self.wants.push(Want::Mute(on));
            }
            Action::Call(call) => {
                self.calls.push(call);
                // An alert's button answers it.
                if self.view() == View::Alert {
                    self.alert_over(now);
                }
            }
            Action::Seek(from, to) => {
                self.seeking = Some((from, to));
                if let Some((x, _)) = self.pointer {
                    self.seek((from, to), x);
                }
            }
            Action::Lyrics => self.ui.lyrics = !self.ui.lyrics,
            Action::Tick(id, done) => {
                if done {
                    self.ui.ticked.insert(id, now.steady);
                } else {
                    self.ui.ticked.remove(&id);
                }
                self.call("Todo1", "SetDone", Body::IdFlag(id, done));
            }
            Action::Type(field) => {
                self.ui.focus = Some(field);
                self.ui.field(field).end(false);
                self.ui.searching |= field == Field::Search;
            }
            Action::Enter(field) => self.enter(field, now),
            Action::Day(day) => {
                self.ui.day = Some(day);
                self.ui.month = None;
            }
            Action::Month(by) => {
                let today = now.wall.date();
                let month = self.ui.month.unwrap_or(self.ui.selected(today));
                self.ui.month = Some(calendar::turned(month, by));
            }
            Action::Today => {
                self.ui.day = None;
                self.ui.month = None;
            }
            Action::OpenNote(id) => {
                let kept = self.kept.iter().find(|kept| kept.note.id == id);
                self.wants
                    .extend(kept.map(|kept| Want::Raise(kept.note.apps.clone())));
                self.dismiss(id);
                self.close(now);
            }
            Action::Dismiss(id) => self.dismiss(id),
            Action::Answer(answer) => self.answer(answer, now),
            Action::Window(id) => {
                self.wants.push(Want::Show(id));
                self.alert_over(now);
            }
            Action::Done => self.alert_over(now),
            Action::DismissAll => {
                let ids: Vec<u32> = self.kept.iter().map(|kept| kept.note.id).collect();
                ids.into_iter().for_each(|id| self.dismiss(id));
            }
            Action::Quiet(on) => {
                (self.disturb)(on);
                self.ui.quiet = on;
            }
            Action::Period(period) => {
                self.ui.period = period;
                self.ui.scroll.remove(&Page::Apps);
            }
            Action::Plan(index) => self.ui.plan = index,
            Action::Tab(tab) => {
                self.ui.tab = tab;
                self.ui.focus = None;
                self.arrive(now);
            }
            Action::Kind(kind) => {
                self.ui.kind = kind;
                self.ui.scroll.remove(&Page::Shelf);
            }
            Action::Clip(id) => {
                self.pastes = false;
                self.clip(id, now);
            }
            Action::ClipGive(id) => self.give(id, now),
            Action::ClearClips => {
                if self.ui.flash(&Flash::Sure) {
                    self.ui.flash = None;
                    self.call("Clipboard1", "Clear", Body::None);
                } else {
                    self.flash(Flash::Sure, now);
                }
            }
            Action::File(uri) => {
                self.pressing = self.pointer.map(|at| (uri, at));
            }
            Action::SaveFile(uri) => self.wants.push(Want::Save(uri)),
            Action::OpenFile(uri) => {
                self.wants.push(Want::Open(uri));
                if self.view() == View::Alert {
                    self.alert_over(now);
                }
            }
            Action::Talk(press) => self.talked(press, now),
            Action::CopyLink => {
                let fix = self.model.share.firewall.clone();
                let words = fix.unwrap_or_else(|| self.model.code.url.clone());
                self.wants.push(Want::Put(Put::Text(words)));
                self.flash(Flash::Link, now);
            }
        }
    }

    /// A notification goes, from COSMIC's list too.
    fn dismiss(&mut self, id: u32) {
        self.kept.retain(|kept| kept.note.id != id);
        self.call(notes::SERVICE, "CloseNotification", Body::Note(id));
    }

    /// isled looks for the words in the copies' whole text.
    fn search(&mut self) {
        let words = self.ui.search.text().trim().to_owned();
        if words.is_empty() {
            self.ui.found.clear();
        } else {
            self.call("Clipboard1", "Search", Body::Text(words));
        }
    }

    /// The card chosen is `by` further on.
    fn choose(&mut self, by: isize, now: &Now) {
        let last = with_cx(self, now, |_, cx| pages::shelf::clips(cx).len());
        let last = last.saturating_sub(1);
        let at = match self.ui.chosen {
            Some(at) => at.min(last).saturating_add_signed(by).min(last),
            None => 0,
        };
        self.ui.chosen = Some(at);
        self.ui.follow = true;
    }

    /// The chosen copy goes into the window in front.
    fn paste(&mut self, now: &Now) {
        let at = self.ui.chosen.unwrap_or(0);
        let id = with_cx(self, now, |_, cx| {
            let all = pages::shelf::clips(cx);
            all.get(at.min(all.len().saturating_sub(1)))
                .map(|clip| clip.id)
        });
        if let Some(id) = id {
            self.pastes = true;
            self.clip(id, now);
        }
    }

    /// What was typed is kept.
    fn enter(&mut self, field: Field, now: &Now) {
        let text = self.ui.field(field).text().trim().to_owned();
        if text.is_empty() {
            return;
        }
        match field {
            Field::Task => self.call("Todo1", "Add", Body::Text(text)),
            Field::Event => {
                let day = self.ui.selected(now.wall.date()).to_string();
                self.call("Calendar1", "Add", Body::Texts(day, text));
            }
            Field::Search | Field::Ask => return,
        }
        self.ui.field(field).clear();
        // The new one is at the end.
        if field == Field::Task {
            self.ui.scroll.insert(Page::Reminders, (f32::MAX, f32::MAX));
        }
    }

    /// The keyboard came to the island, or left it.
    pub fn focus(&mut self, on: bool, now: &Now) {
        self.focused = on;
        if !on {
            if self.view() == View::Voice {
                // Given back as it answered, it stays to be read; taken, it goes.
                if self.voice_types() {
                    self.close_voice(now);
                }
                return;
            }
            self.ui.focus = None;
            if self.held {
                self.close(now);
            } else if self.view() == View::Open && self.pointer.is_none() {
                self.closes = Some(now.steady + CLOSE_AFTER);
            }
        }
    }

    pub fn key(&mut self, key: Key, now: &Now) {
        if self.view() == View::Voice {
            self.voice_typed(key, now);
            return self.tick(now);
        }
        if self.view() != View::Open {
            return;
        }
        match (&key, self.ui.focus) {
            (Key::Page(forward), _) => return self.step_page(*forward, true, now),
            (Key::Tab(index), _) => {
                if let Some(page) = Page::shown(&self.settings, &self.model).get(*index) {
                    self.pick(*page, now);
                }
                return;
            }
            (_, focus)
                if self.ui.page == Page::Shelf
                    && self.ui.tab == Tab::Clipboard
                    && focus.is_none_or(|field| field == Field::Search)
                    && matches!(
                        key,
                        Key::Left { .. } | Key::Right { .. } | Key::Up | Key::Down | Key::Enter
                    ) =>
            {
                return match key {
                    Key::Enter => self.paste(now),
                    Key::Left { .. } | Key::Up => self.choose(-1, now),
                    _ => self.choose(1, now),
                };
            }
            (Key::Escape, Some(Field::Search)) if self.held => return self.close(now),
            (Key::Escape, Some(_)) => {
                self.ui.focus = None;
                return;
            }
            (Key::Escape, None) => return self.close(now),
            _ => {}
        }
        let Some(field) = self.ui.focus else {
            self.page_key(key, now);
            return;
        };
        if key == Key::Enter {
            return self.enter(field, now);
        }
        edited(self.ui.field(field), key);
        if field == Field::Search {
            self.ui.scroll.remove(&Page::Shelf);
            self.ui.chosen = self.ui.chosen.and(Some(0));
            self.search();
        }
    }

    /// A key while nothing is typed: Space plays or starts, a letter begins a new line where the page has a field.
    fn page_key(&mut self, key: Key, now: &Now) {
        let field = match self.ui.page {
            Page::Reminders => Some(Field::Task),
            Page::Calendar => Some(Field::Event),
            Page::Shelf if self.ui.tab == Tab::Clipboard => Some(Field::Search),
            _ => None,
        };
        match (key, field) {
            (Key::Typed(text), None) if text == " " => {
                let idle = timer::idle_view(&self.model.timer_config);
                let action = match self.ui.page {
                    Page::Timer => {
                        pages::timer::main_action(self.model.timer.as_ref().unwrap_or(&idle)).1
                    }
                    _ => pages::call("Media1", "PlayPause", Body::None),
                };
                self.act(action, now);
            }
            (Key::Left { .. }, _) => self.step_page(false, false, now),
            (Key::Right { .. }, _) => self.step_page(true, false, now),
            (Key::Typed(text), Some(field)) if !text.trim().is_empty() => {
                self.ui.focus = Some(field);
                self.ui.field(field).insert(&text);
                if field == Field::Search {
                    self.ui.searching = true;
                    self.search();
                }
            }
            _ => {}
        }
    }

    /// Nobody touched the computer for a while, or someone is back.
    pub fn rest(&mut self, idle: bool, now: &Now) {
        self.idle = idle;
        if idle {
            if let Some(shown) = self.alert.as_mut().filter(|shown| shown.alert.sticky)
                && let Some(until) = shown.until.take()
            {
                shown.left = until.saturating_duration_since(now.steady);
            }
        } else {
            self.resume_alert(now);
        }
    }

    // Time.

    /// Does what is due by `now`.
    pub fn tick(&mut self, now: &Now) {
        let due = |at: Option<Instant>| at.is_some_and(|at| at <= now.steady);
        self.follow_call(now);
        self.tick_agents(now);
        self.tick_voice(now);
        if due(self.opens) {
            if self.voice_works() && self.view() == View::Closed {
                self.reopen_voice(true, now);
            } else {
                self.open(None, false, now);
            }
        }
        if let Some((page, _)) = self.resting.filter(|(_, at)| due(Some(*at))) {
            self.resting = None;
            self.pick(page, now);
        }
        if due(self.closes) {
            self.closes = None;
            // Not while something is being written.
            let writes = self.focused && self.ui.focus.is_some();
            if !writes && self.pointer.is_none() && !self.dragging && !self.ui.dropping {
                self.close(now);
            }
        }
        if due(self.alert.as_ref().and_then(|shown| shown.until)) {
            self.alert_over(now);
        }
        if due(self.song) {
            self.song = None;
            let alert = alerts::of_song(&self.model.playing);
            self.say(alert, now);
        }
        self.ui
            .ticked
            .retain(|_, at| now.steady.saturating_duration_since(*at) < reminders::LINGER);
        if self
            .ui
            .flash
            .as_ref()
            .is_some_and(|(flash, at)| *at + lasts(flash) <= now.steady)
        {
            self.ui.flash = None;
        }
        self.remind(now);
        self.sample(now);
        let times = self.settings.app_usage && self.model.service;
        self.timing.set(times, now.steady, now.ms());
        // With the clock's tick, which comes each minute anyway.
        if times
            && self.report(false, now)
            && self.view() == View::Open
            && self.ui.page == Page::Apps
        {
            self.call("AppUsage1", "GetStats", Body::None);
        }
    }

    /// Asks how the computer is used, while its page or its card on Home shows.
    fn sample(&mut self, now: &Now) {
        let wanted = Wanted::of(&self.settings);
        let page = self.ui.page;
        let shows = self.view() == View::Open
            && wanted.any()
            // Asked for by name it opens without its tab too.
            && (page == Page::System
                || page == Page::Home
                    && self.settings.system_enabled
                    && home::cards(&self.settings, &self.model).contains(&Page::System));
        if !shows {
            self.samples = Samples::default();
        } else if !self.samples.on {
            self.model.board.back(now.steady);
            self.samples = Samples {
                on: true,
                anew: true,
                asked: false,
                next: Some(now.steady + monitor::SETTLES),
            };
        } else if self.samples.next.is_some_and(|at| at <= now.steady) {
            self.samples.next = None;
            self.samples.asked = true;
            self.wants.push(Want::Sample(wanted, self.samples.anew));
        }
    }

    fn remind(&mut self, now: &Now) {
        let ms = now.ms();
        let due: Vec<Alert> = self
            .model
            .reminders
            .iter()
            .filter(|reminder| reminder.due_ms <= ms && !self.reminded.contains(&reminder.id))
            .map(alerts::of_reminder)
            .collect();
        for alert in due {
            if let Kind::Reminder(id) = alert.kind {
                self.reminded.insert(id);
            }
            self.say(alert, now);
        }
        // The clock was set back: what is to come again is said again.
        self.said_to = self.said_to.min(ms);
        if self.settings.event_alerts {
            let tz = now.wall.time_zone();
            let minutes = self.settings.event_alert_minutes;
            let events = std::mem::take(&mut self.model.events);
            let due: Vec<Alert> = alerts::alarms(&events, self.said_to, minutes, tz)
                .iter()
                .take_while(|alarm| alarm.at_ms <= ms)
                .filter(|alarm| !alarm.stale(ms))
                .map(|alarm| {
                    let hours = with_cx(self, now, |_, cx| calendar::hours(cx, alarm.event));
                    alarm.alert(hours)
                })
                .collect();
            self.model.events = events;
            for alert in due {
                self.say(alert, now);
            }
        }
        self.said_to = ms;
    }

    /// When something is next due or changes by itself; unseen (a fullscreen app is over it), only what is due.
    fn wakes(&self, view: View, now: &Now, frame: bool, seen: bool) -> Next {
        let mut at: Option<Instant> = None;
        let mut by = |when: Instant| at = Some(at.map_or(when, |at| at.min(when)));
        let in_ms = |ms: i64| now.steady + Duration::from_millis(ms.max(1) as u64);
        let resting = self.resting.map(|(_, at)| at);
        let agents = self.agents_due();
        let voice = self.voice_due();
        let moves = self.voice_moves(view, now).filter(|_| seen);
        for when in [
            self.opens,
            self.closes,
            self.song,
            self.samples.next,
            resting,
            agents,
            voice,
            moves,
        ]
        .into_iter()
        .flatten()
        {
            by(when);
        }
        if let Some(until) = self.alert.as_ref().and_then(|shown| shown.until) {
            by(until);
        }
        if let Some((flash, at)) = &self.ui.flash {
            by(*at + lasts(flash));
        }
        for ticked in self.ui.ticked.values() {
            by(*ticked + reminders::LINGER);
        }
        let second = now.wall.second() as u32;
        let ms = now.wall.millisecond() as u32;
        by(in_ms(i64::from(clock::next_tick_ms(
            self.settings.hours(self.cosmic).seconds,
            second,
            ms,
        ))));

        // The call's: on the closed island, on its page, and on the others beside the date.
        if let Some(due) = self.model.call.deadline() {
            by(in_ms(due - now.ms()));
        }
        if self.model.call.on() && view != View::Alert && seen {
            by(in_ms(1000 - self.model.call.lasts(now.ms()) % 1000 + 5));
        }

        // The timer's seconds, wherever it shows.
        let page = |page: Page| view == View::Open && self.ui.page == page;
        let timer_shows = view == View::Closed || page(Page::Timer) || page(Page::Home);
        if let Some(view) = self.model.timer.as_ref().filter(|view| view.running)
            && timer_shows
            && seen
        {
            let left = timer::remaining(view, now.ms());
            by(in_ms(left % 1000 + 5));
        }
        let song = &self.model.playing;
        if song.playing() && seen {
            if view == View::Closed && !self.idle && !self.settings.reduce_motion {
                by(now.steady + BARS_EVERY);
            }
            if page(Page::Music) {
                by(in_ms(250));
                if self.ui.lyrics {
                    let ms = song.position_at(now.ms()) / 1000;
                    if let Some(next) = self.model.lyrics.until_next(ms) {
                        by(in_ms((next as f64 / song.rate.max(0.1)) as i64));
                    }
                }
            }
        }
        // Alarms: naps, as the steady clock stands still while the computer sleeps.
        let tz = now.wall.time_zone();
        let minutes = self.settings.event_alert_minutes;
        let alarm = alerts::alarms(&self.model.events, now.ms(), minutes, tz)
            .first()
            .map(|alarm| alarm.at_ms)
            .filter(|_| self.settings.event_alerts);
        let reminder = self
            .model
            .reminders
            .iter()
            .filter(|reminder| !self.reminded.contains(&reminder.id))
            .map(|reminder| reminder.due_ms)
            .min();
        if let Some(due) = alarm.into_iter().chain(reminder).min() {
            by(in_ms(due - now.ms()).min(now.steady + NAP));
        }
        Next { frame, at }
    }

    /// When something is next due while nothing can be drawn.
    pub fn due(&self, now: &Now) -> Option<Instant> {
        self.wakes(self.view, now, false, false).at
    }

    /// Whether the sung line is still sliding to its place.
    fn lyrics_slide(&self, now: &Now) -> bool {
        let song = &self.model.playing;
        if self.view() != View::Open
            || self.ui.page != Page::Music
            || !self.ui.lyrics
            || !song.playing()
        {
            return false;
        }
        let ms = song.position_at(now.ms()) / 1000;
        self.model
            .lyrics
            .line_at(ms)
            .is_some_and(|line| ms - self.model.lyrics.lines[line].time_ms < 450)
    }

    // Drawing.

    /// Where the field typed in has its caret, in the window.
    pub fn caret(&self) -> Option<Rect> {
        self.caret.filter(|_| self.focused)
    }

    /// An input method is composing `words`, not written yet.
    pub fn composes(&mut self, words: String) {
        self.ui.composes = words;
    }

    /// How thick the glass's smoke is; none: the island is black.
    pub fn smoke(&self) -> Option<f32> {
        let glass = self.settings.island_theme == Theme::Glass && self.blurs;
        let tint = self.settings.glass_tint.min(100) as f32 / 100.0;
        glass.then_some(THIN + (THICK - THIN) * tint)
    }

    fn look(&self, view: View) -> Look {
        let notch = self.settings.island_shape == Shape::Notch;
        match (view, notch) {
            (View::Closed, true) => NOTCH,
            (View::Closed, false) => PILL,
            (View::Alert, notch) => {
                let mut look = if notch { NOTCH_ALERT } else { PILL_ALERT };
                if let Some(shown) = &self.alert {
                    look.height = shown.height;
                }
                look
            }
            (View::Voice, notch) => {
                let mut look = if notch { NOTCH_OPEN } else { PILL_OPEN };
                look.height = self.voice_size.1;
                look
            }
            (View::Open, notch) => {
                let mut look = if notch { NOTCH_OPEN } else { PILL_OPEN };
                look.height += self.taller(self.ui.page);
                look
            }
        }
    }

    /// How much taller than the others `page` is.
    fn taller(&self, page: Page) -> f32 {
        match page {
            Page::Home if home::rows(&home::cards(&self.settings, &self.model)).len() > 1 => {
                home::SECOND
            }
            Page::Notifications => pages::notifications::taller(&self.kept, PAGE),
            _ => 0.0,
        }
    }

    /// Draws the island as `face` shows it, at `scale`; what of the window it takes (px), and when to draw it next.
    /// `itself`: not a copy on another display, which stays closed while the island is open.
    pub fn draw(&mut self, face: &mut Face, itself: bool, scale: f32, now: &Now) -> (Rect, Next) {
        let view = match self.view {
            View::Open | View::Voice if !itself => View::Closed,
            view => view,
        };
        let still = self.settings.reduce_motion;
        if still {
            face.views.put(view, now.steady);
        } else {
            face.views.show(view, view != View::Closed, now.steady);
        }
        face.pill = self.settings.island_shape == Shape::Pill;
        self.hide(face, view, itself, now);

        let (w, h) = (
            (WIDTH * scale).round() as u32,
            (HEIGHT * scale).round() as u32,
        );
        if face
            .layer
            .as_ref()
            .is_none_or(|l| (l.width(), l.height()) != (w, h))
        {
            face.layer = Pixmap::new(w, h);
            face.mask = Mask::new(w, h);
        }
        let (Some(mut layer), Some(mut mask)) = (face.layer.take(), face.mask.take()) else {
            return (Rect::default(), self.wakes(view, now, false, true));
        };
        face.views.prune(now.steady);
        self.turning = self
            .turning
            .take()
            .filter(|(_, ease, _)| !ease.done(now.steady));

        layer.fill(tiny_skia::Color::TRANSPARENT);
        let glass = self.smoke().is_some();
        if glass {
            face.shine(&mut layer, scale);
        }
        let mut targets = Vec::new();
        let mut art = self.art.take().unwrap_or_else(Art::new);
        let mut canvas = Canvas {
            layer: &mut layer,
            art: &mut art,
            scale,
            pointer: self.pointer.filter(|_| itself),
            targets: &mut targets,
            shift: (0.0, 0.0),
            alpha: 1.0,
            clip: None,
            glass,
            caret: None,
        };

        // It may only be known as tall as it is once it is laid out.
        let width = self.width(&mut canvas, view, now);
        let look = self.look(view);
        self.move_bot(now);
        let moves = face.springs.step(width, look, now.steady, still);

        let whole = face.springs.gap.value + face.springs.height.value;
        face.lift = (face.up.value(now.steady) * whole).ceil() as f32;

        if view == View::Voice || self.voice_works() {
            self.move_voice(now);
        }

        let mut views = Vec::new();
        face.views.each_into(now.steady, &mut views);
        for (view, alpha, y, _) in views {
            canvas.alpha = alpha as f32;
            canvas.shift = (0.0, y as f32 + face.springs.gap.value as f32 - face.lift);
            if canvas.alpha > 0.0 {
                if view == View::Voice {
                    let light = &self.voice.talk.light;
                    light.draw(
                        canvas.layer,
                        &face.outline(),
                        scale,
                        canvas.alpha,
                        still,
                        glass,
                    );
                }
                self.draw_view(&mut canvas, view, now);
            }
        }
        let caret = canvas.caret;
        self.art = Some(art);
        if itself {
            self.caret = caret;
            self.targets = targets;
        }

        let outline = face.outline();
        let (l, t, r, b) = outline.bounds();
        let mut bounds = Rect::new(l as f32, t as f32, (r - l) as f32, (b - t) as f32);
        bounds.y -= face.lift;
        mask.clear();
        if let Some(path) = path(&outline) {
            let at = face.place(scale);
            mask.fill_path(&path, FillRule::Winding, true, at);
        }
        face.layer = Some(layer);
        face.mask = Some(mask);
        let frame = moves
            || !face.up.done(now.steady)
            || face.views.end() > now.steady
            || (view == View::Alert && self.bot_since.is_some())
            || (itself && (self.turning.is_some() || self.lyrics_slide(now)))
            || self
                .alert
                .as_ref()
                .and_then(|shown| shown.moving.as_ref())
                .is_some_and(|moving| !moving.done(now.steady));
        // Out of sight nothing of it moves.
        let mut next = self.wakes(view, now, frame, !face.away(now.steady));
        next.at = next.at.into_iter().chain(face.hides).min();
        (bounds, next)
    }

    /// The closed island goes out of sight, as its settings say, or comes back.
    fn hide(&mut self, face: &mut Face, view: View, itself: bool, now: &Now) {
        let held = itself && (self.pointer.is_some() || self.dragging || self.ui.dropping);
        let closed = view == View::Closed;
        let goes = match self.settings.auto_hide {
            AutoHide::Off => false,
            AutoHide::Always => true,
            AutoHide::Windows => face.under,
        };
        let up = if closed && face.over {
            true
        } else if closed && goes && !held {
            let after = Duration::from_secs(self.settings.auto_hide_delay.into());
            let at = *face.hides.get_or_insert(now.steady + after);
            face.tucked() || at <= now.steady
        } else {
            face.hides = None;
            false
        };
        if up {
            // Nothing is due while it is there.
            face.hides = None;
        }
        face.tuck(up, self.settings.reduce_motion, now.steady);
        if itself {
            self.tucked = up;
        }
    }

    /// The bot's gesture goes on to now, until it is over.
    fn move_bot(&mut self, now: &Now) {
        if let Some(since) = self.bot_since {
            let played = now.steady.saturating_duration_since(since);
            if !self.bot.tick(played.as_secs_f64()) {
                self.bot_since = None;
            }
        }
    }

    /// How wide the island is to be.
    fn width(&mut self, c: &mut Draw, view: View, now: &Now) -> f32 {
        match view {
            View::Open => {
                self.header = self.header_width(c, now);
                self.open_width()
            }
            View::Voice => {
                self.voice_size = with_talk(self, now, |_, talk, cx| talk.size(c, cx));
                self.voice_size.0
            }
            View::Alert => match &mut self.alert {
                Some(shown) => {
                    if shown.width == 0.0 {
                        (shown.width, shown.height) = alerts::size(c, &shown.alert);
                    }
                    shown.width
                }
                None => alerts::HEIGHT * 4.0,
            },
            View::Closed => {
                let notch = self.settings.island_shape == Shape::Notch;
                let (least, inset) = if notch {
                    (NOTCH_LEAST, 15.0)
                } else {
                    (PILL_LEAST, 8.0)
                };
                let clock = self.middle(c, now);
                let side = self.side(c, now);
                let side = if side > 0.0 { side + SIGN_GAP } else { 0.0 };
                (clock + 2.0 * (side + inset)).ceil().max(least)
            }
        }
    }

    fn open_width(&self) -> f32 {
        if self.ui.page == Page::Music && self.ui.lyrics && self.model.playing.available {
            LYRICS_WIDTH.max(self.header)
        } else if self.ui.page == Page::Home {
            let rows = home::rows(&home::cards(&self.settings, &self.model));
            let wide = home::wide(&rows) + 2.0 * INSET;
            OPEN_WIDTH.max(self.header).max(wide)
        } else {
            OPEN_WIDTH.max(self.header)
        }
    }

    /// What the tabs, the date and the time take.
    fn header_width(&self, c: &mut Draw, now: &Now) -> f32 {
        let tabs = Page::shown(&self.settings, &self.model).len() as f32 * (TAB + 2.0);
        let name = if self.settings.icon_only_tabs {
            0.0
        } else {
            c.measure(self.ui.page.name(), style(13.0, 600)) + 10.0
        };
        let (day, time) = self.date_and_time(now);
        let day = c.measure(&day, style(13.0, 400)) + 8.0;
        let time = c.measure(&time, figures(13.0, 600));
        let dots = self.dots().len() as f32 * (DOT + DOT_GAP);
        let call = self.call_pill(now).map_or(0.0, |length| {
            c.measure(&clock::steady(&length), CALL_PILL) + 36.0
        });
        let extra = if dots + call > 0.0 {
            dots + call + 12.0
        } else {
            0.0
        };
        let spark = if self.settings.voice_assistant {
            GEAR
        } else {
            0.0
        };
        (12.0 + tabs + name + 12.0 + extra + day + time + spark + GEAR + INSET).ceil()
    }

    fn date_and_time(&self, now: &Now) -> (String, String) {
        let at = now.moment();
        let (mut time, half) = self.settings.hours(self.cosmic).time(at);
        if !half.is_empty() {
            time = format!("{time} {half}");
        }
        (clock::long_day(at), time)
    }

    /// The song in the clock's place: its title and its artist.
    fn song_title(&self) -> Option<(&str, &str)> {
        let song = &self.model.playing;
        let shows = self.settings.compact_song_title && song.shows() && song.playing();
        shows.then_some((song.title.as_str(), song.artist.as_str()))
    }

    /// How wide what is in the middle of the closed island is.
    fn middle(&self, c: &mut Draw, now: &Now) -> f32 {
        match self.song_title() {
            Some((title, artist)) => {
                let artist = if artist.is_empty() {
                    0.0
                } else {
                    c.measure(artist, SONG_BY) + 7.0
                };
                (c.measure(title, CLOCK) + artist).min(SONG_MOST)
            }
            None => c.measure(&clock::steady(&self.clock(now)), CLOCK),
        }
    }

    fn clock(&self, now: &Now) -> String {
        if !self.settings.island_clock {
            return String::new();
        }
        let at = now.moment();
        let (time, half) = self.settings.hours(self.cosmic).time(at);
        let mut text = if self.settings.clock_date {
            format!("{} {time}", clock::short_day(at))
        } else {
            time
        };
        if !half.is_empty() {
            text.push(' ');
            text.push_str(half);
        }
        text
    }

    /// The timer, while a phase is under way.
    fn timing(&self) -> Option<&isle_core::pomodoro::PomodoroView> {
        self.model
            .timer
            .as_ref()
            .filter(|view| view.phase != Phase::Idle)
    }

    fn time_left(&self, now: &Now) -> String {
        self.timing()
            .map(|view| timer::clock(timer::remaining(view, now.ms())))
            .unwrap_or_default()
    }

    fn call_time(&self, now: &Now) -> String {
        pages::music::time(self.model.call.lasts(now.ms()) * 1000)
    }

    /// The signs before the clock and after it: what is under way first at the left, the others at the right, or what
    /// goes with the first.
    fn signs(&self) -> (Option<Sign>, Vec<Sign>) {
        let call = &self.model.call;
        let on = [
            (self.voice_works(), Sign::Bot, Sign::Bot),
            (call.on(), Sign::Phone, Sign::CallTime),
            (self.model.playing.shows(), Sign::Cover, Sign::Bars),
            (self.timing().is_some(), Sign::Ring, Sign::TimeLeft),
        ];
        let mut on = on.iter().filter(|(on, ..)| *on);
        let Some((_, first, own)) = on.next() else {
            return (self.unseen().then_some(Sign::Unseen), Vec::new());
        };
        let mut right: Vec<Sign> = on.map(|(_, sign, _)| *sign).collect();
        if call.on() && call.muted() {
            right.insert(0, Sign::Muted);
        }
        if *first != Sign::Bot && (right.is_empty() || *first == Sign::Cover) {
            right.insert(0, *own);
        }
        let beside = *first == Sign::Phone && !right.contains(&Sign::CallTime);
        (Some(if beside { Sign::PhoneTime } else { *first }), right)
    }

    /// What is in use: the camera, the microphone (a call says so itself), and the shelf by a phone.
    fn dots(&self) -> Vec<crate::canvas::Rgb> {
        let tells = self.settings.privacy_indicators;
        [
            (tells && self.model.system.camera_in_use, GREEN),
            (tells && self.model.call.others(), ORANGE),
            (self.model.share.active, VIOLET),
        ]
        .into_iter()
        .filter_map(|(on, ink)| on.then_some(ink))
        .collect()
    }

    /// The way to the call from the other pages, by its length.
    fn call_pill(&self, now: &Now) -> Option<String> {
        let shows = self.model.call.on() && self.ui.page != Page::Call;
        shows.then(|| self.call_time(now))
    }

    fn sign_width(&self, c: &mut Draw, sign: Sign, now: &Now) -> f32 {
        match sign {
            Sign::Unseen => UNSEEN,
            Sign::TimeLeft => c
                .measure(&clock::steady(&self.time_left(now)), COUNT)
                .max(SIGN),
            Sign::CallTime => c
                .measure(&clock::steady(&self.call_time(now)), COUNT)
                .max(SIGN),
            Sign::PhoneTime => SIGN + 4.0 + self.sign_width(c, Sign::CallTime, now),
            _ => SIGN,
        }
    }

    /// How wide what is after the clock is.
    fn after(&self, c: &mut Draw, signs: &[Sign], now: &Now) -> f32 {
        let dots = self.dots().len() as f32;
        let signs: f32 = (signs.iter())
            .map(|sign| self.sign_width(c, *sign, now) + BESIDE)
            .sum();
        let dots = if dots > 0.0 {
            dots * (DOT + DOT_GAP) - DOT_GAP
        } else {
            0.0
        };
        if dots > 0.0 {
            signs + dots
        } else {
            (signs - BESIDE).max(0.0)
        }
    }

    /// How wide the wider side of the clock is; the clock stays in the middle.
    fn side(&self, c: &mut Draw, now: &Now) -> f32 {
        let (left, right) = self.signs();
        let left = left.map_or(0.0, |sign| self.sign_width(c, sign, now));
        left.max(self.after(c, &right, now))
    }

    fn draw_sign(&mut self, c: &mut Draw, sign: Sign, x: f32, cy: f32, now: &Now) {
        let middle = x + SIGN / 2.0;
        match sign {
            Sign::Unseen => c.dot(x + UNSEEN / 2.0, cy, UNSEEN, WHITE, 1.0),
            Sign::Bot => {
                let face = Rect::round(middle, cy, SIGN + 2.0, SIGN + 2.0);
                crate::bots::draw(c, &self.voice.talk.light.bot, face);
            }
            Sign::Phone => c.icon("phone-fill", middle, cy, 16.0, GREEN, 1.0),
            Sign::PhoneTime => {
                self.draw_sign(c, Sign::Phone, x, cy, now);
                self.draw_sign(c, Sign::CallTime, x + SIGN + 4.0, cy, now);
            }
            Sign::CallTime => {
                c.text(&self.call_time(now), COUNT, x, cy, GREEN, 1.0);
            }
            Sign::Muted => c.icon("mic-off-symbolic", middle, cy, 15.0, RED, 1.0),
            Sign::Cover => {
                let art = Rect::new(x, cy - SIGN / 2.0, SIGN, SIGN);
                with_cx(self, now, |_, cx| pages::music::cover(c, cx, art, 5.0));
            }
            Sign::Bars => self.bars(c, x, cy, now),
            Sign::Ring | Sign::TimeLeft => {
                let Some(view) = self.timing() else {
                    return;
                };
                let ink = pages::timer::ink(view.phase);
                if sign == Sign::TimeLeft {
                    c.text(&self.time_left(now), COUNT, x, cy, ink, 1.0);
                    return;
                }
                let share = pages::timer::share(view, now.ms());
                let radius = SIGN / 2.0 - 1.5;
                c.circle(middle, cy, radius, 2.5, ink, 0.25);
                c.arc(middle, cy, radius, 2.5, share, ink, 1.0);
            }
        }
    }

    fn draw_view(&mut self, c: &mut Draw, view: View, now: &Now) {
        match view {
            View::Closed => self.draw_closed(c, now),
            View::Alert => {
                if let Some(shown) = self.alert.take() {
                    let area =
                        Rect::new((WIDTH - shown.width) / 2.0, 0.0, shown.width, shown.height);
                    let how = (shown.moving.as_ref(), shown.answered);
                    with_cx(self, now, |at, cx| {
                        alerts::draw(c, cx, &shown.alert, how, area, at)
                    });
                    self.alert = Some(shown);
                }
            }
            View::Open => self.draw_open(c, now),
            View::Voice => {
                let (width, height) = self.voice_size;
                let area = Rect::new((WIDTH - width) / 2.0, 0.0, width, height);
                with_talk(self, now, |_, talk, cx| talk.draw(c, cx, area));
            }
        }
    }

    fn draw_closed(&mut self, c: &mut Draw, now: &Now) {
        let notch = self.settings.island_shape == Shape::Notch;
        let look = if notch { NOTCH } else { PILL };
        let cy = look.height / 2.0;
        let wide = match self.song_title() {
            Some((title, artist)) => {
                let wide = self.middle(c, now);
                let x = (WIDTH - wide) / 2.0;
                let of = c.fitted(title, CLOCK, x, cy, wide, WHITE, 1.0) + 7.0;
                c.fitted(artist, SONG_BY, x + of, cy, wide - of, WHITE, 0.7);
                wide
            }
            None => c.centred(&self.clock(now), CLOCK, WIDTH / 2.0, cy, WHITE, 1.0),
        };
        let left = WIDTH / 2.0 - wide / 2.0 - SIGN_GAP;
        let right = WIDTH / 2.0 + wide / 2.0 + SIGN_GAP;
        let (before, after) = self.signs();
        if let Some(sign) = before {
            let wide = self.sign_width(c, sign, now);
            self.draw_sign(c, sign, left - wide, cy, now);
        }
        let mut x = right;
        for sign in after {
            self.draw_sign(c, sign, x, cy, now);
            x += self.sign_width(c, sign, now) + BESIDE;
        }
        for ink in self.dots() {
            c.dot(x + DOT / 2.0, cy, DOT, ink, 1.0);
            x += DOT + DOT_GAP;
        }
    }

    /// The music's bars: dancing while it plays, still while it doesn't or nobody is there.
    fn bars(&self, c: &mut Draw, x: f32, cy: f32, now: &Now) {
        const REST: [f32; 4] = [0.45, 1.0, 0.7, 0.35];
        // Each its own pace (Hz) and start, so they never move as one.
        const PACE: [(f64, f64); 4] = [(1.31, 0.0), (1.07, 2.1), (1.53, 4.0), (1.19, 5.3)];
        let dances = self.model.playing.playing() && !self.idle && !self.settings.reduce_motion;
        let t = now.ms() as f64 / 1000.0;
        for (i, rest) in REST.into_iter().enumerate() {
            let share = if dances {
                let (pace, start) = PACE[i];
                0.62 + 0.38 * (t * pace * std::f64::consts::TAU + start).sin() as f32
            } else {
                rest
            };
            let tall = (14.0 * share).max(3.0);
            let alpha = if self.model.playing.playing() {
                1.0
            } else {
                0.43
            };
            let bar = Rect::new(x + i as f32 * 5.0, cy - tall / 2.0, 3.0, tall);
            c.fill(bar, 1.5, WHITE, alpha);
        }
    }

    fn draw_open(&mut self, c: &mut Draw, now: &Now) {
        let width = self.open_width();
        let left = (WIDTH - width) / 2.0;
        self.draw_header(c, left + 12.0, left + width - INSET, now);

        let (shift, alpha) = (c.shift, c.alpha);
        let body = |more: f32| {
            let tall = PAGE + more;
            Rect::new(left + INSET, HEADER, width - 2.0 * INSET, tall)
        };
        let share = self
            .turning
            .as_ref()
            .map_or(1.0, |(_, ease, _)| ease.value(now.steady) as f32);
        if let Some((page, _, forward)) = self.turning {
            let side = if forward { -SLIDE } else { SLIDE };
            // What goes can't be pressed.
            c.alpha = alpha * (1.0 - 2.0 * share).max(0.0) * 0.5;
            c.shift.0 = shift.0 + side * share;
            let area = body(self.taller(page));
            self.draw_page(c, page, area, now);
            c.shift.0 = shift.0 - side * (1.0 - share);
            c.alpha = alpha * share;
        }
        let area = body(self.taller(self.ui.page));
        self.draw_page(c, self.ui.page, area, now);
        (c.shift, c.alpha) = (shift, alpha);
    }

    fn draw_page(&mut self, c: &mut Draw, page: Page, area: Rect, now: &Now) {
        let service = self.model.service;
        with_cx(self, now, |_, cx| {
            if !service && !matches!(page, Page::Notifications | Page::Call) {
                let area = Rect { h: PAGE, ..area };
                return pages::empty(
                    c,
                    area,
                    "warning-symbolic",
                    "Isle\u{2019}s service isn\u{2019}t running",
                    "The island comes back to life once isled does",
                );
            }
            match page {
                Page::Call => pages::call::draw(c, cx, area),
                Page::Home => home::draw(c, cx, area),
                Page::Music => pages::music::draw(c, cx, area),
                Page::Timer => pages::timer::draw(c, cx, area),
                Page::Reminders => reminders::draw(c, cx, area),
                Page::Calendar => calendar::draw(c, cx, area),
                Page::Devices => pages::devices::draw(c, cx, area),
                Page::Notifications => pages::notifications::draw(c, cx, area),
                Page::Apps => pages::apps::draw(c, cx, area),
                Page::Usage => pages::usage::draw(c, cx, area),
                Page::System => pages::system::draw(c, cx, area),
                Page::Shelf => pages::shelf::draw(c, cx, area),
            }
        });
    }

    /// The tabs, the page on show named; the date and the time at the right.
    fn draw_header(&mut self, c: &mut Draw, left: f32, right: f32, now: &Now) {
        let cy = 18.0;
        let mut x = left;
        for page in Page::shown(&self.settings, &self.model) {
            let on = page == self.ui.page;
            let set = style(13.0, 600);
            let mut wide = TAB;
            let named = on && !self.settings.icon_only_tabs;
            if named {
                wide += 6.0 + c.measure(page.name(), set);
            }
            let tab = Rect::new(x, cy - 13.0, wide, 26.0);
            let lit = c.target(tab, Action::Show(page));
            if on {
                c.fill(tab, 13.0, WHITE, 0.14);
                if named {
                    c.text(page.name(), set, x + 32.0, cy, WHITE, 1.0);
                }
            }
            let alpha = if on || lit { 1.0 } else { 0.6 };
            let icon = match page {
                Page::Notifications if self.ui.quiet => "bell-off-fill",
                page => page.icon(on),
            };
            let ink = if page == Page::Call { GREEN } else { WHITE };
            c.icon(icon, x + 18.0, cy, 16.0, ink, alpha);
            if page == Page::Notifications && self.unseen() {
                c.dot(x + 25.0, cy - 6.0, 6.0, RED, 1.0);
            }
            x += wide + 2.0;
        }
        let gear = Rect::new(right - 21.0, cy - 13.0, 26.0, 26.0);
        let lit = c.target(gear, Action::Settings);
        c.icon(
            "settings",
            gear.cx(),
            cy,
            16.0,
            WHITE,
            if lit { 1.0 } else { 0.6 },
        );
        let mut right = right - GEAR;
        if self.settings.voice_assistant {
            let spark = Rect::new(right - 21.0, cy - 13.0, 26.0, 26.0);
            let lit = c.target(spark, Action::Talk(Press::Open));
            let alpha = if lit { 1.0 } else { 0.6 };
            c.icon("sparkle-symbolic", spark.cx(), cy, 16.0, WHITE, alpha);
            right -= GEAR;
        }
        let (day, time) = self.date_and_time(now);
        let wide = c.ending(&time, figures(13.0, 600), right, cy, WHITE, 1.0);
        let wide =
            wide + 8.0 + c.ending(&day, style(13.0, 400), right - wide - 8.0, cy, WHITE, 0.9);
        let mut right = right - wide - 12.0;
        for ink in self.dots().into_iter().rev() {
            c.dot(right - DOT / 2.0, cy, DOT, ink, 1.0);
            right -= DOT + DOT_GAP;
        }
        if let Some(length) = self.call_pill(now) {
            let wide = c.measure(&length, CALL_PILL) + 32.0;
            let pill = Rect::new(right - wide - 4.0, cy - 11.0, wide, 22.0);
            let lit = c.target(pill, Action::Show(Page::Call));
            c.fill(pill, 11.0, GREEN, if lit { 0.32 } else { 0.2 });
            c.icon("phone-fill", pill.x + 14.0, cy, 12.0, GREEN, 1.0);
            c.text(&length, CALL_PILL, pill.x + 23.0, cy, GREEN, 1.0);
        }
    }
}

/// How long what was done is said.
fn lasts(flash: &Flash) -> Duration {
    match flash {
        Flash::Sure => Duration::from_secs(3),
        Flash::Added => ADDED_FOR,
        _ => Duration::from_millis(900),
    }
}

/// `key` typed into `edit`.
fn edited(edit: &mut Edit, key: Key) {
    match key {
        Key::Left { word, extend } => edit.left(word, extend),
        Key::Right { word, extend } => edit.right(word, extend),
        Key::Home { extend } => edit.home(extend),
        Key::End { extend } => edit.end(extend),
        Key::Backspace { word } => {
            edit.backspace(word);
        }
        Key::Delete { word } => {
            edit.delete(word);
        }
        Key::All => edit.select_all(),
        Key::Typed(text) => {
            edit.insert(&text);
        }
        _ => {}
    }
}

/// What the pages draw from: all of the island but the assistant's panel, which draws itself.
macro_rules! cx {
    ($island:ident, $now:ident, $hours:ident) => {
        Cx {
            model: &$island.model,
            settings: &$island.settings,
            ui: &mut $island.ui,
            hours: $hours,
            first_weekday: $island.cosmic.first_weekday,
            now: $now.steady,
            now_ms: $now.ms(),
            at: $now.moment(),
            today: $now.wall.date(),
            tz: $now.wall.time_zone(),
            kept: &$island.kept,
            bot: &$island.bot,
            looks: &$island.looks,
            previews: &$island.previews,
        }
    };
}

/// Runs `f` with the assistant's panel and what it draws from.
fn with_talk<R>(
    island: &mut Island,
    now: &Now,
    f: impl FnOnce(Instant, &mut Talk, &mut Cx) -> R,
) -> R {
    let hours = island.settings.hours(island.cosmic);
    let mut cx = cx!(island, now, hours);
    f(now.steady, &mut island.voice.talk, &mut cx)
}

/// Runs `f` with what the pages draw from.
fn with_cx<R>(island: &mut Island, now: &Now, f: impl FnOnce(Instant, &mut Cx) -> R) -> R {
    let hours = island.settings.hours(island.cosmic);
    let mut cx = cx!(island, now, hours);
    f(now.steady, &mut cx)
}

/// The outline as tiny-skia draws it.
fn path(outline: &Outline) -> Option<tiny_skia::Path> {
    // How far a cubic's handles go along a quarter circle's tangents.
    const K: f64 = 0.552_284_75;
    let mut path = PathBuilder::new();
    let mut at = (0.0, 0.0);
    for step in outline.steps() {
        match step {
            Step::Move(x, y) => {
                path.move_to(x as f32, y as f32);
                at = (x, y);
            }
            Step::Line(x, y) => {
                path.line_to(x as f32, y as f32);
                at = (x, y);
            }
            Step::Arc { to, clockwise, .. } => {
                let (dx, dy) = (to.0 - at.0, to.1 - at.1);
                // A quarter circle leaves along one axis and arrives along the other; which first tells its turn.
                let across = (dx * dy > 0.0) == clockwise;
                let (a, b) = if across {
                    ((at.0 + dx * K, at.1), (to.0, to.1 - dy * K))
                } else {
                    ((at.0, at.1 + dy * K), (to.0 - dx * K, to.1))
                };
                path.cubic_to(
                    a.0 as f32,
                    a.1 as f32,
                    b.0 as f32,
                    b.1 as f32,
                    to.0 as f32,
                    to.1 as f32,
                );
                at = to;
            }
            Step::Close => path.close(),
        }
    }
    path.finish()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::notes::Note;
    use isle_core::agents::Request;

    /// 22 December 2026, 18:06, a Tuesday.
    fn at(ms: u64) -> Now {
        thread_local!(static START: Instant = Instant::now());
        let wall = jiff::civil::date(2026, 12, 22)
            .at(18, 6, 0, 0)
            .to_zoned_datetime(jiff::tz::TimeZone::UTC)
            .unwrap();
        Now {
            steady: START.with(|start| *start) + Duration::from_millis(ms),
            wall: wall
                .checked_add(jiff::SignedDuration::from_millis(ms as i64))
                .unwrap(),
        }
    }

    /// The island and the one display it is on.
    struct OnDisplay {
        island: Island,
        face: Face,
    }

    impl std::ops::Deref for OnDisplay {
        type Target = Island;
        fn deref(&self) -> &Island {
            &self.island
        }
    }

    impl std::ops::DerefMut for OnDisplay {
        fn deref_mut(&mut self) -> &mut Island {
            &mut self.island
        }
    }

    fn told(island: &mut Island, interface: &str, name: &str, json: String, now: &Now) {
        let said = Said::Property(interface.into(), name.into(), json);
        island.hear(said, now);
    }

    /// An island whose isled has a little of everything.
    fn island(settings: Settings) -> OnDisplay {
        let now = at(0);
        let cosmic = CosmicClock {
            military: true,
            seconds: false,
            first_weekday: 1,
        };
        let face = Face::new(&settings, &now);
        let mut island = Island::new(settings, cosmic, &now);
        island.quiet = || false;
        island.disturb = |_| {};
        island.claim = Claim::None;
        island.claims = |_| {};
        island.hear(Said::Service(true), &now);
        let ms = now.ms();
        told(
            &mut island,
            "Media1",
            "NowPlaying",
            song("Night Drive", ms),
            &now,
        );
        let line = |s: i64, text: &str| format!(r#"{{"time_ms":{},"text":"{text}"}}"#, s * 1000);
        let lines = [
            line(60, "The city hums below the wire"),
            line(66, "And every window holds a fire"),
            line(
                72,
                "We take the long way home tonight, past all the harbour lights",
            ),
            line(80, ""),
            line(84, "Keep the radio low"),
        ]
        .join(",");
        let json = format!(r#"{{"track":"x","status":"synced","lines":[{lines}]}}"#);
        told(&mut island, "Media1", "Lyrics", json, &now);
        let todo = r#"[{"id":1,"title":"Water the plants","done":false,"done_at_ms":null},
            {"id":2,"title":"Send the invoice for November","done":false,"done_at_ms":null},
            {"id":3,"title":"Book the train","done":false,"done_at_ms":null},
            {"id":4,"title":"Call home","done":true,"done_at_ms":5}]"#;
        told(&mut island, "Todo1", "Items", todo.into(), &now);
        let events = r#"[{"id":1,"title":"Dinner with Mo","date":"2026-12-22","start":"20:00","end":null},
            {"id":2,"title":"Bin day","date":"2026-12-22","start":null,"end":null},
            {"id":3,"title":"Dentist","date":"2026-12-29","start":"09:00","end":"09:30"}]"#;
        told(&mut island, "Calendar1", "Events", events.into(), &now);
        let system = r#"{"battery":null,"bluetooth":[
            {"path":"/a","name":"AirBuds Pro","icon":"audio-headset","battery":70},
            {"path":"/b","name":"MX Mouse","icon":"input-mouse","battery":15},
            {"path":"/c","name":"Keyboard K3","icon":"input-keyboard","battery":null}]}"#;
        told(&mut island, "System1", "State", system.into(), &now);
        island.calls();
        OnDisplay { island, face }
    }

    fn song(title: &str, ms: i64) -> String {
        format!(
            r#"{{"available":true,"identity":"Player","status":"Playing","title":"{title}",
            "artist":"Lena Vale","album":"Harbour","art_path":null,"length_us":214000000,
            "position_us":73000000,"sampled_at_ms":{ms},"rate":1.0,"can_go_next":true,
            "can_go_previous":true,"can_play_pause":true,"can_seek":true,"resting":false}}"#
        )
    }

    fn timing(running: bool, ms: i64) -> String {
        format!(
            r#"{{"phase":"focus","running":{running},"ends_at_ms":{},"started_at_ms":{ms},
            "remaining_ms":900000,"duration_ms":1500000,"completed_sessions":1,
            "sessions_before_long_break":4}}"#,
            ms + 900_000
        )
    }

    fn picture(shown: &mut OnDisplay, now: &Now) -> (Rect, Next) {
        shown.island.draw(&mut shown.face, true, 1.0, now)
    }

    /// Draws until the island is at rest, from `ms` on; when that was. `ISLE_PICTURES` keeps the last picture there.
    fn settle(shown: &mut OnDisplay, ms: u64, name: &str) -> u64 {
        let mut at_ms = ms;
        for _ in 0..400 {
            let now = at(at_ms);
            shown.island.tick(&now);
            let (bounds, next) = shown.island.draw(&mut shown.face, true, scale(), &now);
            assert!(
                bounds.x >= 0.0 && bounds.right() <= WIDTH,
                "{name}: {bounds:?}"
            );
            assert!(bounds.bottom() <= HEIGHT, "{name}: {bounds:?}");
            if !next.frame {
                keep(&shown.face, shown.island.smoke(), name);
                return at_ms;
            }
            at_ms += 8;
        }
        panic!("{name} never comes to rest");
    }

    /// Small, unless someone looks.
    fn scale() -> f32 {
        if std::env::var_os("ISLE_PICTURES").is_some() {
            2.0
        } else {
            0.5
        }
    }

    fn keep(face: &Face, smoke: Option<f32>, name: &str) {
        let Some(folder) = std::env::var_os("ISLE_PICTURES") else {
            return;
        };
        let (w, h) = ((WIDTH * 2.0) as u32, (HEIGHT * 2.0) as u32);
        let mut pixels = vec![0; (w * h * 4) as usize];
        face.put(&mut pixels, w as usize * 4, [0, 0, w, h], smoke);
        let mut picture = Pixmap::new(w, h).unwrap();
        picture.fill(tiny_skia::Color::from_rgba8(70, 95, 130, 255));
        for (to, px) in picture
            .data_mut()
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip(pixels.as_chunks::<4>().0)
        {
            let rest = 255 - u32::from(px[3]);
            for (i, from) in [2, 1, 0].into_iter().enumerate() {
                to[i] = px[from] + (u32::from(to[i]) * rest / 255) as u8;
            }
        }
        let file = std::path::Path::new(&folder).join(format!("{name}.png"));
        picture.save_png(file).unwrap();
    }

    impl OnDisplay {
        fn draw_once(&mut self, now: &Now) {
            self.island.draw(&mut self.face, true, scale(), now);
        }
    }

    fn press(island: &mut Island, wanted: impl Fn(&Action) -> bool, now: &Now) {
        let target = island.targets.iter().rev().find(|t| wanted(&t.action));
        let rect = target.expect("nothing to press").rect;
        island.point(Some((rect.cx(), rect.cy())), now);
        island.press(Button::Left, now);
        island.release(now);
    }

    #[test]
    fn a_tab_opens_as_the_pointer_rests_on_it() {
        let mut island = island(Settings {
            hover_tabs: true,
            icon_only_tabs: true,
            ..Settings::default()
        });
        island.hear(Said::Toggle(String::new()), &at(0));
        settle(&mut island, 0, "icon-only");
        let tab = island.targets.iter().find_map(|target| {
            let shows = target.action == Action::Show(Page::Timer) && target.rect.y < HEADER;
            shows.then(|| (target.rect.cx(), target.rect.cy()))
        });
        island.point(tab, &at(5000));
        island.tick(&at(5100));
        assert_eq!(island.page(), Page::Home);
        island.tick(&at(5200));
        assert_eq!(island.page(), Page::Timer);
        // The gear opens the settings, and the island gets out of the way.
        settle(&mut island, 5200, "gear");
        let gear = (island.targets.iter()).find(|target| target.action == Action::Settings);
        let gear = gear.map(|target| (target.rect.cx(), target.rect.cy()));
        island.point(gear, &at(9000));
        island.press(Button::Left, &at(9000));
        assert_eq!(island.wants(), [Want::Settings]);
        assert_eq!(island.view(), View::Closed);
    }

    #[test]
    fn it_opens_under_the_pointer_and_closes_once_it_leaves() {
        let mut island = island(Settings::default());
        let ms = settle(&mut island, 0, "closed");
        island.point(Some((WIDTH / 2.0, 10.0)), &at(ms));
        island.tick(&at(ms + 119));
        assert_eq!(island.view(), View::Closed);
        island.tick(&at(ms + 120));
        assert_eq!((island.view(), island.page()), (View::Open, Page::Home));
        assert_eq!(island.keyboard(), Keyboard::Click);
        let ms = settle(&mut island, ms + 120, "home");
        island.point(None, &at(ms));
        island.tick(&at(ms + 299));
        assert_eq!(island.view(), View::Open);
        // Back in time: it stays.
        island.point(Some((WIDTH / 2.0, 100.0)), &at(ms + 299));
        island.tick(&at(ms + 900));
        assert_eq!(island.view(), View::Open);
        island.point(None, &at(ms + 900));
        island.tick(&at(ms + 1200));
        assert_eq!(island.view(), View::Closed);
        assert_eq!(island.keyboard(), Keyboard::None);
    }

    #[test]
    fn opened_from_the_keyboard_it_stays_until_the_keyboard_goes() {
        let mut island = island(Settings::default());
        island.hear(Said::Toggle("timer".into()), &at(0));
        assert_eq!((island.view(), island.page()), (View::Open, Page::Timer));
        assert_eq!(island.keyboard(), Keyboard::Now);
        island.focus(true, &at(10));
        assert_eq!(island.keyboard(), Keyboard::Click);
        island.point(Some((WIDTH / 2.0, 10.0)), &at(10));
        island.point(None, &at(20));
        island.tick(&at(9000));
        assert_eq!(island.view(), View::Open);
        // Another page's shortcut turns to it, its own closes.
        island.hear(Said::Toggle("calendar".into()), &at(9000));
        assert_eq!(island.page(), Page::Calendar);
        island.hear(Said::Toggle("calendar".into()), &at(9100));
        assert_eq!(island.view(), View::Closed);
        island.hear(Said::Toggle(String::new()), &at(9200));
        island.focus(true, &at(9210));
        island.focus(false, &at(9300));
        assert_eq!(island.view(), View::Closed);
    }

    fn mics(names: &[&str], muted: bool) -> Said {
        let recordings = (names.iter().enumerate())
            .map(|(i, name)| crate::mics::Recording {
                index: i as u32,
                names: vec![(*name).to_owned()],
                name: (*name).to_owned(),
            })
            .collect();
        Said::Mics(crate::mics::Mics { recordings, muted })
    }

    #[test]
    fn a_call_is_first_and_its_window_a_press_away() {
        let mut island = island(Settings::default());
        let front = |title: &str| Win {
            id: 4,
            app: "chromium".into(),
            title: title.into(),
            front: true,
        };
        island.windows(vec![front("Meet - kgm-mwyq-mge - Chromium")], &at(0));
        island.hear(mics(&["Chromium"], false), &at(0));
        assert_eq!(island.due(&at(100)), Some(at(2000).steady));
        island.tick(&at(2000));
        assert!(island.model.call.on());
        assert_eq!(island.signs(), (Some(Sign::PhoneTime), vec![Sign::Cover]));
        let ms = settle(&mut island, 75_000, "call-closed");
        island.hear(Said::Toggle(String::new()), &at(ms));
        assert_eq!((island.page(), island.watches()), (Page::Call, Some(4)));
        let ms = settle(&mut island, ms, "call-frame");
        let mut window = Pixmap::new(320, 192).unwrap();
        window.fill(tiny_skia::Color::from_rgba8(40, 90, 160, 255));
        island.pictured(Some(Arc::new(window)));
        island.act(Action::Mute(true), &at(ms));
        assert_eq!(island.wants(), [Want::Mute(true)]);
        let ms = settle(&mut island, ms, "call-muted");
        island.act(Action::Show(Page::Timer), &at(ms));
        assert_eq!(island.watches(), None);
        let ms = settle(&mut island, ms, "call-elsewhere");
        island.press(Button::Right, &at(ms));
        assert_eq!(island.wants(), [Want::Show(4)]);
        assert_eq!(
            island.signs().1,
            [Sign::Muted, Sign::Cover],
            "still muted once it is closed"
        );
        told(
            &mut island,
            "System1",
            "State",
            r#"{"battery":null,"bluetooth":[],"camera_in_use":true}"#.into(),
            &at(ms),
        );
        island.hear(mics(&["Chromium", "Dictation"], true), &at(ms));
        assert_eq!(island.dots(), [GREEN, ORANGE]);
        let ms = settle(&mut island, ms, "call-dots");
        // Hung up with its page open: the next page takes its place.
        island.hear(Said::Toggle(String::new()), &at(ms));
        assert_eq!(island.page(), Page::Timer, "as picked a moment ago");
        island.act(Action::Show(Page::Call), &at(ms));
        island.hear(mics(&[], true), &at(ms));
        island.tick(&at(ms + 4000));
        assert_eq!(island.page(), Page::Home);
        assert!(island.dots() == [GREEN]);
    }

    #[test]
    fn every_page_is_drawn_and_answers() {
        let settings = Settings {
            devices_page: true,
            app_usage: true,
            system_enabled: true,
            home_cards: Page::ALL.map(|page| page.id().to_owned()).to_vec(),
            ..Settings::default()
        };
        let mut island = island(settings);
        let ms = at(0).ms();
        for (id, rank, ago, title, body) in [
            (1, Rank::Low, 200, "Screenshot saved", "In Pictures"),
            (
                2,
                Rank::Normal,
                43,
                "Mo",
                "Are we still on for eight? I can bring the good bread",
            ),
            (
                3,
                Rank::Critical,
                12,
                "Disk almost full",
                "2 GB left on /home",
            ),
            (4, Rank::Normal, 2, "Build finished", ""),
        ] {
            let note = Note {
                id,
                rank,
                title: title.into(),
                body: body.into(),
                ..Note::default()
            };
            notes::keep(&mut island.kept, note, ms - ago * 60_000, ago > 20);
        }
        let plans = format!(
            r#"{{"providers":[
            {{"id":"claude","name":"Claude","plan":"Max 5x","updated_ms":{ms},"note":"","empty":"","windows":[
              {{"label":"5-hour limit","percent":84.2,"resets_at_ms":{}}},
              {{"label":"Weekly limit","percent":31.0,"resets_at_ms":{}}}]}},
            {{"id":"codex","name":"Codex","plan":"Plus","updated_ms":{ms},"note":"","empty":"","windows":[
              {{"label":"5-hour limit","percent":12.0,"resets_at_ms":0}}]}}]}}"#,
            ms + 5_400_000,
            ms + 300_000_000
        );
        told(&mut island, "Usage1", "Usage", plans, &at(0));
        let times = r#"{"today":[{"id":"org.mozilla.firefox","name":"Firefox","ms":7620000},
            {"id":"com.system76.CosmicTerm","name":"COSMIC Terminal","ms":4080000},
            {"id":"org.gnome.Fractal","name":"Fractal","ms":900000}],
            "week":[{"id":"org.mozilla.firefox","name":"Firefox","ms":57620000}],"month":[]}"#;
        told(&mut island, "AppUsage1", "GetStats", times.into(), &at(0));
        island.hear(Said::Toggle("home".into()), &at(0));
        let start = Instant::now();
        for i in 0..40_u32 {
            let part = f64::from(i * 37 % 100) / 100.0;
            let sample = monitor::Sample {
                at: start + Duration::from_secs(u64::from(i) * 2),
                cpu: Some(monitor::Level::At(part * 0.8)),
                cores: 16,
                degrees: Some(61),
                memory: Some(monitor::Level::At((11.4e9, 33.1e9))),
                gpu: Some(monitor::Level::At(part * part)),
                network: Some(monitor::Level::At((part * 3e6, part * part * 9e5))),
            };
            island.hear(Said::Sampled(sample), &at(0));
        }
        let mut ms = settle(&mut island, 0, "home-devices");
        for page in [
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
        ] {
            press(&mut island, |a| *a == Action::Show(page), &at(ms));
            assert_eq!(island.page(), page);
            ms = settle(&mut island, ms, page.id());
        }
        press(&mut island, |a| *a == Action::Show(Page::Music), &at(ms));
        ms = settle(&mut island, ms, "music-again");
        press(&mut island, |a| *a == Action::Lyrics, &at(ms));
        ms = settle(&mut island, ms + 2000, "lyrics");
        island.calls();
        press(
            &mut island,
            |a| matches!(a, Action::Call(call) if call.method == "PlayPause"),
            &at(ms),
        );
        assert_eq!(island.calls()[0].method, "PlayPause");
        press(&mut island, |a| matches!(a, Action::Seek(..)), &at(ms));
        let calls = island.calls();
        let Body::Number(us) = calls[0].body else {
            panic!("{calls:?}")
        };
        // Pressed in the middle of the track.
        assert!((us - 107_000_000).abs() < 1_500_000, "{us}");
    }

    #[test]
    fn a_reminder_and_an_event_are_written() {
        let mut island = island(Settings::default());
        island.hear(Said::Toggle("todo".into()), &at(0));
        island.focus(true, &at(0));
        let ms = settle(&mut island, 0, "todo-keyboard");
        for letter in ["M", "i", "l", "k"] {
            island.key(Key::Typed(letter.into()), &at(ms));
        }
        settle(&mut island, ms, "todo-typing");
        island.calls();
        island.key(Key::Enter, &at(ms));
        let add = Body::Text("Milk".into());
        assert_eq!(island.calls()[0].body, add);
        // Esc stops the typing first, then closes.
        island.key(Key::Escape, &at(ms));
        assert_eq!(island.view(), View::Open);
        island.key(Key::Page(true), &at(ms));
        island.key(Key::Page(true), &at(ms));
        assert_eq!(island.page(), Page::Calendar);
        let ms = settle(&mut island, ms, "calendar-keyboard");
        let day = jiff::civil::date(2026, 12, 29);
        press(&mut island, |a| *a == Action::Day(day), &at(ms));
        settle(&mut island, ms, "calendar-day");
        island.calls();
        island.key(Key::Typed("Gym at 7pm".into()), &at(ms));
        island.key(Key::Enter, &at(ms));
        let add = Body::Texts("2026-12-29".into(), "Gym at 7pm".into());
        assert_eq!(island.calls()[0].body, add);
        island.key(Key::Escape, &at(ms));
        island.key(Key::Escape, &at(ms));
        assert_eq!(island.view(), View::Closed);
    }

    #[test]
    fn what_an_input_method_composes_shows_before_it_is_written() {
        let mut island = island(Settings::default());
        island.hear(Said::Toggle("todo".into()), &at(0));
        island.focus(true, &at(0));
        let ms = settle(&mut island, 0, "todo-plain");
        assert_eq!(island.caret(), None);
        press(&mut island, |a| *a == Action::Type(Field::Task), &at(ms));
        picture(&mut island, &at(ms));
        let before = island.caret().unwrap();
        island.composes("nihongo".into());
        settle(&mut island, ms, "todo-composing");
        assert!(island.caret().unwrap().x > before.x + 20.0);
        assert_eq!(island.ui.task.text(), "");
        island.composes(String::new());
        picture(&mut island, &at(ms));
        assert_eq!(island.caret(), Some(before));
    }

    #[test]
    fn a_ticked_reminder_lingers() {
        let mut island = island(Settings::default());
        island.hear(Said::Toggle("todo".into()), &at(0));
        let ms = settle(&mut island, 0, "todo-before");
        press(&mut island, |a| *a == Action::Tick(1, true), &at(ms));
        assert_eq!(island.calls().last().unwrap().body, Body::IdFlag(1, true));
        let done = r#"[{"id":1,"title":"Water the plants","done":true,"done_at_ms":9}]"#;
        told(&mut island, "Todo1", "Items", done.into(), &at(ms));
        settle(&mut island, ms, "todo-ticked");
        let ticks = |island: &Island| {
            island
                .targets
                .iter()
                .filter(|t| matches!(t.action, Action::Tick(..)))
                .count()
        };
        assert_eq!(ticks(&island), 1);
        settle(&mut island, ms + 900, "todo-gone");
        assert_eq!(ticks(&island), 0);
    }

    #[test]
    fn alerts_come_one_at_a_time_and_wait_while_it_is_open() {
        let mut island = island(Settings::default());
        let power = r#"{"kind":"power","plugged":true,"percent":76}"#;
        let buds = r#"{"kind":"bluetooth","connected":true,
            "device":{"path":"/a","name":"AirBuds Pro","icon":"audio-headset","battery":70}}"#;
        island.hear(Said::System(power.into()), &at(0));
        island.hear(Said::System(buds.into()), &at(0));
        assert_eq!(island.view(), View::Alert);
        settle(&mut island, 0, "alert-power");
        island.tick(&at(2600));
        assert_eq!(island.view(), View::Alert);
        settle(&mut island, 2600, "alert-buds");
        island.tick(&at(5300));
        assert_eq!(island.view(), View::Closed);

        island.hear(Said::Toggle("home".into()), &at(6000));
        island.hear(Said::System(power.into()), &at(6100));
        assert_eq!(island.view(), View::Open);
        island.hear(Said::Toggle(String::new()), &at(7000));
        assert_eq!(island.view(), View::Alert);
        // The pointer holds it, and opens the island; the alert is over then.
        island.point(Some((WIDTH / 2.0, 20.0)), &at(7100));
        island.tick(&at(7220));
        assert_eq!(island.view(), View::Open);
        island.point(None, &at(7300));
        island.tick(&at(7700));
        assert_eq!(island.view(), View::Closed);
    }

    fn note(id: u32, title: &str) -> Said {
        let mut face = Pixmap::new(60, 60).unwrap();
        face.fill(tiny_skia::Color::from_rgba8(230, 120, 60, 255));
        Said::Note(Note {
            id,
            title: title.into(),
            body: "Dinner at 8, and then the film?".into(),
            picture: Some(std::sync::Arc::new(face)),
            says: true,
            ..Note::default()
        })
    }

    fn volume(level: f32) -> Said {
        Said::Level(isle_core::osd::volume(level, false, "Speakers"))
    }

    fn title(island: &Island) -> Option<&str> {
        island.alert.as_ref().map(|s| s.alert.title.as_str())
    }

    #[test]
    fn a_level_takes_the_place_of_what_is_said() {
        let mut island = island(Settings::default());
        island.hear(note(1, "Mo"), &at(0));
        settle(&mut island, 0, "alert-note");
        island.hear(volume(0.4), &at(1000));
        assert_eq!(title(&island), Some("Volume"));
        let ms = settle(&mut island, 1000, "alert-volume");
        let width = island.face.springs.width.value;
        // Louder: the same one goes on, no wider, for as long again.
        island.hear(volume(1.0), &at(ms));
        settle(&mut island, ms, "alert-volume-full");
        assert_eq!(island.face.springs.width.value, width);
        island.tick(&at(ms + 1499));
        assert_eq!(title(&island), Some("Volume"));
        // The notification comes back after it.
        island.tick(&at(ms + 1500));
        assert_eq!(title(&island), Some("Mo"));
        island.hear(Said::Level(isle_core::osd::brightness(55)), &at(ms + 1600));
        settle(&mut island, ms + 1600, "alert-brightness");
        // Open, it is dropped.
        island.hear(Said::Toggle("home".into()), &at(ms + 1700));
        island.hear(volume(0.2), &at(ms + 1800));
        island.hear(Said::Toggle(String::new()), &at(ms + 1900));
        assert_ne!(title(&island), Some("Volume"));
    }

    #[test]
    fn a_level_can_stay_with_cosmic() {
        let mut island = island(Settings {
            replace_osd: false,
            ..Settings::default()
        });
        island.hear(volume(0.4), &at(0));
        assert_eq!(island.view(), View::Closed);
    }

    #[test]
    fn notifications_wait_under_a_fullscreen_window_and_come_as_one() {
        let mut island = island(Settings::default());
        island.hear(note(1, "Mo"), &at(0));
        island.cover(true, &at(400));
        island.tick(&at(60_000));
        assert_eq!(title(&island), Some("Mo"));
        for id in 2..=4 {
            island.hear(note(id, "Mo"), &at(60_000));
        }
        assert_eq!(island.waiting.len(), 3);
        island.hear(note(5, "Mo"), &at(60_000));
        island.hear(note(6, "Mo"), &at(60_000));
        island.hear(volume(0.4), &at(60_000));
        assert_eq!(island.waiting.len(), 1);
        // Read elsewhere meanwhile.
        island.hear(Said::NoteGone(5), &at(61_000));
        island.cover(false, &at(70_000));
        // The first has its whole time again.
        island.tick(&at(73_999));
        assert_eq!(title(&island), Some("Mo"));
        island.tick(&at(74_000));
        assert_eq!(title(&island), Some("4 new notifications"));
        settle(&mut island, 74_000, "alert-notes");
        for id in [2, 3, 4, 6] {
            island.hear(Said::NoteGone(id), &at(75_000));
        }
        island.tick(&at(78_001));
        assert_eq!(island.view(), View::Closed);
    }

    #[test]
    fn the_pointer_on_a_notification_opens_the_list() {
        let mut island = island(Settings::default());
        island.hear(note(1, "Mo"), &at(0));
        island.point(Some((WIDTH / 2.0, 20.0)), &at(1000));
        island.tick(&at(1099));
        assert_eq!(island.view(), View::Alert);
        island.tick(&at(30_000));
        assert_eq!(
            (island.view(), island.page()),
            (View::Open, Page::Notifications)
        );
        island.close(&at(30_000));
        // Taken back by its app while it shows; and nobody there to see one.
        island.point(None, &at(30_100));
        island.hear(note(2, "Mo"), &at(31_000));
        island.hear(Said::NoteGone(2), &at(31_100));
        assert_eq!(island.view(), View::Closed);
        island.rest(true, &at(32_000));
        island.hear(note(3, "Mo"), &at(32_000));
        island.tick(&at(90_000));
        assert_eq!(island.view(), View::Alert);
        island.rest(false, &at(90_000));
        island.tick(&at(94_000));
        assert_eq!(island.view(), View::Closed);
    }

    fn shelf() -> OnDisplay {
        let mut island = island(Settings::default());
        let ms = at(0).ms();
        let clips = format!(
            r#"[{{"id":5,"kind":"text","preview":"The good bread is at the corner shop until six","at_ms":{ms}}},
            {{"id":4,"kind":"link","preview":"https://en.wikipedia.org/wiki/Isle_of_Skye","at_ms":{}}},
            {{"id":3,"kind":"files","preview":"Plan.pdf\nNotes.md","uris":["file:///a/Plan.pdf","file:///a/Notes.md"],"at_ms":{}}},
            {{"id":2,"kind":"image","preview":"","image":"/a/b.png","width":1920,"height":1080,"at_ms":{}}},
            {{"id":1,"kind":"text","preview":"fn main() {{\n    go();\n}}","pinned":true,"at_ms":{}}}]"#,
            ms - 120_000,
            ms - 900_000,
            ms - 7_200_000,
            ms - 90_000_000
        );
        told(&mut island, "Clipboard1", "Items", clips, &at(0));
        let files = r#"[{"uri":"file:///a/Photo.jpg","name":"Photo.jpg"},
            {"uri":"file:///a/r.pdf","name":"Quarterly report for 2026.pdf"}]"#;
        told(&mut island, "Shelf1", "Items", files.into(), &at(0));
        island.calls();
        island
    }

    #[test]
    fn a_copy_is_found_and_pasted_from_the_keyboard() {
        let mut island = shelf();
        assert_eq!(island.wants().len(), 2, "each file's look is asked for");
        island.hear(Said::Toggle("clipboard".into()), &at(0));
        assert_eq!(island.keyboard(), Keyboard::Now);
        island.focus(true, &at(0));
        let ms = settle(&mut island, 0, "clipboard");
        for letter in ["b", "r"] {
            island.key(Key::Typed(letter.into()), &at(ms));
        }
        let search = island.calls().pop().unwrap();
        assert!(matches!(&search.body, Body::Text(words) if words == "br"));
        // One that holds it further on than its card shows.
        island.hear(Said::Found("br".into(), vec![1]), &at(ms));
        let ms = settle(&mut island, ms, "clipboard-search");
        let right = Key::Right {
            word: false,
            extend: false,
        };
        // The pinned one is first.
        island.key(right, &at(ms));
        island.key(Key::Enter, &at(ms));
        let get = island.calls().pop().unwrap();
        assert!(get.method == "GetText" && matches!(get.body, Body::Id(5)));
        assert_eq!(island.view(), View::Open);
        island.hear(Said::Text("Bread".into()), &at(ms));
        assert_eq!(island.view(), View::Closed);
        assert_eq!(
            island.wants(),
            [Want::Put(Put::Text("Bread".into())), Want::Paste]
        );
    }

    #[test]
    fn a_card_copies_and_clearing_asks_once_more() {
        let mut island = shelf();
        island.wants();
        island.hear(Said::Toggle("shelf".into()), &at(0));
        let ms = settle(&mut island, 0, "shelf");
        press(&mut island, |a| *a == Action::Clip(3), &at(ms));
        let uris = ["file:///a/Plan.pdf", "file:///a/Notes.md"].map(String::from);
        assert_eq!(island.wants(), [Want::Put(Put::Files(uris.to_vec()))]);
        assert_eq!(island.view(), View::Open);
        settle(&mut island, ms, "clipboard-copied");
        press(&mut island, |a| *a == Action::ClearClips, &at(ms));
        assert!(island.calls().iter().all(|call| call.method != "Clear"));
        settle(&mut island, ms, "clipboard-sure");
        press(&mut island, |a| *a == Action::ClearClips, &at(ms));
        assert!(island.calls().iter().any(|call| call.method == "Clear"));
    }

    #[test]
    fn files_are_dragged_in_and_out() {
        let mut island = shelf();
        island.wants();
        assert!(island.drag(true, &at(0)));
        assert_eq!((island.view(), island.page()), (View::Open, Page::Shelf));
        let ms = settle(&mut island, 0, "files-drop");
        island.hear(Said::Dropped(vec!["file:///a/c".into()]), &at(ms));
        let add = island.calls().pop().unwrap();
        assert!((add.interface, add.method) == ("Shelf1", "Add"));
        settle(&mut island, ms, "files-added");
        // Nobody stays: it closes again.
        island.tick(&at(ms + 2000));
        assert_eq!(island.view(), View::Closed);

        island.hear(Said::Toggle("files".into()), &at(ms + 3000));
        let ms = settle(&mut island, ms + 3000, "files");
        let photo = Action::File("file:///a/Photo.jpg".into());
        let spot = island.targets.iter().find(|t| t.action == photo).unwrap();
        let (x, y) = (spot.rect.cx(), spot.rect.cy());
        // Pressed it is copied, as the picture it is; pulled away it is dragged out, and the island stays.
        press(&mut island, |a| *a == photo, &at(ms));
        let picture = Want::Put(Put::Image("/a/Photo.jpg".into()));
        assert_eq!(island.wants(), [picture]);
        island.point(Some((x, y)), &at(ms + 1000));
        island.press(Button::Left, &at(ms + 1000));
        island.point(Some((x + 20.0, y)), &at(ms + 1100));
        assert_eq!(island.wants(), [Want::Drag("file:///a/Photo.jpg".into())]);
        assert!(!island.drag(true, &at(ms + 1200)), "not onto itself");
        island.release(&at(ms + 1300));
        assert!(island.wants().is_empty());
        island.dragged(&at(ms + 1400));
        // Twice, it opens.
        for ms in [ms + 5000, ms + 5200] {
            press(&mut island, |a| *a == photo, &at(ms));
        }
        assert_eq!(
            island.wants().pop(),
            Some(Want::Open("file:///a/Photo.jpg".into()))
        );
    }

    #[test]
    fn a_phone_is_shown_the_code_and_let_in() {
        let mut island = shelf();
        island.hear(Said::Toggle("files".into()), &at(0));
        let ms = settle(&mut island, 0, "files-again");
        let on = r#"{"active":true,"session":1,"network":"home","asking":[],"phones":[]}"#;
        told(&mut island, "Share1", "State", on.into(), &at(ms));
        assert!(island.calls().iter().any(|call| call.method == "Code"));
        let rows: Vec<String> = (0..29)
            .map(|y| {
                (0..29)
                    .map(|x| if (x * y + x) % 3 == 0 { '1' } else { '0' })
                    .collect()
            })
            .collect();
        let code = serde_json::json!({"url": "http://10.0.0.2:47830/abc", "qr": rows});
        told(&mut island, "Share1", "Code", code.to_string(), &at(ms));
        let ms = settle(&mut island, ms, "phone");
        press(&mut island, |a| *a == Action::CopyLink, &at(ms));
        let link = Put::Text("http://10.0.0.2:47830/abc".into());
        assert_eq!(island.wants().pop(), Some(Want::Put(link)));
        island.close(&at(ms));
        let ms = settle(&mut island, ms, "closed-sharing");
        let asks = r#"{"active":true,"session":1,"network":"unknown","asking":[
            {"id":"p","device":"iPhone · Safari","address":"10.0.0.7","code":"4821"}],
            "phones":[{"id":"q","device":"Android phone · Chrome","address":"10.0.0.9","here":false}]}"#;
        told(&mut island, "Share1", "State", asks.into(), &at(ms));
        assert_eq!(title(&island), Some("Allow iPhone · Safari?"));
        let ms = settle(&mut island, ms, "alert-phone");
        let allow = pages::call("Share1", "Answer", Body::TextFlag("p".into(), true));
        press(&mut island, |a| *a == allow, &at(ms));
        assert_eq!(island.view(), View::Closed);
        assert_eq!(island.calls().last().unwrap().method, "Answer");
        island.ui.tab = Tab::Phone;
        island.hear(Said::Toggle("shelf".into()), &at(ms));
        let ms = settle(&mut island, ms, "phone-asks");
        let off = r#"{"active":false,"ended":"stopped"}"#;
        told(&mut island, "Share1", "State", off.into(), &at(ms));
        assert_eq!(island.ui.tab, Tab::Files);
    }

    #[test]
    fn a_notification_opens_its_app_and_goes_from_cosmic_s_list() {
        let mut island = island(Settings::default());
        let ids = |island: &mut Island| -> Vec<u32> {
            let calls = island.calls().into_iter();
            calls
                .filter_map(|call| match call.body {
                    Body::Note(id) if call.method == "CloseNotification" => Some(id),
                    _ => None,
                })
                .collect()
        };
        for id in 1..=4 {
            let Said::Note(mut note) = note(id, "Mo") else {
                unreachable!()
            };
            note.apps = vec!["org.gnome.Fractal".into()];
            // Said by COSMIC: only listed here.
            note.says = id == 1;
            island.hear(Said::Note(note), &at(0));
        }
        // Pressed as it shows.
        island.point(Some((WIDTH / 2.0, 20.0)), &at(1000));
        island.press(Button::Left, &at(1000));
        let raise = Want::Raise(vec!["org.gnome.Fractal".into()]);
        assert_eq!(island.wants(), std::slice::from_ref(&raise));
        assert_eq!(ids(&mut island), [1]);
        assert_eq!((island.view(), island.kept.len()), (View::Closed, 3));
        // And in the list.
        island.point(None, &at(1100));
        island.hear(Said::Toggle("notifications".into()), &at(2000));
        let ms = settle(&mut island, 2000, "notifications-same");
        press(&mut island, |a| *a == Action::OpenNote(2), &at(ms));
        assert_eq!(island.wants(), [raise]);
        assert_eq!(ids(&mut island), [2]);
        island.hear(Said::NoteGone(3), &at(ms));
        assert_eq!(island.kept.len(), 1);
        island.hear(Said::Toggle("notifications".into()), &at(ms + 2000));
        let ms = settle(&mut island, ms + 2000, "notifications-one");
        press(&mut island, |a| *a == Action::Quiet(true), &at(ms));
        let ms = settle(&mut island, ms, "notifications-quiet");
        press(&mut island, |a| *a == Action::DismissAll, &at(ms));
        assert_eq!(ids(&mut island), [4]);
        assert!(island.ui.quiet && island.kept.is_empty());
    }

    #[test]
    fn the_app_in_front_is_timed_only_where_asked() {
        let timed = |app_usage: bool| {
            let mut island = island(Settings {
                app_usage,
                ..Settings::default()
            });
            island.tick(&at(0));
            island.front(Some("org.gnome.Fractal"), &at(0));
            island.calls();
            for minute in 1..=3 {
                island.tick(&at(minute * 60_000));
            }
            let calls = island.calls().into_iter();
            let times = calls.filter_map(|call| match call.body {
                Body::Times(times) => Some(times),
                _ => None,
            });
            times.flatten().map(|(_, _, _, ms)| ms).sum::<i64>()
        };
        assert_eq!(timed(true), 180_000);
        assert_eq!(timed(false), 0);
    }

    #[test]
    fn a_plan_nearly_used_up_is_said() {
        let mut island = island(Settings::default());
        let resets = at(0).ms() + 5_400_000;
        let limit = Said::Limit("Claude".into(), "5-hour limit".into(), 80.4, resets);
        island.hear(limit, &at(0));
        assert_eq!(title(&island), Some("Claude"));
        settle(&mut island, 0, "alert-usage");
    }

    #[test]
    fn do_not_disturb_lets_through_only_what_matters() {
        let mut island = island(Settings::default());
        island.quiet = || true;
        island.hear(note(1, "Mo"), &at(0));
        let power = r#"{"kind":"power","plugged":true,"percent":76}"#;
        island.hear(Said::System(power.into()), &at(0));
        assert_eq!(island.view(), View::Closed);
        island.hear(volume(0.4), &at(0));
        assert_eq!(title(&island), Some("Volume"));
        let Said::Note(mut alarm) = note(2, "Gas alarm") else {
            unreachable!()
        };
        alarm.rank = Rank::Critical;
        island.hear(Said::Note(alarm), &at(100));
        assert_eq!(title(&island), Some("Gas alarm"));
        let low = r#"{"kind":"battery_low","percent":5}"#;
        island.hear(Said::System(low.into()), &at(200));
        // The volume is stale by then.
        assert_eq!(island.waiting.len(), 1);
        island.tick(&at(20_100));
        assert_eq!(title(&island), Some("Low Battery"));
    }

    #[test]
    fn a_copy_says_the_same_but_never_opens() {
        let mut shown = island(Settings::default());
        let mut copy = Face::new(&Settings::default(), &at(0));
        let mut both = |shown: &mut OnDisplay, from: u64| {
            let mut wide = (0.0, 0.0);
            for ms in 0..250 {
                let now = at(from + ms * 8);
                let ours = shown.island.draw(&mut shown.face, true, 1.0, &now).0;
                let other = shown.island.draw(&mut copy, false, 1.0, &now).0;
                wide = (ours.w, other.w);
            }
            wide
        };
        shown.hear(note(1, "Mo"), &at(0));
        let (ours, other) = both(&mut shown, 0);
        assert!(ours == other && ours > 280.0);
        shown.hear(Said::Toggle("music".into()), &at(2100));
        let (ours, other) = both(&mut shown, 2100);
        assert!(ours > OPEN_WIDTH && other < 280.0, "{ours} {other}");
        // Only what the island itself shows can be pressed.
        assert!(!shown.targets.is_empty());
    }

    #[test]
    fn being_offline_is_taken_back() {
        let mut island = island(Settings::default());
        island.hear(
            Said::System(r#"{"kind":"network","connected":false}"#.into()),
            &at(0),
        );
        assert_eq!(island.view(), View::Alert);
        settle(&mut island, 0, "alert-offline");
        island.hear(
            Said::System(r#"{"kind":"network","connected":true}"#.into()),
            &at(900),
        );
        assert_eq!(island.view(), View::Closed);
    }

    #[test]
    fn a_new_song_is_said_and_the_first_is_not() {
        let mut island = island(Settings::default());
        island.tick(&at(1000));
        assert_eq!(island.view(), View::Closed);
        told(
            &mut island,
            "Media1",
            "NowPlaying",
            song("Low Tide", at(1000).ms()),
            &at(1000),
        );
        island.tick(&at(1399));
        assert_eq!(island.view(), View::Closed);
        island.tick(&at(1400));
        assert_eq!(island.view(), View::Alert);
        settle(&mut island, 1400, "alert-song");
    }

    #[test]
    fn the_timer_s_end_offers_what_comes_next() {
        let mut island = island(Settings::default());
        told(
            &mut island,
            "Pomodoro1",
            "State",
            timing(true, at(0).ms()),
            &at(0),
        );
        settle(&mut island, 0, "closed-timer");
        let ended = r#"{"phase":"short_break","running":false,"ends_at_ms":null,"started_at_ms":null,
            "remaining_ms":300000,"duration_ms":300000,"completed_sessions":2,
            "sessions_before_long_break":4}"#;
        // The signal may come before the state that goes with it.
        island.hear(
            Said::PhaseFinished("focus".into(), "short_break".into()),
            &at(100),
        );
        assert_eq!(island.view(), View::Closed);
        told(&mut island, "Pomodoro1", "State", ended.into(), &at(110));
        assert_eq!(island.view(), View::Alert);
        assert!(island.chimes());
        let ms = settle(&mut island, 110, "alert-timer");
        island.calls();
        press(&mut island, |a| matches!(a, Action::Call(_)), &at(ms));
        assert_eq!(island.calls()[0].method, "Start");
        assert_eq!(island.view(), View::Closed);
    }

    #[test]
    fn a_reminder_waits_for_someone_to_see_it() {
        let mut island = island(Settings::default());
        let due = at(5000).ms();
        let json = format!(r#"[{{"id":7,"text":"Take the bread out","due_ms":{due}}}]"#);
        told(&mut island, "Reminders1", "Items", json, &at(0));
        island.rest(true, &at(1000));
        let (_, next) = picture(&mut island, &at(1000));
        assert!(next.at.unwrap() <= at(5000).steady);
        island.tick(&at(5000));
        assert_eq!(island.view(), View::Alert);
        island.tick(&at(500_000));
        assert_eq!(island.view(), View::Alert);
        island.calls();
        settle(&mut island, 500_000, "alert-reminder");
        island.rest(false, &at(501_000));
        island.tick(&at(509_000));
        assert_eq!(island.view(), View::Closed);
        assert_eq!(island.calls()[0].method, "Dismiss");
    }

    #[test]
    fn an_event_is_said_before_it_starts() {
        let mut island = island(Settings::default());
        let json =
            r#"[{"id":1,"title":"Standup","date":"2026-12-22","start":"18:15","end":"18:30"}]"#;
        told(&mut island, "Calendar1", "Events", json.into(), &at(0));
        island.tick(&at(4 * 60_000 - 1));
        assert_eq!(island.view(), View::Closed);
        island.tick(&at(4 * 60_000));
        assert_eq!(island.view(), View::Alert);
        settle(&mut island, 4 * 60_000, "alert-event");
    }

    #[test]
    fn at_rest_it_draws_only_as_the_clock_ticks() {
        let mut island = OnDisplay {
            island: Island::new(Settings::default(), CosmicClock::load(), &at(0)),
            face: Face::new(&Settings::default(), &at(0)),
        };
        island.cosmic.seconds = false;
        island.hear(Said::Service(true), &at(0));
        let ms = settle(&mut island, 0, "clock");
        let (_, next) = picture(&mut island, &at(ms));
        let wait = next.at.unwrap() - at(ms).steady;
        assert!(wait > Duration::from_secs(55), "{wait:?}");
    }

    #[test]
    fn left_alone_it_hides_and_the_pointer_brings_it_back() {
        let mut island = island(Settings {
            auto_hide: AutoHide::Always,
            auto_hide_delay: 1,
            ..Settings::default()
        });
        picture(&mut island, &at(0));
        let (bounds, next) = picture(&mut island, &at(900));
        assert!(bounds.bottom() > 20.0);
        assert_eq!(next.at.map(|when| when <= at(1000).steady), Some(true));
        picture(&mut island, &at(1000));
        let (bounds, _) = picture(&mut island, &at(1500));
        assert!(bounds.bottom() <= 0.0 && island.face.away(at(1500).steady));

        // An alert comes down, and goes again with what it said.
        let song = alerts::of_song(&island.model.playing);
        island.say(song, &at(2000));
        (2000..2600).step_by(16).for_each(|ms| {
            picture(&mut island, &at(ms));
        });
        assert!(picture(&mut island, &at(2600)).0.bottom() > 40.0);
        island.alert_over(&at(3000));
        (3000..4100).step_by(16).for_each(|ms| {
            picture(&mut island, &at(ms));
        });
        assert!(picture(&mut island, &at(4600)).0.bottom() <= 0.0);

        // The pointer has it back, and opens it by moving on it.
        island.point(Some((300.0, 1.0)), &at(5000));
        assert_eq!(island.opens, None);
        picture(&mut island, &at(5000));
        assert!(picture(&mut island, &at(5400)).0.bottom() > 20.0);
        assert_eq!((island.opens, island.view()), (None, View::Closed));
        island.point(Some((301.0, 5.0)), &at(5500));
        island.tick(&at(5700));
        assert_eq!(island.view(), View::Open);
    }

    #[test]
    fn it_makes_room_for_a_window_that_reaches_it() {
        let mut island = island(Settings {
            auto_hide: AutoHide::Windows,
            auto_hide_delay: 1,
            ..Settings::default()
        });
        picture(&mut island, &at(0));
        picture(&mut island, &at(3000));
        assert!(!island.face.tucked());
        island.face.under = true;
        picture(&mut island, &at(3100));
        picture(&mut island, &at(4100));
        assert!(island.face.tucked());
        island.face.under = false;
        picture(&mut island, &at(4500));
        assert!(!island.face.tucked());
    }

    #[test]
    fn a_focus_session_is_quiet() {
        thread_local!(static QUIET: std::cell::Cell<bool> = const { std::cell::Cell::new(false) });
        let mut island = island(Settings::default());
        island.quiet = || QUIET.get();
        island.disturb = |on| QUIET.set(on);
        told(
            &mut island,
            "Pomodoro1",
            "State",
            timing(true, at(0).ms()),
            &at(0),
        );
        assert!(QUIET.get());
        // Turned off by hand, it stays off.
        QUIET.set(false);
        told(
            &mut island,
            "Pomodoro1",
            "State",
            timing(false, at(0).ms()),
            &at(10),
        );
        assert!(!QUIET.get());
    }

    #[test]
    fn the_pill_is_drawn_free_of_the_edge() {
        let settings = Settings {
            island_shape: Shape::Pill,
            ..Settings::default()
        };
        let mut island = island(settings);
        settle(&mut island, 0, "pill");
        let (bounds, _) = picture(&mut island, &at(9000));
        assert_eq!((bounds.y, bounds.h), (3.0, 28.0));
        island.hear(Said::Toggle("music".into()), &at(9000));
        settle(&mut island, 9000, "pill-music");
    }

    #[test]
    fn without_motion_it_is_there_at_once() {
        let settings = Settings {
            reduce_motion: true,
            ..Settings::default()
        };
        let mut island = island(settings);
        island.hear(Said::Toggle("music".into()), &at(0));
        let (bounds, next) = picture(&mut island, &at(0));
        assert!(!next.frame);
        assert_eq!(bounds.w, OPEN_WIDTH + 2.0 * NOTCH_OPEN.shoulder);
    }

    fn asking(id: &str, provider: &str, project: &str) -> Request {
        let json = format!(
            r#"{{"id":"{id}","provider":"{provider}","project":"{project}","session":"s","tool":"Bash",
            "input":"cargo test --workspace && git push origin main --follow-tags","always":true}}"#
        );
        serde_json::from_str(&json).unwrap()
    }

    fn resolved(island: &mut Island) -> Vec<Body> {
        let calls = island.calls().into_iter();
        calls
            .filter(|call| call.method == "Resolve")
            .map(|call| call.body)
            .collect()
    }

    fn answer(id: &str, answer: &str) -> Body {
        Body::Texts(id.into(), answer.into())
    }

    #[test]
    fn an_agent_is_answered_on_the_island() {
        let mut island = island(Settings::default());
        island.hear(Said::Asking(asking("1", "claude", "isle")), &at(0));
        assert_eq!(island.view(), View::Alert);
        for ms in (0..450).step_by(50) {
            island.draw_once(&at(ms));
        }
        // Pressed by whoever was about to press something else: not yet.
        press(
            &mut island,
            |action| *action == Action::Answer("allow"),
            &at(450),
        );
        assert_eq!(resolved(&mut island), []);
        let ms = settle(&mut island, 450, "agent-asks").max(1000);
        // The pointer on it opens nothing.
        island.point(Some((WIDTH / 2.0, 20.0)), &at(ms));
        island.tick(&at(ms + 5000));
        assert_eq!(island.view(), View::Alert);
        press(
            &mut island,
            |action| *action == Action::Answer("always"),
            &at(ms + 5000),
        );
        assert_eq!(resolved(&mut island), [answer("1", "always")]);
        island.draw_once(&at(ms + 5200));
        keep(&island.face, island.island.smoke(), "agent-allowed");
        island.point(None, &at(ms + 5300));
        island.tick(&at(ms + 6000));
        assert_eq!(island.view(), View::Closed);
        assert_eq!(resolved(&mut island), []);

        // Denied.
        let ms = ms + 7000;
        island.hear(Said::Asking(asking("2", "codex", "isle")), &at(ms));
        for later in (0..700).step_by(50) {
            island.draw_once(&at(ms + later));
        }
        press(
            &mut island,
            |action| *action == Action::Answer("deny"),
            &at(ms + 700),
        );
        assert_eq!(resolved(&mut island), [answer("2", "deny")]);
        island.draw_once(&at(ms + 760));
        keep(&island.face, island.island.smoke(), "agent-denied");
    }

    #[test]
    fn an_agent_asks_in_its_terminal_when_nobody_sees_the_island() {
        let mut island = island(Settings {
            agent_asks_codex: false,
            ..Settings::default()
        });
        island.hear(Said::Asking(asking("1", "codex", "isle")), &at(0));
        assert_eq!(resolved(&mut island), [answer("1", "")]);
        island.quiet = || true;
        island.hear(Said::Asking(asking("2", "claude", "isle")), &at(0));
        assert_eq!(resolved(&mut island), [answer("2", "")]);
        island.quiet = || false;
        // Something covers the island while two wait.
        island.hear(Said::Asking(asking("3", "claude", "isle")), &at(0));
        island.hear(Said::Asking(asking("4", "claude", "harbour")), &at(0));
        island.cover(true, &at(50));
        let mut both = resolved(&mut island);
        both.sort_by_key(|body| format!("{body:?}"));
        assert_eq!(both, [answer("3", ""), answer("4", "")]);
        island.cover(false, &at(60));
        assert_eq!(island.view(), View::Closed);
        // Answered in the terminal: nothing more to say.
        island.hear(Said::Asking(asking("5", "claude", "isle")), &at(70));
        island.hear(Said::Withdrawn("5".into()), &at(80));
        assert_eq!(
            (island.view(), resolved(&mut island)),
            (View::Closed, vec![])
        );
    }

    #[test]
    fn an_ask_comes_back_once_the_island_was_looked_at() {
        let mut island = island(Settings::default());
        island.hear(Said::Asking(asking("1", "claude", "isle")), &at(0));
        island.hear(Said::Toggle("timer".into()), &at(100));
        assert_eq!(island.view(), View::Open);
        assert_eq!(resolved(&mut island), []);
        island.hear(Said::Toggle("timer".into()), &at(2000));
        assert_eq!(island.view(), View::Alert);
    }

    fn agent_event(kind: &str) -> isle_core::agents::Event {
        let json = format!(
            r#"{{"provider":"claude","kind":"{kind}","project":"isle","session":"s","message":"All 214 tests pass now. The parser was one off."}}"#
        );
        serde_json::from_str(&json).unwrap()
    }

    #[test]
    fn a_permission_said_twice_is_shown_once() {
        let mut island = island(Settings::default());
        island.hear(Said::Agent(agent_event("permission")), &at(0));
        assert_eq!(island.view(), View::Closed);
        island.hear(Said::Asking(asking("1", "claude", "isle")), &at(400));
        island.hear(Said::Withdrawn("1".into()), &at(600));
        island.tick(&at(2000));
        assert_eq!(island.view(), View::Closed);
        // Long after, one that the island can't ask.
        island.hear(Said::Agent(agent_event("permission")), &at(90_000));
        island.tick(&at(91_600));
        assert_eq!(island.view(), View::Alert);
        settle(&mut island, 91_600, "agent-permission");
    }

    #[test]
    fn an_agent_says_that_it_is_done() {
        let mut island = island(Settings::default());
        island.hear(Said::Agent(agent_event("done")), &at(0));
        settle(&mut island, 0, "agent-done");
        press(&mut island, |action| *action == Action::Done, &at(3000));
        assert_eq!(island.view(), View::Closed);
    }

    #[test]
    fn agents_are_hooked_as_their_switches_say() {
        let hooks = |island: &mut Island| -> Vec<Body> {
            let calls = island.calls().into_iter();
            calls
                .filter(|call| call.method == "SetHooked")
                .map(|call| call.body)
                .collect()
        };
        let flag = |ai: &str, on| Body::TextFlag(ai.into(), on);
        let there = |hooked: bool, edited: i64| {
            format!(
                r#"{{"claude":{{"found":true,"hooked":{hooked},"edited_ms":{edited}}},"codex":{{"found":false,"hooked":false,"edited_ms":0}}}}"#
            )
        };
        let mut island = island(Settings::default());
        told(&mut island, "Agents1", "Agents", there(false, 1), &at(0));
        assert_eq!(hooks(&mut island), [flag("claude", true)]);
        island.hear(
            Said::Hooked(
                "claude".into(),
                true,
                Err("its settings are not JSON".into()),
            ),
            &at(10),
        );
        settle(&mut island, 10, "agent-refused");
        // The same file isn't tried again; mended, it is.
        told(&mut island, "Agents1", "Agents", there(false, 1), &at(20));
        assert_eq!(hooks(&mut island), []);
        told(&mut island, "Agents1", "Agents", there(false, 2), &at(30));
        assert_eq!(hooks(&mut island), [flag("claude", true)]);
        told(&mut island, "Agents1", "Agents", there(true, 3), &at(40));
        island.hear(Said::Hooked("claude".into(), true, Ok(())), &at(40));
        settle(&mut island, 40, "agent-connected");
        // Taken out by hand it stays out; switched off, it goes.
        told(
            &mut island,
            "Agents1",
            "Agents",
            there(false, 4),
            &at(20_000),
        );
        assert_eq!(hooks(&mut island), []);
        let off = Settings {
            agent_alerts_claude: false,
            ..Settings::default()
        };
        let cosmic = island.cosmic;
        island.set(off, cosmic, &at(21_000));
        assert_eq!(hooks(&mut island), [flag("claude", false)]);
    }

    // The assistant.

    fn said(island: &mut Island, json: &str, now: &Now) {
        told(island, "Assistant1", "State", json.into(), now);
    }

    fn methods(island: &mut Island) -> Vec<&'static str> {
        island.calls().iter().map(|call| call.method).collect()
    }

    fn typed_to(island: &mut Island, words: &str, now: &Now) {
        island.key(Key::Typed(words.into()), now);
    }

    fn talks(settings: Settings) -> OnDisplay {
        let mut island = island(settings);
        said(&mut island, r#"{"phase":"idle","turn":3,"step":5}"#, &at(0));
        island.calls();
        island
    }

    fn deeds(island: &mut Island) -> Vec<(u64, Deed)> {
        let wants = island.wants().into_iter();
        wants
            .filter_map(|want| match want {
                Want::Do(id, deed) => Some((id, deed)),
                _ => None,
            })
            .collect()
    }

    const CHAT: &str = r#"[{"role":"user","text":"What is on today?","spoken":true,"at":1798999400000},
        {"role":"assistant","text":"Dinner with Mo at **20:00**, and it is bin day.","at":1798999404000},
        {"role":"user","text":"Install the GNU image editor for me please, and tell me once it is there so that I can open it","at":1798999500000},
        {"role":"command","command":"flatpak install -y flathub org.gimp.GIMP","status":"done","at":1798999540000},
        {"role":"assistant","text":"GIMP is installed. Two things:\n- it is in the *Graphics* group\n- `flatpak run org.gimp.GIMP` starts it too","at":1798999560000}]"#;

    #[test]
    fn the_assistant_listens_thinks_and_answers() {
        let mut island = talks(Settings::default());
        settle(&mut island, 0, "voice-0");
        island.hear(Said::Toggle("assistant".into()), &at(5000));
        assert_eq!(island.view(), View::Voice);
        assert_eq!(island.keyboard(), Keyboard::Now);
        island.focus(true, &at(5010));
        assert!(methods(&mut island).contains(&"Listen"));
        said(
            &mut island,
            r#"{"phase":"listening","turn":3,"step":5}"#,
            &at(5100),
        );
        for i in 0..20 {
            island.hear(Said::Voice(0.7), &at(5100 + i * 40));
            island.draw_once(&at(5100 + i * 40));
        }
        let ms = settle(&mut island, 6000, "voice-1-listens");
        said(
            &mut island,
            r#"{"phase":"thinking","heard":"What is on my calendar today?","activity":"Reading your calendar","turn":3,"step":5}"#,
            &at(ms),
        );
        for i in 0..40 {
            island.draw_once(&at(ms + i * 40));
        }
        settle(&mut island, ms + 1600, "voice-2-thinks");
        let ms = ms + 2500;
        said(
            &mut island,
            r#"{"phase":"reply","heard":"What is on my calendar today?","reply":"**Dinner with Mo** at 20:00, and it is bin day: `put the bins out` before you leave. Tomorrow is free until the dentist next week.","turn":4,"step":5}"#,
            &at(ms),
        );
        assert_eq!(island.keyboard(), Keyboard::None);
        // The keyboard going back to its app doesn't close it; reading time does.
        island.focus(false, &at(ms + 10));
        assert_eq!(island.view(), View::Voice);
        settle(&mut island, ms + 20, "voice-3-answers");
        island.tick(&at(ms + 9000));
        assert_eq!(island.view(), View::Closed);
        assert!(methods(&mut island).contains(&"End"));
    }

    #[test]
    fn a_request_is_typed_and_its_actions_are_done_in_turn() {
        let mut island = talks(Settings::default());
        island.hear(Said::Toggle("home".into()), &at(0));
        settle(&mut island, 0, "voice-4-home");
        press(&mut island, |a| *a == Action::Talk(Press::Open), &at(4000));
        island.focus(true, &at(4010));
        assert!(methods(&mut island).contains(&"Warm"));
        settle(&mut island, 4020, "voice-5-types");
        typed_to(&mut island, "Turn it down and next song", &at(8000));
        settle(&mut island, 8010, "voice-6-typed");
        island.key(Key::Enter, &at(12000));
        let calls = island.calls();
        let asked = calls.iter().find(|call| call.method == "Ask").unwrap();
        let Body::Request { words, context, .. } = &asked.body else {
            panic!()
        };
        assert_eq!(words.as_deref(), Some("Turn it down and next song"));
        let context: serde_json::Value = serde_json::from_str(context).unwrap();
        assert_eq!(context["provider"], "auto");
        assert!(context["notifications"].is_null());
        assert!(!context["actions"].to_string().contains("arrange"));
        let acting = r#"{"phase":"acting","turn":3,"step":6,"actions":[
            {"type":"volume","command":"down"},{"type":"media","command":"next"},{"type":"arrange"}]}"#;
        said(&mut island, acting, &at(12100));
        let first = deeds(&mut island);
        assert_eq!(first[0].1, Deed::Volume(crate::deeds::Level::By(-10.0)));
        assert_eq!(first.len(), 1, "one after the other");
        // Said again, it is not done again.
        said(&mut island, acting, &at(12110));
        island.hear(Said::Did(first[0].0, crate::deeds::done("")), &at(12200));
        let second = deeds(&mut island);
        assert!(matches!(&second[..], [(_, Deed::Isled(call))] if call.method == "Next"));
        island.calls();
        let no = crate::deeds::failed("nothing plays");
        island.hear(Said::Did(second[0].0, no), &at(12300));
        let calls = island.calls();
        let Some(Body::Results(6, json)) = calls.last().map(|call| call.body.clone()) else {
            panic!("{calls:?}")
        };
        let results: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(results[0]["ok"], true);
        assert_eq!(results[1]["detail"], "nothing plays");
        assert_eq!(results[2]["ok"], false);
    }

    #[test]
    fn closed_at_work_it_answers_in_an_alert() {
        let mut island = talks(Settings::default());
        island.hear(Said::Toggle("assistant".into()), &at(0));
        island.focus(true, &at(5));
        typed_to(&mut island, "Hi", &at(10));
        assert!(methods(&mut island).contains(&"Cancel"));
        island.key(Key::Enter, &at(20));
        said(
            &mut island,
            r#"{"phase":"thinking","turn":3,"step":5}"#,
            &at(30),
        );
        island.key(Key::Escape, &at(40));
        assert_eq!(island.view(), View::Closed);
        settle(&mut island, 50, "voice-7-busy");
        said(
            &mut island,
            r#"{"phase":"reply","reply":"Hello **there**","turn":4,"step":5}"#,
            &at(5000),
        );
        assert_eq!(island.view(), View::Alert);
        settle(&mut island, 5010, "voice-8-alert");
        island.point(Some((WIDTH / 2.0, 6.0)), &at(8000));
        island.press(Button::Left, &at(8000));
        assert_eq!(island.view(), View::Voice);
        assert_eq!(island.keyboard(), Keyboard::None);
    }

    #[test]
    fn a_command_runs_only_once_its_user_says_so() {
        let mut island = talks(Settings::default());
        island.hear(Said::Toggle("assistant".into()), &at(0));
        island.focus(true, &at(5));
        typed_to(&mut island, "Clean up", &at(10));
        island.key(Key::Enter, &at(20));
        let user = crate::deeds::User::read().unwrap();
        let action = crate::deeds::tests::shown("rm -r ~/.cache/thumbnails", &user);
        let card = |status: &str| {
            format!(
                r#""card":{{"id":"7","command":"rm -r ~/.cache/thumbnails","why":"Empty the thumbnails kept",
                "detail":"They are made again as needed","risks":["removes"],"status":"{status}",
                "output":"removed one\nremoved two","seconds":4,"stop":["systemctl","--user","stop","isle-run-7"]}}"#
            )
        };
        let acting = format!(
            r#"{{"phase":"acting","turn":3,"step":6,"actions":[{action}],{}}}"#,
            card("waiting")
        );
        said(&mut island, &acting, &at(100));
        settle(&mut island, 110, "voice-9-card");
        // A key meant for something else doesn't start it.
        assert!(deeds(&mut island).is_empty());
        island.key(Key::Enter, &at(300));
        assert!(deeds(&mut island).is_empty());
        island.key(Key::Enter, &at(4000));
        let run = deeds(&mut island);
        assert!(matches!(&run[..], [(_, Deed::Run(_))]), "{run:?}");
        let running = format!(
            r#"{{"phase":"thinking","turn":3,"step":6,{}}}"#,
            card("running")
        );
        said(&mut island, &running, &at(4100));
        settle(&mut island, 4110, "voice-10-runs");

        // Closed, the next one is asked about in an alert, and denied by being put away.
        island.key(Key::Escape, &at(8000));
        assert_eq!(island.view(), View::Closed);
        island.calls();
        let next = acting.replace(r#""step":6"#, r#""step":7"#);
        said(&mut island, &next, &at(8100));
        island.hear(
            Said::Did(run[0].0, crate::deeds::done("started")),
            &at(8110),
        );
        assert_eq!(island.view(), View::Alert);
        settle(&mut island, 8120, "voice-11-asks");
        island.press(Button::Right, &at(12000));
        let calls = island.calls();
        assert!(deeds(&mut island).is_empty());
        let denied = calls.iter().any(|call| match &call.body {
            Body::Results(7, json) => json.contains("denied"),
            _ => false,
        });
        assert!(denied, "{calls:?}");
    }

    #[test]
    fn the_conversation_opens_over_it() {
        let mut island = talks(Settings::default());
        told(&mut island, "Assistant1", "History", CHAT.into(), &at(0));
        island.hear(Said::Toggle("home".into()), &at(0));
        settle(&mut island, 0, "voice-12-home");
        press(&mut island, |a| *a == Action::Talk(Press::Open), &at(3000));
        settle(&mut island, 3010, "voice-13-chat");
        press(
            &mut island,
            |a| matches!(a, Action::Talk(Press::Copy(..))),
            &at(6000),
        );
        assert!(matches!(island.wants()[..], [Want::Put(Put::Text(_))]));
        island.scroll(-80.0, false, &at(6010));
        settle(&mut island, 6020, "voice-14-copied");
        press(&mut island, |a| *a == Action::Talk(Press::New), &at(8000));
        assert!(methods(&mut island).contains(&"NewChat"));
        settle(&mut island, 8010, "voice-15-new");
        press(&mut island, |a| *a == Action::Talk(Press::Undo), &at(10000));
        assert!(methods(&mut island).contains(&"UndoNewChat"));
    }

    #[test]
    fn what_is_missing_is_put_right_from_the_island() {
        let mut island = talks(Settings::default());
        island.hear(Said::Toggle("assistant".into()), &at(0));
        said(
            &mut island,
            r#"{"phase":"error","error":"Claude is signed out","hint":"Sign in, then ask again.","sign_in":true,"provider":"claude","turn":3,"step":5}"#,
            &at(100),
        );
        settle(&mut island, 110, "voice-16-error");
        press(
            &mut island,
            |a| *a == Action::Talk(Press::SignIn),
            &at(3000),
        );
        assert!(
            matches!(&deeds(&mut island)[..], [(_, Deed::SignIn { ai, .. })] if ai == "claude")
        );
        // With the assistant off there is no way to it.
        let mut off = talks(Settings {
            voice_assistant: false,
            ..Settings::default()
        });
        off.hear(Said::Toggle("assistant".into()), &at(0));
        assert_eq!(off.view(), View::Closed);
    }
    #[test]
    fn glass_is_cut_to_the_island() {
        for (shape, tint) in [(Shape::Notch, 0), (Shape::Pill, 100)] {
            let mut island = talks(Settings {
                island_theme: Theme::Glass,
                island_shape: shape,
                glass_tint: tint,
                system_enabled: true,
                ..Settings::default()
            });
            // Without a blur behind it words could not be read.
            assert_eq!(island.smoke(), None);
            island.blurs = true;
            let name = format!("glass-{shape:?}");
            settle(&mut island, 0, &format!("{name}-closed"));
            let whole = island.face.whole(scale());
            assert!(!whole.is_empty());
            island.hear(Said::Toggle("home".into()), &at(0));
            settle(&mut island, 0, &format!("{name}-home"));
            let (bounds, _) = picture(&mut island, &at(5000));
            let whole = island.face.whole(1.0);
            for [x, y, w, h] in &whole {
                assert!(*x as f32 >= bounds.x && (x + w) as f32 <= bounds.right());
                assert!(*y as f32 >= bounds.y && (y + h) as f32 <= bounds.bottom());
            }
            let area: i32 = whole.iter().map(|[_, _, w, h]| w * h).sum();
            assert!(area as f32 > 0.9 * bounds.w * bounds.h);
            // Its middle is see-through, its rows of buttons are not much more.
            let (w, h) = (WIDTH as usize, HEIGHT as usize);
            let mut pixels = vec![0; w * h * 4];
            let part = [0, 0, w as u32, h as u32];
            island.face.put(&mut pixels, w * 4, part, island.smoke());
            let inside = (bounds.bottom() as usize - 6) * w + w / 2;
            assert!((130..240).contains(&pixels[inside * 4 + 3]));
            press(&mut island, |a| *a == Action::Show(Page::System), &at(5000));
            settle(&mut island, 5010, &format!("{name}-system"));
        }
    }
}

// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 zickrian

//! What the island says on its own for a moment, as `docs/product-spec.md` §6 has it.

use std::sync::Arc;
use std::time::{Duration, Instant};

use isle_core::osd::{self, Fill, Glyph, Reading};
use isle_core::pomodoro::{Phase, PomodoroView, Transition};
use isle_core::timer;
use jiff::civil::DateTime;
use jiff::tz::TimeZone;
use tiny_skia::Pixmap;

use crate::bus::{Body, Call};
use crate::canvas::{BLUE, GREEN, RED, Rect, Rgb, WHITE, figures, style};
use crate::model::{Event, NowPlaying, Phone, Reminder, SystemEvent};
use crate::notes::{Note, Rank};
use crate::pages::{Action, Cx, Draw, Page, music, pill};
use crate::settings::Settings;

const SHORT: Duration = Duration::from_millis(2600);
const LONG: Duration = Duration::from_secs(8);
const NOTICE: Duration = Duration::from_secs(4);
/// A reminder or an event stays until someone has had this long to see it.
const STICKY: Duration = Duration::from_secs(20);
/// A notification that isn't kept anywhere.
const PASSING: Duration = Duration::from_millis(2500);
/// More notifications than this waiting come as one.
pub const NOTES_WAITING: usize = 3;

pub const HEIGHT: f32 = 50.0;
const BADGE: f32 = 30.0;
const PAD: f32 = 12.0;
const MOST: f32 = 400.0;

/// What an alert is of: one of the same kind takes the place of the one before.
#[derive(Debug, Clone, PartialEq)]
pub enum Kind {
    Power,
    Network,
    Device(String),
    Song,
    Timer,
    Reminder(u64),
    Event(u64),
    /// The volume or the brightness.
    Level,
    Note(u32),
    /// Notifications that waited, as one.
    Notes(Vec<u32>),
    /// A phone asks to connect.
    Phone(String),
    /// Files came from a phone: how many so far.
    Received(usize),
    Sharing,
    Saved,
    /// An AI plan's limit: whose and which.
    Limit(String, String),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Badge {
    Icon(&'static str, Option<Rgb>),
    /// A device that connected, in a ring of its battery.
    Device(&'static str, Option<f64>),
    /// The song's cover.
    Cover,
    /// A notification's picture, or its app's icon.
    Picture(Arc<Pixmap>),
    /// The volume's speaker, its waves as loud as it is.
    Speaker,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Alert {
    pub kind: Kind,
    pub badge: Badge,
    pub title: String,
    pub subtitle: String,
    pub value: Option<String>,
    pub level: Option<Reading>,
    /// The last is the main one.
    pub buttons: Vec<(&'static str, Action)>,
    pub length: Duration,
    /// Its time runs only while someone is at the computer.
    pub sticky: bool,
    /// It takes the place of what is on show instead of waiting.
    pub instant: bool,
    /// Said even during Do Not Disturb.
    pub urgent: bool,
    /// The page it opens.
    pub page: Page,
    /// What isled is told once it was seen.
    pub seen: Option<Call>,
    pub chime: bool,
}

impl Alert {
    fn new(
        kind: Kind,
        badge: Badge,
        title: impl Into<String>,
        subtitle: impl Into<String>,
    ) -> Self {
        Self {
            kind,
            badge,
            title: title.into(),
            subtitle: subtitle.into(),
            value: None,
            level: None,
            buttons: Vec::new(),
            length: SHORT,
            sticky: false,
            instant: false,
            urgent: false,
            page: Page::Home,
            seen: None,
            chime: false,
        }
    }

    /// Stale in a moment: it is dropped where another would wait.
    pub fn passes(&self) -> bool {
        self.kind == Kind::Level
    }

    /// Whether Do Not Disturb keeps it away: what the apps, the computer and the calendar say, but not what the user
    /// asked to be told or does themselves.
    pub fn disturbs(&self) -> bool {
        use Kind::*;
        !self.urgent
            && matches!(
                self.kind,
                Power
                    | Network
                    | Device(_)
                    | Event(_)
                    | Note(_)
                    | Notes(_)
                    | Limit(..)
                    | Received(_)
                    | Sharing
                    | Saved
            )
    }

    /// Whether the pointer resting on it holds it to be read, instead of opening the island over it.
    pub fn holds(&self) -> bool {
        !self.buttons.is_empty()
    }
}

pub fn of_level(reading: Reading) -> Alert {
    let badge = match reading.speaker {
        Some(_) => Badge::Speaker,
        None => Badge::Icon("sun-symbolic", None),
    };
    let mut alert = Alert::new(Kind::Level, badge, reading.title, &reading.subtitle);
    alert.length = Duration::from_millis(osd::OSD_MS.into());
    alert.instant = true;
    if reading.speaker.is_some() {
        alert.page = Page::Music;
    }
    alert.level = Some(reading);
    alert
}

pub fn of_note(note: Note, settings: &Settings) -> Alert {
    let critical = note.rank == Rank::Critical;
    let badge = match note.picture {
        Some(picture) => Badge::Picture(picture),
        None => Badge::Icon("bell", critical.then_some(RED)),
    };
    let mut alert = Alert::new(Kind::Note(note.id), badge, note.title, note.body);
    alert.length = if critical {
        STICKY
    } else if note.passing {
        PASSING
    } else {
        Duration::from_secs(settings.notification_seconds.into())
    };
    alert.sticky = true;
    alert.page = Page::Notifications;
    alert.instant = critical;
    alert.urgent = critical;
    alert
}

/// The notifications `ids` as one, once they are too many to come one by one.
pub fn of_notes(ids: Vec<u32>, settings: &Settings) -> Alert {
    let title = format!("{} new notifications", ids.len());
    let badge = Badge::Icon("bell", None);
    let mut alert = Alert::new(Kind::Notes(ids), badge, title, "Hover to read them");
    alert.page = Page::Notifications;
    alert.length = Duration::from_secs(settings.notification_seconds.into());
    alert.sticky = true;
    alert
}

/// A limit of an AI plan that is nearly used up; `when` it resets.
pub fn of_limit(plan: String, limit: &str, percent: f64, when: &str, settings: &Settings) -> Alert {
    let critical = percent.round() >= f64::from(settings.usage_critical);
    let subtitle = if when.is_empty() {
        limit.to_owned()
    } else {
        format!("{limit} \u{b7} resets {when}")
    };
    let kind = Kind::Limit(plan.clone(), limit.to_owned());
    let badge = Badge::Icon("gauge", critical.then_some(RED));
    let mut alert = Alert::new(kind, badge, plan, subtitle);
    alert.value = Some(format!("{:.0}%", percent.round()));
    alert.length = STICKY;
    alert.page = Page::Usage;
    alert
}

/// A phone asks to connect: the code its page shows is to be the same.
pub fn of_phone(phone: &Phone) -> Alert {
    let answer = |on| crate::pages::call("Share1", "Answer", Body::TextFlag(phone.id.clone(), on));
    let title = format!("Allow {}?", phone.device);
    let line = format!("Code {} \u{b7} {}", phone.code, phone.address);
    let badge = Badge::Icon("smartphone-symbolic", None);
    let mut alert = Alert::new(Kind::Phone(phone.id.clone()), badge, title, line);
    alert.buttons = vec![("Deny", answer(false)), ("Allow", answer(true))];
    alert.length = STICKY;
    alert.sticky = true;
    alert.instant = true;
    alert.page = Page::Shelf;
    alert
}

/// `name` came from a phone, the last of `count`.
pub fn of_received(name: String, count: usize) -> Alert {
    let badge = Badge::Icon("smartphone-symbolic", Some(GREEN));
    let mut alert = if count > 1 {
        let title = format!("{count} files from your phone");
        Alert::new(Kind::Received(count), badge, title, "On the shelf")
    } else {
        let line = "From your phone \u{b7} on the shelf";
        Alert::new(Kind::Received(count), badge, name, line)
    };
    alert.length = NOTICE;
    alert.page = Page::Shelf;
    alert
}

pub fn of_network_gone() -> Alert {
    let badge = Badge::Icon("smartphone-symbolic", None);
    let line = "This computer\u{2019}s network changed";
    let mut alert = Alert::new(Kind::Sharing, badge, "Phone sharing stopped", line);
    alert.length = NOTICE;
    alert
}

/// A file of the shelf's was saved into Downloads, or why not.
pub fn of_saved(done: Result<std::path::PathBuf, String>) -> Alert {
    let mut alert = match done {
        Ok(path) => {
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            let badge = Badge::Icon("save-symbolic", Some(GREEN));
            let mut alert = Alert::new(Kind::Saved, badge, "Saved to Downloads", name);
            let folder = path.parent().unwrap_or(&path);
            let show = Action::OpenFile(crate::files::uri(folder));
            alert.buttons = vec![("Show", show)];
            alert
        }
        Err(why) => {
            let badge = Badge::Icon("warning-symbolic", Some(RED));
            Alert::new(Kind::Saved, badge, "Couldn\u{2019}t save to Downloads", why)
        }
    };
    alert.length = NOTICE;
    alert
}

/// How a level on show moves: its bar, and the speaker's waves.
#[derive(Debug, Clone)]
pub struct Moving {
    fill: Fill,
    glyph: Glyph,
}

impl Moving {
    /// Towards `reading`, from how it stood (`before`) or, just shown, from nothing.
    pub fn towards(reading: &Reading, before: Option<&Self>, now: Instant) -> Self {
        let speaker = reading.speaker.unwrap_or_default();
        Self {
            fill: Fill {
                to: reading.level,
                from: before.map_or(0.0, |before| before.fill.at(now)),
                since: now,
                fresh: before.is_none(),
            },
            glyph: Glyph {
                now: speaker,
                was: before.map_or(speaker, |before| before.glyph.now),
                since: now,
                fresh: before.is_none(),
            },
        }
    }

    pub fn done(&self, now: Instant) -> bool {
        now.saturating_duration_since(self.fill.since) >= osd::moves_for()
    }
}

/// What `event` is worth saying, if its switch is on. A connection found again is told by `None` and
/// `takes_back`.
pub fn of_system(event: &SystemEvent, settings: &Settings) -> Option<Alert> {
    let percent = |p: f64| Some(format!("{p:.0}%"));
    let on = |on: bool, alert: Alert| on.then_some(alert);
    match event {
        SystemEvent::Power {
            plugged,
            percent: p,
        } => {
            let (icon, title, line) = if *plugged {
                ("bolt", "Charging", "Charger connected")
            } else {
                ("battery-symbolic", "On Battery", "Charger disconnected")
            };
            let badge = Badge::Icon(icon, plugged.then_some(GREEN));
            let mut alert = Alert::new(Kind::Power, badge, title, line);
            alert.value = percent(*p);
            on(settings.alert_power, alert)
        }
        // Always: the work is about to be lost.
        SystemEvent::BatteryLow { percent: p } => {
            let badge = Badge::Icon("battery-low-symbolic", Some(RED));
            let mut alert = Alert::new(
                Kind::Power,
                badge,
                "Low Battery",
                "Plug in your charger soon",
            );
            alert.value = percent(*p);
            alert.length = LONG;
            alert.urgent = true;
            Some(alert)
        }
        SystemEvent::BatteryFull => {
            let badge = Badge::Icon("bolt", Some(GREEN));
            let mut alert = Alert::new(Kind::Power, badge, "Fully Charged", "");
            alert.value = percent(100.0);
            on(settings.alert_power, alert)
        }
        SystemEvent::Network { connected: false } => on(
            settings.alert_network,
            Alert::new(
                Kind::Network,
                Badge::Icon("wifi-off-symbolic", None),
                "Offline",
                "The network connection was lost",
            ),
        ),
        SystemEvent::Bluetooth {
            connected: true,
            device,
        } => {
            let badge = Badge::Device(crate::icons::device(&device.icon), device.battery);
            let mut alert = Alert::new(
                Kind::Device(device.path.clone()),
                badge,
                &device.name,
                "Connected",
            );
            alert.value = device.battery.and_then(percent);
            alert.page = Page::Devices;
            on(settings.alert_bluetooth, alert)
        }
        SystemEvent::BluetoothLow { device } => {
            let badge = Badge::Icon(crate::icons::device(&device.icon), Some(RED));
            let mut alert = Alert::new(
                Kind::Device(device.path.clone()),
                badge,
                &device.name,
                "Low battery",
            );
            alert.value = device.battery.and_then(percent);
            alert.length = LONG;
            alert.urgent = true;
            alert.page = Page::Devices;
            on(settings.alert_bluetooth_battery, alert)
        }
        _ => None,
    }
}

/// The alert `event` makes untrue: back online, or a device gone.
pub fn takes_back(event: &SystemEvent) -> Option<Kind> {
    match event {
        SystemEvent::Network { connected: true } => Some(Kind::Network),
        SystemEvent::Bluetooth {
            connected: false,
            device,
        } => Some(Kind::Device(device.path.clone())),
        _ => None,
    }
}

pub fn of_song(song: &NowPlaying) -> Alert {
    let mut alert = Alert::new(Kind::Song, Badge::Cover, &song.title, &song.artist);
    alert.page = Page::Music;
    alert
}

/// The end of `finished`, as `Pomodoro1.PhaseFinished` names it.
pub fn of_phase(finished: &str, next: &str, view: &PomodoroView) -> Option<Alert> {
    let phase = |name: &str| serde_json::from_value::<Phase>(name.into()).ok();
    let transition = Transition {
        finished: phase(finished)?,
        next: phase(next)?,
    };
    let (title, line, button) = timer::finished(transition, view);
    let mut alert = Alert::new(Kind::Timer, Badge::Icon("timer-fill", None), title, line);
    alert.buttons.extend(button.map(|words| {
        let start = crate::pages::call("Pomodoro1", "Start", Body::None);
        (words, start)
    }));
    alert.length = LONG;
    alert.page = Page::Timer;
    alert.chime = true;
    Some(alert)
}

pub fn of_reminder(reminder: &Reminder) -> Alert {
    let mut alert = Alert::new(
        Kind::Reminder(reminder.id),
        Badge::Icon("bell", None),
        &reminder.text,
        "Reminder",
    );
    alert.length = LONG;
    alert.sticky = true;
    alert.page = Page::Reminders;
    alert.chime = true;
    alert.seen = Some(Call {
        interface: "Reminders1",
        method: "Dismiss",
        body: Body::Id(reminder.id),
    });
    alert
}

/// One event's alarm: `minutes` before it (0: as it starts), at `at_ms`.
#[derive(Debug, Clone, PartialEq)]
pub struct Alarm<'a> {
    pub at_ms: i64,
    pub minutes: u32,
    pub event: &'a Event,
}

/// An alarm the computer slept through is said this late at most.
const LATE_MS: i64 = 60_000;

/// Every alarm of `events` after `from` (ms since 1970), soonest first: `minutes` before each event with a time, and
/// at its start.
pub fn alarms<'a>(events: &'a [Event], from: i64, minutes: u32, tz: &TimeZone) -> Vec<Alarm<'a>> {
    let mut all: Vec<Alarm> = events
        .iter()
        .filter_map(|event| Some((event, starts(event, tz)?)))
        .flat_map(|(event, start)| {
            let before = (minutes > 0).then(|| Alarm {
                at_ms: start - i64::from(minutes) * 60_000,
                minutes,
                event,
            });
            let now = Alarm {
                at_ms: start,
                minutes: 0,
                event,
            };
            before.into_iter().chain([now])
        })
        .filter(|alarm| alarm.at_ms > from)
        .collect();
    all.sort_by_key(|alarm| alarm.at_ms);
    all
}

/// When `event` starts (ms since 1970); none for one that lasts all day.
fn starts(event: &Event, tz: &TimeZone) -> Option<i64> {
    let start: DateTime = format!("{}T{}:00", event.date, event.start.as_ref()?)
        .parse()
        .ok()?;
    Some(
        start
            .to_zoned_datetime(tz.clone())
            .ok()?
            .timestamp()
            .as_millisecond(),
    )
}

impl Alarm<'_> {
    /// Whether it is too late to say at `now_ms`: the one before once the event started, the one at the start a
    /// minute after.
    pub fn stale(&self, now_ms: i64) -> bool {
        let late = if self.minutes > 0 {
            i64::from(self.minutes) * 60_000
        } else {
            LATE_MS
        };
        now_ms - self.at_ms >= late
    }

    pub fn alert(&self, hours: String) -> Alert {
        let title = match self.minutes {
            0 => format!("{} now", self.event.title),
            n => format!("{} in {n} min", self.event.title),
        };
        let badge = Badge::Icon("calendar-fill", Some(BLUE));
        let mut alert = Alert::new(Kind::Event(self.event.id), badge, title, hours);
        alert.length = STICKY;
        alert.sticky = true;
        alert.page = Page::Calendar;
        alert
    }
}

const TITLE: crate::canvas::Style = style(14.0, 600);
const LINE: crate::canvas::Style = style(12.0, 400);
const VALUE: crate::canvas::Style = figures(17.0, 600);
const PERCENT: crate::canvas::Style = figures(12.0, 600);
const BAR: f32 = osd::LEVEL_WIDTH as f32;
/// Room for "100%", so the bar stands still as the figure grows.
const PERCENT_ROOM: f32 = 34.0;

/// How wide it is, all its words shown where there is room.
pub fn width(c: &mut Draw, alert: &Alert) -> f32 {
    let words = c
        .measure(&alert.title, TITLE)
        .max(c.measure(&alert.subtitle, LINE));
    let mut width = PAD + BADGE + 12.0 + words + PAD + 6.0;
    if let Some(value) = &alert.value {
        width += c.measure(value, VALUE) + 24.0;
    }
    if alert.level.is_some() {
        width += BAR + 8.0 + PERCENT_ROOM + 16.0;
    }
    for (button, _) in &alert.buttons {
        width += c.measure(button, style(12.0, 600)) + 26.0 + 6.0;
    }
    if !alert.buttons.is_empty() {
        width += 10.0;
    }
    let least = match alert.kind {
        Kind::Song => 300.0,
        Kind::Note(_) | Kind::Notes(_) => 290.0,
        _ => 220.0,
    };
    width.clamp(least, MOST)
}

/// `moving`: how its level stands now, for one that has a level.
pub fn draw(
    c: &mut Draw,
    cx: &Cx,
    alert: &Alert,
    moving: Option<&Moving>,
    area: Rect,
    now: Instant,
) {
    let badge = Rect::new(area.x + PAD, area.cy() - BADGE / 2.0, BADGE, BADGE);
    match &alert.badge {
        Badge::Cover => music::cover(c, cx, badge, 7.0),
        Badge::Picture(picture) => c.picture(picture, badge, 7.0),
        Badge::Speaker => {
            c.fill(badge, BADGE / 2.0, WHITE, 0.14);
            if let Some(moving) = moving {
                speaker(c, &moving.glyph, badge, now);
            }
        }
        Badge::Icon(icon, rgb) => {
            let (back, alpha) = rgb.map_or((WHITE, 0.14), |rgb| (rgb, 0.22));
            c.fill(badge, BADGE / 2.0, back, alpha);
            c.icon(
                icon,
                badge.cx(),
                badge.cy(),
                16.0,
                rgb.unwrap_or(WHITE),
                1.0,
            );
        }
        Badge::Device(icon, battery) => {
            c.circle(badge.cx(), badge.cy(), BADGE / 2.0 - 1.25, 2.5, GREEN, 0.25);
            let share = battery.map_or(1.0, |b| b as f32 / 100.0);
            c.arc(
                badge.cx(),
                badge.cy(),
                BADGE / 2.0 - 1.25,
                2.5,
                share,
                GREEN,
                1.0,
            );
            c.icon(icon, badge.cx(), badge.cy(), 15.0, WHITE, 1.0);
        }
    }
    let mut right = area.right() - PAD - 6.0;
    for (i, (words, action)) in alert.buttons.iter().rev().enumerate() {
        let wide = c.measure(words, style(12.0, 600)) + 26.0;
        right -= if i == 0 { wide - 4.0 } else { wide };
        // One that turns another down stands out from it.
        let main = i == 0 && alert.buttons.len() > 1;
        pill(c, words, right, area.cy(), main, action.clone());
        right -= 6.0;
    }
    if !alert.buttons.is_empty() {
        right -= 6.0;
    }
    if let (Some(reading), Some(moving)) = (&alert.level, moving) {
        c.ending(&reading.text, PERCENT, right, area.cy(), WHITE, 1.0);
        right -= PERCENT_ROOM + 8.0;
        let bar = Rect::new(right - BAR, area.cy() - 2.5, BAR, 5.0);
        c.fill(bar, 2.5, WHITE, 0.18);
        let filled = BAR * moving.fill.at(now) as f32;
        if filled > 0.5 {
            // Never narrower than it is round.
            let filled = Rect {
                w: filled.max(5.0),
                ..bar
            };
            c.fill(filled, 2.5, WHITE, 1.0);
        }
        right -= BAR + 14.0;
    }
    if let Some(value) = &alert.value {
        right -= c.ending(value, VALUE, right, area.cy(), WHITE, 1.0) + 14.0;
    }
    let x = badge.right() + 12.0;
    let one = alert.subtitle.is_empty();
    let first = area.cy() - if one { 0.0 } else { 8.5 };
    c.fitted(&alert.title, TITLE, x, first, right - x, WHITE, 1.0);
    c.fitted(
        &alert.subtitle,
        LINE,
        x,
        area.cy() + 9.5,
        right - x,
        WHITE,
        0.55,
    );
}

/// The speaker, slashed while muted, and a wave a third of the volume.
fn speaker(c: &mut Draw, glyph: &Glyph, badge: Rect, now: Instant) {
    const WAVES: [&str; 3] = [
        "speaker-wave-1-symbolic",
        "speaker-wave-2-symbolic",
        "speaker-wave-3-symbolic",
    ];
    const SIZE: f32 = 16.0;
    let (body, off) = glyph.bodies(now);
    let mut part = |name: &'static str, alpha: f64, scale: f64| {
        if alpha > 0.0 {
            // A wave grows out from the speaker's cone, left of the middle.
            let x = badge.cx() - 0.05 * SIZE * (1.0 - scale as f32);
            c.icon(
                name,
                x,
                badge.cy(),
                SIZE * scale as f32,
                WHITE,
                alpha as f32,
            );
        }
    };
    part("speaker-0-symbolic", body, 1.0);
    part("speaker-off-symbolic", off, 1.0);
    for (index, name) in (0..).zip(WAVES) {
        let (alpha, scale) = glyph.wave(index, now);
        part(name, alpha, scale);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Device;

    fn event(start: Option<&str>) -> Event {
        Event {
            id: 1,
            title: "Standup".into(),
            date: "2026-12-22".into(),
            start: start.map(Into::into),
            end: None,
        }
    }

    #[test]
    fn an_event_is_said_before_it_and_as_it_starts() {
        let tz = TimeZone::UTC;
        let events = [event(Some("09:00"))];
        let start: i64 = "2026-12-22T09:00:00Z"
            .parse::<jiff::Timestamp>()
            .unwrap()
            .as_millisecond();
        let all = alarms(&events, start - 3_600_000, 5, &tz);
        let at: Vec<i64> = all.iter().map(|alarm| start - alarm.at_ms).collect();
        assert_eq!(at, [300_000, 0]);
        assert_eq!(all[0].alert(String::new()).title, "Standup in 5 min");
        assert_eq!(all[1].alert(String::new()).title, "Standup now");
        // Slept through: "in 5 min" is no longer true once it started.
        assert!(!all[0].stale(start - 1));
        assert!(all[0].stale(start));
        assert!(all[1].stale(start + 60_000));
        assert_eq!(alarms(&events, start, 5, &tz), []);
        assert_eq!(alarms(&[event(None)], 0, 5, &tz), []);
        assert_eq!(alarms(&events, 0, 0, &tz).len(), 1);
    }

    #[test]
    fn a_switch_off_says_nothing_but_a_low_battery_always_does() {
        let settings = Settings {
            alert_power: false,
            alert_bluetooth: false,
            ..Settings::default()
        };
        let plugged = SystemEvent::Power {
            plugged: true,
            percent: 76.0,
        };
        assert_eq!(of_system(&plugged, &settings), None);
        assert!(of_system(&plugged, &Settings::default()).is_some());
        assert!(of_system(&SystemEvent::BatteryLow { percent: 10.0 }, &settings).is_some());
        let buds = SystemEvent::Bluetooth {
            connected: true,
            device: Device::default(),
        };
        assert_eq!(of_system(&buds, &settings), None);
        let back = SystemEvent::Network { connected: true };
        assert_eq!(of_system(&back, &settings), None);
        assert_eq!(takes_back(&back), Some(Kind::Network));
    }

    #[test]
    fn a_phase_s_end_is_read_by_its_name() {
        let view = timer::idle_view(&Default::default());
        let alert = of_phase("focus", "short_break", &view).unwrap();
        assert_eq!(alert.title, "Focus session done");
        assert!(!alert.buttons.is_empty());
        assert!(of_phase("nap", "focus", &view).is_none());
    }
}

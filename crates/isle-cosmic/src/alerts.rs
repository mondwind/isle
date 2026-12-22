// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 zickrian

//! What the island says on its own for a moment, as `docs/product-spec.md` §6 has it.

use std::time::Duration;

use isle_core::pomodoro::{Phase, PomodoroView, Transition};
use isle_core::timer;
use jiff::civil::DateTime;
use jiff::tz::TimeZone;

use crate::bus::{Body, Call};
use crate::canvas::{BLUE, GREEN, RED, Rect, Rgb, WHITE, figures, style};
use crate::model::{Event, NowPlaying, Reminder, SystemEvent};
use crate::pages::{Action, Cx, Draw, Page, music, pill};
use crate::settings::Settings;

const SHORT: Duration = Duration::from_millis(2600);
const LONG: Duration = Duration::from_secs(8);
/// A reminder or an event stays until someone has had this long to see it.
const STICKY: Duration = Duration::from_secs(20);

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
}

#[derive(Debug, Clone, PartialEq)]
pub enum Badge {
    Icon(&'static str, Option<Rgb>),
    /// A device that connected, in a ring of its battery.
    Device(&'static str, Option<f64>),
    /// The song's cover.
    Cover,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Alert {
    pub kind: Kind,
    pub badge: Badge,
    pub title: String,
    pub subtitle: String,
    pub value: Option<String>,
    pub button: Option<(&'static str, Call)>,
    pub length: Duration,
    /// Its time runs only while someone is at the computer.
    pub sticky: bool,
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
            button: None,
            length: SHORT,
            sticky: false,
            page: Page::Home,
            seen: None,
            chime: false,
        }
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
    alert.button = button.map(|words| {
        let start = Call {
            interface: "Pomodoro1",
            method: "Start",
            body: Body::None,
        };
        (words, start)
    });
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

/// How wide it is, all its words shown where there is room.
pub fn width(c: &mut Draw, alert: &Alert) -> f32 {
    let words = c
        .measure(&alert.title, TITLE)
        .max(c.measure(&alert.subtitle, LINE));
    let mut width = PAD + BADGE + 12.0 + words + PAD + 6.0;
    if let Some(value) = &alert.value {
        width += c.measure(value, VALUE) + 24.0;
    }
    if let Some((button, _)) = &alert.button {
        width += c.measure(button, style(12.0, 600)) + 26.0 + 16.0;
    }
    let least = if alert.kind == Kind::Song {
        300.0
    } else {
        220.0
    };
    width.clamp(least, MOST)
}

pub fn draw(c: &mut Draw, cx: &Cx, alert: &Alert, area: Rect) {
    let badge = Rect::new(area.x + PAD, area.cy() - BADGE / 2.0, BADGE, BADGE);
    match &alert.badge {
        Badge::Cover => music::cover(c, cx, badge, 7.0),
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
    if let Some((words, call)) = &alert.button {
        let wide = c.measure(words, style(12.0, 600)) + 26.0;
        right -= wide - 4.0;
        pill(
            c,
            words,
            right,
            area.cy(),
            false,
            Action::Call(call.clone()),
        );
        right -= 12.0;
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
        assert!(alert.button.is_some());
        assert!(of_phase("nap", "focus", &view).is_none());
    }
}

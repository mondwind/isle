// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 zickrian

//! The focus timer: its ring, where it is in the round, and what starts and stops it.

use isle_core::pomodoro::{Phase, PomodoroView};
use isle_core::timer::{self, PRESETS};

use super::{Action, Cx, Draw, call, pill};
use crate::bus::Body;
use crate::canvas::{GREEN, GREY, GREY_LIT, ORANGE, Rect, Rgb, WHITE, figures, style};

const RING: f32 = 124.0;
const LINE: f32 = 5.0;

/// The colour of what the timer is in.
pub fn ink(phase: Phase) -> Rgb {
    match phase {
        Phase::Idle | Phase::Focus => ORANGE,
        Phase::ShortBreak | Phase::LongBreak => GREEN,
    }
}

/// How much of the phase is left, 0 to 1.
pub fn share(view: &PomodoroView, now_ms: i64) -> f32 {
    if view.phase == Phase::Idle || view.duration_ms <= 0 {
        return 1.0;
    }
    (timer::remaining(view, now_ms) as f64 / view.duration_ms as f64) as f32
}

/// The button that starts, pauses or goes on.
pub fn main_action(view: &PomodoroView) -> (&'static str, Action) {
    if view.running {
        ("Pause", call("Pomodoro1", "Pause", Body::None))
    } else if view.phase == Phase::Idle || view.started_at_ms.is_none() {
        ("Start", call("Pomodoro1", "Start", Body::None))
    } else {
        ("Resume", call("Pomodoro1", "Start", Body::None))
    }
}

pub fn ring(c: &mut Draw, view: &PomodoroView, now_ms: i64, x: f32, cy: f32, side: f32) {
    let (line, radius) = (LINE * side / RING + 0.8, side / 2.0 - LINE / 2.0);
    let ink = ink(view.phase);
    c.circle(x + side / 2.0, cy, radius, line, ink, 0.16);
    c.arc(
        x + side / 2.0,
        cy,
        radius,
        line,
        share(view, now_ms),
        ink,
        1.0,
    );
}

pub fn draw(c: &mut Draw, cx: &mut Cx, area: Rect) {
    let config = &cx.model.timer_config;
    let idle = timer::idle_view(config);
    let view = cx.model.timer.as_ref().unwrap_or(&idle);
    let left = timer::remaining(view, cx.now_ms);

    ring(c, view, cx.now_ms, area.x + 8.0, area.cy(), RING);
    let middle = area.x + 8.0 + RING / 2.0;
    c.centred(
        &timer::clock(left),
        figures(26.0, 600),
        middle,
        area.cy() - 5.0,
        WHITE,
        1.0,
    );
    c.centred(
        timer::phase_name(view.phase),
        style(12.0, 500),
        middle,
        area.cy() + 18.0,
        WHITE,
        0.55,
    );

    let x = area.x + 8.0 + RING + 32.0;
    let mut y = area.y + 20.0;
    let round = timer::round_of(view);
    c.text(
        &format!("Session {} of {}", round.now, round.total),
        style(17.0, 600),
        x,
        y,
        WHITE,
        1.0,
    );
    for i in 0..round.total.min(12) {
        let at = area.right() - 6.0 - (round.total.min(12) - 1 - i) as f32 * 15.0;
        let (rgb, alpha) = if i < round.done {
            (ORANGE, 1.0)
        } else if round.working && i == round.done {
            (ORANGE, 0.5)
        } else {
            (WHITE, 0.18)
        };
        c.dot(at, y, 7.0, rgb, alpha);
    }
    y += 23.0;
    let ends = view
        .running
        .then(|| timer::ends_at(cx.at, left, cx.hours.twelve));
    c.fitted(
        &timer::round_note(view, config, ends.as_deref()),
        style(12.0, 400),
        x,
        y,
        area.right() - x,
        WHITE,
        0.55,
    );

    let y = area.bottom() - 18.0;
    let (words, action) = main_action(view);
    let mut at = x + pill(c, words, x, y, true, action) + 8.0;
    if view.phase == Phase::Idle {
        // The lengths, while no session has them.
        let y = y - 40.0;
        let mut at = x;
        for (i, (work, rest)) in PRESETS.into_iter().enumerate() {
            let words = format!("{work} / {rest}");
            let set = figures(12.0, 600);
            let width = c.measure(&words, set) + 24.0;
            let rect = Rect::new(at, y - 13.0, width, 26.0);
            let mut chosen = config.clone();
            (chosen.focus_minutes, chosen.short_break_minutes) = (work, rest);
            let json = serde_json::to_string(&chosen).unwrap_or_default();
            let lit = c.target(rect, call("Pomodoro1", "SetConfig", Body::Text(json)));
            if timer::preset_of(config) == Some(i) {
                c.fill(rect, 13.0, ORANGE, 0.22);
                c.centred(&words, set, rect.cx(), y, ORANGE, 1.0);
            } else {
                c.fill(rect, 13.0, if lit { GREY_LIT } else { GREY }, 1.0);
                c.centred(&words, set, rect.cx(), y, WHITE, 0.85);
            }
            at += width + 6.0;
        }
    } else {
        at += pill(
            c,
            "Skip",
            at,
            y,
            false,
            call("Pomodoro1", "Skip", Body::None),
        ) + 8.0;
        pill(
            c,
            "Reset",
            at,
            y,
            false,
            call("Pomodoro1", "Stop", Body::None),
        );
    }
}

// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 zickrian

//! How much of the user's AI plans is used: one plan at a time, as isled read it.

use super::{Action, Cx, Draw, clock_of, empty};
use crate::canvas::{ORANGE, RED, Rect, Rgb, WHITE, figures, style};
use crate::model::{Limit, Plan};
use crate::settings::Settings;

/// Isle's own order (pageOrder.js's `PROVIDER_ORDER`).
const ORDER: [&str; 6] = ["claude", "codex", "grok", "agy", "opencode", "qwen"];
/// The most limits a plan shows.
const LIMITS: usize = 3;

/// A plan's own id, without the pool: "agy-argon" is Antigravity's.
fn own(id: &str) -> &str {
    id.split('-').next().unwrap_or(id)
}

/// Each AI's colour, as its mark has it (palette.js's `AI`).
pub fn ink(id: &str) -> Rgb {
    match own(id) {
        "claude" => [0.851, 0.467, 0.341],
        "codex" => [0.063, 0.639, 0.498],
        "agy" => [0.192, 0.525, 1.0],
        "qwen" => [0.412, 0.314, 0.937],
        _ => [0.929, 0.941, 0.961],
    }
}

pub fn logo(id: &str) -> &'static str {
    match own(id) {
        "claude" => "claude",
        "codex" => "openai",
        "grok" => "grok",
        "agy" => "agy",
        "opencode" => "opencode",
        "qwen" => "qwen",
        _ => "gauge",
    }
}

/// The plans on the page, in Isle's order.
pub fn plans<'a>(plans: &'a [Plan], settings: &Settings) -> Vec<&'a Plan> {
    if !settings.usage_enabled {
        return Vec::new();
    }
    let place = |plan: &&Plan| {
        let at = ORDER.iter().position(|id| *id == own(&plan.id));
        at.unwrap_or(ORDER.len())
    };
    let mut all: Vec<&Plan> = plans.iter().collect();
    all.sort_by_key(place);
    all
}

/// "resets in 2h 15m", from how long there is left.
fn resets(at_ms: i64, now_ms: i64) -> String {
    let minutes = (at_ms - now_ms + 59_999) / 60_000;
    match (minutes / 1440, minutes / 60 % 24, minutes % 60) {
        _ if at_ms <= 0 => String::new(),
        _ if minutes <= 0 => "resets now".into(),
        (0, 0, m) => format!("resets in {m}m"),
        (0, h, 0) => format!("resets in {h}h"),
        (0, h, m) => format!("resets in {h}h {m}m"),
        (d, 0, _) => format!("resets in {d}d"),
        (d, h, _) => format!("resets in {d}d {h}h"),
    }
}

/// When a limit resets, for its alert: the time, with its day once that isn't within the next hours.
pub fn when(cx: &Cx, at_ms: i64) -> String {
    let time = clock_of(cx, at_ms);
    match at_ms - cx.now_ms {
        _ if at_ms <= 0 => String::new(),
        ..72_000_000 => time,
        _ => {
            let at = jiff::Timestamp::from_millisecond(at_ms).unwrap_or_default();
            let day = at
                .to_zoned_datetime(cx.tz.clone())
                .strftime("%a")
                .to_string();
            format!("{day} {time}")
        }
    }
}

pub fn draw(c: &mut Draw, cx: &mut Cx, area: Rect) {
    let all = plans(&cx.model.usage.providers, cx.settings);
    let shown = cx.ui.plan.min(all.len().saturating_sub(1));
    let Some(plan) = all.get(shown) else {
        return empty(
            c,
            area,
            "gauge",
            "No AI plan found",
            "Sign in to Claude Code, Codex or another one",
        );
    };
    let mut right = area.right();
    if all.len() > 1 {
        // A dot each at the right; the wheel turns them too.
        let step = 14.0;
        let top = area.cy() - (all.len() - 1) as f32 * step / 2.0;
        for i in 0..all.len() {
            let cy = top + i as f32 * step;
            let spot = Rect::round(right - 4.0, cy, 18.0, step);
            let lit = c.target(spot, Action::Plan(i));
            let alpha = if i == shown {
                1.0
            } else if lit {
                0.6
            } else {
                0.28
            };
            c.dot(right - 4.0, cy, 6.0, WHITE, alpha);
        }
        right -= 24.0;
    }

    let y = area.y + 12.0;
    c.drawing(logo(&plan.id), area.x + 9.0, y, 18.0);
    let mut x = area.x + 26.0;
    x += c.text(&plan.name, style(14.0, 600), x, y, WHITE, 1.0) + 8.0;
    x += c.text(&plan.plan, style(12.0, 500), x, y, WHITE, 0.5) + 14.0;
    let from_log = plan.note.starts_with("As of");
    let (said, rgb, alpha) = match plan.note.as_str() {
        note if !from_log && !note.is_empty() => (note.to_owned(), ORANGE, 1.0),
        _ if plan.updated_ms > 0 => {
            let word = if from_log { "As of" } else { "Updated" };
            let at = clock_of(cx, plan.updated_ms);
            (format!("{word} {at}"), WHITE, 0.45)
        }
        _ => (String::new(), WHITE, 0.45),
    };
    let set = style(12.0, 400);
    let wide = c.measure(&said, set).min(right - x);
    c.fitted(&said, set, right - wide, y, wide, rgb, alpha);

    if plan.windows.is_empty() {
        let words = if plan.empty.is_empty() {
            "No limits reported yet"
        } else {
            &plan.empty
        };
        let y = area.y + 40.0;
        c.paragraph(
            words,
            style(13.0, 400),
            area.x,
            y,
            right - area.x,
            3,
            WHITE,
            0.55,
        );
        return;
    }
    for (i, limit) in plan.windows.iter().take(LIMITS).enumerate() {
        let top = area.y + 36.0 + i as f32 * 39.0;
        let row = Rect::new(area.x, top, right - area.x, 32.0);
        draw_limit(c, cx, limit, ink(&plan.id), row);
    }
}

fn draw_limit(c: &mut Draw, cx: &Cx, limit: &Limit, ink: Rgb, row: Rect) {
    let y = row.y + 8.0;
    let percent = limit.percent.clamp(0.0, 100.0).round() as f32;
    let (rgb, instead) = weight(percent, cx.settings);
    c.text(&limit.label, style(13.0, 500), row.x, y, WHITE, 0.95);
    let words = format!("{percent:.0}%");
    let wide = c.ending(&words, figures(13.0, 600), row.right(), y, rgb, 1.0);
    c.ending(
        &resets(limit.resets_at_ms, cx.now_ms),
        figures(12.0, 400),
        row.right() - wide.max(34.0) - 10.0,
        y,
        WHITE,
        0.45,
    );
    let track = Rect::new(row.x, row.y + 21.0, row.w, 6.0);
    bar(c, track, percent, instead.unwrap_or(ink));
}

/// What `percent` is written in, and what its bar is in instead of the AI's colour once it is nearly used up.
pub fn weight(percent: f32, settings: &Settings) -> (Rgb, Option<Rgb>) {
    if percent >= settings.usage_critical as f32 {
        (RED, Some(RED))
    } else if percent >= settings.usage_warn as f32 {
        (ORANGE, None)
    } else {
        (WHITE, None)
    }
}

pub fn bar(c: &mut Draw, track: Rect, percent: f32, ink: Rgb) {
    c.fill(track, track.h / 2.0, WHITE, 0.1);
    if percent > 0.0 {
        let fill = Rect {
            w: (track.w * percent / 100.0).max(track.h),
            ..track
        };
        c.fill(fill, track.h / 2.0, ink, 1.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plans_come_in_isle_s_order_and_only_while_wanted() {
        let plan = |id: &str| Plan {
            id: id.into(),
            ..Plan::default()
        };
        let read = [
            plan("agy-argon"),
            plan("new"),
            plan("codex"),
            plan("claude"),
        ];
        let mut settings = Settings::default();
        let ids: Vec<&str> = plans(&read, &settings)
            .iter()
            .map(|p| p.id.as_str())
            .collect();
        assert_eq!(ids, ["claude", "codex", "agy-argon", "new"]);
        settings.usage_enabled = false;
        assert!(plans(&read, &settings).is_empty());
    }

    #[test]
    fn a_limit_says_when_it_resets() {
        let minute = 60_000;
        assert_eq!(resets(0, 5), "");
        assert_eq!(resets(minute * 135, 0), "resets in 2h 15m");
        assert_eq!(resets(minute * 12 - 10, 0), "resets in 12m");
        assert_eq!(resets(minute * 60 * 76, 0), "resets in 3d 4h");
        assert_eq!(resets(5, 9), "resets now");
    }

    #[test]
    fn every_logo_is_there() {
        for id in ORDER.into_iter().chain(["new"]) {
            assert!(crate::icons::svg(logo(id)).is_some(), "{id}");
        }
    }
}

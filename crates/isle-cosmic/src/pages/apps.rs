// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 zickrian

//! Where the time went: how long each app was in front today, in seven days and in thirty.

use super::{Action, Cx, Draw, Page, empty, list};
use crate::canvas::{GREY, Rect, WHITE, figures, style};
use crate::model::AppTime;

const BAR: f32 = 30.0;
const ROW: f32 = 28.0;
/// The bar of the app used most (px).
const LONGEST: f32 = 250.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Period {
    #[default]
    Today,
    Week,
    Month,
}

impl Period {
    const ALL: [(Period, &'static str, &'static str); 3] = [
        (Period::Today, "Today", "today"),
        (Period::Week, "7 days", "in 7 days"),
        (Period::Month, "30 days", "in 30 days"),
    ];
}

/// "1h 12m", "12m", or "<1m".
pub fn length(ms: i64) -> String {
    let minutes = ms / 60_000;
    match (minutes / 60, minutes % 60) {
        (0, 0) => "<1m".into(),
        (0, m) => format!("{m}m"),
        (h, 0) => format!("{h}h"),
        (h, m) => format!("{h}h {m}m"),
    }
}

pub fn draw(c: &mut Draw, cx: &mut Cx, area: Rect) {
    let apps: &[AppTime] = match cx.ui.period {
        Period::Today => &cx.model.apps.today,
        Period::Week => &cx.model.apps.week,
        Period::Month => &cx.model.apps.month,
    };
    let y = area.y + 12.0;
    let wide = c.text("App Usage", style(14.0, 600), area.x, y, WHITE, 1.0);
    let total: i64 = apps.iter().map(|app| app.ms.max(0)).sum();

    let set = style(12.0, 600);
    let widths = Period::ALL.map(|(_, name, _)| c.measure(name, set) + 22.0);
    let mut x = area.right() - widths.iter().sum::<f32>();
    let back = Rect::new(x - 2.0, y - 13.0, area.right() - x + 4.0, 26.0);
    c.fill(back, 13.0, GREY, 1.0);
    for ((period, name, during), wide_of) in Period::ALL.into_iter().zip(widths) {
        let rect = Rect::new(x, y - 11.0, wide_of, 22.0);
        let on = period == cx.ui.period;
        let lit = c.target(rect, Action::Period(period));
        if on {
            c.fill(rect, 11.0, WHITE, 0.22);
            if total > 0 {
                let words = format!("{} {during}", length(total));
                let from = area.x + wide + 10.0;
                c.text(&words, style(12.0, 400), from, y, WHITE, 0.5);
            }
        }
        let alpha = if on || lit { 1.0 } else { 0.6 };
        c.centred(name, set, rect.cx(), y, WHITE, alpha);
        x += wide_of;
    }

    let area = Rect::new(area.x, area.y + BAR, area.w, area.h - BAR);
    let Some(most) = apps.first().map(|app| app.ms.max(1)) else {
        let hint = "Time in the app in front shows up here";
        return empty(c, area, "apps", "No usage yet", hint);
    };
    let tall = apps.len() as f32 * ROW;
    let at = cx.ui.hold_scroll(Page::Apps, tall, area.h);
    list(c, area, at, tall, |c| {
        for (i, app) in apps.iter().enumerate() {
            let cy = area.y - at + (i as f32 + 0.5) * ROW;
            if cy + ROW < area.y || cy - ROW > area.bottom() {
                continue;
            }
            let looks = cx.looks.get(&app.id);
            let tile = Rect::new(area.x + 2.0, cy - 10.0, 20.0, 20.0);
            match looks.and_then(|looks| looks.icon.as_ref()) {
                Some(icon) => c.picture(icon, tile, 0.0),
                None => c.icon("apps", tile.cx(), tile.cy(), 16.0, WHITE, 0.6),
            }
            let right = area.right() - 2.0;
            c.ending(&length(app.ms), figures(12.0, 500), right, cy, WHITE, 0.7);
            let track = Rect::new(right - 64.0 - LONGEST, cy - 3.0, LONGEST, 6.0);
            c.fill(track, 3.0, WHITE, 0.08);
            let share = app.ms.max(0) as f32 / most as f32;
            let fill = Rect {
                w: (LONGEST * share).max(6.0),
                ..track
            };
            let ink = looks.and_then(|looks| looks.ink).unwrap_or(WHITE);
            c.fill(fill, 3.0, ink, 1.0);
            let x = tile.right() + 10.0;
            let room = track.x - 12.0 - x;
            c.fitted(&app.name, style(13.0, 500), x, cy, room, WHITE, 0.95);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_are_short() {
        assert_eq!(length(59_000), "<1m");
        assert_eq!(length(12 * 60_000), "12m");
        assert_eq!(length(72 * 60_000), "1h 12m");
        assert_eq!(length(120 * 60_000), "2h");
    }
}

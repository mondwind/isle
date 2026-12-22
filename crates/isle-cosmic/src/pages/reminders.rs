// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 zickrian

//! What there is to do: ticked off here, written here.

use std::time::Duration;

use super::{Action, Cx, Draw, Field, Page, field};
use crate::canvas::{ORANGE, Rect, WHITE, style};

const ROW: f32 = 26.0;
const RING: f32 = 18.0;
const FIELD: f32 = 30.0;
/// How long one ticked stays, struck through, before it goes.
pub const LINGER: Duration = Duration::from_millis(900);

/// One row: its ring, its words, struck through once done.
#[allow(clippy::too_many_arguments)]
pub fn row(c: &mut Draw, id: u64, title: &str, done: bool, x: f32, cy: f32, width: f32, ring: f32) {
    let spot = Rect::new(x - 4.0, cy - ring / 2.0 - 4.0, ring + 8.0, ring + 8.0);
    let lit = c.target(spot, Action::Tick(id, !done));
    let middle = x + ring / 2.0;
    if done {
        c.circle(middle, cy, ring / 2.0 - 0.75, 1.5, ORANGE, 1.0);
        c.dot(middle, cy, ring - 7.0, ORANGE, 1.0);
    } else {
        c.circle(
            middle,
            cy,
            ring / 2.0 - 0.75,
            1.5,
            WHITE,
            if lit { 1.0 } else { 0.55 },
        );
    }
    let from = x + ring + 9.0;
    let ink = if done { 0.38 } else { 0.95 };
    let wide = c.fitted(
        title,
        style(13.0, 400),
        from,
        cy,
        width - ring - 9.0,
        WHITE,
        ink,
    );
    if done {
        c.fill(Rect::new(from, cy, wide, 1.5), 0.75, WHITE, 0.45);
    }
}

pub fn draw(c: &mut Draw, cx: &mut Cx, area: Rect) {
    let now = cx.now;
    let open: Vec<(u64, &str, bool)> = cx
        .model
        .todo
        .iter()
        .filter_map(|item| {
            let ticked = cx.ui.ticked.get(&item.id);
            let lingers = ticked.is_some_and(|at| now.saturating_duration_since(*at) < LINGER);
            (!item.done || lingers).then_some((item.id, item.title.as_str(), ticked.is_some()))
        })
        .collect();
    let left = open.iter().filter(|(_, _, done)| !done).count();
    let done = cx.model.todo.iter().filter(|item| item.done).count();

    let y = area.y + 9.0;
    c.text("Reminders", style(14.0, 600), area.x, y, ORANGE, 1.0);
    let said = match (left, done) {
        (0, 0) => String::new(),
        (left, 0) => left.to_string(),
        (left, done) => format!("{done} done \u{b7} {left} left"),
    };
    c.ending(&said, style(12.0, 500), area.right(), y, WHITE, 0.5);

    let list = Rect::new(area.x, area.y + 24.0, area.w, area.h - 24.0 - FIELD - 6.0);
    if open.is_empty() {
        let words = if done > 0 { "All done" } else { "No reminders" };
        c.centred(words, style(13.0, 500), list.cx(), list.cy(), WHITE, 0.45);
    } else {
        let tall = open.len() as f32 * ROW;
        let at = cx.ui.hold_scroll(Page::Reminders, tall, list.h);
        super::list(c, list, at, tall, |c| {
            for (i, (id, title, done)) in open.iter().enumerate() {
                let cy = list.y - at + (i as f32 + 0.5) * ROW;
                row(c, *id, title, *done, list.x + 2.0, cy, list.w - 4.0, RING);
            }
        });
    }
    field(
        c,
        cx,
        Field::Task,
        Rect::new(area.x, area.bottom() - FIELD, area.w, FIELD),
        "New reminder",
    );
}

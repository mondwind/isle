// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 zickrian

//! Home: a card for each page with something to say, each opening its page.

use isle_core::timer;

use super::{Action, Cx, Draw, Page, calendar, music, reminders};
use crate::canvas::{ORANGE, RED, Rect, WHITE, figures, style};

const GAP: f32 = 8.0;
const PAD: f32 = 10.0;
/// One row of cards, and how much taller Home is with a second.
pub const ROW: f32 = 150.0;
pub const SECOND: f32 = ROW + GAP;
const REMINDERS_MOST: usize = 4;

/// The cards, a row each: three small ones a row, Music taking the room of two.
pub fn rows(pages: &[Page]) -> Vec<Vec<Page>> {
    let mut rows: Vec<Vec<Page>> = Vec::new();
    let mut taken = 3;
    let has = |page: &Page| !matches!(page, Page::Home | Page::Devices);
    let count = pages.iter().filter(|page| has(page)).count();
    for page in pages.iter().copied().filter(has) {
        // Three or fewer share one row, whatever they are.
        let size = if page == Page::Music && count > 3 {
            2
        } else {
            1
        };
        if taken + size > 3 {
            rows.push(Vec::new());
            taken = 0;
        }
        taken += size;
        if let Some(row) = rows.last_mut() {
            row.push(page);
        }
    }
    rows
}

pub fn draw(c: &mut Draw, cx: &mut Cx, area: Rect) {
    let pages = Page::shown(cx.settings);
    let rows = rows(&pages);
    for (i, row) in rows.iter().enumerate() {
        let sizes: Vec<f32> = row
            .iter()
            .map(|page| if *page == Page::Music { 1.6 } else { 1.0 })
            .collect();
        let room = area.w - GAP * (row.len() - 1) as f32;
        let whole: f32 = sizes.iter().sum();
        let mut x = area.x;
        for (page, size) in row.iter().zip(sizes) {
            let card = Rect::new(x, area.y + i as f32 * SECOND, room * size / whole, ROW);
            let lit = c.target(card, Action::Show(*page));
            c.fill(card, 12.0, WHITE, if lit { 0.12 } else { 0.07 });
            let inner = card.inset(PAD);
            let y = inner.y + 7.0;
            c.icon(page.icon(true), inner.x + 7.0, y, 14.0, WHITE, 0.68);
            c.text(
                page.name(),
                style(12.0, 600),
                inner.x + 20.0,
                y,
                WHITE,
                0.68,
            );
            let body = Rect::new(inner.x, inner.y + 22.0, inner.w, inner.h - 22.0);
            match page {
                Page::Music => song(c, cx, body),
                Page::Timer => clock(c, cx, body),
                Page::Reminders => tasks(c, cx, inner, body),
                Page::Calendar => day(c, cx, inner, body),
                Page::Home | Page::Devices => {}
            }
            x += card.w + GAP;
        }
    }
}

fn quiet(c: &mut Draw, body: Rect, icon: &'static str, words: &str) {
    c.icon(icon, body.cx(), body.cy() - 14.0, 20.0, WHITE, 0.3);
    c.centred(
        words,
        style(12.0, 500),
        body.cx(),
        body.cy() + 10.0,
        WHITE,
        0.5,
    );
}

fn song(c: &mut Draw, cx: &Cx, body: Rect) {
    let playing = &cx.model.playing;
    if !playing.available {
        quiet(c, body, "music", "Nothing is playing");
        return;
    }
    let art = Rect::new(body.x, body.y + 2.0, 60.0, 60.0);
    music::cover(c, cx, art, 10.0);
    let x = art.right() + 12.0;
    let room = body.right() - x;
    c.fitted(
        &playing.title,
        style(14.0, 600),
        x,
        art.cy() - 9.0,
        room,
        WHITE,
        1.0,
    );
    c.fitted(
        &playing.artist,
        style(12.0, 400),
        x,
        art.cy() + 10.0,
        room,
        WHITE,
        0.55,
    );
    music::transport(c, cx, body.cx(), body.bottom() - 13.0);
}

fn clock(c: &mut Draw, cx: &Cx, body: Rect) {
    let idle = timer::idle_view(&cx.model.timer_config);
    let view = cx.model.timer.as_ref().unwrap_or(&idle);
    let side = 84.0;
    let x = body.cx() - side / 2.0;
    super::timer::ring(c, view, cx.now_ms, x, body.cy() - 2.0, side);
    let left = timer::clock(timer::remaining(view, cx.now_ms));
    c.centred(
        &left,
        figures(17.0, 600),
        body.cx(),
        body.cy() - 11.0,
        WHITE,
        1.0,
    );
    // It starts and pauses here.
    let (_, action) = super::timer::main_action(view);
    let icon = if view.running {
        "pause-symbolic"
    } else {
        "play-symbolic"
    };
    super::round_button(
        c,
        icon,
        body.cx(),
        body.cy() + 14.0,
        14.0,
        0.85,
        true,
        action,
    );
}

fn tasks(c: &mut Draw, cx: &Cx, inner: Rect, body: Rect) {
    let open: Vec<_> = cx
        .model
        .todo
        .iter()
        .filter(|item| {
            !item.done
                || cx
                    .ui
                    .ticked
                    .get(&item.id)
                    .is_some_and(|at| cx.now.saturating_duration_since(*at) < reminders::LINGER)
        })
        .collect();
    if open.is_empty() {
        quiet(c, body, "check-symbolic", "All done");
        return;
    }
    let left = open.iter().filter(|item| !item.done).count();
    c.ending(
        &left.to_string(),
        figures(12.0, 600),
        inner.right(),
        inner.y + 7.0,
        ORANGE,
        1.0,
    );
    for (i, item) in open.iter().take(REMINDERS_MOST).enumerate() {
        let cy = body.y + 14.0 + i as f32 * 25.0;
        reminders::row(c, item.id, &item.title, item.done, body.x, cy, body.w, 15.0);
    }
}

fn day(c: &mut Draw, cx: &Cx, inner: Rect, body: Rect) {
    let date = isle_core::clock::short_day(cx.at);
    c.ending(
        &date,
        figures(12.0, 600),
        inner.right(),
        inner.y + 7.0,
        RED,
        1.0,
    );
    // What is left of today, else the next day with something on.
    let time = format!("{:02}:{:02}", cx.at.hour, cx.at.minute);
    let mut left = calendar::on(&cx.model.events, cx.today);
    left.retain(|event| {
        event
            .end
            .as_ref()
            .or(event.start.as_ref())
            .is_none_or(|t| *t >= time)
    });
    let mut head = None;
    if left.is_empty() {
        let today = cx.today.to_string();
        let next = cx
            .model
            .events
            .iter()
            .filter(|event| event.date > today)
            .min_by(|a, b| a.date.cmp(&b.date));
        if let Some(next) = next.and_then(|event| event.date.parse().ok()) {
            left = calendar::on(&cx.model.events, next);
            head = Some(calendar::day_name(next, cx.today));
        }
    }
    if left.is_empty() {
        quiet(c, body, "calendar", "Nothing coming up");
        return;
    }
    let mut y = body.y + 4.0;
    if let Some(head) = &head {
        c.fitted(head, style(11.0, 600), body.x, y + 5.0, body.w, WHITE, 0.5);
        y += 18.0;
    }
    let most = if head.is_some() { 2 } else { 3 };
    for event in left.into_iter().take(most) {
        c.fill(Rect::new(body.x, y + 1.0, 3.0, 26.0), 1.5, ORANGE, 1.0);
        let (x, room) = (body.x + 10.0, body.w - 10.0);
        c.fitted(
            &event.title,
            style(12.0, 600),
            x,
            y + 7.0,
            room,
            WHITE,
            0.95,
        );
        c.fitted(
            &calendar::hours(cx, event),
            figures(11.0, 400),
            x,
            y + 22.0,
            room,
            WHITE,
            0.5,
        );
        y += 34.0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_few_cards_share_a_row_and_more_take_two() {
        use Page::*;
        assert_eq!(rows(&[Home, Music, Timer]), [vec![Music, Timer]]);
        assert_eq!(rows(&[Home, Timer, Reminders, Calendar]).len(), 1);
        assert_eq!(
            rows(&[Home, Music, Timer, Reminders, Calendar, Devices]),
            [vec![Music, Timer], vec![Reminders, Calendar]]
        );
        assert!(rows(&[Home]).is_empty());
    }
}

// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 zickrian

//! Home: a card for each page with something to say, each opening its page.

use isle_core::timer;

use super::{Action, Cx, Draw, Page, apps, calendar, music, reminders, system, usage};
use crate::canvas::{ORANGE, RED, Rect, WHITE, figures, style};
use crate::model::Model;
use crate::settings::Settings;

const GAP: f32 = 8.0;
const PAD: f32 = 10.0;
/// One row of cards, and how much taller Home is with a second.
pub const ROW: f32 = 150.0;
pub const SECOND: f32 = ROW + GAP;
const REMINDERS_MOST: usize = 4;

/// A card's share of its row: Music takes the room of two.
fn size(page: Page) -> usize {
    if page == Page::Music { 2 } else { 1 }
}

/// The least a card takes (px).
fn least(page: Page) -> f32 {
    match page {
        Page::Music => 224.0,
        Page::Calendar => 164.0,
        _ => 152.0,
    }
}

/// The cards picked for Home whose page has a tab, in the tabs' order; Music's only with a track.
pub fn cards(settings: &Settings, model: &Model) -> Vec<Page> {
    let mut pages = Page::shown(settings, model);
    pages.retain(|page| {
        !matches!(page, Page::Home | Page::Shelf)
            && (settings.home_cards.iter()).any(|name| Page::from_id(name) == Some(*page))
            && (*page != Page::Music || model.playing.available)
    });
    pages
}

/// The cards, a row each: up to three share one, more go in two, the top one the larger half and Music never alone.
pub fn rows(cards: &[Page]) -> Vec<Vec<Page>> {
    if cards.is_empty() {
        return Vec::new();
    }
    if cards.len() <= 3 {
        return vec![cards.to_vec()];
    }
    let sum = |cards: &[Page]| cards.iter().map(|page| size(*page)).sum::<usize>();
    let whole = sum(cards);
    let split = (1..cards.len())
        .filter(|at| cards[..*at] != [Page::Music] && cards[*at..] != [Page::Music])
        .find(|at| sum(&cards[..*at]) * 2 >= whole)
        .unwrap_or(cards.len() - 1);
    vec![cards[..split].to_vec(), cards[split..].to_vec()]
}

/// How wide the cards are at least, side by side.
pub fn wide(rows: &[Vec<Page>]) -> f32 {
    let of = |row: &Vec<Page>| {
        row.iter().map(|page| least(*page)).sum::<f32>() + GAP * (row.len() - 1) as f32
    };
    rows.iter().map(of).fold(0.0, f32::max)
}

pub fn draw(c: &mut Draw, cx: &mut Cx, area: Rect) {
    let rows = rows(&cards(cx.settings, cx.model));
    if rows.is_empty() {
        let area = Rect { h: ROW, ..area };
        let hint = "Pick its cards in Isle\u{2019}s settings";
        return super::empty(c, area, "home", "Nothing on Home", hint);
    }
    for (i, row) in rows.iter().enumerate() {
        let room = area.w - GAP * (row.len() - 1) as f32;
        let whole: f32 = row.iter().map(|page| least(*page)).sum();
        let mut x = area.x;
        for page in row {
            let wide = room * least(*page) / whole;
            let card = Rect::new(x, area.y + i as f32 * SECOND, wide, ROW);
            let lit = c.target(card, Action::Show(*page));
            c.fill(card, 12.0, WHITE, if lit { 0.12 } else { 0.07 });
            let inner = card.inset(PAD);
            x += card.w + GAP;
            // It is titled as its page is.
            if *page == Page::Calendar {
                month(c, cx, inner);
                continue;
            }
            let y = inner.y + 7.0;
            c.icon(page.icon(true), inner.x + 7.0, y, 14.0, WHITE, 0.68);
            let set = style(12.0, 600);
            c.text(page.name(), set, inner.x + 20.0, y, WHITE, 0.68);
            let body = Rect::new(inner.x, inner.y + 22.0, inner.w, inner.h - 22.0);
            match page {
                Page::Music => song(c, cx, body),
                Page::Notifications => notes(c, cx, inner, body),
                Page::Timer => clock(c, cx, body),
                Page::Reminders => tasks(c, cx, inner, body),
                Page::Apps => used(c, cx, body),
                Page::Devices => devices(c, cx, body),
                Page::Usage => limits(c, cx, body),
                Page::System => {
                    if !system::meters(c, cx, body) {
                        quiet(c, body, page.icon(true), "CPU and memory are off");
                    }
                }
                Page::Call | Page::Home | Page::Calendar | Page::Shelf => {}
            }
        }
    }
}

/// How many haven't been seen, and the latest two.
fn notes(c: &mut Draw, cx: &Cx, inner: Rect, body: Rect) {
    let unseen = cx.kept.iter().filter(|kept| !kept.seen).count();
    if unseen > 0 {
        let words = unseen.to_string();
        let set = figures(11.0, 700);
        let wide = (c.measure(&words, set) + 10.0).max(16.0);
        let spot = Rect::new(inner.right() - wide, inner.y - 1.0, wide, 16.0);
        c.fill(spot, 8.0, RED, 1.0);
        c.centred(&words, set, spot.cx(), spot.cy(), WHITE, 1.0);
    }
    if cx.kept.is_empty() {
        return quiet(c, body, "bell", "No notifications");
    }
    for (i, kept) in cx.kept.iter().rev().take(2).enumerate() {
        let (note, y) = (&kept.note, body.y + 4.0 + i as f32 * 52.0);
        let tile = Rect::new(body.x, y, 18.0, 18.0);
        match &note.picture {
            Some(picture) => c.picture(picture, tile, 5.0),
            None => c.icon("bell", tile.cx(), tile.cy(), 14.0, WHITE, 0.7),
        }
        let x = tile.right() + 8.0;
        let room = body.right() - x;
        c.fitted(&note.title, style(12.0, 600), x, y + 7.0, room, WHITE, 0.95);
        let set = style(11.0, 400);
        c.paragraph(&note.body, set, x, y + 22.0, room, 2, WHITE, 0.55);
    }
}

/// Today's whole, and the app used most.
fn used(c: &mut Draw, cx: &Cx, body: Rect) {
    let today = &cx.model.apps.today;
    let Some(most) = today.first() else {
        return quiet(c, body, "apps", "Nothing timed today");
    };
    let total = apps::length(today.iter().map(|app| app.ms.max(0)).sum());
    let y = body.y + 20.0;
    let wide = c.text(&total, figures(22.0, 600), body.x, y, WHITE, 1.0);
    c.text(
        "today",
        style(12.0, 400),
        body.x + wide + 6.0,
        y + 3.0,
        WHITE,
        0.5,
    );
    let y = body.bottom() - 18.0;
    let tile = Rect::round(body.x + 12.0, y, 24.0, 24.0);
    match cx.looks.get(&most.id).and_then(|looks| looks.icon.as_ref()) {
        Some(icon) => c.picture(icon, tile, 0.0),
        None => c.icon("apps", tile.cx(), tile.cy(), 16.0, WHITE, 0.6),
    }
    let x = tile.right() + 8.0;
    let room = body.right() - x;
    c.fitted(&most.name, style(12.0, 600), x, y - 7.0, room, WHITE, 0.95);
    let time = apps::length(most.ms);
    c.fitted(&time, figures(11.0, 400), x, y + 8.0, room, WHITE, 0.5);
}

fn devices(c: &mut Draw, cx: &Cx, body: Rect) {
    let all = &cx.model.system.bluetooth;
    if all.is_empty() {
        return quiet(c, body, "headphones", "No devices connected");
    }
    for (i, device) in all.iter().take(3).enumerate() {
        let cy = body.y + 18.0 + i as f32 * 32.0;
        let icon = crate::icons::device(&device.icon);
        c.icon(icon, body.x + 9.0, cy, 16.0, WHITE, 0.85);
        let mut right = body.right();
        if let Some(battery) = device.battery {
            let ink = if battery <= 20.0 { RED } else { WHITE };
            let words = format!("{battery:.0}%");
            right -= c.ending(&words, figures(12.0, 600), right, cy, ink, 0.9) + 8.0;
        }
        let x = body.x + 26.0;
        c.fitted(
            &device.name,
            style(12.0, 500),
            x,
            cy,
            right - x,
            WHITE,
            0.95,
        );
    }
}

/// Each plan's most used limit.
fn limits(c: &mut Draw, cx: &Cx, body: Rect) {
    let plans = usage::plans(&cx.model.usage.providers, cx.settings);
    for (i, plan) in plans.into_iter().take(3).enumerate() {
        let y = body.y + 10.0 + i as f32 * 34.0;
        c.drawing(usage::logo(&plan.id), body.x + 7.0, y, 14.0);
        let most = plan.windows.iter().map(|limit| limit.percent);
        let percent = most.fold(0.0, f64::max).clamp(0.0, 100.0).round() as f32;
        let (words, ink) = usage::weight(percent, cx.settings);
        let right = body.right();
        let wide = c.ending(
            &format!("{percent:.0}%"),
            figures(12.0, 600),
            right,
            y,
            words,
            1.0,
        );
        let room = right - wide - 8.0 - body.x - 20.0;
        c.fitted(
            &plan.name,
            style(12.0, 500),
            body.x + 20.0,
            y,
            room,
            WHITE,
            0.95,
        );
        let track = Rect::new(body.x, y + 12.0, body.w, 5.0);
        usage::bar(c, track, percent, ink.unwrap_or(usage::ink(&plan.id)));
    }
}

/// The month, today in red, and a dot on each day with something on.
fn month(c: &mut Draw, cx: &Cx, inner: Rect) {
    let first = cx.today.first_of_month();
    let y = inner.y + 7.0;
    let name = calendar::month_name(first).to_uppercase();
    let wide = c.text(&name, style(12.0, 700), inner.x + 2.0, y, RED, 1.0);
    let year = first.year().to_string();
    let x = inner.x + wide + 8.0;
    c.text(&year, figures(12.0, 600), x, y, WHITE, 0.45);
    let cell = inner.w / 7.0;
    for i in 0..7 {
        let day = (i + cx.first_weekday) % 7;
        let alpha = if day == 0 || day == 6 { 0.35 } else { 0.6 };
        let x = inner.x + (i as f32 + 0.5) * cell;
        let set = style(9.0, 600);
        c.centred(calendar::initial(day), set, x, inner.y + 25.0, WHITE, alpha);
    }
    let (lead, rows) = calendar::weeks(first, cx.first_weekday);
    let top = inner.y + 34.0;
    let tall = (inner.bottom() - top) / rows as f32;
    for day in 1..=first.days_in_month() {
        let Ok(date) = first.with().day(day).build() else {
            continue;
        };
        let at = lead + day as u32 - 1;
        let x = inner.x + ((at % 7) as f32 + 0.5) * cell;
        let y = top + ((at / 7) as f32 + 0.5) * tall;
        let now = date == cx.today;
        if now {
            c.dot(x, y, tall.min(18.0), RED, 1.0);
        }
        let set = figures(10.5, if now { 700 } else { 500 });
        let alpha = if now { 1.0 } else { 0.85 };
        c.centred(&day.to_string(), set, x, y - 0.5, WHITE, alpha);
        if !calendar::on(&cx.model.events, date).is_empty() {
            c.dot(x, y + 6.5, 2.5, if now { WHITE } else { RED }, 1.0);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_few_cards_share_a_row_and_more_take_two() {
        use Page::*;
        assert_eq!(rows(&[Music, Timer]), [vec![Music, Timer]]);
        assert_eq!(rows(&[Timer, Reminders, Calendar]).len(), 1);
        assert_eq!(
            rows(&[Notifications, Timer, Reminders, Calendar]),
            [vec![Notifications, Timer], vec![Reminders, Calendar]]
        );
        assert_eq!(
            rows(&[Music, Notifications, Timer, Reminders, Calendar]),
            [vec![Music, Notifications], vec![Timer, Reminders, Calendar]]
        );
        assert_eq!(rows(&[Music, Timer, Reminders, Calendar])[0].len(), 2);
        assert!(rows(&[]).is_empty());
    }

    #[test]
    fn music_has_a_card_only_with_a_track() {
        let settings = Settings {
            home_cards: vec!["calendar".into(), "music".into(), "devices".into()],
            ..Settings::default()
        };
        let mut model = Model::default();
        // Devices has no tab.
        assert_eq!(cards(&settings, &model), [Page::Calendar]);
        model.playing.available = true;
        assert_eq!(cards(&settings, &model), [Page::Music, Page::Calendar]);
    }
}

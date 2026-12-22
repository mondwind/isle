// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 zickrian

//! A month, and what is on the day chosen in it: Isle's own events, added in words ("Dinner 8:00 pm").

use jiff::ToSpan;
use jiff::civil::Date;

use super::{Action, Cx, Draw, Field, Page, call, field, round_button};
use crate::bus::Body;
use crate::canvas::{ORANGE, RED, Rect, WHITE, figures, style};
use crate::model::Event;

const CELL: f32 = 28.0;
const GRID: f32 = 105.0;
const FIELD: f32 = 30.0;
const GAP: f32 = 24.0;
const ROW: f32 = 34.0;

const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];
const DAYS: [&str; 7] = [
    "Sunday",
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
];

pub fn month_name(date: Date) -> &'static str {
    MONTHS[date.month() as usize - 1]
}

/// A weekday's first letter; 0 for Sunday.
pub fn initial(weekday: u32) -> &'static str {
    &DAYS[weekday as usize][..1]
}

/// How many days of the month before come first, and how many weeks the month takes.
pub fn weeks(first: Date, first_weekday: u32) -> (u32, u32) {
    let lead = (first.weekday().to_sunday_zero_offset() as u32 + 7 - first_weekday % 7) % 7;
    (lead, (lead + first.days_in_month() as u32).div_ceil(7))
}

/// `date`'s events, the all-day ones first.
pub fn on(events: &[Event], date: Date) -> Vec<&Event> {
    let key = date.to_string();
    let mut found: Vec<&Event> = events.iter().filter(|event| event.date == key).collect();
    found.sort_by(|a, b| a.start.cmp(&b.start));
    found
}

/// "Today", "Tomorrow", or the day.
pub fn day_name(date: Date, today: Date) -> String {
    match (date - today).get_days() {
        0 if date == today => "Today".into(),
        1 if today.tomorrow().is_ok_and(|next| next == date) => "Tomorrow".into(),
        _ => format!(
            "{} {}",
            DAYS[date.weekday().to_sunday_zero_offset() as usize],
            date.day()
        ),
    }
}

/// "17:30 – 18:00", or "All day".
pub fn hours(cx: &Cx, event: &Event) -> String {
    match (&event.start, &event.end) {
        (Some(start), Some(end)) => format!("{} \u{2013} {}", cx.hhmm(start), cx.hhmm(end)),
        (Some(start), None) => cx.hhmm(start),
        _ => "All day".into(),
    }
}

pub fn draw(c: &mut Draw, cx: &mut Cx, area: Rect) {
    let selected = cx.ui.selected(cx.today);
    month(
        c,
        cx,
        Rect::new(area.x, area.y, 7.0 * CELL, area.h),
        selected,
    );

    let x = area.x + 7.0 * CELL + GAP;
    let right = Rect::new(x, area.y, area.right() - x, area.h);
    c.text(
        &day_name(selected, cx.today),
        style(14.0, 600),
        right.x,
        right.y + 9.0,
        WHITE,
        1.0,
    );
    if selected != cx.today {
        let words = "Today";
        let set = style(12.0, 600);
        let wide = c.measure(words, set);
        let spot = Rect::new(right.right() - wide - 8.0, right.y, wide + 12.0, 20.0);
        let lit = c.target(spot, Action::Today);
        c.text(
            words,
            set,
            spot.x + 6.0,
            right.y + 9.0,
            RED,
            if lit { 1.0 } else { 0.85 },
        );
    }
    let events = on(&cx.model.events, selected);
    let list = Rect::new(
        right.x,
        right.y + 24.0,
        right.w,
        right.h - 24.0 - FIELD - 6.0,
    );
    if events.is_empty() {
        c.centred(
            "No events",
            style(13.0, 500),
            list.cx(),
            list.cy(),
            WHITE,
            0.45,
        );
    } else {
        let tall = events.len() as f32 * ROW;
        let at = cx.ui.hold_scroll(Page::Calendar, tall, list.h);
        let cx: &Cx = cx;
        super::list(c, list, at, tall, |c| {
            for (i, event) in events.iter().enumerate() {
                let row = Rect::new(list.x, list.y - at + i as f32 * ROW, list.w, ROW);
                event_row(c, cx, event, row);
            }
        });
    }
    field(
        c,
        cx,
        Field::Event,
        Rect::new(right.x, right.bottom() - FIELD, right.w, FIELD),
        "New event, like \u{201c}Dinner 8:00 pm\u{201d}",
    );
}

/// A coloured line, the title and its hours; under the pointer, a × that takes it out.
fn event_row(c: &mut Draw, cx: &Cx, event: &Event, row: Rect) {
    c.fill(
        Rect::new(row.x, row.y + 3.0, 3.0, row.h - 8.0),
        1.5,
        ORANGE,
        1.0,
    );
    let x = row.x + 11.0;
    let over = c.hovers(row);
    let room = row.right() - x - if over { 26.0 } else { 0.0 };
    c.fitted(
        &event.title,
        style(13.0, 500),
        x,
        row.y + 9.0,
        room,
        WHITE,
        0.95,
    );
    c.fitted(
        &hours(cx, event),
        figures(11.0, 400),
        x,
        row.y + 24.0,
        room,
        WHITE,
        0.55,
    );
    if over {
        round_button(
            c,
            "close-symbolic",
            row.right() - 12.0,
            row.cy() - 1.0,
            10.0,
            0.6,
            true,
            call("Calendar1", "Remove", Body::Id(event.id)),
        );
    }
}

fn month(c: &mut Draw, cx: &mut Cx, area: Rect, selected: Date) {
    let first = cx.ui.month.unwrap_or(selected).first_of_month();
    let name = month_name(first);
    let title = if first.year() == cx.today.year() {
        name.to_owned()
    } else {
        format!("{name} {}", first.year())
    };
    let y = area.y + 9.0;
    c.text(&title, style(12.0, 700), area.x + 9.0, y, RED, 1.0);
    let right = area.right() - 12.0;
    round_button(
        c,
        "chevron-left-symbolic",
        right - 24.0,
        y,
        10.0,
        0.6,
        true,
        Action::Month(-1),
    );
    round_button(
        c,
        "chevron-right-symbolic",
        right,
        y,
        10.0,
        0.6,
        true,
        Action::Month(1),
    );

    let y = area.y + 30.0;
    for i in 0..7 {
        let day = (i + cx.first_weekday) % 7;
        let alpha = if day == 0 || day == 6 { 0.4 } else { 0.7 };
        let letter = initial(day);
        c.centred(
            letter,
            style(10.0, 600),
            area.x + (i as f32 + 0.5) * CELL,
            y,
            WHITE,
            alpha,
        );
    }
    let (lead, rows) = weeks(first, cx.first_weekday);
    let tall = GRID / rows as f32;
    let top = area.bottom() - GRID;
    for day in 1..=first.days_in_month() {
        let Ok(date) = first.with().day(day).build() else {
            continue;
        };
        let cell = lead + day as u32 - 1;
        let rect = Rect::new(
            area.x + (cell % 7) as f32 * CELL,
            top + (cell / 7) as f32 * tall,
            CELL,
            tall,
        );
        let lit = c.target(rect, Action::Day(date));
        let side = tall.min(20.0);
        let (now, chosen) = (date == cx.today, date == selected);
        if now {
            c.dot(rect.cx(), rect.cy(), side, RED, 1.0);
        } else if chosen {
            c.dot(rect.cx(), rect.cy(), side, WHITE, 0.95);
        } else if lit {
            c.dot(rect.cx(), rect.cy(), side, WHITE, 0.14);
        }
        let ink = if chosen && !now { [0.0; 3] } else { WHITE };
        let weekend = matches!(date.weekday().to_sunday_zero_offset(), 0 | 6);
        let alpha = if weekend && !now && !chosen { 0.5 } else { 1.0 };
        let set = figures(11.0, if now || chosen { 700 } else { 500 });
        c.centred(&day.to_string(), set, rect.cx(), rect.cy(), ink, alpha);
        if !now && !chosen && !on(&cx.model.events, date).is_empty() {
            c.dot(rect.cx(), rect.bottom() - 1.5, 3.0, ORANGE, 1.0);
        }
    }
}

/// The month `by` months from `month`.
pub fn turned(month: Date, by: i32) -> Date {
    month
        .first_of_month()
        .checked_add(by.months())
        .unwrap_or(month)
}

#[cfg(test)]
mod tests {
    use super::*;
    use jiff::civil::date;

    #[test]
    fn a_month_starts_on_its_weekday() {
        // 1 December 2026 is a Tuesday.
        assert_eq!(weeks(date(2026, 12, 1), 0), (2, 5));
        assert_eq!(weeks(date(2026, 12, 1), 1), (1, 5));
        // A 31-day month from a Saturday takes six weeks, one of 28 from a Sunday four.
        assert_eq!(weeks(date(2026, 8, 1), 0), (6, 6));
        assert_eq!(weeks(date(2026, 2, 1), 0), (0, 4));
    }

    #[test]
    fn days_near_are_named() {
        let today = date(2026, 12, 31);
        assert_eq!(day_name(today, today), "Today");
        assert_eq!(day_name(date(2027, 1, 1), today), "Tomorrow");
        assert_eq!(day_name(date(2026, 12, 30), today), "Wednesday 30");
        assert_eq!(day_name(date(2027, 1, 31), today), "Sunday 31");
    }

    #[test]
    fn months_turn_over_the_year() {
        assert_eq!(turned(date(2026, 12, 31), 1), date(2027, 1, 1));
        assert_eq!(turned(date(2027, 1, 1), -1), date(2026, 12, 1));
    }

    #[test]
    fn a_day_s_events_go_by_time() {
        let event = |id, start: Option<&str>| Event {
            id,
            title: String::new(),
            date: "2026-12-22".into(),
            start: start.map(Into::into),
            end: None,
        };
        let events = [
            event(1, Some("18:00")),
            event(2, Some("09:00")),
            event(3, None),
        ];
        let ids: Vec<u64> = on(&events, date(2026, 12, 22))
            .iter()
            .map(|e| e.id)
            .collect();
        assert_eq!(ids, [3, 2, 1]);
        assert!(on(&events, date(2026, 12, 23)).is_empty());
    }
}

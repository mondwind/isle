// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 zickrian

//! The apps' notifications that came since the island is there. COSMIC's service has them too: one put away here is
//! put away there, and the other way round.

use super::{Action, Cx, Draw, Page, empty, list};
use crate::canvas::{GREY, GREY_LIT, RED, Rect, WHITE, figures, style};
use crate::notes::{Kept, Rank};

const BAR: f32 = 30.0;
const CARD: f32 = 36.0;
const GAP: f32 = 6.0;
const CAPTION: f32 = 18.0;
/// How many cards taller than the others the page may be.
const MORE: f32 = 3.0;

/// How long ago, in a word: "now", "5m", "2h", "Mon", "12 Oct".
pub fn ago(at_ms: i64, now_ms: i64, tz: &jiff::tz::TimeZone) -> String {
    let minutes = (now_ms - at_ms).max(0) / 60_000;
    match minutes {
        0 => "now".into(),
        1..60 => format!("{minutes}m"),
        60..1440 => format!("{}h", minutes / 60),
        _ => {
            let day = jiff::Timestamp::from_millisecond(at_ms)
                .unwrap_or_default()
                .to_zoned_datetime(tz.clone());
            let how = if minutes < 6 * 1440 { "%a" } else { "%-d %b" };
            day.strftime(how).to_string()
        }
    }
}

/// `kept` (newest last) as the page lists it: the critical first, the quiet last, the newest first within each.
pub fn ordered(kept: &[Kept]) -> Vec<&Kept> {
    let mut all: Vec<&Kept> = kept.iter().rev().collect();
    all.sort_by_key(|kept| kept.note.rank);
    all
}

/// The word over each card: only in a list with more than one kind, and the critical need none, being red.
fn captions(ranks: &[Rank]) -> Vec<Option<&'static str>> {
    let mixed = ranks.windows(2).any(|two| two[0] != two[1]);
    (0..ranks.len())
        .map(|i| {
            let first = i == 0 || ranks[i - 1] != ranks[i];
            match ranks[i] {
                Rank::Normal if mixed && first => Some("NOW"),
                Rank::Low if mixed && first => Some("EARLIER"),
                _ => None,
            }
        })
        .collect()
}

/// How much taller than the other pages the list makes this one: by whole cards.
pub fn taller(kept: &[Kept], room: f32) -> f32 {
    let over = kept.len() as f32 * (CARD + GAP) - (room - BAR);
    (over / (CARD + GAP)).ceil().clamp(0.0, MORE) * (CARD + GAP)
}

pub fn draw(c: &mut Draw, cx: &mut Cx, area: Rect) {
    let y = area.y + 12.0;
    c.text("Notifications", style(14.0, 600), area.x, y, WHITE, 1.0);
    let mut right = area.right();
    if !cx.kept.is_empty() {
        let set = style(12.0, 600);
        let wide = c.measure("Clear", set) + 24.0;
        let rect = Rect::new(right - wide, y - 13.0, wide, 26.0);
        let lit = c.target(rect, Action::DismissAll);
        c.fill(rect, 13.0, if lit { GREY_LIT } else { GREY }, 1.0);
        c.centred("Clear", set, rect.cx(), y, WHITE, 0.9);
        right = rect.x - 6.0;
    }
    let quiet = cx.ui.quiet;
    let rect = Rect::new(right - 34.0, y - 13.0, 34.0, 26.0);
    let lit = c.target(rect, Action::Quiet(!quiet));
    let (back, ink) = match (quiet, lit) {
        (true, _) => (WHITE, [0.0; 3]),
        (false, true) => (GREY_LIT, WHITE),
        (false, false) => (GREY, WHITE),
    };
    c.fill(rect, 13.0, back, 1.0);
    let icon = if quiet { "bell-off-fill" } else { "bell" };
    c.icon(icon, rect.cx(), rect.cy(), 15.0, ink, 1.0);
    if quiet {
        c.ending(
            "Do Not Disturb is on",
            style(12.0, 400),
            rect.x - 10.0,
            y,
            WHITE,
            0.5,
        );
    }

    let area = Rect::new(area.x, area.y + BAR, area.w, area.h - BAR);
    if cx.kept.is_empty() {
        empty(
            c,
            area,
            "bell",
            "No notifications",
            "You\u{2019}re all caught up",
        );
        return;
    }
    let all = ordered(cx.kept);
    let ranks: Vec<Rank> = all.iter().map(|kept| kept.note.rank).collect();
    let captions = captions(&ranks);
    let words = captions.iter().flatten().count() as f32;
    let tall = all.len() as f32 * (CARD + GAP) + words * CAPTION + 2.0;
    let at = cx.ui.hold_scroll(Page::Notifications, tall, area.h);
    list(c, area, at, tall, |c| {
        let mut y = area.y - at;
        for (kept, caption) in all.iter().zip(captions) {
            if let Some(caption) = caption {
                c.text(
                    caption,
                    style(10.0, 700),
                    area.x + 4.0,
                    y + CAPTION / 2.0 - 1.0,
                    WHITE,
                    0.45,
                );
                y += CAPTION;
            }
            let rect = Rect::new(area.x, y, area.w, CARD);
            // Only those in sight are laid out.
            if rect.bottom() > area.y && rect.y < area.bottom() {
                card(c, cx, kept, rect);
            }
            y += CARD + GAP;
        }
    });
}

fn card(c: &mut Draw, cx: &Cx, kept: &Kept, rect: Rect) {
    let note = &kept.note;
    let (critical, low) = (note.rank == Rank::Critical, note.rank == Rank::Low);
    let lit = c.target(rect, Action::OpenNote(note.id));
    let (rgb, alpha) = match (critical, lit) {
        (true, false) => (RED, 0.22),
        (true, true) => (RED, 0.32),
        (false, false) => (WHITE, 0.07),
        (false, true) => (WHITE, 0.12),
    };
    c.fill(rect, 12.0, rgb, alpha);
    let tile = Rect::new(rect.x + 8.0, rect.cy() - 10.0, 20.0, 20.0);
    match &note.picture {
        Some(picture) => c.picture(picture, tile, 5.0),
        None => c.icon("bell", tile.cx(), tile.cy(), 15.0, WHITE, 0.8),
    }
    let mut right = rect.right() - 12.0;
    if lit {
        let spot = Rect::new(right - 14.0, rect.cy() - 11.0, 22.0, 22.0);
        let over = c.target(spot, Action::Dismiss(note.id));
        c.icon(
            "close-symbolic",
            spot.cx(),
            spot.cy(),
            11.0,
            WHITE,
            if over { 1.0 } else { 0.6 },
        );
        right -= 24.0;
    } else {
        let ink = if critical { RED } else { WHITE };
        let alpha = if critical { 1.0 } else { 0.45 };
        let words = ago(kept.at_ms, cx.now_ms, cx.tz);
        right -= c.ending(&words, figures(11.0, 500), right, rect.cy(), ink, alpha) + 10.0;
    }
    let x = tile.right() + 10.0;
    let room = right - x;
    let (title, text) = if low { (500, 0.4) } else { (600, 0.6) };
    // The text begins where the title ends, and has a third of the line at least.
    let most = if note.body.is_empty() {
        room
    } else {
        room * 0.66
    };
    let wide = c.fitted(
        &note.title,
        style(13.0, title),
        x,
        rect.cy(),
        most,
        WHITE,
        if low { 0.75 } else { 1.0 },
    );
    if !note.body.is_empty() {
        c.fitted(
            &note.body,
            style(13.0, 400),
            x + wide + 8.0,
            rect.cy(),
            room - wide - 8.0,
            WHITE,
            text,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::notes::Note;

    fn kept(id: u32, rank: Rank) -> Kept {
        Kept {
            note: Note {
                id,
                rank,
                ..Note::default()
            },
            at_ms: 0,
            seen: true,
        }
    }

    #[test]
    fn what_matters_comes_first() {
        let all = [
            kept(1, Rank::Low),
            kept(2, Rank::Normal),
            kept(3, Rank::Critical),
            kept(4, Rank::Normal),
        ];
        let order: Vec<u32> = ordered(&all).iter().map(|kept| kept.note.id).collect();
        assert_eq!(order, [3, 4, 2, 1]);
        use Rank::*;
        assert_eq!(
            captions(&[Critical, Normal, Normal, Low]),
            [None, Some("NOW"), None, Some("EARLIER")]
        );
        assert_eq!(captions(&[Normal, Normal]), [None, None]);
    }

    #[test]
    fn how_long_ago_is_said_in_a_word() {
        let tz = jiff::tz::TimeZone::UTC;
        // 22 December 2026, a Tuesday.
        let now = 1_797_962_760_000;
        let said = |minutes: i64| ago(now - minutes * 60_000, now, &tz);
        assert_eq!(said(0), "now");
        assert_eq!(said(59), "59m");
        assert_eq!(said(125), "2h");
        assert_eq!(said(1440), "Mon");
        assert_eq!(said(20 * 1440), "2 Dec");
        // A clock set back.
        assert_eq!(ago(now + 5, now, &tz), "now");
    }
}

// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 zickrian

//! The song that plays: its cover, where it is and its buttons, its lyrics beside it when asked for.

use std::path::Path;

use isle_core::lrc::LyricLine;

use super::{Action, Cx, Draw, Page, call, empty, round_button};
use crate::bus::Body;
use crate::canvas::{Rect, WHITE, figures, style};

const COVER: f32 = 104.0;
const LYRICS_COVER: f32 = 64.0;
/// The player beside its lyrics, and the room between them.
const SIDE: f32 = 248.0;
const SIDE_GAP: f32 = 26.0;
/// Where the line sung stands in the lyrics, from their top.
const ANCHOR: f32 = 0.36;
const LINE_GAP: f32 = 7.0;

/// The song's cover, or a music note where it has none (or covers are off).
pub fn cover(c: &mut Draw, cx: &Cx, rect: Rect, radius: f32) {
    let path = cx
        .model
        .playing
        .art_path
        .as_deref()
        .filter(|_| cx.settings.album_covers);
    if !path.is_some_and(|path| c.cover(Path::new(path), rect, radius)) {
        c.fill(rect, radius, WHITE, 0.12);
        c.icon(
            "music-fill",
            rect.cx(),
            rect.cy(),
            rect.w * 0.42,
            WHITE,
            0.55,
        );
    }
}

/// "3:07", "1:02:03".
pub fn time(us: i64) -> String {
    let s = us.max(0) / 1_000_000;
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
    } else {
        format!("{}:{:02}", s / 60, s % 60)
    }
}

/// Back, play or pause, and on, round `middle`.
pub fn transport(c: &mut Draw, cx: &Cx, middle: f32, cy: f32) {
    let song = &cx.model.playing;
    let icon = if song.playing() {
        "pause-symbolic"
    } else {
        "play-symbolic"
    };
    let media = |method| call("Media1", method, Body::None);
    round_button(
        c,
        "backward-symbolic",
        middle - 46.0,
        cy,
        18.0,
        0.9,
        song.can_go_previous,
        media("Previous"),
    );
    round_button(
        c,
        icon,
        middle,
        cy,
        22.0,
        1.0,
        song.can_play_pause,
        media("PlayPause"),
    );
    round_button(
        c,
        "forward-symbolic",
        middle + 46.0,
        cy,
        18.0,
        0.9,
        song.can_go_next,
        media("Next"),
    );
}

/// The track, how much of the song is over, and its times at either end.
fn progress(c: &mut Draw, cx: &Cx, x: f32, right: f32, cy: f32) {
    let song = &cx.model.playing;
    if song.length_us <= 0 {
        return;
    }
    let at = song.position_at(cx.now_ms);
    let set = figures(12.0, 500);
    let side = c.measure(&time(song.length_us), set).max(28.0);
    c.ending(&time(at), set, x + side, cy, WHITE, 0.6);
    c.ending(&time(song.length_us), set, right, cy, WHITE, 0.6);
    let track = Rect::new(
        x + side + 10.0,
        cy - 2.0,
        right - x - 2.0 * side - 20.0,
        4.0,
    );
    let spot = Rect::new(track.x, cy - 10.0, track.w, 20.0);
    let lit = song.can_seek
        && c.target(
            spot,
            Action::Seek(track.x + c.shift.0, track.right() + c.shift.0),
        );
    let tall = if lit { 6.0 } else { 4.0 };
    let track = Rect::new(track.x, cy - tall / 2.0, track.w, tall);
    c.fill(track, tall / 2.0, WHITE, 0.2);
    let share = (at as f64 / song.length_us as f64).clamp(0.0, 1.0) as f32;
    c.fill(
        Rect {
            w: (track.w * share).max(tall),
            ..track
        },
        tall / 2.0,
        WHITE,
        0.95,
    );
}

pub fn draw(c: &mut Draw, cx: &mut Cx, area: Rect) {
    if !cx.model.playing.available {
        empty(
            c,
            area,
            "music",
            "Nothing is playing",
            "Play something and it shows here",
        );
        return;
    }
    let beside = cx.ui.lyrics;
    let player = Rect {
        w: if beside { SIDE } else { area.w },
        ..area
    };
    let side = if beside { LYRICS_COVER } else { COVER };
    let top = if beside {
        player.y + 4.0
    } else {
        player.cy() - side / 2.0
    };
    let art = Rect::new(player.x, top, side, side);
    cover(c, cx, art, if beside { 12.0 } else { 16.0 });

    let song = &cx.model.playing;
    let x = art.right() + if beside { 14.0 } else { 20.0 };
    let (first, second) = if beside {
        (art.cy() - 10.0, art.cy() + 11.0)
    } else {
        (art.y + 14.0, art.y + 36.0)
    };
    let title = style(if beside { 15.0 } else { 17.0 }, 600);
    c.fitted(&song.title, title, x, first, player.right() - x, WHITE, 1.0);
    let line = if beside {
        song.artist.clone()
    } else {
        song.subtitle()
    };
    c.fitted(
        &line,
        style(13.0, 400),
        x,
        second,
        player.right() - x,
        WHITE,
        0.55,
    );

    let (left, bar, buttons) = if beside {
        (player.x, art.bottom() + 24.0, player.bottom() - 18.0)
    } else {
        (x, art.y + 62.0, art.bottom() - 12.0)
    };
    progress(c, cx, left, player.right(), bar);
    transport(c, cx, (left + player.right()) / 2.0, buttons);
    let icon = if beside { "lyrics-fill" } else { "lyrics" };
    let alpha = if beside { 1.0 } else { 0.6 };
    round_button(
        c,
        icon,
        player.right() - 12.0,
        buttons,
        16.0,
        alpha,
        true,
        Action::Lyrics,
    );

    if beside {
        let x = player.right() + SIDE_GAP;
        lyrics(c, cx, Rect::new(x, area.y, area.right() - x, area.h));
    }
}

/// What the lyrics say when there are none to follow.
fn said(status: &str) -> (&'static str, &'static str) {
    match status {
        "loading" => ("Looking for lyrics", ""),
        "instrumental" => ("Instrumental", "No words in this one"),
        "error" => ("No connection", "Isle looks again on its own"),
        "unavailable" => (
            "Lyrics are unavailable",
            "LRCLIB isn\u{2019}t answering; Isle looks again on its own",
        ),
        "off" => ("Lyrics are off", ""),
        _ => ("No lyrics", ""),
    }
}

/// The sung line whole, those to come dimmer the further off, those sung dimmest.
fn brightness(line: usize, sung: Option<usize>) -> f32 {
    let ahead = line as isize - sung.map_or(-1, |line| line as isize);
    match ahead {
        0 => 1.0,
        1 => 0.59,
        2 => 0.45,
        3.. => 0.35,
        _ => 0.29,
    }
}

fn lyrics(c: &mut Draw, cx: &mut Cx, area: Rect) {
    let song = &cx.model.playing;
    let ms = song.position_at(cx.now_ms) / 1000;
    let lyrics = &cx.model.lyrics;
    let synced = lyrics.status == "synced";
    if lyrics.lines.is_empty() || !(synced || lyrics.status == "plain") {
        let (title, hint) = said(&lyrics.status);
        empty(c, area, "lyrics", title, hint);
        return;
    }
    let set = style(
        if synced { 18.0 } else { 15.0 },
        if synced { 700 } else { 500 },
    );
    let words = |line: &LyricLine| {
        if line.text.trim().is_empty() {
            "\u{266a}".to_owned()
        } else {
            line.text.clone()
        }
    };
    // Each line's top: a long one wraps.
    let mut tops = Vec::with_capacity(lyrics.lines.len() + 1);
    let mut tall = 0.0;
    for line in &lyrics.lines {
        tops.push(tall);
        tall += c.height(&words(line), set, area.w, 3) + LINE_GAP;
    }
    tops.push(tall);
    let sung = synced.then(|| lyrics.line_at(ms)).flatten();
    let at = if synced {
        // The line sung slides to its place over its first 400 ms.
        let now = sung.unwrap_or(0);
        let gone = (ms - lyrics.lines[now].time_ms).max(0) as f32 / 400.0;
        let eased = 1.0 - (1.0 - gone.min(1.0)).powi(3);
        let from = tops[now.saturating_sub(1)];
        from + (tops[now] - from) * eased - area.h * ANCHOR
    } else {
        cx.ui.hold_scroll(Page::Music, tall, area.h)
    };
    let seekable = synced && song.can_seek;
    super::list(c, area, at.max(0.5), f32::MAX, |c| {
        for (i, line) in lyrics.lines.iter().enumerate() {
            let y = area.y - at + tops[i];
            let height = tops[i + 1] - tops[i] - LINE_GAP;
            if y + height < area.y || y > area.bottom() {
                continue;
            }
            let row = Rect::new(area.x, y, area.w, height);
            // A line pressed is sung from its start.
            let lit = seekable
                && c.target(
                    row,
                    call("Media1", "SetPosition", Body::Number(line.time_ms * 1000)),
                );
            let alpha = if synced { brightness(i, sung) } else { 0.85 };
            let alpha = if lit { alpha.max(0.8) } else { alpha };
            c.paragraph(&words(line), set, area.x, y, area.w, 3, WHITE, alpha);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_are_written_as_a_player_does() {
        assert_eq!(time(187_000_000), "3:07");
        assert_eq!(time(3_723_000_000), "1:02:03");
        assert_eq!(time(-5), "0:00");
    }

    #[test]
    fn lines_dim_the_further_they_are() {
        assert_eq!(brightness(3, Some(3)), 1.0);
        assert!(brightness(4, Some(3)) > brightness(5, Some(3)));
        assert!(brightness(9, Some(3)) > brightness(2, Some(3)));
        // Before the first line, the first is the next to come.
        assert_eq!(brightness(0, None), brightness(4, Some(3)));
    }
}

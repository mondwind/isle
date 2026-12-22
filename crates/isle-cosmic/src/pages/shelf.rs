// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 zickrian

//! Things to keep close: what was copied, files, and a phone to share them with.

use super::{Action, Cx, Draw, Field, Page, call, field_plain, pill, round_button, sideways};
use crate::bus::Body;
use crate::canvas::{BLUE, GREEN, GREY, GREY_LIT, ORANGE, RED, Rect, WHITE, figures, style};
use crate::files;
use crate::model::{Clip, Phone};

const BAR: f32 = 36.0;
const CARD: f32 = 136.0;
const GAP: f32 = 8.0;
const TILE: f32 = 84.0;
const PREVIEW: f32 = 52.0;
/// The most files on the shelf (isle-core's `shelf::CAPACITY`).
pub const FILES: usize = 6;
/// The code's side with its white edge.
const CODE: f32 = 132.0;
const ROWS: usize = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Tab {
    #[default]
    Clipboard,
    Files,
    /// While sharing with a phone.
    Phone,
}

/// What was just done, said where it was done for a moment.
#[derive(Debug, Clone, PartialEq)]
pub enum Flash {
    Clip(u64),
    File(String),
    Added,
    Link,
    /// Clear all asks once more.
    Sure,
}

/// The kinds of copies, each with its filter's icon.
const KINDS: [(&str, &str); 4] = [
    ("text", "text"),
    ("link", "link"),
    ("image", "image"),
    ("files", "file"),
];

/// The copies on show: the pinned first, of the kind picked, with the words searched for in what a card shows or, as
/// isled found, anywhere in their text.
pub fn clips<'a>(cx: &'a Cx) -> Vec<&'a Clip> {
    let query = cx.ui.search.text().trim().to_lowercase();
    let mut all: Vec<&Clip> = (cx.model.clips.iter())
        .filter(|clip| cx.ui.kind.is_none_or(|kind| clip.kind == kind))
        .filter(|clip| {
            query.is_empty()
                || clip.preview.to_lowercase().contains(&query)
                || cx.ui.found.contains(&clip.id)
                || app(cx, clip).is_some_and(|name| name.to_lowercase().contains(&query))
        })
        .collect();
    all.sort_by_key(|clip| !clip.pinned);
    all
}

/// The app `clip` was copied from, by its name.
fn app<'a>(cx: &'a Cx, clip: &Clip) -> Option<&'a str> {
    let looks = cx.looks.get(&clip.app_id)?;
    (!looks.name.is_empty()).then_some(looks.name.as_str())
}

pub fn draw(c: &mut Draw, cx: &mut Cx, area: Rect) {
    let y = area.y + 14.0;
    let mut x = area.x;
    let tabs = [
        (Tab::Clipboard, "Clipboard"),
        (Tab::Files, "Files"),
        (Tab::Phone, "Phone"),
    ];
    let tabs = &tabs[..if cx.model.share.active { 3 } else { 2 }];
    let set = style(12.0, 600);
    let whole: f32 = tabs
        .iter()
        .map(|(_, name)| c.measure(name, set) + 24.0)
        .sum();
    c.fill(Rect::new(x, y - 13.0, whole + 4.0, 26.0), 13.0, GREY, 1.0);
    x += 2.0;
    for (tab, name) in tabs {
        let wide = c.measure(name, set) + 24.0;
        let rect = Rect::new(x, y - 11.0, wide, 22.0);
        let on = cx.ui.tab == *tab;
        let lit = c.target(rect, Action::Tab(*tab));
        if on {
            c.fill(rect, 11.0, WHITE, 0.22);
        }
        c.centred(
            name,
            set,
            rect.cx(),
            y,
            WHITE,
            if on || lit { 1.0 } else { 0.6 },
        );
        x += wide;
    }
    let bar = Rect::new(x + 14.0, area.y, area.right() - x - 14.0, 28.0);
    let page = Rect::new(area.x, area.y + BAR, area.w, area.h - BAR);
    match cx.ui.tab {
        Tab::Clipboard => clipboard(c, cx, bar, page),
        Tab::Files => shelf(c, cx, bar, page),
        Tab::Phone => phone(c, cx, bar, area, page),
    }
}

fn hint(c: &mut Draw, area: Rect, icon: &'static str, title: &str, words: &str) {
    let (x, y) = (area.cx(), area.cy());
    c.icon(icon, x, y - 24.0, 22.0, WHITE, 0.35);
    c.centred(title, style(14.0, 600), x, y + 2.0, WHITE, 0.85);
    c.centred(words, style(12.0, 400), x, y + 21.0, WHITE, 0.5);
}

// Clipboard.

fn clipboard(c: &mut Draw, cx: &mut Cx, bar: Rect, area: Rect) {
    let y = bar.cy();
    let off = !cx.settings.clipboard_history;
    let mut right = bar.right();
    if !off && !cx.model.clips.is_empty() {
        let sure = cx.ui.flash(&Flash::Sure);
        if sure {
            let words = "Clear all?";
            let wide = c.measure(words, style(12.0, 600)) + 26.0;
            pill(c, words, right - wide, y, false, Action::ClearClips);
            right -= wide + 6.0;
        } else {
            let (x, act) = (right - 12.0, Action::ClearClips);
            round_button(c, "trash", x, y, 14.0, 0.6, true, act);
            right -= 32.0;
        }
        if cx.ui.searching {
            let rect = Rect::new(right - 160.0, y - 13.0, 160.0, 26.0);
            field_plain(c, cx, Field::Search, rect, "Search");
            right = rect.x - 8.0;
        } else {
            let (x, act) = (right - 12.0, Action::Type(Field::Search));
            round_button(c, "search", x, y, 14.0, 0.6, true, act);
            right -= 36.0;
        }
        for (kind, icon) in KINDS.into_iter().rev() {
            let on = cx.ui.kind == Some(kind);
            let next = if on { None } else { Some(kind) };
            let spot = Rect::round(right - 12.0, y, 26.0, 26.0);
            let lit = c.target(spot, Action::Kind(next));
            if on {
                c.fill(spot, 13.0, WHITE, 0.16);
            }
            let dim = if cx.ui.kind.is_some() { 0.4 } else { 0.6 };
            let alpha = if on || lit { 1.0 } else { dim };
            c.icon(icon, spot.cx(), y, 14.0, WHITE, alpha);
            right -= 28.0;
        }
    }

    let found = clips(cx);
    if found.is_empty() {
        let (icon, title, words) = if off {
            let words = "Turn it on in Isle\u{2019}s settings";
            ("clipboard", "Clipboard history is off", words)
        } else if cx.model.clips.is_empty() {
            let words = "Copy something and it shows up here";
            ("clipboard", "Nothing copied yet", words)
        } else {
            (
                "search",
                "Nothing found",
                "Try other words or another filter",
            )
        };
        return hint(c, area, icon, title, words);
    }
    let found: Vec<Clip> = found.into_iter().cloned().collect();
    let long = found.len() as f32 * (CARD + GAP) - GAP;
    let chosen = cx.ui.chosen.map(|at| at.min(found.len() - 1));
    if let Some(at) = chosen.filter(|_| std::mem::take(&mut cx.ui.follow)) {
        // The card chosen by keyboard comes into view.
        let (from, to) = (at as f32 * (CARD + GAP), at as f32 * (CARD + GAP) + CARD);
        let (now, end) = cx.ui.scroll.entry(Page::Shelf).or_default();
        *end = (long - area.w).max(0.0);
        *now = now.min(from - 16.0).max(to + 16.0 - area.w);
    }
    let at = cx.ui.hold_scroll(Page::Shelf, long, area.w);
    let cx: &Cx = cx;
    sideways(c, area, at, long, |c| {
        for (i, clip) in found.iter().enumerate() {
            let x = area.x - at + i as f32 * (CARD + GAP);
            if x < area.right() && x + CARD > area.x {
                let rect = Rect::new(x, area.y, CARD, area.h);
                card(c, cx, clip, rect, chosen == Some(i));
            }
        }
    });
}

/// Looks like code: braces, semicolons at a line's end, arrows, indents.
fn is_code(text: &str) -> bool {
    text.lines().any(|line| {
        let end = line.trim_end();
        end.ends_with(['{', '}', ';'])
            || line.contains("=>")
            || line.contains("</")
            || (line.starts_with("  ") && !end.is_empty())
    })
}

/// A link's site.
fn host(url: &str) -> &str {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let host = rest.split(['/', '?', '#']).next().unwrap_or(rest);
    host.rsplit('@').next().unwrap_or(host)
}

fn card(c: &mut Draw, cx: &Cx, clip: &Clip, rect: Rect, chosen: bool) {
    let lit = c.target(rect, Action::Clip(clip.id));
    c.fill(rect, 12.0, WHITE, if lit { 0.12 } else { 0.07 });
    let foot = rect.bottom() - 14.0;
    let body = Rect::new(
        rect.x + 10.0,
        rect.y + 8.0,
        rect.w - 20.0,
        foot - 12.0 - rect.y - 8.0,
    );
    let mut over = false;
    match clip.kind.as_str() {
        "image" => {
            let thumb = clip.thumb.as_deref().or(clip.image.as_deref());
            over = thumb.is_some_and(|path| c.photo(path.as_ref(), rect, 12.0));
            if !over {
                c.icon("image", rect.cx(), rect.cy() - 8.0, 22.0, WHITE, 0.4);
            }
            if let (Some(w), Some(h)) = (clip.width, clip.height)
                && !lit
            {
                let words = format!("{w} \u{d7} {h}");
                let set = figures(10.0, 600);
                let wide = c.measure(&words, set) + 12.0;
                let spot = Rect::new(rect.x + 6.0, rect.y + 6.0, wide, 17.0);
                c.fill(spot, 8.5, [0.0; 3], 0.55);
                c.centred(&words, set, spot.cx(), spot.cy(), WHITE, 0.95);
            }
        }
        "link" => {
            c.icon("link", body.x + 7.0, body.y + 9.0, 14.0, BLUE, 1.0);
            let set = style(12.0, 600);
            c.fitted(
                host(&clip.preview),
                set,
                body.x + 20.0,
                body.y + 9.0,
                body.w - 20.0,
                WHITE,
                0.95,
            );
            let words = clip.preview.trim();
            c.paragraph(
                words,
                style(11.0, 400),
                body.x,
                body.y + 28.0,
                body.w,
                2,
                WHITE,
                0.55,
            );
        }
        "files" => {
            let mut names = clip.preview.lines();
            let first = names.next().unwrap_or_default();
            let icon = "file";
            c.icon(icon, body.x + 10.0, body.y + 13.0, 20.0, WHITE, 0.8);
            c.paragraph(
                first,
                style(12.0, 600),
                body.x,
                body.y + 38.0,
                body.w,
                2,
                WHITE,
                0.95,
            );
            if clip.uris.len() > 1 {
                let more = format!("+{} more", clip.uris.len() - 1);
                c.text(
                    &more,
                    style(11.0, 500),
                    body.x + 28.0,
                    body.y + 13.0,
                    WHITE,
                    0.55,
                );
            }
        }
        _ => {
            let text = clip.preview.trim();
            let set = style(if is_code(text) { 11.0 } else { 12.0 }, 400);
            c.paragraph(text, set, body.x, body.y + 8.0, body.w, 4, WHITE, 0.92);
        }
    }

    let flashes = cx.ui.flash(&Flash::Clip(clip.id));
    let buttons = lit && !flashes;
    if over {
        let shade = Rect::new(rect.x + 6.0, foot - 10.0, rect.w - 12.0, 20.0);
        c.fill(shade, 10.0, [0.0; 3], 0.6);
    }
    let edge = if over { 12.0 } else { 10.0 };
    let (x, mut right) = (rect.x + edge, rect.right() - edge);
    if flashes {
        c.icon("check-symbolic", x + 6.0, foot, 12.0, GREEN, 1.0);
        c.text("Copied", style(11.0, 600), x + 17.0, foot, GREEN, 1.0);
    } else if buttons {
        let remove = call("Clipboard1", "Remove", Body::Id(clip.id));
        small(c, "close-symbolic", right - 7.0, foot, 9.0, remove);
        right -= 22.0;
        if clip.kind != "link" {
            let icon = if clip.kind == "text" {
                "tasks"
            } else {
                "shelf"
            };
            small(c, icon, right - 7.0, foot, 13.0, Action::ClipGive(clip.id));
            right -= 22.0;
        }
        let pin = call(
            "Clipboard1",
            "SetPinned",
            Body::IdFlag(clip.id, !clip.pinned),
        );
        let icon = if clip.pinned { "pin-fill" } else { "pin" };
        small(c, icon, right - 7.0, foot, 13.0, pin);
        right -= 22.0;
    } else {
        let words = super::notifications::ago(clip.at_ms, cx.now_ms, cx.tz);
        let ink = if over { 0.85 } else { 0.45 };
        right -= c.ending(&words, figures(10.0, 500), right, foot, WHITE, ink) + 6.0;
        if clip.pinned {
            c.icon("pin-fill", right - 5.0, foot, 11.0, ORANGE, 1.0);
            right -= 16.0;
        }
    }
    if !flashes {
        let looks = cx.looks.get(&clip.app_id);
        let mut x = x;
        if let Some(icon) = looks.and_then(|looks| looks.icon.as_ref()) {
            c.picture(icon, Rect::new(x, foot - 7.0, 14.0, 14.0), 0.0);
            x += 18.0;
        }
        if let Some(name) = app(cx, clip)
            && right - x > 24.0
        {
            c.fitted(name, style(10.0, 500), x, foot, right - x, WHITE, 0.6);
        }
    }
    if chosen {
        c.outline(rect.inset(1.0), 11.0, 2.0, WHITE, 0.95);
    }
}

/// A button on a card.
fn small(c: &mut Draw, icon: &'static str, x: f32, y: f32, size: f32, action: Action) {
    let lit = c.target(Rect::round(x, y, 22.0, 22.0), action);
    c.icon(icon, x, y, size, WHITE, if lit { 1.0 } else { 0.65 });
}

// Files.

fn shelf(c: &mut Draw, cx: &Cx, bar: Rect, area: Rect) {
    let y = bar.cy();
    let mut right = bar.right();
    if !cx.model.share.active {
        let words = "Phone";
        let set = style(12.0, 600);
        let wide = c.measure(words, set) + 42.0;
        let rect = Rect::new(right - wide, y - 13.0, wide, 26.0);
        let lit = c.target(rect, call("Share1", "Start", Body::None));
        c.fill(rect, 13.0, if lit { GREY_LIT } else { GREY }, 1.0);
        c.icon("smartphone-symbolic", rect.x + 18.0, y, 13.0, WHITE, 0.9);
        c.text(words, set, rect.x + 29.0, y, WHITE, 0.95);
        right = rect.x - 12.0;
    }
    let all = &cx.model.shelf;
    let (count, full) = (all.len(), all.len() >= FILES);
    let own = all.iter().any(|item| files::is_own(&item.uri));
    let (words, ink) = match (cx.ui.dropping, full) {
        (true, true) => ("Full \u{b7} remove a file first".to_owned(), RED),
        (true, false) => ("Drop to keep it on the shelf".to_owned(), WHITE),
        _ if cx.ui.flash(&Flash::Added) => ("Added".to_owned(), GREEN),
        _ if count == 0 => (String::new(), WHITE),
        _ if full => ("Full \u{b7} remove a file to add another".to_owned(), WHITE),
        _ if own => {
            let words =
                format!("{count} of {FILES} \u{b7} click to copy, \u{2193} to save, or drag out");
            (words, WHITE)
        }
        _ => {
            let words = format!("{count} of {FILES} \u{b7} click to copy, or drag into any app");
            (words, WHITE)
        }
    };
    let set = style(12.0, 400);
    let wide = c.measure(&words, set).min(right - bar.x);
    let alpha = if ink == WHITE { 0.5 } else { 1.0 };
    c.fitted(&words, set, right - wide, y, wide, ink, alpha);

    if cx.ui.dropping {
        let edge = if full { RED } else { WHITE };
        c.fill(area, 14.0, edge, 0.06);
        c.outline(
            area.inset(0.75),
            13.0,
            1.5,
            edge,
            if full { 0.7 } else { 0.35 },
        );
    }
    if all.is_empty() && !cx.ui.dropping {
        let words = "Drop files here, then drag them into any app";
        return hint(c, area, "shelf", "No files on the shelf", words);
    }
    let step = (area.w - TILE) / (FILES - 1) as f32;
    let mut x = area.x;
    if cx.ui.dropping && !full {
        let slot = preview_of(x, area);
        c.outline(slot.inset(0.75), 10.0, 1.5, WHITE, 0.6);
        c.icon("plus-symbolic", slot.cx(), slot.cy(), 16.0, WHITE, 0.7);
        c.centred(
            "Drop here",
            style(11.0, 500),
            slot.cx(),
            slot.bottom() + 14.0,
            WHITE,
            0.7,
        );
        x += step;
    }
    for item in all {
        tile(
            c,
            cx,
            &item.uri,
            &item.name,
            Rect::new(x, area.y, TILE, area.h),
        );
        x += step;
    }
}

fn preview_of(x: f32, area: Rect) -> Rect {
    Rect::new(x + (TILE - PREVIEW) / 2.0, area.y + 14.0, PREVIEW, PREVIEW)
}

fn tile(c: &mut Draw, cx: &Cx, uri: &str, name: &str, rect: Rect) {
    let lit = c.target(rect, Action::File(uri.to_owned()));
    if lit {
        c.fill(rect, 12.0, WHITE, 0.08);
    }
    let square = preview_of(rect.x, rect);
    match cx.previews.get(uri) {
        Some(Some(picture)) => c.picture(picture, square, 10.0),
        _ => {
            c.fill(square, 10.0, WHITE, 0.1);
            c.icon("file", square.cx(), square.cy(), 22.0, WHITE, 0.7);
        }
    }
    let y = square.bottom() + 15.0;
    if cx.ui.flash(&Flash::File(uri.to_owned())) {
        c.centred("Copied", style(11.0, 600), rect.cx(), y, GREEN, 1.0);
    } else {
        let set = style(11.0, 500);
        // As many letters as fit, the middle left out.
        let mut most = 16;
        let mut words = files::short(name, most);
        while c.measure(&words, set) > rect.w - 6.0 && most > 5 {
            most -= 1;
            words = files::short(name, most);
        }
        c.centred(&words, set, rect.cx(), y, WHITE, 0.85);
    }
    let remove = call("Shelf1", "Remove", Body::Text(uri.to_owned()));
    corner(
        c,
        "close-symbolic",
        square.right() - 1.0,
        square.y + 1.0,
        8.0,
        remove,
    );
    if lit && files::is_own(uri) {
        let save = Action::SaveFile(uri.to_owned());
        corner(
            c,
            "save-symbolic",
            square.x + 1.0,
            square.y + 1.0,
            10.0,
            save,
        );
    }
}

/// A round button on a preview's corner.
fn corner(c: &mut Draw, icon: &'static str, x: f32, y: f32, size: f32, action: Action) {
    let lit = c.target(Rect::round(x, y, 22.0, 22.0), action);
    c.dot(x, y, 18.0, if lit { [0.45; 3] } else { [0.24; 3] }, 1.0);
    c.icon(icon, x, y, size, WHITE, 1.0);
}

// Phone.

fn note(network: &str) -> Option<&'static str> {
    match network {
        "public" => Some("This network looks public \u{b7} use your phone\u{2019}s hotspot"),
        "open" => Some("Open Wi-Fi: others nearby could see the files \u{b7} try a hotspot"),
        "unknown" => Some("Only share on a network you trust"),
        _ => None,
    }
}

fn phone(c: &mut Draw, cx: &Cx, bar: Rect, whole: Rect, area: Rect) {
    let share = &cx.model.share;
    let code = Rect::new(whole.right() - CODE, whole.y, CODE, CODE);
    qr(c, &cx.model.code.qr, code);
    let right = code.x - 20.0;
    let stop = "Stop";
    let wide = c.measure(stop, style(12.0, 600)) + 26.0;
    let stops = call("Share1", "Stop", Body::None);
    pill(c, stop, right - wide, bar.cy(), false, stops);

    let (mut y, w) = (area.y, right - area.x);
    let asks = share.asking.len().min(2);
    let phones = share.phones.len().min(ROWS - asks.min(ROWS));
    let network = note(&share.network);
    if asks == 0 && phones < ROWS {
        c.text(
            "Scan with your phone",
            style(15.0, 600),
            area.x,
            y + 9.0,
            WHITE,
            1.0,
        );
        y += 26.0;
    }
    if asks + phones == 0 {
        let avoid = matches!(share.network.as_str(), "public" | "open");
        let first = network
            .filter(|_| avoid)
            .unwrap_or("Same Wi-Fi as this computer, or its hotspot");
        let steps = [
            first,
            "Scan the code with the camera",
            "Allow it here with the code it shows",
        ];
        for (i, words) in steps.into_iter().enumerate() {
            let cy = y + 8.0;
            c.dot(area.x + 8.0, cy, 16.0, WHITE, 0.14);
            c.centred(
                &(i + 1).to_string(),
                figures(10.0, 700),
                area.x + 8.0,
                cy,
                WHITE,
                0.9,
            );
            let ink = if i == 0 && avoid { ORANGE } else { WHITE };
            let alpha = if ink == WHITE { 0.75 } else { 1.0 };
            c.fitted(
                words,
                style(12.0, 400),
                area.x + 24.0,
                cy,
                w - 24.0,
                ink,
                alpha,
            );
            y += 21.0;
        }
        let blocked = share.firewall.is_some();
        let (words, button) = if blocked {
            ("Phone can\u{2019}t connect? ufw may block it", "Copy fix")
        } else {
            ("Can\u{2019}t scan? Send the link another way", "Copy link")
        };
        let button = if cx.ui.flash(&Flash::Link) {
            "Copied"
        } else {
            button
        };
        let cy = whole.bottom() - 14.0;
        let wide = c.measure(button, style(12.0, 600)) + 26.0;
        pill(c, button, right - wide, cy, false, Action::CopyLink);
        c.fitted(
            words,
            style(12.0, 400),
            area.x,
            cy,
            w - wide - 10.0,
            WHITE,
            0.5,
        );
        return;
    }
    for ask in share.asking.iter().take(asks) {
        let row = Rect::new(area.x, y, w, 40.0);
        c.fill(row, 12.0, WHITE, 0.07);
        let set = style(12.0, 600);
        let allow = c.measure("Allow", set) + 26.0;
        let deny = c.measure("Deny", set) + 26.0;
        let answer = |on| call("Share1", "Answer", Body::TextFlag(ask.id.clone(), on));
        let from = row.right() - 8.0 - allow;
        pill(c, "Allow", from, row.cy(), true, answer(true));
        pill(c, "Deny", from - 6.0 - deny, row.cy(), false, answer(false));
        let room = from - 6.0 - deny - row.x - 20.0;
        let words = format!("Code {}", ask.code);
        c.fitted(
            &words,
            figures(13.0, 700),
            row.x + 12.0,
            row.y + 13.0,
            room,
            WHITE,
            1.0,
        );
        c.fitted(
            &said(ask),
            style(11.0, 400),
            row.x + 12.0,
            row.y + 28.0,
            room,
            WHITE,
            0.5,
        );
        y += 46.0;
    }
    for phone in share.phones.iter().take(phones) {
        let row = Rect::new(area.x, y, w, 26.0);
        c.fill(row, 10.0, WHITE, 0.07);
        let (dot, alpha) = if phone.here {
            (GREEN, 0.95)
        } else {
            (WHITE, 0.5)
        };
        c.dot(
            row.x + 13.0,
            row.cy(),
            7.0,
            dot,
            if phone.here { 1.0 } else { 0.35 },
        );
        let mut words = said(phone);
        if !phone.here {
            words.push_str(" \u{b7} away");
        }
        let x = row.x + 24.0;
        c.fitted(
            &words,
            style(12.0, 500),
            x,
            row.cy(),
            row.right() - 32.0 - x,
            WHITE,
            alpha,
        );
        let gone = call("Share1", "Remove", Body::Text(phone.id.clone()));
        small(
            c,
            "close-symbolic",
            row.right() - 15.0,
            row.cy(),
            10.0,
            gone,
        );
        y += 32.0;
    }
    if let Some(words) = network
        && asks + phones < ROWS
    {
        c.icon("warning-symbolic", area.x + 7.0, y + 8.0, 12.0, ORANGE, 1.0);
        c.fitted(
            words,
            style(11.0, 500),
            area.x + 19.0,
            y + 8.0,
            w - 19.0,
            ORANGE,
            1.0,
        );
    }
}

fn said(phone: &Phone) -> String {
    format!("{} \u{b7} {}", phone.device, phone.address)
}

/// The code, black on white, each of its squares whole pixels so a camera reads it.
fn qr(c: &mut Draw, rows: &[String], rect: Rect) {
    c.fill(rect, 10.0, WHITE, 1.0);
    let Some(side) = rows.first().map(|row| row.len()).filter(|side| *side > 0) else {
        return;
    };
    // Two squares of white round it.
    let px = ((rect.w * c.scale / (side + 4) as f32).floor()).max(1.0) / c.scale;
    let from =
        |start: f32| ((start + (rect.w - px * side as f32) / 2.0) * c.scale).round() / c.scale;
    let (x0, y0) = (from(rect.x), from(rect.y));
    for (y, row) in rows.iter().enumerate() {
        let row = row.as_bytes();
        let mut x = 0;
        while x < row.len() {
            let run = row[x..]
                .iter()
                .take_while(|square| **square == b'1')
                .count();
            if run > 0 {
                let square = Rect::new(x0 + x as f32 * px, y0 + y as f32 * px, run as f32 * px, px);
                c.fill(square, 0.0, [0.0; 3], 1.0);
            }
            x += run.max(1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_link_is_told_by_its_site() {
        assert_eq!(host("https://jo@example.org/a?b"), "example.org");
        assert_eq!(host("http://example.org"), "example.org");
        assert_eq!(host("odd"), "odd");
    }

    #[test]
    fn code_looks_like_code() {
        assert!(is_code("fn main() {\n    go();\n}"));
        assert!(is_code("<p>Hi</p>"));
        assert!(!is_code("Dinner at 8?\nBring bread"));
    }
}

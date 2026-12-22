// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 zickrian

//! The call under way: its window live, who it is with, how long it lasts, mute, and the way back to it.

use isle_core::call::{PREVIEW_HEIGHT, kind, preview_width};

use super::{Action, Cx, Draw, music};
use crate::canvas::{BLACK, CARD, GREEN, GREY, GREY_LIT, Rect, Rgb, WHITE, figures, style};

const TALL: f32 = PREVIEW_HEIGHT as f32;
const RADIUS: f32 = 14.0;
const GAP: f32 = 22.0;
const BAR: f32 = 16.0;

/// "4:12".
pub fn length(cx: &Cx) -> String {
    music::time(cx.model.call.lasts(cx.now_ms) * 1000)
}

pub fn draw(c: &mut Draw, cx: &mut Cx, area: Rect) {
    let call = &cx.model.call;
    let there = call.window().is_some();
    let picture = call.picture.as_ref().filter(|_| cx.settings.call_preview);
    let wide = match picture {
        // As it was taken: the window's shape, within bounds.
        Some(picture) => TALL * picture.width() as f32 / picture.height() as f32,
        None => preview_width(None) as f32,
    };
    let preview = Rect::new(area.x, area.cy() - TALL / 2.0, wide, TALL);
    match picture {
        Some(picture) => c.picture(picture, preview, RADIUS),
        None => frame(c, cx, preview),
    }
    c.outline(preview, RADIUS, 1.0, WHITE, 0.1);
    if there && c.target(preview, Action::OpenCall) {
        c.dot(preview.cx(), preview.cy(), 34.0, BLACK, 0.6);
        c.icon(
            "open-symbolic",
            preview.cx(),
            preview.cy(),
            16.0,
            WHITE,
            1.0,
        );
    }

    let x = preview.right() + GAP;
    let (right, cy) = (area.right(), area.cy());
    let name = call.name();
    let set = style(17.0, 700);
    let long = c.ending(
        &length(cx),
        figures(17.0, 700),
        right,
        cy - 33.0,
        GREEN,
        1.0,
    );
    c.fitted(
        &name,
        set,
        x,
        cy - 33.0,
        right - long - 12.0 - x,
        WHITE,
        1.0,
    );
    let kind = kind(cx.model.system.camera_in_use, &name, call.app());
    c.fitted(&kind, style(11.0, 400), x, cy - 12.0, right - x, WHITE, 0.6);

    let (sign, words) = if call.muted() {
        ("mic-off-symbolic", "Muted")
    } else {
        ("mic-symbolic", "Mute")
    };
    let (back, lit, ink) = if call.muted() {
        (WHITE, [0.86; 3], BLACK)
    } else {
        (GREY, GREY_LIT, WHITE)
    };
    let mute = Some(Action::Mute(!call.muted()));
    button(
        c,
        sign,
        words,
        (x, false),
        cy + 26.0,
        [back, lit, ink],
        mute,
    );
    let open = there.then_some(Action::OpenCall);
    let green = [GREEN, GREEN.map(|part| (part * 1.15).min(1.0)), BLACK];
    button(
        c,
        "open-symbolic",
        "Open call",
        (right, true),
        cy + 26.0,
        green,
        open,
    );
}

/// The window without its picture: a bar with three dots over the app's icon.
fn frame(c: &mut Draw, cx: &Cx, rect: Rect) {
    c.fill(rect, RADIUS, CARD, 1.0);
    let line = Rect::new(rect.x, rect.y + BAR, rect.w, 1.0);
    c.fill(line, 0.0, WHITE, 0.08);
    for dot in 0..3 {
        let x = rect.x + 13.0 + dot as f32 * 8.0;
        c.dot(x, rect.y + BAR / 2.0 + 1.0, 4.0, WHITE, 0.3);
    }
    let cy = rect.cy() + BAR / 2.0;
    let looks = cx.looks.get(cx.model.call.app_id());
    match looks.and_then(|looks| looks.icon.as_ref()) {
        Some(icon) => c.picture(icon, Rect::round(rect.cx(), cy, 32.0, 32.0), 0.0),
        None => c.icon("phone-fill", rect.cx(), cy, 28.0, WHITE, 0.5),
    }
}

/// A pill with a sign and its caption, from `x` on, or up to it; its colours at rest, under the pointer, and its ink's.
fn button(
    c: &mut Draw,
    sign: &'static str,
    words: &str,
    (x, ends): (f32, bool),
    cy: f32,
    [back, lit, ink]: [Rgb; 3],
    action: Option<Action>,
) {
    let set = style(12.0, 600);
    let wide = 12.0 + 13.0 + 6.0 + c.measure(words, set) + 13.0;
    let rect = Rect::new(if ends { x - wide } else { x }, cy - 13.0, wide, 26.0);
    let alpha = if action.is_some() { 1.0 } else { 0.4 };
    let over = action.is_some_and(|action| c.target(rect, action));
    c.fill(rect, 13.0, if over { lit } else { back }, alpha);
    c.icon(sign, rect.x + 18.5, cy, 13.0, ink, alpha);
    c.text(words, set, rect.x + 31.0, cy, ink, alpha);
}

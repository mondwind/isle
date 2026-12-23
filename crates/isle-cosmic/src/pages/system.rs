// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 zickrian

//! The computer's own use: a card each for the processor, memory, graphics and network, with its last minute.

use super::{Cx, Draw, empty};
use crate::canvas::{BLUE, CARD, GREEN, ORANGE, RED, Rect, Rgb, WHITE, figures, style};
use crate::monitor::{Heat, Metric, Wanted, load};

const GAP: f32 = 8.0;
const PURPLE: Rgb = [0.75, 0.35, 0.95];
const AMBER: Rgb = [1.0, 0.839, 0.039];

/// The colour of something that hot; none while calm.
fn ink(heat: Heat) -> Option<Rgb> {
    match heat {
        Heat::Calm => None,
        Heat::Warm => Some(AMBER),
        Heat::Hot => Some(RED),
    }
}

pub fn draw(c: &mut Draw, cx: &Cx, area: Rect) {
    let wanted = Wanted::of(cx.settings);
    let cards: Vec<_> = [
        (wanted.cpu, Metric::Cpu, "CPU", BLUE),
        (wanted.memory, Metric::Memory, "Memory", GREEN),
        (wanted.gpu, Metric::Gpu, "GPU", PURPLE),
        (wanted.network, Metric::Network, "Network", ORANGE),
    ]
    .into_iter()
    .filter(|card| card.0)
    .collect();
    if cards.is_empty() {
        let hint = "Turn on CPU, memory, GPU or network in Settings.";
        return empty(c, area, "display-symbolic", "No metrics selected", hint);
    }
    let wide = (area.w - GAP * (cards.len() - 1) as f32) / cards.len() as f32;
    for (i, (_, metric, name, rgb)) in cards.into_iter().enumerate() {
        let card = cx.model.board.card(metric);
        let spot = Rect::new(area.x + i as f32 * (wide + GAP), area.y, wide, area.h);
        // Dimmed where there is nothing to read.
        let dim = |alpha: f32| if card.live { alpha } else { 0.35 };
        c.fill(spot, 12.0, CARD, if card.live { 1.0 } else { 0.6 });
        let (x, room) = (spot.x + 10.0, wide - 20.0);
        let y = spot.y + 8.0;
        c.fitted(name, style(12.0, 500), x, y + 7.0, room, WHITE, dim(0.6));
        let text = if card.text.is_empty() {
            "\u{2014}"
        } else {
            &card.text
        };
        c.fitted(text, figures(16.0, 700), x, y + 25.0, room, WHITE, dim(1.0));
        let (hue, alpha) = ink(card.heat).map_or((WHITE, dim(0.55)), |hue| (hue, 1.0));
        c.fitted(
            &card.detail,
            figures(11.0, 500),
            x,
            y + 43.0,
            room,
            hue,
            alpha,
        );
        if cx.settings.system_network_graph {
            let graph = Rect::new(x, y + 55.0, room, spot.bottom() - 7.0 - y - 55.0);
            let network = metric == Metric::Network;
            c.graph(&card.line(false, network), graph, rgb, true);
            if network {
                c.graph(&card.line(true, true), graph, rgb, false);
            }
        }
    }
}

/// The processor and memory on Home: a meter each.
pub fn meters(c: &mut Draw, cx: &Cx, body: Rect) -> bool {
    let wanted = Wanted::of(cx.settings);
    let mut y = body.y + 12.0;
    for (on, metric, name) in [
        (wanted.cpu, Metric::Cpu, "CPU"),
        (wanted.memory, Metric::Memory, "Memory"),
    ] {
        if !on {
            continue;
        }
        let card = cx.model.board.card(metric);
        c.text(name, style(12.0, 500), body.x, y, WHITE, 0.95);
        let text = if card.live { &card.text } else { "\u{2014}" };
        c.ending(text, figures(12.0, 600), body.right(), y, WHITE, 0.9);
        let track = Rect::new(body.x, y + 13.0, body.w, 5.0);
        c.fill(track, 2.5, WHITE, 0.1);
        let share = card.share.clamp(0.0, 1.0) as f32;
        if share > 0.0 {
            let filled = Rect {
                w: (track.w * share).max(5.0),
                ..track
            };
            let hue = ink(load(card.share));
            let alpha = if hue.is_some() { 1.0 } else { 0.8 };
            c.fill(filled, 2.5, hue.unwrap_or(WHITE), alpha);
        }
        y += 40.0;
    }
    wanted.cpu || wanted.memory
}

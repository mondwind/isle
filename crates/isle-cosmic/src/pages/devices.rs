// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 zickrian

//! Isle's own headphones, mice and keyboards on Bluetooth, and their batteries.

use super::{Cx, Draw, Page, empty};
use crate::canvas::{GREEN, RED, Rect, WHITE, figures, style};

const ROW: f32 = 46.0;
const GAP: f32 = 6.0;

pub fn draw(c: &mut Draw, cx: &mut Cx, area: Rect) {
    let devices = &cx.model.system.bluetooth;
    if devices.is_empty() {
        empty(
            c,
            area,
            "bluetooth-symbolic",
            "No devices connected",
            "Bluetooth devices show here with their battery",
        );
        return;
    }
    let tall = devices.len() as f32 * (ROW + GAP) - GAP;
    let at = cx.ui.hold_scroll(Page::Devices, tall, area.h);
    super::list(c, area, at, tall, |c| {
        for (i, device) in devices.iter().enumerate() {
            let row = Rect::new(area.x, area.y - at + i as f32 * (ROW + GAP), area.w, ROW);
            c.fill(row, 12.0, WHITE, 0.07);
            let tile = Rect::new(row.x + 8.0, row.cy() - 15.0, 30.0, 30.0);
            c.fill(tile, 8.0, WHITE, 0.14);
            c.icon(
                crate::icons::device(&device.icon),
                tile.cx(),
                tile.cy(),
                16.0,
                WHITE,
                1.0,
            );
            let mut right = row.right() - 14.0;
            if let Some(battery) = device.battery {
                let low = battery <= 20.0;
                let ink = if low { RED } else { GREEN };
                c.circle(right - 9.0, row.cy(), 8.0, 2.5, ink, 0.25);
                c.arc(
                    right - 9.0,
                    row.cy(),
                    8.0,
                    2.5,
                    battery as f32 / 100.0,
                    ink,
                    1.0,
                );
                right -= 26.0;
                right -= c.ending(
                    &format!("{battery:.0}%"),
                    figures(13.0, 600),
                    right,
                    row.cy(),
                    WHITE,
                    0.9,
                );
                right -= 12.0;
            }
            let x = tile.right() + 12.0;
            c.fitted(
                &device.name,
                style(13.0, 600),
                x,
                row.cy(),
                right - x,
                WHITE,
                1.0,
            );
        }
    });
}

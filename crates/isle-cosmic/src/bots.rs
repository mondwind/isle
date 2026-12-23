// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 zickrian

//! Isle's assistant as it looks (bot.js draws the same): a soft, lit body with two eyes, posed by `isle_core::bot`.

use std::f64::consts::PI;

use isle_core::bot::{Badge, Bot, EyePose, Glyph, Icon, Pose, SAMPLES, Shades, shapes};
use tiny_skia::{
    Color, FillRule, GradientStop, LineCap, LinearGradient, Mask, Paint, Path, PathBuilder, Pixmap,
    Point, RadialGradient, Shader, SpreadMode, Stroke, Transform,
};

use crate::canvas::{Rect, rounded};
use crate::pages::Draw;

/// Room round its box for a hop or a shake, as a part of its size.
const ROOM: f32 = 0.2;

/// A still copy in `rect`: with `fills` its body as large as that, not its box; `badge` on its corner.
pub fn icon(c: &mut Draw, icon: &Icon, rect: Rect, fills: bool, badge: Option<Badge>) {
    let size = f64::from(rect.w * c.scale);
    let pose = icon.bot.pose(size);
    let (x, y, w, h) = icon.bot.bounds(size);
    drawn(c, rect, |into, place| {
        let place = if fills {
            let share = size / w.max(h).max(1.0);
            let middle = (size - w * share, size - h * share);
            place
                .pre_translate((middle.0 / 2.0) as f32, (middle.1 / 2.0) as f32)
                .pre_scale(share as f32, share as f32)
                .pre_translate(-x as f32, -y as f32)
        } else {
            place
        };
        paint(into, &pose, place)?;
        if let Some(badge) = badge {
            corner(into, badge, size as f32, place);
        }
        Some(())
    });
}

/// The living one, as it stands now.
pub fn draw(c: &mut Draw, bot: &Bot, rect: Rect) {
    let pose = bot.pose(f64::from(rect.w * c.scale));
    drawn(c, rect, |into, place| paint(into, &pose, place));
}

/// Hands `paint` a picture as large as `rect` and the room round it, and draws that.
fn drawn(c: &mut Draw, rect: Rect, paint: impl FnOnce(&mut Pixmap, Transform) -> Option<()>) {
    let room = rect.w * ROOM;
    let (w, h) = (rect.w + 2.0 * room, rect.h + 2.0 * room);
    let pixels = |side: f32| (side * c.scale).ceil().max(1.0) as u32;
    let Some(mut into) = Pixmap::new(pixels(w), pixels(h)) else {
        return;
    };
    let place = Transform::from_translate(room * c.scale, room * c.scale);
    if paint(&mut into, place).is_some() {
        let whole = Rect::new(rect.x - room, rect.y - room, w, h);
        c.picture(&into, whole, 0.0);
    }
}

fn color(rgb: [f64; 3], alpha: f64) -> Color {
    let part = |v: f64| v.clamp(0.0, 1.0) as f32;
    Color::from_rgba(part(rgb[0]), part(rgb[1]), part(rgb[2]), part(alpha)).unwrap_or(Color::BLACK)
}

fn point((x, y): (f64, f64)) -> Point {
    Point::from_xy(x as f32, y as f32)
}

fn shaded(shader: Shader<'static>) -> Paint<'static> {
    Paint {
        shader,
        anti_alias: true,
        ..Paint::default()
    }
}

fn solid(rgb: [f64; 3], alpha: f64) -> Paint<'static> {
    shaded(Shader::SolidColor(color(rgb, alpha)))
}

fn stops(all: &[(f64, [f64; 3], f64)]) -> Vec<GradientStop> {
    all.iter()
        .map(|&(at, rgb, alpha)| GradientStop::new(at as f32, color(rgb, alpha)))
        .collect()
}

/// From the first circle (its middle and radius) to the second.
fn radial(
    from: ((f64, f64), f64),
    to: ((f64, f64), f64),
    all: &[(f64, [f64; 3], f64)],
) -> Option<Paint<'static>> {
    let shader = RadialGradient::new(
        point(from.0),
        from.1 as f32,
        point(to.0),
        to.1 as f32,
        stops(all),
        SpreadMode::Pad,
        Transform::identity(),
    )?;
    Some(shaded(shader))
}

/// Down from `top` to `bottom`.
fn down(top: f64, bottom: f64, all: &[(f64, [f64; 3], f64)]) -> Option<Paint<'static>> {
    let (from, to) = (point((0.0, top)), point((0.0, bottom)));
    let shader = LinearGradient::new(from, to, stops(all), SpreadMode::Pad, Transform::identity())?;
    Some(shaded(shader))
}

/// A body's light: its lit side at the top left, itself, then its shade.
fn lit(r: f64, shades: &Shades, alpha: f64) -> Option<Paint<'static>> {
    radial(
        ((-0.38 * r, -0.42 * r), 0.0),
        ((-0.1 * r, -0.1 * r), 1.35 * r),
        &[
            (0.0, shades.light, alpha),
            (0.45, shades.base, alpha),
            (1.0, shades.shade, alpha),
        ],
    )
}

/// A smooth curve through the body's points.
fn outline(points: &[(f64, f64); SAMPLES]) -> Option<Path> {
    let p = |i: usize| points[i % SAMPLES];
    let mut path = PathBuilder::new();
    path.move_to(p(0).0 as f32, p(0).1 as f32);
    for i in 0..SAMPLES {
        let (a, b, c, d) = (p(i + SAMPLES - 1), p(i), p(i + 1), p(i + 2));
        path.cubic_to(
            (b.0 + (c.0 - a.0) / 6.0) as f32,
            (b.1 + (c.1 - a.1) / 6.0) as f32,
            (c.0 - (d.0 - b.0) / 6.0) as f32,
            (c.1 - (d.1 - b.1) / 6.0) as f32,
            c.0 as f32,
            c.1 as f32,
        );
    }
    path.close();
    path.finish()
}

fn paint(into: &mut Pixmap, pose: &Pose, place: Transform) -> Option<()> {
    let r = pose.radius;
    let body = place
        .pre_translate(pose.centre.0 as f32, pose.centre.1 as f32)
        .pre_scale(pose.scale.0 as f32, pose.scale.1 as f32);
    let shape = outline(&pose.outline)?;
    let winding = FillRule::Winding;
    into.fill_path(&shape, &lit(r, &pose.body, 1.0)?, winding, body, None);

    // Within the body: its own colours' other parts, the glow caught along its lower edge, and a glint.
    let mut mask = Mask::new(into.width(), into.height())?;
    mask.fill_path(&shape, winding, true, body);
    for (of, shades, alpha) in pose.parts.iter().filter(|(.., alpha)| *alpha > 0.0) {
        let natural = shapes().get(*of).and_then(|shape| shape.natural.as_ref());
        let parts = natural.map(|natural| natural.parts.as_slice());
        for (part, shades) in parts.unwrap_or_default().iter().zip(shades) {
            let mut path = PathBuilder::new();
            for points in part.paths.iter().filter(|points| points.len() >= 4) {
                for (i, [x, y]) in points.as_chunks::<2>().0.iter().enumerate() {
                    let (x, y) = ((r * x) as f32, (r * y) as f32);
                    if i == 0 {
                        path.move_to(x, y);
                    } else {
                        path.line_to(x, y);
                    }
                }
                path.close();
            }
            if let (Some(path), Some(paint)) = (path.finish(), lit(r, shades, *alpha)) {
                into.fill_path(&path, &paint, winding, body, Some(&mask));
            }
        }
    }
    let side = (4.0 * r) as f32;
    let cover = tiny_skia::Rect::from_xywh(-side / 2.0, -side / 2.0, side, side)?;
    let (caught, glint) = if pose.dark { (0.55, 0.32) } else { (0.32, 0.6) };
    let caught = [(0.0, pose.glow, 0.0), (1.0, pose.glow, caught)];
    let caught = down(0.35 * r, 1.15 * r, &caught)?;
    into.fill_rect(cover, &caught, body, Some(&mask));
    let at = (-0.42 * r, -0.5 * r);
    let glint = [(0.0, [1.0; 3], glint), (1.0, [1.0; 3], 0.0)];
    let glint = radial((at, 0.0), (at, 0.42 * r), &glint)?;
    into.fill_rect(cover, &glint, body, Some(&mask));

    // A rim of light, so a dark body reads on black.
    let (top, middle, bottom) = if pose.dark {
        (0.35, 0.08, 0.6)
    } else {
        (0.5, 0.0, 0.25)
    };
    let rim = [
        (0.0, [1.0; 3], top),
        (0.5, [1.0; 3], middle),
        (1.0, pose.glow, bottom),
    ];
    let line = Stroke {
        width: (r / 15.0).max(0.8) as f32,
        ..Stroke::default()
    };
    into.stroke_path(&shape, &down(-r, r, &rim)?, &line, body, None);
    for eye in &pose.eyes {
        paint_eye(into, eye, pose.eye_color, body);
    }
    Some(())
}

/// An eye lies on the head, turned and foreshortened; it squashes shut to blink, and smiling it is an arc.
fn paint_eye(into: &mut Pixmap, eye: &EyePose, rgb: [f64; 3], body: Transform) {
    let turned = |angle: f64| Transform::from_rotate(angle.to_degrees() as f32);
    let here = body
        .pre_translate(eye.centre.0 as f32, eye.centre.1 as f32)
        .pre_concat(turned(eye.roll))
        .pre_scale(eye.scale.0 as f32, eye.scale.1 as f32)
        .pre_concat(turned(eye.tilt));
    let (w, h) = (eye.w as f32, eye.h as f32);
    // Sleepy or set on something: an upper lid down over it, its bottom still round.
    let lid = (eye.open < 0.99).then(|| {
        let top = h / 2.0 - h * eye.open as f32;
        let seen = rounded(Rect::new(-w, top, 2.0 * w, h / 2.0 + 1.0 - top), 0.0)?;
        let mut mask = Mask::new(into.width(), into.height())?;
        mask.fill_path(&seen, FillRule::Winding, true, here);
        Some(mask)
    });
    let lid = lid.flatten();
    if eye.curve < 0.98 {
        let alpha = if eye.curve > 0.02 {
            1.0 - eye.curve
        } else {
            1.0
        };
        if let Some(path) = rounded(Rect::new(-w / 2.0, -h / 2.0, w, h), w.min(h) / 2.0) {
            let paint = solid(rgb, alpha);
            into.fill_path(&path, &paint, FillRule::Winding, here, lid.as_ref());
        }
    }
    if eye.curve > 0.02 {
        // ^ : rising from where the eye's bottom was.
        let arc = eye.w / 2.0;
        let cy = arc * 0.55 + (1.0 - eye.lid) * arc * 0.3;
        let points = (0..=16).map(|i| {
            let angle = PI * (1.18 + 0.64 * f64::from(i) / 16.0);
            (arc * angle.cos(), cy + arc * angle.sin())
        });
        let alpha = if eye.curve < 0.98 { eye.curve } else { 1.0 };
        let wide = (eye.w * 0.42).max(1.0) as f32;
        line(into, points, wide, &solid(rgb, alpha), here, lid.as_ref());
    }
}

/// A line through `points`, its ends round.
fn line(
    into: &mut Pixmap,
    points: impl IntoIterator<Item = (f64, f64)>,
    width: f32,
    paint: &Paint,
    at: Transform,
    mask: Option<&Mask>,
) {
    let mut path = PathBuilder::new();
    for (i, (x, y)) in points.into_iter().enumerate() {
        if i == 0 {
            path.move_to(x as f32, y as f32);
        } else {
            path.line_to(x as f32, y as f32);
        }
    }
    let stroke = Stroke {
        width,
        line_cap: LineCap::Round,
        ..Stroke::default()
    };
    if let Some(path) = path.finish() {
        into.stroke_path(&path, paint, &stroke, at, mask);
    }
}

/// The badge at its top left, ringed in the island's black, `size` being the bot's (px).
fn corner(into: &mut Pixmap, badge: Badge, size: f32, place: Transform) {
    let r = size * 0.17;
    let (ring, middle) = (r * 0.19, r * 1.06);
    let mut disc = |radius: f32, rgb: [f64; 3]| {
        if let Some(path) = PathBuilder::from_circle(middle, middle, radius) {
            into.fill_path(&path, &solid(rgb, 1.0), FillRule::Winding, place, None);
        }
    };
    disc(r + ring, [0.0; 3]);
    disc(r, badge.color);
    let wide = (r * 0.32).max(1.0);
    let (x, y, s) = (f64::from(middle), f64::from(middle), f64::from(r) * 0.42);
    let white = solid([1.0; 3], 1.0);
    let mut stroke = |points: &[(f64, f64)]| {
        line(into, points.iter().copied(), wide, &white, place, None);
    };
    match badge.glyph {
        Glyph::Bang => {
            stroke(&[(x, y - s * 1.1), (x, y + s * 0.25)]);
            stroke(&[(x, y + s * 1.05), (x, y + s * 1.06)]);
        }
        Glyph::Check => stroke(&[
            (x - s, y + s * 0.05),
            (x - s * 0.25, y + s * 0.8),
            (x + s * 1.05, y - s * 0.7),
        ]),
        Glyph::Cross => {
            stroke(&[(x - s * 0.8, y - s * 0.8), (x + s * 0.8, y + s * 0.8)]);
            stroke(&[(x + s * 0.8, y - s * 0.8), (x - s * 0.8, y + s * 0.8)]);
        }
    }
}

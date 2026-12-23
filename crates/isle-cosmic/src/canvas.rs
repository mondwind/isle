// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 zickrian

//! What the island is drawn with: shapes, icons, covers and words, in logical pixels, on the processor. A frame of
//! the open island is a few hundred kilobytes; no graphics card is woken for it.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use cosmic_text::{
    Attrs, Buffer, CacheKey, Ellipsize, EllipsizeHeightLimit, Family, FeatureTag, FontFeatures,
    FontSystem, Metrics, Shaping, SwashCache, SwashContent, Weight, Wrap, fontdb,
};
use tiny_skia::{
    Color, FillRule, FilterQuality, LineCap, Mask, Paint, PathBuilder, Pattern, Pixmap,
    PremultipliedColorU8, SpreadMode, Stroke, Transform,
};

/// A colour, 0 to 1, without its opacity.
pub type Rgb = [f32; 3];

pub const WHITE: Rgb = [1.0, 1.0, 1.0];
pub const BLACK: Rgb = [0.0, 0.0, 0.0];
/// palette.js's.
pub const GREEN: Rgb = [0.188, 0.820, 0.345];
pub const RED: Rgb = [1.0, 0.271, 0.227];
pub const BLUE: Rgb = [0.039, 0.518, 1.0];
pub const ORANGE: Rgb = [1.0, 0.624, 0.039];
/// A button's grey, and under the pointer (stylesheet.css's #2c2c2e and #3a3a3c); a card's and a field's (#1c1c1e).
pub const GREY: Rgb = [0.173, 0.173, 0.180];
pub const GREY_LIT: Rgb = [0.227, 0.227, 0.235];
pub const CARD: Rgb = [0.110, 0.110, 0.118];

const FAMILY: &str = "Inter Variable";
/// Isle's own typeface, so the island looks the same whatever is installed.
static INTER: &[u8] = include_bytes!("../../../data/fonts/InterVariable.ttf");

/// The words kept shaped, and the icons and covers kept drawn: past these all are let go and made again as needed.
const WORDS_KEPT: usize = 400;
const COVERS_KEPT: usize = 12;

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }

    /// `w` × `h` round `(cx, cy)`.
    pub fn round(cx: f32, cy: f32, w: f32, h: f32) -> Self {
        Self::new(cx - w / 2.0, cy - h / 2.0, w, h)
    }

    pub fn right(&self) -> f32 {
        self.x + self.w
    }

    pub fn bottom(&self) -> f32 {
        self.y + self.h
    }

    pub fn cx(&self) -> f32 {
        self.x + self.w / 2.0
    }

    pub fn cy(&self) -> f32 {
        self.y + self.h / 2.0
    }

    /// Smaller by `by` on every side.
    pub fn inset(&self, by: f32) -> Self {
        Self::new(
            self.x + by,
            self.y + by,
            (self.w - 2.0 * by).max(0.0),
            (self.h - 2.0 * by).max(0.0),
        )
    }

    pub fn contains(&self, (x, y): (f32, f32)) -> bool {
        x >= self.x && x < self.right() && y >= self.y && y < self.bottom()
    }

    /// What of it is inside `other`.
    pub fn within(&self, other: &Rect) -> Self {
        let (x, y) = (self.x.max(other.x), self.y.max(other.y));
        Self::new(
            x,
            y,
            (self.right().min(other.right()) - x).max(0.0),
            (self.bottom().min(other.bottom()) - y).max(0.0),
        )
    }
}

/// How words are set: size (px), weight, and whether every figure is as wide.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Style {
    pub size: f32,
    pub weight: u16,
    pub tabular: bool,
    /// Set as code is.
    pub mono: bool,
    /// The words are an answer in light Markdown.
    pub marks: bool,
}

impl Style {
    pub const fn marked(self) -> Self {
        Self {
            marks: true,
            ..self
        }
    }
}

/// `size` px at `weight`.
pub const fn style(size: f32, weight: u16) -> Style {
    Style {
        size,
        weight,
        tabular: false,
        mono: false,
        marks: false,
    }
}

/// The same, its figures all as wide: a time that counts never moves what is beside it.
pub const fn figures(size: f32, weight: u16) -> Style {
    Style {
        size,
        weight,
        tabular: true,
        mono: false,
        marks: false,
    }
}

pub const fn code(size: f32) -> Style {
    Style {
        size,
        weight: 400,
        tabular: false,
        mono: true,
        marks: false,
    }
}

/// Everything a set line of words depends on.
#[derive(PartialEq, Eq, Hash)]
struct WordsKey {
    text: String,
    size: u32,
    weight: u16,
    tabular: bool,
    mono: bool,
    marks: bool,
    width: Option<u32>,
    lines: usize,
}

/// Words laid out, in device pixels.
struct Words {
    buffer: Buffer,
    width: f32,
    height: f32,
}

/// Fonts, icons and covers, kept between frames.
pub struct Art {
    fonts: FontSystem,
    glyphs: SwashCache,
    words: HashMap<WordsKey, Rc<Words>>,
    icons: HashMap<(&'static str, u32), Option<Rc<Pixmap>>>,
    covers: HashMap<(PathBuf, u32, u32), Option<Rc<Pixmap>>>,
    /// The last part drawn to (device pixels), as shapes need it: made only for one that crosses its edge.
    mask: Option<([i32; 4], Rc<Mask>)>,
}

impl Art {
    pub fn new() -> Self {
        let mut db = fontdb::Database::new();
        // Behind Inter: other scripts and emoji come from the system's fonts.
        db.load_system_fonts();
        db.load_font_source(fontdb::Source::Binary(std::sync::Arc::new(INTER)));
        Self {
            fonts: FontSystem::new_with_locale_and_db(locale(), db),
            glyphs: SwashCache::new(),
            words: HashMap::new(),
            icons: HashMap::new(),
            covers: HashMap::new(),
            mask: None,
        }
    }

    /// Lets through what is in `clip` alone, on a layer `width` × `height`.
    fn mask(&mut self, clip: [i32; 4], width: u32, height: u32) -> Option<Rc<Mask>> {
        if let Some((at, mask)) = &self.mask
            && *at == clip
            && (mask.width(), mask.height()) == (width, height)
        {
            return Some(mask.clone());
        }
        let mut mask = Mask::new(width, height)?;
        let [l, t, r, b] = clip.map(|v| v.max(0) as usize);
        for row in mask
            .data_mut()
            .chunks_exact_mut(width as usize)
            .take(b)
            .skip(t)
        {
            row[l..r].fill(255);
        }
        let mask = Rc::new(mask);
        self.mask = Some((clip, mask.clone()));
        Some(mask)
    }

    /// `text` laid out at `scale` on at most `lines` lines `width` wide, ending in "…" where it is longer.
    fn set(
        &mut self,
        text: &str,
        style: Style,
        scale: f32,
        width: Option<f32>,
        lines: usize,
    ) -> Rc<Words> {
        let size = style.size * scale;
        let width = width.map(|w| (w * scale).max(1.0));
        let key = WordsKey {
            text: text.to_owned(),
            size: size.to_bits(),
            weight: style.weight,
            tabular: style.tabular,
            mono: style.mono,
            marks: style.marks,
            width: width.map(f32::to_bits),
            lines,
        };
        if let Some(words) = self.words.get(&key) {
            return words.clone();
        }
        if self.words.len() >= WORDS_KEPT {
            self.words.clear();
        }
        let mut buffer = Buffer::new(
            &mut self.fonts,
            Metrics::new(size, (size * 1.21).round().max(1.0)),
        );
        buffer.set_wrap(if lines > 1 {
            Wrap::WordOrGlyph
        } else {
            Wrap::None
        });
        if width.is_some() {
            buffer.set_ellipsize(Ellipsize::End(EllipsizeHeightLimit::Lines(lines.max(1))));
        }
        buffer.set_size(width, None);
        let mut attrs = Attrs::new()
            .family(if style.mono {
                Family::Monospace
            } else {
                Family::Name(FAMILY)
            })
            .weight(Weight(style.weight));
        if style.tabular {
            let mut features = FontFeatures::new();
            features.enable(FeatureTag::new(b"tnum"));
            attrs = attrs.font_features(features);
        }
        if style.marks {
            let runs = isle_core::panel::markup(text)
                .into_iter()
                .enumerate()
                .flat_map(|(i, line)| {
                    let end = (i > 0).then(|| isle_core::panel::Run {
                        text: "\n".into(),
                        bold: false,
                        code: false,
                    });
                    end.into_iter().chain(line)
                })
                .collect::<Vec<_>>();
            let spans = runs.iter().map(|run| {
                let mut own = attrs.clone();
                if run.bold {
                    own = own.weight(Weight(700));
                }
                if run.code {
                    own = own.family(Family::Monospace);
                }
                (run.text.as_str(), own)
            });
            buffer.set_rich_text(spans, &attrs, Shaping::Advanced, None);
        } else {
            buffer.set_text(text, &attrs, Shaping::Advanced, None);
        }
        buffer.shape_until_scroll(&mut self.fonts, false);
        let (mut widest, mut height) = (0.0f32, 0.0f32);
        for run in buffer.layout_runs() {
            widest = widest.max(run.line_w);
            height = height.max(run.line_top + run.line_height);
        }
        let words = Rc::new(Words {
            buffer,
            width: widest,
            height,
        });
        self.words.insert(key, words.clone());
        words
    }

    /// Isle's icon `name`, `side` device pixels square; none for one it has not.
    fn icon(&mut self, name: &'static str, side: u32) -> Option<Rc<Pixmap>> {
        self.icons
            .entry((name, side))
            .or_insert_with(|| crate::pictures::drawn(crate::icons::svg(name)?, side).map(Rc::new))
            .clone()
    }

    /// The picture at `path`, cut to a square `side` device pixels wide; none for one that can't be read.
    fn cover(&mut self, path: &Path, side: u32) -> Option<Rc<Pixmap>> {
        self.photo(path, side, side)
    }

    /// The same, cut to `width` by `height`.
    fn photo(&mut self, path: &Path, width: u32, height: u32) -> Option<Rc<Pixmap>> {
        let key = (path.to_owned(), width, height);
        if let Some(cover) = self.covers.get(&key) {
            return cover.clone();
        }
        if self.covers.len() >= COVERS_KEPT {
            self.covers.clear();
        }
        let cover = crate::pictures::filling(path, width, height).map(Rc::new);
        self.covers.insert(key, cover.clone());
        cover
    }
}

/// The user's language, for the shapes some scripts share.
fn locale() -> String {
    ["LC_ALL", "LC_CTYPE", "LANG"]
        .iter()
        .find_map(|name| std::env::var(name).ok().filter(|value| !value.is_empty()))
        .and_then(|value| value.split(['.', '@']).next().map(|l| l.replace('_', "-")))
        .filter(|value| value != "C" && value != "POSIX")
        .unwrap_or_else(|| "en-US".into())
}

/// What a press on a part of the island asks for, and where it is.
pub struct Target<A> {
    pub rect: Rect,
    pub action: A,
}

/// The island's content being drawn: into `layer`, whose top left is the window's.
pub struct Canvas<'a, A> {
    pub layer: &'a mut Pixmap,
    pub art: &'a mut Art,
    pub scale: f32,
    /// Where the pointer is, in the window.
    pub pointer: Option<(f32, f32)>,
    /// What can be pressed, the last drawn on top.
    pub targets: &'a mut Vec<Target<A>>,
    /// Moves everything drawn by this much.
    pub shift: (f32, f32),
    /// Everything's opacity.
    pub alpha: f32,
    /// Only this much of the window is drawn to and pressed in, when a list scrolls.
    pub clip: Option<Rect>,
    /// On glass: greys are panes of white, the signal colours and grey words a step brighter.
    pub glass: bool,
    /// Where the caret of the field typed in was drawn, in the window.
    pub caret: Option<Rect>,
}

impl<A> Canvas<'_, A> {
    /// `rgb` on glass, lifted a quarter towards white if it is a colour.
    fn lifted(&self, rgb: Rgb) -> Rgb {
        let most = rgb.into_iter().fold(0.0, f32::max);
        let least = rgb.into_iter().fold(1.0, f32::min);
        if self.glass && most - least > 0.3 {
            rgb.map(|part| part + (1.0 - part) * 0.25)
        } else {
            rgb
        }
    }

    /// A word's or an icon's.
    fn inked(&self, rgb: Rgb, alpha: f32) -> (Rgb, f32) {
        let alpha = match alpha {
            _ if !self.glass || rgb != WHITE => alpha,
            0.4.. => alpha + (1.0 - alpha) * 0.35,
            _ => alpha * 1.17,
        };
        (self.lifted(rgb), alpha)
    }

    /// A surface's.
    fn paned(&self, rgb: Rgb, alpha: f32) -> (Rgb, f32) {
        let dark = rgb.iter().all(|part| (0.09..0.3).contains(part));
        if self.glass && dark {
            (WHITE, alpha * rgb[0] * 0.8)
        } else {
            (self.lifted(rgb), alpha)
        }
    }

    /// On a whole device pixel.
    fn snap(&self, v: f32) -> f32 {
        (v * self.scale).round() / self.scale
    }

    fn paint(&self, rgb: Rgb, alpha: f32) -> Paint<'static> {
        let mut paint = Paint::default();
        paint.set_color(
            Color::from_rgba(rgb[0], rgb[1], rgb[2], (alpha * self.alpha).clamp(0.0, 1.0))
                .unwrap_or(Color::TRANSPARENT),
        );
        paint.anti_alias = true;
        paint
    }

    fn at(&self) -> Transform {
        Transform::from_translate(self.shift.0, self.shift.1).post_scale(self.scale, self.scale)
    }

    /// Whether something at `rect` shows at all (a list's rows past its edges are never drawn).
    fn visible(&self, rect: &Rect) -> bool {
        self.clip.is_none_or(|clip| {
            let moved = self.moved(*rect);
            moved.bottom() > clip.y && moved.y < clip.bottom()
        })
    }

    /// What keeps a shape in `rect` inside the part drawn to; none where all of it is.
    fn held(&mut self, rect: &Rect) -> Option<Rc<Mask>> {
        let clip = self.clip?;
        let moved = self.moved(*rect);
        if moved.within(&clip) == moved {
            return None;
        }
        let px = self.clip_px();
        self.art.mask(px, self.layer.width(), self.layer.height())
    }

    pub fn moved(&self, rect: Rect) -> Rect {
        Rect::new(rect.x + self.shift.0, rect.y + self.shift.1, rect.w, rect.h)
    }

    /// Something to press; whether the pointer is on it.
    pub fn target(&mut self, rect: Rect, action: A) -> bool {
        let mut rect = self.moved(rect);
        if let Some(clip) = &self.clip {
            rect = rect.within(clip);
        }
        let lit = self.pointer.is_some_and(|at| rect.contains(at));
        // What is still fading in or out can't be pressed.
        if self.alpha > 0.5 {
            self.targets.push(Target { rect, action });
        }
        lit
    }

    pub fn hovers(&self, rect: Rect) -> bool {
        let rect = self.moved(rect);
        self.pointer
            .is_some_and(|at| rect.contains(at) && self.clip.is_none_or(|clip| clip.contains(at)))
    }

    /// A filled box, its corners `radius` round.
    pub fn fill(&mut self, rect: Rect, radius: f32, rgb: Rgb, alpha: f32) {
        if rect.w <= 0.0 || rect.h <= 0.0 || !self.visible(&rect) {
            return;
        }
        let Some(path) = rounded(rect, radius) else {
            return;
        };
        let mask = self.held(&rect);
        let (rgb, alpha) = self.paned(rgb, alpha);
        let (paint, at) = (self.paint(rgb, alpha), self.at());
        self.layer
            .fill_path(&path, &paint, FillRule::Winding, at, mask.as_deref());
    }

    /// A circle's line, `line` wide.
    pub fn circle(&mut self, cx: f32, cy: f32, radius: f32, line: f32, rgb: Rgb, alpha: f32) {
        self.arc(cx, cy, radius, line, 1.0, rgb, alpha);
    }

    pub fn dot(&mut self, cx: f32, cy: f32, side: f32, rgb: Rgb, alpha: f32) {
        self.fill(Rect::round(cx, cy, side, side), side / 2.0, rgb, alpha);
    }

    /// `share` of a circle, clockwise from twelve o'clock, its ends round.
    #[allow(clippy::too_many_arguments)]
    pub fn arc(
        &mut self,
        cx: f32,
        cy: f32,
        radius: f32,
        line: f32,
        share: f32,
        rgb: Rgb,
        alpha: f32,
    ) {
        let share = share.clamp(0.0, 1.0);
        let side = 2.0 * radius + line;
        if share <= 0.0 || !self.visible(&Rect::round(cx, cy, side, side)) {
            return;
        }
        let path = if share >= 1.0 {
            PathBuilder::from_circle(cx, cy, radius)
        } else {
            let steps = ((radius * self.scale * share * 3.0) as usize).clamp(8, 256);
            let mut path = PathBuilder::new();
            for i in 0..=steps {
                let angle = share * i as f32 / steps as f32 * std::f32::consts::TAU;
                let (x, y) = (cx + radius * angle.sin(), cy - radius * angle.cos());
                if i == 0 {
                    path.move_to(x, y);
                } else {
                    path.line_to(x, y);
                }
            }
            path.finish()
        };
        let Some(path) = path else { return };
        let stroke = Stroke {
            width: line,
            line_cap: LineCap::Round,
            ..Stroke::default()
        };
        let mask = self.held(&Rect::round(cx, cy, side, side));
        let (paint, at) = (self.paint(rgb, alpha), self.at());
        self.layer
            .stroke_path(&path, &paint, &stroke, at, mask.as_deref());
    }

    /// Isle's icon `name`, `size` px, in one colour.
    pub fn icon(&mut self, name: &'static str, cx: f32, cy: f32, size: f32, rgb: Rgb, alpha: f32) {
        let (rgb, alpha) = self.inked(rgb, alpha);
        if !self.visible(&Rect::round(cx, cy, size, size)) {
            return;
        }
        let side = (size * self.scale).round().max(1.0) as u32;
        let Some(icon) = self.art.icon(name, side) else {
            return;
        };
        let x = ((cx + self.shift.0) * self.scale - side as f32 / 2.0).round() as i32;
        let y = ((cy + self.shift.1) * self.scale - side as f32 / 2.0).round() as i32;
        let clip = self.clip_px();
        let alpha = alpha * self.alpha;
        stamp(self.layer, clip, x, y, side, side, |i| {
            tinted(rgb, alpha * f32::from(icon.pixels()[i].alpha()) / 255.0)
        });
    }

    /// Isle's icon `name`, `size` px, in its own colours.
    pub fn drawing(&mut self, name: &'static str, cx: f32, cy: f32, size: f32) {
        let side = (size * self.scale).round().max(1.0) as u32;
        if let Some(icon) = self.art.icon(name, side) {
            self.picture(&icon, Rect::round(cx, cy, size, size), 0.0);
        }
    }

    /// The picture at `path` in `rect` (a square), its corners `radius` round; whether there was one.
    pub fn cover(&mut self, path: &Path, rect: Rect, radius: f32) -> bool {
        let side = (rect.w * self.scale).round().max(1.0) as u32;
        let Some(cover) = self.art.cover(path, side) else {
            return false;
        };
        self.picture(&cover, rect, radius);
        true
    }

    /// The picture at `path` filling `rect`, its corners `radius` round; whether there was one.
    pub fn photo(&mut self, path: &Path, rect: Rect, radius: f32) -> bool {
        let px = |length: f32| (length * self.scale).round().max(1.0) as u32;
        let Some(photo) = self.art.photo(path, px(rect.w), px(rect.h)) else {
            return false;
        };
        self.picture(&photo, rect, radius);
        true
    }

    /// A line through `points` (0 to 1 each way, up from the bottom) in `rect`, `filled` faintly below; a flat one while
    /// there are under two.
    pub fn graph(&mut self, points: &[(f32, f32)], rect: Rect, rgb: Rgb, filled: bool) {
        const LINE: f32 = 1.5;
        let rgb = if self.glass { WHITE } else { rgb };
        let flat = [(0.0, 0.0), (1.0, 0.0)];
        let known = points.len() > 1;
        if !known && !filled {
            return;
        }
        let (base, high) = (rect.bottom() - LINE, rect.h - 2.0 * LINE);
        let mut path = PathBuilder::new();
        for (i, (along, up)) in (if known { points } else { &flat }).iter().enumerate() {
            let x = rect.x + LINE + along * (rect.w - 2.0 * LINE);
            let y = base - up * high;
            if i == 0 {
                path.move_to(x, y);
            } else {
                path.line_to(x, y);
            }
        }
        let below = known.then(|| {
            let mut below = path.clone();
            below.line_to(rect.x + LINE + (rect.w - 2.0 * LINE), base);
            below.line_to(rect.x + LINE + points[0].0 * (rect.w - 2.0 * LINE), base);
            below.close();
            below.finish()
        });
        let mask = self.held(&rect);
        let at = self.at();
        if filled && let Some(Some(below)) = below {
            let paint = self.paint(rgb, 0.16);
            self.layer
                .fill_path(&below, &paint, FillRule::Winding, at, mask.as_deref());
        }
        let Some(path) = path.finish() else { return };
        let stroke = Stroke {
            width: LINE,
            line_cap: LineCap::Round,
            line_join: tiny_skia::LineJoin::Round,
            ..Stroke::default()
        };
        let alpha = match (known, filled) {
            (false, _) => 0.25,
            (true, true) => 0.95,
            (true, false) => 0.5,
        };
        let paint = self.paint(rgb, alpha);
        self.layer
            .stroke_path(&path, &paint, &stroke, at, mask.as_deref());
    }

    /// A round-cornered line around `rect`, half of it outside.
    pub fn outline(&mut self, rect: Rect, radius: f32, line: f32, rgb: Rgb, alpha: f32) {
        let Some(path) = rounded(rect, radius) else {
            return;
        };
        let mask = self.held(&rect);
        let stroke = tiny_skia::Stroke {
            width: line,
            ..tiny_skia::Stroke::default()
        };
        let (paint, at) = (self.paint(rgb, alpha), self.at());
        self.layer
            .stroke_path(&path, &paint, &stroke, at, mask.as_deref());
    }

    /// `picture`, of `rect`'s shape, in it.
    pub fn picture(&mut self, picture: &Pixmap, rect: Rect, radius: f32) {
        let rect = Rect {
            x: self.snap(rect.x),
            y: self.snap(rect.y),
            ..rect
        };
        let mask = self.held(&rect);
        if let Some(path) = rounded(rect, radius) {
            let share = rect.w / picture.width() as f32;
            let paint = Paint {
                shader: Pattern::new(
                    picture.as_ref(),
                    SpreadMode::Pad,
                    FilterQuality::Bilinear,
                    self.alpha,
                    Transform::from_scale(share, share).post_translate(rect.x, rect.y),
                ),
                anti_alias: true,
                ..Paint::default()
            };
            let at = self.at();
            self.layer
                .fill_path(&path, &paint, FillRule::Winding, at, mask.as_deref());
        }
    }

    /// How wide `text` is.
    pub fn measure(&mut self, text: &str, style: Style) -> f32 {
        self.art.set(text, style, self.scale, None, 1).width / self.scale
    }

    /// How tall `text` is on at most `lines` lines `width` wide.
    pub fn height(&mut self, text: &str, style: Style, width: f32, lines: usize) -> f32 {
        self.art
            .set(text, style, self.scale, Some(width), lines)
            .height
            / self.scale
    }

    /// `text` from `x`, its line centred on `cy`; how wide it is.
    pub fn text(&mut self, text: &str, style: Style, x: f32, cy: f32, rgb: Rgb, alpha: f32) -> f32 {
        let words = self.art.set(text, style, self.scale, None, 1);
        self.words(&words, x, cy, rgb, alpha)
    }

    /// `text` in the middle of `cx`.
    pub fn centred(
        &mut self,
        text: &str,
        style: Style,
        cx: f32,
        cy: f32,
        rgb: Rgb,
        alpha: f32,
    ) -> f32 {
        let words = self.art.set(text, style, self.scale, None, 1);
        self.words(&words, cx - words.width / self.scale / 2.0, cy, rgb, alpha)
    }

    /// `text` ending at `right`.
    pub fn ending(
        &mut self,
        text: &str,
        style: Style,
        right: f32,
        cy: f32,
        rgb: Rgb,
        alpha: f32,
    ) -> f32 {
        let words = self.art.set(text, style, self.scale, None, 1);
        self.words(&words, right - words.width / self.scale, cy, rgb, alpha)
    }

    /// `text` in at most `width` px, ending in "…" when it is longer.
    #[allow(clippy::too_many_arguments)]
    pub fn fitted(
        &mut self,
        text: &str,
        style: Style,
        x: f32,
        cy: f32,
        width: f32,
        rgb: Rgb,
        alpha: f32,
    ) -> f32 {
        if width < 4.0 {
            return 0.0;
        }
        let whole = self.art.set(text, style, self.scale, None, 1);
        let words = if whole.width <= width * self.scale + 0.5 {
            whole
        } else {
            self.art.set(text, style, self.scale, Some(width), 1)
        };
        self.words(&words, x, cy, rgb, alpha)
    }

    /// `text` wrapped onto at most `lines` lines from `top`; how tall it is.
    #[allow(clippy::too_many_arguments)]
    pub fn paragraph(
        &mut self,
        text: &str,
        style: Style,
        x: f32,
        top: f32,
        width: f32,
        lines: usize,
        rgb: Rgb,
        alpha: f32,
    ) -> f32 {
        let words = self.art.set(text, style, self.scale, Some(width), lines);
        let height = words.height / self.scale;
        self.words(&words, x, top + height / 2.0, rgb, alpha);
        height
    }

    fn words(&mut self, words: &Rc<Words>, x: f32, cy: f32, rgb: Rgb, alpha: f32) -> f32 {
        let width = words.width / self.scale;
        let box_ = Rect::new(
            x,
            cy - words.height / self.scale / 2.0,
            width,
            words.height / self.scale,
        );
        if !self.visible(&box_) {
            return width;
        }
        let left = ((x + self.shift.0) * self.scale).round();
        let top = ((cy + self.shift.1) * self.scale - words.height / 2.0).round();
        let (rgb, alpha) = self.inked(rgb, alpha);
        let alpha = alpha * self.alpha;
        let clip = self.clip_px();
        for run in words.buffer.layout_runs() {
            for glyph in run.glyphs {
                let placed = glyph.physical((left, top + run.line_y.round()), 1.0);
                self.glyph(clip, placed.cache_key, placed.x, placed.y, rgb, alpha);
            }
        }
        width
    }

    fn glyph(&mut self, clip: [i32; 4], key: CacheKey, x: i32, y: i32, rgb: Rgb, alpha: f32) {
        let Some(image) = self.art.glyphs.get_image(&mut self.art.fonts, key) else {
            return;
        };
        let (left, top) = (x + image.placement.left, y - image.placement.top);
        let (w, h) = (image.placement.width, image.placement.height);
        match image.content {
            SwashContent::Mask => stamp(self.layer, clip, left, top, w, h, |i| {
                tinted(rgb, alpha * f32::from(image.data[i]) / 255.0)
            }),
            // An emoji: its own colours.
            SwashContent::Color => stamp(self.layer, clip, left, top, w, h, |i| {
                let px = &image.data[i * 4..i * 4 + 4];
                let a = alpha * f32::from(px[3]) / 255.0;
                let of = |c: u8| f32::from(c) / 255.0;
                tinted([of(px[0]), of(px[1]), of(px[2])], a)
            }),
            SwashContent::SubpixelMask => {}
        }
    }

    /// The part of the layer drawn to, in device pixels: left, top, right, bottom.
    fn clip_px(&self) -> [i32; 4] {
        let (w, h) = (self.layer.width() as i32, self.layer.height() as i32);
        match self.clip {
            None => [0, 0, w, h],
            Some(clip) => [
                ((clip.x * self.scale).round() as i32).clamp(0, w),
                ((clip.y * self.scale).round() as i32).clamp(0, h),
                ((clip.right() * self.scale).round() as i32).clamp(0, w),
                ((clip.bottom() * self.scale).round() as i32).clamp(0, h),
            ],
        }
    }

    /// Fades what is drawn in `rect` (in the window) out towards its top and bottom edges over `by` px: a list goes
    /// on past them. `top` and `bottom` say which edges have more behind them.
    pub fn fade_edges(&mut self, rect: Rect, by: f32, top: bool, bottom: bool) {
        let width = self.layer.width() as usize;
        let [l, t, r, b] = {
            let before = self.clip.replace(rect);
            let px = self.clip_px();
            self.clip = before;
            px
        };
        let by = by * self.scale;
        for y in t..b {
            let mut share = 1.0f32;
            if top {
                share = share.min((y - t) as f32 / by);
            }
            if bottom {
                share = share.min((b - 1 - y) as f32 / by);
            }
            if share >= 1.0 {
                continue;
            }
            let keep = (share * 255.0) as u32;
            let row = y as usize * width;
            for px in &mut self.layer.data_mut()[(row + l as usize) * 4..(row + r as usize) * 4] {
                *px = (u32::from(*px) * keep / 255) as u8;
            }
        }
    }

    /// The same towards its left and right edges.
    pub fn fade_sides(&mut self, rect: Rect, by: f32, left: bool, right: bool) {
        let width = self.layer.width() as usize;
        let [l, t, r, b] = {
            let before = self.clip.replace(rect);
            let px = self.clip_px();
            self.clip = before;
            px
        };
        let by = by * self.scale;
        for x in l..r {
            let mut share = 1.0f32;
            if left {
                share = share.min((x - l) as f32 / by);
            }
            if right {
                share = share.min((r - 1 - x) as f32 / by);
            }
            if share >= 1.0 {
                continue;
            }
            let keep = (share * 255.0) as u32;
            for y in t..b {
                let at = (y as usize * width + x as usize) * 4;
                for px in &mut self.layer.data_mut()[at..at + 4] {
                    *px = (u32::from(*px) * keep / 255) as u8;
                }
            }
        }
    }
}

/// A box with round corners.
pub fn rounded(rect: Rect, radius: f32) -> Option<tiny_skia::Path> {
    let r = radius.min(rect.w / 2.0).min(rect.h / 2.0).max(0.0);
    let (l, t, right, b) = (rect.x, rect.y, rect.right(), rect.bottom());
    if r <= 0.0 {
        return tiny_skia::Rect::from_ltrb(l, t, right, b).map(PathBuilder::from_rect);
    }
    // How far a cubic's handles stand from a quarter circle's ends.
    let k = r * 0.447_715_24;
    let mut path = PathBuilder::new();
    path.move_to(l + r, t);
    path.line_to(right - r, t);
    path.cubic_to(right - k, t, right, t + k, right, t + r);
    path.line_to(right, b - r);
    path.cubic_to(right, b - k, right - k, b, right - r, b);
    path.line_to(l + r, b);
    path.cubic_to(l + k, b, l, b - k, l, b - r);
    path.line_to(l, t + r);
    path.cubic_to(l, t + k, l + k, t, l + r, t);
    path.close();
    path.finish()
}

/// `rgb` at `alpha`, as the layer holds it.
fn tinted(rgb: Rgb, alpha: f32) -> PremultipliedColorU8 {
    let a = alpha.clamp(0.0, 1.0);
    let of = |c: f32| (c.clamp(0.0, 1.0) * a * 255.0 + 0.5) as u8;
    let whole = (a * 255.0 + 0.5) as u8;
    PremultipliedColorU8::from_rgba(
        of(rgb[0]).min(whole),
        of(rgb[1]).min(whole),
        of(rgb[2]).min(whole),
        whole,
    )
    .unwrap_or(PremultipliedColorU8::TRANSPARENT)
}

/// Lays `w` × `h` pixels over the layer at (`x`, `y`), each as `pixel` says, inside `clip`.
fn stamp(
    layer: &mut Pixmap,
    clip: [i32; 4],
    x: i32,
    y: i32,
    w: u32,
    h: u32,
    pixel: impl Fn(usize) -> PremultipliedColorU8,
) {
    let width = layer.width() as i32;
    let pixels = layer.pixels_mut();
    for row in y.max(clip[1])..(y + h as i32).min(clip[3]) {
        for col in x.max(clip[0])..(x + w as i32).min(clip[2]) {
            let over = pixel(((row - y) * w as i32 + (col - x)) as usize);
            if over.alpha() == 0 {
                continue;
            }
            let under = &mut pixels[(row * width + col) as usize];
            let rest = 255 - u32::from(over.alpha());
            let mix = |o: u8, u: u8| (u32::from(o) + (u32::from(u) * rest + 127) / 255) as u8;
            let alpha = mix(over.alpha(), under.alpha());
            *under = PremultipliedColorU8::from_rgba(
                mix(over.red(), under.red()).min(alpha),
                mix(over.green(), under.green()).min(alpha),
                mix(over.blue(), under.blue()).min(alpha),
                alpha,
            )
            .unwrap_or(*under);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_laid_over_never_breaks_a_pixel() {
        let mut layer = Pixmap::new(4, 4).unwrap();
        for alpha in [0.1, 0.5, 1.0] {
            stamp(&mut layer, [0, 0, 4, 4], -1, -1, 6, 6, |_| {
                tinted(ORANGE, alpha)
            });
        }
        let px = layer.pixels()[5];
        assert_eq!(px.alpha(), 255);
        assert_eq!((px.red(), px.green()), (255, 159));
    }

    #[test]
    fn a_long_line_is_cut_to_its_room() {
        let mut art = Art::new();
        let whole = art.set("A rather long song title", style(17.0, 600), 2.0, None, 1);
        let cut = art.set(
            "A rather long song title",
            style(17.0, 600),
            2.0,
            Some(80.0),
            1,
        );
        assert!(whole.width > 160.0);
        assert!(cut.width <= 160.5, "{}", cut.width);
    }

    #[test]
    fn a_heavier_weight_is_drawn_wider() {
        // Inter is one file for every weight: the weight asked for has to reach the font's own axis.
        let mut art = Art::new();
        let light = art.set("Focus", style(20.0, 400), 1.0, None, 1).width;
        let heavy = art.set("Focus", style(20.0, 700), 1.0, None, 1).width;
        assert!(heavy > light, "{heavy} {light}");
    }

    #[test]
    fn every_figure_is_as_wide() {
        let mut art = Art::new();
        let ones = art.set("11:11", figures(16.0, 600), 1.0, None, 1).width;
        let eights = art.set("08:08", figures(16.0, 600), 1.0, None, 1).width;
        assert!((ones - eights).abs() < 0.01, "{ones} {eights}");
    }
}

// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 zickrian

//! Pictures others hand over: a song's cover, a notification's face, an app's icon. Whatever they are, they come out
//! as a square, and none too large to read is read.

use std::path::{Path, PathBuf};

use image::DynamicImage;
use tiny_skia::{Pixmap, Transform};

/// A file is at most this large, and its picture this many pixels a side: what an app hands over is not Isle's to
/// trust.
const BYTES: u64 = 16 * 1024 * 1024;
const SVG_BYTES: u64 = 1024 * 1024;
const MOST: u32 = 8192;
/// A notification's picture, enough for its 30 px at twice the size.
const SIDE: u32 = 60;

/// The picture at `path`, cut to a square `side` pixels wide; none for one that can't be read.
pub fn square(path: &Path, side: u32) -> Option<Pixmap> {
    filling(path, side, side)
}

/// The same, cut to `width` by `height`.
pub fn filling(path: &Path, width: u32, height: u32) -> Option<Pixmap> {
    cut(&read(path)?, width, height)
}

/// All of the picture at `path`, in the middle of a square `side` pixels wide.
pub fn whole(path: &Path, side: u32) -> Option<Pixmap> {
    let picture = read(path)?.resize(side, side, image::imageops::FilterType::Triangle);
    let mut square = image::RgbaImage::new(side, side);
    let (x, y) = ((side - picture.width()) / 2, (side - picture.height()) / 2);
    image::imageops::overlay(&mut square, &picture, x.into(), y.into());
    cut(&square.into(), side, side)
}

/// The picture at `path` as a PNG.
pub fn png(path: &Path) -> Option<Vec<u8>> {
    if path.extension().is_some_and(|ending| ending == "png") {
        return std::fs::read(path).ok();
    }
    let mut png = std::io::Cursor::new(Vec::new());
    read(path)?
        .write_to(&mut png, image::ImageFormat::Png)
        .ok()?;
    Some(png.into_inner())
}

fn read(path: &Path) -> Option<DynamicImage> {
    if !small(path, BYTES) {
        return None;
    }
    let mut reader = image::ImageReader::open(path)
        .ok()?
        .with_guessed_format()
        .ok()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MOST);
    limits.max_image_height = Some(MOST);
    reader.limits(limits);
    reader.decode().ok()
}

fn small(path: &Path, most: u64) -> bool {
    std::fs::metadata(path).is_ok_and(|meta| meta.is_file() && meta.len() <= most)
}

fn cut(picture: &DynamicImage, width: u32, height: u32) -> Option<Pixmap> {
    let picture = picture
        .resize_to_fill(width, height, image::imageops::FilterType::Triangle)
        .into_rgba8();
    let mut pixmap = Pixmap::new(width, height)?;
    for (to, from) in pixmap.pixels_mut().iter_mut().zip(picture.pixels()) {
        let [r, g, b, a] = from.0;
        *to = tiny_skia::ColorU8::from_rgba(r, g, b, a).premultiply();
    }
    Some(pixmap)
}

/// A notification's own pixels, `stride` bytes a row, three (RGB) or four (RGBA) each.
pub fn from_pixels(
    width: i32,
    height: i32,
    stride: i32,
    channels: i32,
    pixels: &[u8],
) -> Option<Pixmap> {
    let [width, height] = [width, height].map(|side| u32::try_from(side).ok());
    let (width, height) = (width?, height?);
    let (stride, channels) = (
        usize::try_from(stride).ok()?,
        usize::try_from(channels).ok()?,
    );
    let row = width as usize * channels;
    if !(1..=MOST).contains(&width)
        || !(1..=MOST).contains(&height)
        || !(3..=4).contains(&channels)
        || stride < row
    {
        return None;
    }
    let mut packed = Vec::with_capacity(row * height as usize);
    for y in 0..height as usize {
        // The last row may end with its last pixel.
        packed.extend_from_slice(pixels.get(y.checked_mul(stride)?..)?.get(..row)?);
    }
    let picture = if channels == 3 {
        image::RgbImage::from_raw(width, height, packed)?.into()
    } else {
        image::RgbaImage::from_raw(width, height, packed)?.into()
    };
    cut(&picture, SIDE, SIDE)
}

/// The picture or icon in the file at `path`.
pub fn from_file(path: &Path) -> Option<Pixmap> {
    let name = path.file_stem()?.to_string_lossy();
    if path.extension().is_none_or(|end| end != "svg") {
        return square(path, SIDE);
    }
    if !small(path, SVG_BYTES) {
        return None;
    }
    let mut icon = drawn(&std::fs::read_to_string(path).ok()?, SIDE)?;
    // Drawn for a light window: on the island it is white.
    if name.ends_with("-symbolic") {
        for pixel in icon.pixels_mut() {
            let a = pixel.alpha();
            *pixel = tiny_skia::ColorU8::from_rgba(255, 255, 255, a).premultiply();
        }
    }
    Some(icon)
}

/// `svg`, `side` pixels at its longer side.
pub fn drawn(svg: &str, side: u32) -> Option<Pixmap> {
    // Files it points to are not fetched.
    let nothing = resvg::usvg::Resolvers {
        image_href: resvg::usvg::ImageHrefResolver {
            resolve_string: Box::new(|_, _, _| None),
            ..Default::default()
        },
    };
    let tree = resvg::usvg::Tree::from_str(svg, &resvg::usvg::Options::default(), &nothing).ok()?;
    let mut pixmap = Pixmap::new(side, side)?;
    let size = tree.size();
    let scale = side as f32 / size.width().max(size.height());
    let middle = |length: f32| (side as f32 - length * scale) / 2.0;
    resvg::render(
        &tree,
        Transform::from_scale(scale, scale)
            .post_translate(middle(size.width()), middle(size.height())),
        &mut pixmap.as_mut(),
    );
    Some(pixmap)
}

/// The icon called `name` in COSMIC's icon theme, else in the ones every app falls back to.
pub fn of_icon(name: &str) -> Option<Pixmap> {
    if name.contains('/') || name.starts_with('.') {
        return None;
    }
    let mut themes = vec!["Cosmic".to_owned(), "hicolor".into(), "Adwaita".into()];
    if let Some(chosen) = crate::settings::icon_theme() {
        themes.insert(0, chosen);
    }
    find_icon(&icon_folders(), &themes, name).and_then(|path| from_file(&path))
}

fn icon_folders() -> Vec<PathBuf> {
    let system = std::env::var_os("XDG_DATA_DIRS")
        .filter(|dirs| !dirs.is_empty())
        .unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    dirs::home_dir()
        .map(|home| home.join(".icons"))
        .into_iter()
        .chain(dirs::data_dir().map(|data| data.join("icons")))
        .chain(std::env::split_paths(&system).map(|data| data.join("icons")))
        .collect()
}

/// Themes keep their icons as `48x48/apps` or as `apps/48`: the file for the size that suits best, a drawn one before
/// any picture.
fn find_icon(folders: &[PathBuf], themes: &[String], name: &str) -> Option<PathBuf> {
    let files = [format!("{name}.svg"), format!("{name}.png")];
    for theme in themes {
        let mut best: Option<(u32, PathBuf)> = None;
        for folder in folders {
            for size in inside(&folder.join(theme)) {
                for kind in inside(&size) {
                    for (file, drawn) in files.iter().zip([true, false]) {
                        let path = kind.join(file);
                        if !path.is_file() {
                            continue;
                        }
                        let fits = if drawn {
                            u32::MAX
                        } else {
                            fit(&size).max(fit(&kind))
                        };
                        if best.as_ref().is_none_or(|(least, _)| fits > *least) {
                            best = Some((fits, path));
                        }
                    }
                }
            }
        }
        if let Some((_, path)) = best {
            return Some(path);
        }
    }
    None
}

fn inside(folder: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return Vec::new();
    };
    let mut folders: Vec<PathBuf> = entries.flatten().map(|entry| entry.path()).collect();
    folders.retain(|path| path.is_dir());
    folders.sort();
    folders
}

/// How well the size a folder is named for ("48x48", "48") suits: the nearest that is large enough, then the largest.
fn fit(folder: &Path) -> u32 {
    let name = folder.file_name().unwrap_or_default().to_string_lossy();
    let size = name.split(['x', '@']).next().unwrap_or_default();
    match size.parse::<u32>() {
        Ok(size) if size >= SIDE => 100_000 - size.min(90_000),
        Ok(size) => size,
        Err(_) => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wrong_pixels_are_no_picture() {
        assert!(from_pixels(2, 2, 6, 3, &[9; 12]).is_some());
        assert!(from_pixels(2, 2, 8, 3, &[9; 14]).is_some());
        for (width, height, stride, channels, length) in [
            (2, 2, 6, 3, 11),
            (-2, 2, 6, 3, 12),
            (2, 0, 6, 3, 12),
            (2, 2, 4, 3, 12),
            (2, 2, 6, 5, 40),
            (i32::MAX, i32::MAX, i32::MAX, 4, 12),
        ] {
            let pixels = vec![9; length];
            assert!(
                from_pixels(width, height, stride, channels, &pixels).is_none(),
                "{width}×{height}"
            );
        }
    }

    #[test]
    fn an_icon_is_found_in_either_order_of_folders() {
        let dir = std::env::temp_dir().join(format!("isle-cosmic-icons-{}", std::process::id()));
        let file = |path: &str| {
            let path = dir.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, "").unwrap();
            path
        };
        file("hicolor/32x32/apps/mail.png");
        let large = file("hicolor/128x128/apps/mail.png");
        file("hicolor/512x512/apps/mail.png");
        let drawn = file("Cosmic/apps/scalable/files.svg");
        file("hicolor/64x64/apps/files.png");
        let themes = ["Cosmic".to_owned(), "hicolor".to_owned()];
        let find = |name: &str| find_icon(std::slice::from_ref(&dir), &themes, name);
        assert_eq!(find("mail"), Some(large));
        assert_eq!(find("files"), Some(drawn));
        assert_eq!(find("none"), None);
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(of_icon("../../etc/passwd").is_none());
    }

    #[test]
    fn a_symbolic_icon_is_white() {
        let dir = std::env::temp_dir().join(format!("isle-cosmic-svg-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("mail-symbolic.svg");
        let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16"><rect width="16" height="16"/></svg>"#;
        std::fs::write(&path, svg).unwrap();
        let icon = from_file(&path);
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(icon.unwrap().pixel(30, 30).unwrap().red(), 255);
    }
}

// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 zickrian

//! The shelf's files: what each looks like, opening one, and saving one into Downloads.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{Context, bail};
use tiny_skia::Pixmap;

use crate::pictures;

/// A tile's preview, at twice its 52 px.
const SIDE: u32 = 104;
const PICTURES: [&str; 5] = ["png", "jpg", "jpeg", "webp", "jfif"];

/// The local path of a `file://` address.
pub fn path(uri: &str) -> Option<PathBuf> {
    let text = uri.strip_prefix("file://")?;
    // "file://localhost/…" is this computer too.
    let text = text.strip_prefix("localhost").unwrap_or(text);
    if !text.starts_with('/') {
        return None;
    }
    let (mut bytes, mut rest) = (Vec::new(), text.as_bytes());
    while let Some((first, after)) = rest.split_first() {
        let code = (*first == b'%')
            .then(|| std::str::from_utf8(after.get(..2)?).ok())
            .flatten()
            .and_then(|code| u8::from_str_radix(code, 16).ok());
        match code {
            Some(byte) => {
                bytes.push(byte);
                rest = &after[2..];
            }
            None => {
                bytes.push(*first);
                rest = after;
            }
        }
    }
    use std::os::unix::ffi::OsStringExt;
    Some(PathBuf::from(std::ffi::OsString::from_vec(bytes)))
}

/// `path` as a `file://` address.
pub fn uri(path: &Path) -> String {
    use std::os::unix::ffi::OsStrExt;
    let mut uri = String::from("file://");
    for byte in path.as_os_str().as_bytes() {
        if byte.is_ascii_alphanumeric() || b"/-._~!$&'()*+,;=:@".contains(byte) {
            uri.push(*byte as char);
        } else {
            uri.push_str(&format!("%{byte:02X}"));
        }
    }
    uri
}

/// Whether the shelf keeps the file itself: one from a phone, or a picture that was copied.
pub fn is_own(uri: &str) -> bool {
    let own = dirs::data_dir().map(|data| data.join("isle/shelf"));
    matches!((own, path(uri)), (Some(own), Some(path)) if path.starts_with(&own))
}

pub fn is_picture(uri: &str) -> bool {
    PICTURES.contains(&ending(uri).as_str())
}

fn ending(name: &str) -> String {
    match name.rsplit_once('.') {
        Some((_, ending)) if !ending.contains('/') => ending.to_lowercase(),
        _ => String::new(),
    }
}

/// What the file looks like: itself for a picture, the thumbnail another app made, or its kind's icon.
pub fn preview(uri: &str) -> Option<Arc<Pixmap>> {
    let path = path(uri)?;
    let thumb = || {
        let name = format!("{:x}.png", md5::compute(uri.as_bytes()));
        let folder = dirs::cache_dir()?.join("thumbnails");
        ["large", "x-large", "normal"]
            .iter()
            .find_map(|size| pictures::whole(&folder.join(size).join(&name), SIDE))
    };
    let picture = is_picture(uri)
        .then(|| pictures::square(&path, SIDE))
        .flatten();
    picture
        .or_else(thumb)
        .or_else(|| {
            let icon = if path.is_dir() { "folder" } else { kind(uri) };
            pictures::of_icon(icon).or_else(|| pictures::of_icon("text-x-generic"))
        })
        .map(Arc::new)
}

/// The theme's icon for the kind of file `name` is, by its ending.
fn kind(name: &str) -> &'static str {
    match ending(name).as_str() {
        "pdf" => "application-pdf",
        "png" | "jpg" | "jpeg" | "webp" | "gif" | "svg" | "heic" | "avif" | "bmp" | "tiff" => {
            "image-x-generic"
        }
        "mp4" | "mkv" | "webm" | "mov" | "avi" => "video-x-generic",
        "mp3" | "flac" | "ogg" | "oga" | "opus" | "wav" | "m4a" => "audio-x-generic",
        "zip" | "gz" | "xz" | "zst" | "bz2" | "tar" | "7z" | "rar" | "deb" | "rpm" => {
            "package-x-generic"
        }
        "doc" | "docx" | "odt" | "rtf" => "x-office-document",
        "xls" | "xlsx" | "ods" | "csv" => "x-office-spreadsheet",
        "ppt" | "pptx" | "odp" => "x-office-presentation",
        "html" | "htm" => "text-html",
        "sh" | "py" | "rs" | "js" | "ts" | "c" | "h" | "cpp" | "go" | "java" => "text-x-script",
        _ => "text-x-generic",
    }
}

/// `name` with its middle left out where it is longer than `most` letters: its ending stays.
pub fn short(name: &str, most: usize) -> String {
    let letters: Vec<char> = name.chars().collect();
    if letters.len() <= most {
        return name.to_owned();
    }
    let end = most / 2;
    let start: String = letters[..most - end - 1].iter().collect();
    let rest: String = letters[letters.len() - end..].iter().collect();
    format!("{}\u{2026}{}", start.trim_end(), rest.trim_start())
}

/// Opens what is at `uri` in the user's own app for it.
pub fn open(uri: &str) {
    run("xdg-open", &[uri]);
}

/// Runs `program` beside the island.
pub fn run(program: &'static str, with: &[&str]) {
    let with: Vec<String> = with.iter().map(|word| (*word).to_owned()).collect();
    std::thread::spawn(move || {
        let done = std::process::Command::new(program)
            .args(&with)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();
        if let Err(err) = done {
            log::warn!("{program} could not be run: {err}");
        }
    });
}

/// Copies the file at `from` into Downloads, never over another; where it is then.
pub fn save(from: &str) -> anyhow::Result<PathBuf> {
    let folder = dirs::download_dir()
        .or_else(|| Some(dirs::home_dir()?.join("Downloads")))
        .context("There is no Downloads folder")?;
    let from = path(from).context("It is no longer on the shelf")?;
    save_in(&from, &folder)
}

fn save_in(from: &Path, folder: &Path) -> anyhow::Result<PathBuf> {
    let mut file = match std::fs::File::open(from) {
        Ok(file) => file,
        Err(_) => bail!("It is no longer on the shelf"),
    };
    std::fs::create_dir_all(folder)
        .ok()
        .context("Downloads can\u{2019}t be written to")?;
    let name = from.file_name().context("It is no longer on the shelf")?;
    let name = Path::new(name);
    let stem = name.file_stem().unwrap_or_default().to_string_lossy();
    let ending = name
        .extension()
        .map(|ending| format!(".{}", ending.to_string_lossy()))
        .unwrap_or_default();
    for number in 1..1000 {
        let to = match number {
            1 => folder.join(name),
            _ => folder.join(format!("{stem} ({number}){ending}")),
        };
        let mut copy = match std::fs::File::create_new(&to) {
            Ok(copy) => copy,
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(_) => bail!("Downloads can\u{2019}t be written to"),
        };
        let copied = std::io::copy(&mut file, &mut copy).and_then(|_| copy.flush());
        if let Err(err) = copied {
            // Half a file is none.
            std::fs::remove_file(&to).ok();
            if err.kind() == std::io::ErrorKind::StorageFull {
                bail!("There isn\u{2019}t enough space");
            }
            bail!("Downloads can\u{2019}t be written to");
        }
        return Ok(to);
    }
    bail!("Downloads has too many files of this name")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_is_a_path_and_back() {
        let odd = Path::new("/home/jo/Bücher & 100%/a b.pdf");
        assert_eq!(
            uri(odd),
            "file:///home/jo/B%C3%BCcher%20&%20100%25/a%20b.pdf"
        );
        assert_eq!(path(&uri(odd)).as_deref(), Some(odd));
        assert_eq!(path("file://localhost/a").as_deref(), Some(Path::new("/a")));
        assert_eq!(path("file:///100%").as_deref(), Some(Path::new("/100%")));
        assert_eq!(path("https://a.org/b"), None);
        assert_eq!(path("file://server/share"), None);
    }

    #[test]
    fn a_long_name_keeps_its_ending() {
        assert_eq!(short("a.pdf", 12), "a.pdf");
        assert_eq!(
            short("Quarterly report 2026.pdf", 12),
            "Quart\u{2026}26.pdf"
        );
        assert_eq!(kind("a/B.PDF"), "application-pdf");
        assert_eq!(kind("file:///a.b/c"), "text-x-generic");
    }

    #[test]
    fn saving_never_writes_over_a_file() {
        let dir = std::env::temp_dir().join(format!("isle-cosmic-save-{}", std::process::id()));
        let folder = dir.join("Downloads");
        std::fs::create_dir_all(&dir).unwrap();
        let from = dir.join("Photo.jpg");
        std::fs::write(&from, "new").unwrap();
        assert_eq!(save_in(&from, &folder).unwrap(), folder.join("Photo.jpg"));
        let second = save_in(&from, &folder).unwrap();
        assert_eq!(second, folder.join("Photo (2).jpg"));
        assert_eq!(std::fs::read_to_string(second).unwrap(), "new");
        std::fs::remove_file(&from).unwrap();
        let err = save_in(&from, &folder).unwrap_err();
        assert_eq!(err.to_string(), "It is no longer on the shelf");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

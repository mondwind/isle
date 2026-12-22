// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 zickrian

//! The apps' notifications. COSMIC's own service keeps getting, listing and answering for them; the island only
//! listens beside it, and shows them where COSMIC is set to show none itself (`settings::Notices`), so none shows
//! twice.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use anyhow::bail;
use futures_util::StreamExt;
use log::debug;
use smithay_client_toolkit::reexports::calloop::channel::Sender;
use tiny_skia::Pixmap;
use zbus::fdo::MonitoringProxy;
use zbus::message::Type;
use zbus::zvariant::{Structure, Value};
use zbus::{MatchRule, Message, MessageStream};

use crate::bus::Said;
use crate::pictures;
use crate::settings::Notices;

pub const SERVICE: &str = "org.freedesktop.Notifications";
/// Characters of a text the island may show: far more than fit, while an app may send a whole letter.
const SHOWN_TEXT: usize = 500;
/// Notifications whose number COSMIC has yet to give; one never answered goes with the oldest.
const UNANSWERED: usize = 32;

/// The most the island lists.
const KEPT: usize = 200;

/// How much a notification matters, the most first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub enum Rank {
    Critical,
    #[default]
    Normal,
    /// Only for the list.
    Low,
}

/// One in the island's list, and when it came (ms since 1970).
#[derive(Debug, Clone, PartialEq)]
pub struct Kept {
    pub note: Note,
    pub at_ms: i64,
    pub seen: bool,
}

/// Puts `note` in the list, the newest last; it takes the place of what it replaces.
pub fn keep(kept: &mut Vec<Kept>, note: Note, at_ms: i64, seen: bool) {
    kept.retain(|other| other.note.id != note.id);
    if !note.passing {
        kept.push(Kept { note, at_ms, seen });
    }
    let over = kept.len().saturating_sub(KEPT);
    kept.drain(..over);
}

/// A notification, as COSMIC's service took it.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Note {
    pub id: u32,
    pub title: String,
    pub body: String,
    /// The sender's face or the app's icon, square.
    pub picture: Option<Arc<Pixmap>>,
    pub rank: Rank,
    /// The names its app may go by, the best first.
    pub apps: Vec<String>,
    /// Whether the island says it as it comes: not where COSMIC does, nor one that is only for the list.
    pub says: bool,
    /// It isn't kept anywhere: "Screenshot taken".
    pub passing: bool,
}

/// A notification as it was sent: its picture is still to be read.
struct Sent {
    note: Note,
    picture: Picture,
}

#[derive(Debug, Default)]
struct Picture {
    data: Option<(i32, i32, i32, i32, Vec<u8>)>,
    /// A file, or an icon's name, best first.
    names: Vec<String>,
}

/// Listens on a connection of its own: one that listens to others can do nothing else.
pub async fn follow(said: Sender<Said>) -> anyhow::Result<()> {
    let bus = zbus::Connection::session().await?;
    let method = |member: &'static str| -> zbus::Result<MatchRule<'static>> {
        Ok(MatchRule::builder()
            .msg_type(Type::MethodCall)
            .interface(SERVICE)?
            .member(member)?
            .build())
    };
    let rules = [
        method("Notify")?,
        // Its answers: the number each notification got.
        MatchRule::builder()
            .msg_type(Type::MethodReturn)
            .sender(SERVICE)?
            .build(),
        MatchRule::builder()
            .msg_type(Type::Signal)
            .sender(SERVICE)?
            .interface(SERVICE)?
            .member("NotificationClosed")?
            .build(),
    ];
    MonitoringProxy::new(&bus)
        .await?
        .become_monitor(&rules, 0)
        .await?;
    let mut messages = MessageStream::from(&bus);
    // By who sent it and its number among their messages.
    let mut sent: Vec<(String, u32, Sent)> = Vec::new();
    while let Some(message) = messages.next().await {
        let message = message?;
        let header = message.header();
        match message.message_type() {
            Type::MethodCall => {
                let Some(from) = header.sender() else {
                    continue;
                };
                match read(&message) {
                    Ok(Some(note)) => {
                        if sent.len() >= UNANSWERED {
                            sent.remove(0);
                        }
                        let serial = header.primary().serial_num().get();
                        sent.push((from.to_string(), serial, note));
                    }
                    Ok(None) => {}
                    Err(err) => debug!("a notification could not be read: {err}"),
                }
            }
            Type::MethodReturn => {
                let to = header.destination().map(ToString::to_string);
                let serial = header.reply_serial().map(|serial| serial.get());
                let which = sent.iter().position(|(from, number, _)| {
                    Some(from) == to.as_ref() && Some(*number) == serial
                });
                let Some(which) = which else {
                    continue;
                };
                let (_, _, mut answered) = sent.remove(which);
                let Ok(id) = message.body().deserialize::<u32>() else {
                    continue;
                };
                answered.note.id = id;
                answered.note.says = answered.note.rank != Rank::Low && Notices::load().isle;
                let said = said.clone();
                // A large picture holds up nothing else.
                tokio::task::spawn_blocking(move || {
                    let Sent { mut note, picture } = answered;
                    note.picture = picture.read().map(Arc::new);
                    said.send(Said::Note(note)).ok();
                });
            }
            Type::Signal => {
                // Not one whose time was up (1): the island gives each its own.
                if let Ok((id, 2..)) = message.body().deserialize::<(u32, u32)>() {
                    said.send(Said::NoteGone(id)).ok();
                }
            }
            Type::Error => {}
        }
    }
    bail!("the session bus went away")
}

/// What an app calls with: its name, what it replaces, its icon, the title, the text, buttons, hints and how long.
type Notify<'a> = (
    &'a str,
    u32,
    &'a str,
    &'a str,
    &'a str,
    Vec<&'a str>,
    HashMap<&'a str, Value<'a>>,
    i32,
);

/// `Notify`'s call; none for one that says nothing.
fn read(message: &Message) -> anyhow::Result<Option<Sent>> {
    let body = message.body();
    let (app, _, icon, title, text, _, hints, _): Notify = body.deserialize()?;
    let urgency = hints.get("urgency").and_then(|value| match value {
        Value::U8(urgency) => Some(*urgency),
        _ => None,
    });
    let flag = |name: &str| matches!(hints.get(name), Some(Value::Bool(true)));
    let word = |name: &str| match hints.get(name) {
        Some(Value::Str(word)) if !word.is_empty() => Some(word.to_string()),
        _ => None,
    };
    let (title, body) = (one_line(title), one_line(&plain(text)));
    let (title, body) = if title.is_empty() {
        (one_line(app), body)
    } else {
        (title, body)
    };
    if title.is_empty() {
        return Ok(None);
    }
    let data = ["image-data", "image_data", "icon_data"]
        .iter()
        .find_map(|name| raw(hints.get(name)?));
    let names = [
        word("image-path"),
        word("image_path"),
        (!icon.is_empty()).then(|| icon.to_owned()),
        word("desktop-entry"),
        (!app.is_empty()).then(|| app.to_lowercase()),
    ];
    Ok(Some(Sent {
        note: Note {
            title,
            body,
            rank: match urgency {
                Some(0) => Rank::Low,
                Some(2) => Rank::Critical,
                _ => Rank::Normal,
            },
            apps: word("desktop-entry")
                .into_iter()
                .chain((!app.is_empty()).then(|| app.to_owned()))
                .collect(),
            passing: flag("transient"),
            ..Note::default()
        },
        picture: Picture {
            data,
            names: names.into_iter().flatten().collect(),
        },
    }))
}

/// A picture sent with the notification itself: `(iiibiiay)`.
fn raw(value: &Value) -> Option<(i32, i32, i32, i32, Vec<u8>)> {
    let picture: &Structure = value.downcast_ref().ok()?;
    let fields = picture.fields();
    let number = |index: usize| match fields.get(index) {
        Some(Value::I32(number)) => Some(*number),
        _ => None,
    };
    // Eight bits a colour is all the specification knows.
    if number(4)? != 8 {
        return None;
    }
    let Some(Value::Array(pixels)) = fields.get(6) else {
        return None;
    };
    let pixels = Vec::<u8>::try_from(pixels.try_clone().ok()?).ok()?;
    Some((number(0)?, number(1)?, number(2)?, number(5)?, pixels))
}

impl Picture {
    fn read(self) -> Option<Pixmap> {
        if let Some((width, height, stride, channels, pixels)) = self.data
            && let Some(picture) = pictures::from_pixels(width, height, stride, channels, &pixels)
        {
            return Some(picture);
        }
        self.names.iter().find_map(|name| {
            let path = name.strip_prefix("file://").unwrap_or(name);
            if path.starts_with('/') {
                pictures::from_file(Path::new(path))
            } else {
                pictures::of_icon(name)
            }
        })
    }
}

/// `text` without the few tags a notification may hold, as COSMIC and GNOME read them: "Ann <ann@example.com>" keeps
/// its address.
fn plain(text: &str) -> String {
    let mut words = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('<') {
        words.push_str(&rest[..at]);
        rest = &rest[at..];
        match rest.find('>') {
            Some(end) if is_tag(&rest[1..end]) => rest = &rest[end + 1..],
            _ => {
                words.push('<');
                rest = &rest[1..];
            }
        }
    }
    words.push_str(rest);
    words
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&#39;", "'")
        .replace("&amp;", "&")
}

fn is_tag(inside: &str) -> bool {
    let name = inside.trim_start_matches('/');
    let name = name.split([' ', '/']).next().unwrap_or_default();
    ["b", "i", "u", "a", "img", "br", "p"].contains(&name.to_ascii_lowercase().as_str())
}

/// `text` on one line, and no longer than anything that shows of it.
fn one_line(text: &str) -> String {
    let mut line = String::new();
    for word in text.split_whitespace() {
        if !line.is_empty() {
            line.push(' ');
        }
        line.push_str(word);
        if line.len() > SHOWN_TEXT * 4 {
            break;
        }
    }
    line.chars().take(SHOWN_TEXT).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sent(title: &str, body: &str, hints: HashMap<&str, Value>) -> Option<Sent> {
        let message = Message::method_call("/org/freedesktop/Notifications", "Notify")
            .unwrap()
            .interface(SERVICE)
            .unwrap()
            .build(&(
                "Fractal",
                0u32,
                "",
                title,
                body,
                vec!["default", "Open"],
                hints,
                -1i32,
            ))
            .unwrap();
        read(&message).unwrap()
    }

    #[test]
    fn a_notification_is_read_as_it_was_sent() {
        let hints = HashMap::from([
            ("urgency", Value::U8(2)),
            ("transient", Value::Bool(true)),
            ("desktop-entry", Value::from("org.gnome.Fractal")),
        ]);
        let Sent { note, picture } =
            sent("Mo ", "<b>Dinner</b>\n at 8 &amp; a film?", hints).unwrap();
        assert_eq!(note.title, "Mo");
        assert_eq!(note.body, "Dinner at 8 & a film?");
        assert!(note.rank == Rank::Critical && note.passing);
        assert_eq!(note.apps, ["org.gnome.Fractal", "Fractal"]);
        assert_eq!(picture.names, ["org.gnome.Fractal", "fractal"]);
        // No title: the app's name stands in. A quiet one is told apart.
        let bare = sent("", "Done", HashMap::new()).unwrap().note;
        assert_eq!((bare.title.as_str(), bare.rank), ("Fractal", Rank::Normal));
        let quiet = sent("Mo", "", HashMap::from([("urgency", Value::U8(0))])).unwrap();
        assert_eq!(quiet.note.rank, Rank::Low);
    }

    #[test]
    fn the_list_keeps_the_newest_and_nothing_twice() {
        let note = |id| Note {
            id,
            ..Note::default()
        };
        let mut kept = Vec::new();
        for id in 0..KEPT as u32 + 5 {
            keep(&mut kept, note(id), i64::from(id), true);
        }
        assert_eq!((kept.len(), kept[0].note.id), (KEPT, 5));
        keep(&mut kept, note(7), 999, true);
        assert_eq!((kept.len(), kept[KEPT - 1].at_ms), (KEPT, 999));
        // "Screenshot taken" is only said.
        let passing = Note {
            passing: true,
            ..note(8)
        };
        keep(&mut kept, passing, 1000, true);
        assert_eq!(kept.len(), KEPT - 1);
    }

    #[test]
    fn a_picture_sent_along_is_taken() {
        let pixels: Vec<u8> = [200, 30, 40].repeat(4);
        let picture = Structure::from((2i32, 2i32, 6i32, false, 8i32, 3i32, pixels));
        let hints = HashMap::from([("image-data", Value::from(picture))]);
        let picture = sent("Mo", "", hints).unwrap().picture.read().unwrap();
        let middle = picture.pixel(picture.width() / 2, picture.height() / 2);
        assert_eq!(middle.unwrap().red(), 200);
    }

    #[test]
    fn only_tags_are_taken_out() {
        assert_eq!(
            plain("Ann <ann@example.com> wrote"),
            "Ann <ann@example.com> wrote"
        );
        assert_eq!(plain(r#"<a href="https://x">See</a> it<br/>"#), "See it");
        assert_eq!(plain("1 < 2 &lt;b&gt;"), "1 < 2 <b>");
        assert_eq!(one_line(&"é".repeat(9000)).chars().count(), SHOWN_TEXT);
    }
}

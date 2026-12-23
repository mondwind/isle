// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 zickrian

//! The clipboard: what is copied anywhere, for isled's history, what goes back on it, and pasting it.

use std::hash::{BuildHasher, RandomState};
use std::io::{Read, Write};
use std::os::fd::{AsFd, OwnedFd};
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use log::{debug, warn};
use smithay_client_toolkit::dispatch2::Dispatch2;
use smithay_client_toolkit::reexports::calloop::channel::Sender;
use smithay_client_toolkit::reexports::client::event_created_child;
use smithay_client_toolkit::reexports::client::globals::GlobalList;
use smithay_client_toolkit::reexports::client::protocol::wl_keyboard::KeymapFormat;
use smithay_client_toolkit::reexports::client::protocol::wl_seat::WlSeat;
use smithay_client_toolkit::reexports::client::{Connection, Proxy, QueueHandle};
use wayland_protocols::ext::data_control::v1::client::ext_data_control_device_v1::{
    self, ExtDataControlDeviceV1,
};
use wayland_protocols::ext::data_control::v1::client::ext_data_control_manager_v1::ExtDataControlManagerV1;
use wayland_protocols::ext::data_control::v1::client::ext_data_control_offer_v1::{
    self, ExtDataControlOfferV1,
};
use wayland_protocols::ext::data_control::v1::client::ext_data_control_source_v1::{
    self, ExtDataControlSourceV1,
};
use wayland_protocols_misc::zwp_virtual_keyboard_v1::client::zwp_virtual_keyboard_manager_v1::ZwpVirtualKeyboardManagerV1;

use crate::bus::{Body, Call, Said};
use crate::window::{Extra, Window};

/// Set by password managers (KeePassXC and others) on secrets they copy.
const SECRET_HINT: &str = "x-kde-passwordManagerHint";
/// On what the island itself puts there: it is in the history already.
const OWN: &str = "application/x-isle-own";
/// How file managers put copied files there.
const FILES: &str = "x-special/gnome-copied-files";
pub const URIS: &str = "text/uri-list";
const PNG: &str = "image/png";
/// Plain text, best first.
const TEXTS: [&str; 5] = [
    "text/plain;charset=utf-8",
    "UTF8_STRING",
    "text/plain",
    "STRING",
    "TEXT",
];
/// Larger copies are not kept (isled refuses them too).
const TEXT_BYTES: usize = 512 * 1024;
const IMAGE_BYTES: usize = 16 * 1024 * 1024;
/// An app that says nothing for so long isn't going to.
const ANSWERS_IN: Duration = Duration::from_secs(5);
/// The assistant doesn't wait longer than this for the text selected.
const SELECTED_IN: Duration = Duration::from_millis(500);
/// A password manager clears what it copied this soon after; the copy then leaves the history too.
const CLEARED_IN: Duration = Duration::from_secs(90);
/// A secret that could not be read stands for any copy this soon after it: better one copy left out.
const UNREAD_FOR: Duration = Duration::from_secs(30);
/// They paste with Ctrl+Shift+V; looked for in their windows' name.
const TERMINALS: [&str; 22] = [
    "term",
    "console",
    "kgx",
    "ptyxis",
    "kitty",
    "alacritty",
    "wezterm",
    "konsole",
    "rxvt",
    "tilix",
    "terminator",
    "foot",
    "blackbox",
    "ghostty",
    "warp",
    "tabby",
    "hyper",
    "guake",
    "tilda",
    "contour",
    "yakuake",
    "st-256color",
];

/// What was copied.
#[derive(Debug, Clone, PartialEq)]
pub enum Copied {
    Files(Vec<String>),
    Text(String),
    /// A PNG.
    Image(Vec<u8>),
    /// A password: only its text, never to be kept; none if it could not be read.
    Secret(Option<String>),
    /// The clipboard was emptied.
    Nothing,
}

/// What the island puts on the clipboard.
#[derive(Debug, Clone, PartialEq)]
pub enum Put {
    Text(String),
    Files(Vec<String>),
    /// The picture in this file, as a PNG.
    Image(PathBuf),
}

// What is kept.

/// The copy before, as far as the next one depends on it.
#[derive(Debug, Default)]
enum Last {
    #[default]
    Other,
    /// Text in the history, by its id once isled said it.
    Text(Option<u64>, Instant),
    /// A password's hash; none if it could not be read.
    Secret(Option<u64>, Instant),
}

/// Decides which copies the history gets.
#[derive(Debug, Default)]
pub struct History {
    last: Last,
    /// Salted afresh each time: a secret can be recognised, not looked up.
    salt: RandomState,
}

impl History {
    /// `copied` in the app `app`: what isled is told.
    pub fn take(&mut self, copied: Copied, app: String, now: Instant) -> Option<Call> {
        let call = |method, body| {
            Some(Call {
                interface: "Clipboard1",
                method,
                body,
            })
        };
        match copied {
            Copied::Files(uris) => {
                self.last = Last::Other;
                call("AddFiles", Body::Uris(uris, app))
            }
            Copied::Image(png) => {
                self.last = Last::Other;
                call("AddImage", Body::Bytes(png, app))
            }
            Copied::Text(text) => {
                // The password manager quits, and what it held comes back as plain text.
                if let Last::Secret(hash, at) = self.last {
                    let again = match hash {
                        Some(hash) => hash == self.salt.hash_one(&text),
                        None => now.saturating_duration_since(at) < UNREAD_FOR,
                    };
                    if again {
                        return None;
                    }
                }
                self.last = Last::Text(None, now);
                call("AddText", Body::Texts(text, app))
            }
            Copied::Secret(text) => {
                self.last = Last::Secret(text.map(|text| self.salt.hash_one(&text)), now);
                None
            }
            Copied::Nothing => {
                let last = std::mem::take(&mut self.last);
                match last {
                    Last::Text(Some(id), at) if now.saturating_duration_since(at) < CLEARED_IN => {
                        call("Remove", Body::Id(id))
                    }
                    Last::Secret(..) => {
                        self.last = last;
                        None
                    }
                    _ => None,
                }
            }
        }
    }

    /// isled keeps the last text as `id`.
    pub fn added(&mut self, id: u64) {
        if let Last::Text(last, _) = &mut self.last {
            *last = Some(id);
        }
    }
}

/// The files of a list of them, as `kind` has it.
pub fn uris(text: &str, kind: &str) -> Vec<String> {
    text.lines()
        .map(str::trim)
        // "copy" or "cut" comes first in the one, comments in the other.
        .skip(usize::from(kind == FILES))
        .filter(|line| line.starts_with("file://"))
        .map(str::to_owned)
        .collect()
}

/// Whether windows called `app` are a terminal's.
pub fn is_terminal(app: &str) -> bool {
    let app = app.to_lowercase();
    TERMINALS.iter().any(|name| app.contains(name))
}

/// Reads at most `most` bytes: none if there are more, or the app holding them stopped answering.
pub fn read_all(pipe: OwnedFd, most: usize) -> Option<Vec<u8>> {
    read_within(pipe, most, ANSWERS_IN)
}

fn read_within(pipe: OwnedFd, most: usize, long: Duration) -> Option<Vec<u8>> {
    let until = Instant::now() + long;
    let mut file = std::fs::File::from(pipe);
    let (mut all, mut part) = (Vec::new(), vec![0; 64 * 1024]);
    loop {
        let left = until.saturating_duration_since(Instant::now());
        let left = rustix::event::Timespec::try_from(left).ok()?;
        let mut poll = [rustix::event::PollFd::new(
            &file,
            rustix::event::PollFlags::IN,
        )];
        match rustix::event::poll(&mut poll, Some(&left)) {
            Ok(0) => return None,
            Ok(_) => {}
            Err(rustix::io::Errno::INTR) => continue,
            Err(_) => return None,
        }
        match file.read(&mut part).ok()? {
            0 => return Some(all),
            read => all.extend_from_slice(&part[..read]),
        }
        if all.len() > most {
            return None;
        }
    }
}

/// What is on the clipboard as `kinds`, each read by `read`: files first; then plain text (a spreadsheet's cells come
/// with a picture of them too), else a picture.
fn look(kinds: &[String], read: impl Fn(&str, usize) -> Option<Vec<u8>>) -> Option<Copied> {
    let has = |kind: &str| kinds.iter().any(|other| other == kind);
    let text = || {
        let kind = TEXTS.into_iter().find(|kind| has(kind))?;
        let bytes = read(kind, TEXT_BYTES)?;
        Some(String::from_utf8_lossy(&bytes).replace('\0', ""))
    };
    if has(SECRET_HINT) {
        return Some(Copied::Secret(text().or_else(text)));
    }
    if let Some(kind) = [FILES, URIS].into_iter().find(|kind| has(kind)) {
        let list = read(kind, TEXT_BYTES).unwrap_or_default();
        let uris = uris(&String::from_utf8_lossy(&list), kind);
        if !uris.is_empty() {
            return Some(Copied::Files(uris));
        }
        // Such as a link dragged from a browser: kept as text.
    }
    let text = text();
    // A browser's Copy Image gives the picture's address as text too.
    let address = |text: &str| {
        let text = text.trim();
        let starts = ["http://", "https://", "data:", "file:"];
        !text.contains(char::is_whitespace) && starts.iter().any(|start| text.starts_with(start))
    };
    let said = (text.as_deref())
        .is_some_and(|text| !text.trim().is_empty() && !(has(PNG) && address(text)));
    if said {
        text.map(Copied::Text)
    } else if has(PNG) {
        let png = read(PNG, IMAGE_BYTES)?;
        (!png.is_empty()).then_some(Copied::Image(png))
    } else if text.is_some_and(|text| text.is_empty()) {
        Some(Copied::Nothing)
    } else {
        None
    }
}

// On Wayland.

/// An offer's kinds, as they come in.
#[derive(Default)]
pub struct Kinds(Mutex<Vec<String>>);

/// The clipboard of the seat; nothing on a desktop that keeps it from the island.
#[derive(Default)]
pub struct Clipboard {
    manager: Option<ExtDataControlManagerV1>,
    keyboards: Option<ZwpVirtualKeyboardManagerV1>,
    device: Option<(ExtDataControlDeviceV1, WlSeat)>,
    offer: Option<ExtDataControlOfferV1>,
    /// The text selected, and the window it was selected in.
    selected: Option<(ExtDataControlOfferV1, Option<isize>)>,
    /// What is there as the island starts was copied before.
    started: bool,
    said: Option<Sender<Said>>,
}

impl Clipboard {
    pub fn new(globals: &GlobalList, qh: &QueueHandle<Window>, said: Sender<Said>) -> Self {
        Self {
            manager: globals.bind(qh, 1..=1, Extra).ok(),
            keyboards: globals.bind(qh, 1..=1, Extra).ok(),
            said: Some(said),
            ..Self::default()
        }
    }

    pub fn seat(&mut self, seat: &WlSeat, qh: &QueueHandle<Window>) {
        if self.device.is_none()
            && let Some(manager) = &self.manager
        {
            let device = manager.get_data_device(seat, qh, Extra);
            self.device = Some((device, seat.clone()));
        }
    }

    pub fn put(&self, put: Put, qh: &QueueHandle<Window>) {
        let (Some(manager), Some((device, _))) = (&self.manager, &self.device) else {
            return;
        };
        let source = manager.create_data_source(qh, put.clone());
        for kind in kinds_of(&put) {
            source.offer((*kind).to_owned());
        }
        source.offer(OWN.into());
        device.set_selection(Some(&source));
    }

    /// Presses Ctrl+V, or Ctrl+Shift+V, in the window with the keyboard.
    pub fn paste(&self, terminal: bool, qh: &QueueHandle<Window>) {
        let (Some(keyboards), Some((_, seat))) = (&self.keyboards, &self.device) else {
            return;
        };
        let keymap = match keymap() {
            Ok(keymap) => keymap,
            Err(err) => return warn!("nothing could be pasted: {err}"),
        };
        let keyboard = keyboards.create_virtual_keyboard(seat, qh, Extra);
        let (keymap, long) = keymap;
        keyboard.keymap(KeymapFormat::XkbV1 as u32, keymap.as_fd(), long);
        const SHIFT: u32 = 1;
        const CONTROL: u32 = 4;
        const V: u32 = 47;
        let held = if terminal { CONTROL | SHIFT } else { CONTROL };
        keyboard.modifiers(held, 0, 0, 0);
        keyboard.key(0, V, 1);
        keyboard.key(1, V, 0);
        keyboard.modifiers(0, 0, 0, 0);
        keyboard.destroy();
    }

    /// Something else is selected, in the window `front`.
    fn selects(&mut self, offer: Option<ExtDataControlOfferV1>, front: Option<isize>) {
        let before = self.selected.take();
        if let Some((before, _)) = before {
            before.destroy();
        }
        self.selected = offer.map(|offer| (offer, front));
    }

    /// Reads the text selected in the window `target`, in its own time: nothing where there is none, or it is slow.
    pub fn selection(&self, target: isize) -> impl FnOnce() -> String + use<> {
        let offer = (self.selected.as_ref())
            .filter(|(_, front)| *front == Some(target))
            .map(|(offer, _)| offer.clone());
        move || {
            let read = || {
                let offer = offer?;
                let kinds = offer.data::<Kinds>()?.0.lock().ok()?.clone();
                let has = |kind: &str| kinds.iter().any(|other| other == kind);
                let kind = TEXTS.into_iter().find(|kind| has(kind))?;
                if has(SECRET_HINT) {
                    return None;
                }
                let (from, to) = pipe()?;
                offer.receive(kind.to_owned(), to.as_fd());
                drop(to);
                Connection::from_backend(offer.backend().upgrade()?)
                    .flush()
                    .ok()?;
                let bytes = read_within(from, TEXT_BYTES, SELECTED_IN)?;
                Some(String::from_utf8_lossy(&bytes).replace('\0', ""))
            };
            read().unwrap_or_default()
        }
    }

    /// Something else is on the clipboard.
    fn changed(&mut self, offer: Option<ExtDataControlOfferV1>, conn: &Connection) {
        if let Some(before) = self.offer.take() {
            before.destroy();
        }
        self.offer.clone_from(&offer);
        if !std::mem::replace(&mut self.started, true) {
            return;
        }
        let Some(said) = self.said.clone() else {
            return;
        };
        let Some(offer) = offer else {
            said.send(Said::Copied(Copied::Nothing)).ok();
            return;
        };
        let kinds = (offer.data::<Kinds>())
            .and_then(|kinds| Some(kinds.0.lock().ok()?.clone()))
            .unwrap_or_default();
        if kinds.iter().any(|kind| kind == OWN) {
            return;
        }
        let conn = conn.clone();
        // The app that holds it may take its time.
        std::thread::spawn(move || {
            let read = |kind: &str, most: usize| {
                let (from, to) = pipe()?;
                offer.receive(kind.to_owned(), to.as_fd());
                drop(to);
                conn.flush().ok()?;
                read_all(from, most)
            };
            match look(&kinds, read) {
                Some(copied) => drop(said.send(Said::Copied(copied))),
                None => debug!("a copy could not be read, or is of no kind the history keeps"),
            }
        });
    }
}

pub fn pipe() -> Option<(OwnedFd, OwnedFd)> {
    rustix::pipe::pipe_with(rustix::pipe::PipeFlags::CLOEXEC).ok()
}

/// A keyboard with one key: V, where every layout with Latin letters for its shortcuts has it.
fn keymap() -> std::io::Result<(OwnedFd, u32)> {
    const KEYMAP: &str = "xkb_keymap {
xkb_keycodes \"isle\" { minimum = 8; maximum = 255; <V> = 55; };
xkb_types \"isle\" { include \"complete\" };
xkb_compatibility \"isle\" { include \"complete\" };
xkb_symbols \"isle\" { key <V> { [ v, V ] }; };
};\0";
    let file = rustix::fs::memfd_create("isle-keymap", rustix::fs::MemfdFlags::CLOEXEC)?;
    let mut file = std::fs::File::from(file);
    file.write_all(KEYMAP.as_bytes())?;
    Ok((file.into(), KEYMAP.len() as u32))
}

fn kinds_of(put: &Put) -> &'static [&'static str] {
    match put {
        Put::Text(_) => &TEXTS,
        Put::Files(_) => &[FILES, URIS],
        Put::Image(_) => &[PNG],
    }
}

/// Writes `put` as `kind` for an app that asked, in its own time.
pub fn give(put: Put, kind: String, to: OwnedFd) {
    std::thread::spawn(move || {
        let bytes = match (&put, kind.as_str()) {
            (Put::Text(text), _) => text.clone().into_bytes(),
            (Put::Files(uris), FILES) => format!("copy\n{}", uris.join("\n")).into_bytes(),
            (Put::Files(uris), URIS) => format!("{}\r\n", uris.join("\r\n")).into_bytes(),
            (Put::Image(path), _) => crate::pictures::png(path).unwrap_or_default(),
            _ => Vec::new(),
        };
        // An app may take what it needs and go.
        std::fs::File::from(to).write_all(&bytes).ok();
    });
}

impl Dispatch2<ExtDataControlDeviceV1, Window> for Extra {
    fn event(
        &self,
        window: &mut Window,
        _: &ExtDataControlDeviceV1,
        event: ext_data_control_device_v1::Event,
        conn: &Connection,
        _: &QueueHandle<Window>,
    ) {
        use ext_data_control_device_v1::Event;
        match event {
            Event::Selection { id } => window.clipboard.changed(id, conn),
            Event::PrimarySelection { id } => {
                let front = window.windows.list().into_iter().find(|win| win.front);
                window.clipboard.selects(id, front.map(|win| win.id));
            }
            Event::Finished => {
                if let Some((device, _)) = window.clipboard.device.take() {
                    device.destroy();
                }
            }
            _ => {}
        }
    }

    event_created_child!(Window, ExtDataControlDeviceV1, [
        ext_data_control_device_v1::EVT_DATA_OFFER_OPCODE => (ExtDataControlOfferV1, Kinds::default())
    ]);
}

impl Dispatch2<ExtDataControlOfferV1, Window> for Kinds {
    fn event(
        &self,
        _: &mut Window,
        _: &ExtDataControlOfferV1,
        event: ext_data_control_offer_v1::Event,
        _: &Connection,
        _: &QueueHandle<Window>,
    ) {
        if let ext_data_control_offer_v1::Event::Offer { mime_type } = event
            && let Ok(mut kinds) = self.0.lock()
        {
            kinds.push(mime_type);
        }
    }
}

impl Dispatch2<ExtDataControlSourceV1, Window> for Put {
    fn event(
        &self,
        _: &mut Window,
        source: &ExtDataControlSourceV1,
        event: ext_data_control_source_v1::Event,
        _: &Connection,
        _: &QueueHandle<Window>,
    ) {
        match event {
            ext_data_control_source_v1::Event::Send { mime_type, fd } => {
                give(self.clone(), mime_type, fd);
            }
            ext_data_control_source_v1::Event::Cancelled => source.destroy(),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seen(kinds: &[(&str, &str)]) -> Option<Copied> {
        let names: Vec<String> = kinds.iter().map(|(kind, _)| (*kind).to_owned()).collect();
        look(&names, |kind, _| {
            let found = kinds.iter().find(|(name, _)| *name == kind)?;
            Some(found.1.as_bytes().to_vec())
        })
    }

    #[test]
    fn a_copy_is_taken_for_what_it_is() {
        let text = |text: &str| Some(Copied::Text(text.into()));
        assert_eq!(seen(&[("text/plain", "Hello")]), text("Hello"));
        // A spreadsheet's cells, and a browser's picture.
        assert_eq!(seen(&[(PNG, "p"), ("UTF8_STRING", "1\t2")]), text("1\t2"));
        let picture = seen(&[(PNG, "p"), ("text/plain", "https://a.org/b.png")]);
        assert_eq!(picture, Some(Copied::Image(b"p".to_vec())));
        let files = seen(&[
            (FILES, "copy\nfile:///a%20b\nfile:///c"),
            ("text/plain", "/a b"),
        ]);
        let both = vec!["file:///a%20b".to_owned(), "file:///c".to_owned()];
        assert_eq!(files, Some(Copied::Files(both)));
        let link = seen(&[(URIS, "https://a.org"), ("text/plain", "https://a.org")]);
        assert_eq!(link, text("https://a.org"));
        let secret = seen(&[(SECRET_HINT, "secret"), ("text/plain", "hunter2")]);
        assert_eq!(secret, Some(Copied::Secret(Some("hunter2".into()))));
        assert_eq!(seen(&[("text/plain", "")]), Some(Copied::Nothing));
        assert_eq!(seen(&[("application/x-odd", "?")]), None);
        assert_eq!(seen(&[("text/plain", "  \n")]), None);
    }

    #[test]
    fn a_password_never_stays() {
        let now = Instant::now();
        let mut history = History::default();
        let mut take = |copied, secs| {
            let at = now + Duration::from_secs(secs);
            history
                .take(copied, String::new(), at)
                .map(|call| call.method)
        };
        let text = || Copied::Text("hunter2".into());
        assert_eq!(take(Copied::Secret(Some("hunter2".into())), 0), None);
        // Put back without its hint as the password manager quits, and even after the clipboard was cleared.
        assert_eq!(take(text(), 1), None);
        assert_eq!(take(Copied::Nothing, 2), None);
        assert_eq!(take(text(), 3), None);
        assert_eq!(take(Copied::Text("else".into()), 4), Some("AddText"));
        assert_eq!(take(text(), 5), Some("AddText"));
        assert_eq!(take(Copied::Secret(None), 6), None);
        assert_eq!(take(text(), 20), None);
        assert_eq!(take(text(), 60), Some("AddText"));
    }

    #[test]
    fn what_is_cleared_soon_leaves_the_history_too() {
        let now = Instant::now();
        let mut history = History::default();
        history.take(Copied::Text("hunter2".into()), String::new(), now);
        history.added(7);
        let call = history.take(
            Copied::Nothing,
            String::new(),
            now + Duration::from_secs(20),
        );
        assert!(matches!(call.unwrap().body, Body::Id(7)));
        history.take(Copied::Text("notes".into()), String::new(), now);
        history.added(8);
        let late = now + Duration::from_secs(100);
        assert!(history.take(Copied::Nothing, String::new(), late).is_none());
    }

    #[test]
    fn terminals_are_known() {
        for app in [
            "com.system76.CosmicTerm",
            "org.gnome.Ptyxis",
            "foot",
            "org.wezfurlong.wezterm",
        ] {
            assert!(is_terminal(app), "{app}");
        }
        assert!(!is_terminal("org.mozilla.firefox"));
    }

    #[test]
    fn no_more_is_read_than_is_kept() {
        let read = |text: &'static [u8], most| {
            let (from, to) = pipe().unwrap();
            std::fs::File::from(to).write_all(text).unwrap();
            read_all(from, most)
        };
        assert_eq!(read(b"hello", 5).as_deref(), Some(&b"hello"[..]));
        assert_eq!(read(b"hello", 4), None);
    }
}

// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 zickrian

//! The other windows, as COSMIC lists them: whose is in front, and bringing an app's to the front.

use smithay_client_toolkit::dispatch2::Dispatch2;
use smithay_client_toolkit::reexports::client::event_created_child;
use smithay_client_toolkit::reexports::client::globals::GlobalList;
use smithay_client_toolkit::reexports::client::protocol::wl_seat::WlSeat;
use smithay_client_toolkit::reexports::client::{Connection, QueueHandle};
use wayland_protocols::ext::foreign_toplevel_list::v1::client::ext_foreign_toplevel_handle_v1::{
    self, ExtForeignToplevelHandleV1,
};
use wayland_protocols::ext::foreign_toplevel_list::v1::client::ext_foreign_toplevel_list_v1::{
    self, ExtForeignToplevelListV1,
};

use crate::calls::Win;
use crate::protocols::toplevel_info::zcosmic_toplevel_handle_v1::{
    self, State, ZcosmicToplevelHandleV1,
};
use crate::protocols::toplevel_info::zcosmic_toplevel_info_v1::ZcosmicToplevelInfoV1;
use crate::protocols::toplevel_management::zcosmic_toplevel_manager_v1::ZcosmicToplevelManagerV1;
use crate::window::{Extra, Window};

/// What a window can be made to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Move {
    Focus,
    Close,
    Minimize,
    Maximize,
    Unmaximize,
    Fullscreen,
    Unfullscreen,
}

impl Move {
    pub fn named(name: &str) -> Option<Self> {
        Some(match name {
            "focus" => Self::Focus,
            "close" => Self::Close,
            "minimize" => Self::Minimize,
            "maximize" => Self::Maximize,
            "unmaximize" => Self::Unmaximize,
            "fullscreen" => Self::Fullscreen,
            "unfullscreen" => Self::Unfullscreen,
            _ => return None,
        })
    }
}

struct Other {
    handle: ExtForeignToplevelHandleV1,
    cosmic: Option<ZcosmicToplevelHandleV1>,
    app: String,
    title: String,
    front: bool,
    full: bool,
    id: isize,
    /// Which came to the front when: the later, the larger.
    used: u64,
}

/// Every window there is; none on a desktop that tells of none.
#[derive(Default)]
pub struct Windows {
    info: Option<ZcosmicToplevelInfoV1>,
    manager: Option<ZcosmicToplevelManagerV1>,
    all: Vec<Other>,
    /// How many windows came, and came to the front.
    count: u64,
}

impl Windows {
    pub fn new(globals: &GlobalList, qh: &QueueHandle<Window>) -> Self {
        // Before 2 it lists windows its own way.
        let info: Option<ZcosmicToplevelInfoV1> = globals.bind(qh, 2..=3, Extra).ok();
        if info.is_some() {
            // Its windows come as events; nothing else is asked of it.
            let _: Option<ExtForeignToplevelListV1> = globals.bind(qh, 1..=1, Extra).ok();
        }
        Self {
            manager: globals.bind(qh, 1..=4, Extra).ok(),
            info,
            all: Vec::new(),
            count: 0,
        }
    }

    /// The app in front, by its windows' name.
    pub fn front(&self) -> Option<&str> {
        (self.all.iter())
            .find(|other| other.front && !other.app.is_empty())
            .map(|other| other.app.as_str())
    }

    /// Whether a window has a whole display.
    pub fn fullscreen(&self) -> bool {
        self.all.iter().any(|other| other.full)
    }

    /// Brings a window of the first of `apps` that has one to the front.
    pub fn raise(&self, apps: &[String], seat: &WlSeat) {
        let Some(manager) = &self.manager else {
            return;
        };
        let window = apps
            .iter()
            .find_map(|app| self.all.iter().find(|other| same(&other.app, app)));
        if let Some(handle) = window.and_then(|other| other.cosmic.as_ref()) {
            manager.activate(handle, seat);
        }
    }

    /// Every window, the one used last first.
    pub fn list(&self) -> Vec<Win> {
        let mut all: Vec<&Other> = self.all.iter().collect();
        all.sort_by_key(|other| std::cmp::Reverse(other.used));
        let win = |other: &Other| Win {
            id: other.id,
            app: other.app.clone(),
            title: other.title.clone(),
            front: other.front,
        };
        all.into_iter().map(win).collect()
    }

    /// Brings the window `list` calls `id` to the front.
    pub fn show(&self, id: isize, seat: &WlSeat) {
        self.make(id, Move::Focus, seat);
    }

    /// The window `list` calls `id` is to do this.
    pub fn make(&self, id: isize, does: Move, seat: &WlSeat) {
        let window = self.all.iter().find(|other| other.id == id);
        let (Some(manager), Some(handle)) = (
            &self.manager,
            window.and_then(|other| other.cosmic.as_ref()),
        ) else {
            return;
        };
        match does {
            Move::Focus => manager.activate(handle, seat),
            Move::Close => manager.close(handle),
            Move::Minimize => manager.set_minimized(handle),
            Move::Maximize => manager.set_maximized(handle),
            Move::Unmaximize => manager.unset_maximized(handle),
            // On the display it is on.
            Move::Fullscreen => manager.set_fullscreen(handle, None),
            Move::Unfullscreen => manager.unset_fullscreen(handle),
        }
    }

    /// Its handle, for a picture of it.
    pub fn handle(&self, id: isize) -> Option<&ExtForeignToplevelHandleV1> {
        let window = self.all.iter().find(|other| other.id == id);
        window.map(|other| &other.handle)
    }

    /// Gives the window in front the keyboard.
    pub fn refocus(&self, seat: &WlSeat) {
        let front = self.all.iter().find(|other| other.front);
        if let (Some(manager), Some(handle)) =
            (&self.manager, front.and_then(|other| other.cosmic.as_ref()))
        {
            manager.activate(handle, seat);
        }
    }

    fn of(&mut self, handle: &ExtForeignToplevelHandleV1) -> Option<&mut Other> {
        self.all.iter_mut().find(|other| other.handle == *handle)
    }
}

/// Whether windows called `window` are those of the app that calls itself `app`: "org.gnome.Fractal" is "Fractal" too.
fn same(window: &str, app: &str) -> bool {
    let app = app.strip_suffix(".desktop").unwrap_or(app);
    let last = window.rsplit('.').next().unwrap_or(window);
    !app.is_empty() && (window.eq_ignore_ascii_case(app) || last.eq_ignore_ascii_case(app))
}

impl Dispatch2<ExtForeignToplevelListV1, Window> for Extra {
    fn event(
        &self,
        window: &mut Window,
        _: &ExtForeignToplevelListV1,
        event: ext_foreign_toplevel_list_v1::Event,
        _: &Connection,
        qh: &QueueHandle<Window>,
    ) {
        if let ext_foreign_toplevel_list_v1::Event::Toplevel { toplevel } = event {
            let windows = &mut window.windows;
            let cosmic =
                (windows.info.as_ref()).map(|info| info.get_cosmic_toplevel(&toplevel, qh, Extra));
            windows.count += 1;
            windows.all.push(Other {
                handle: toplevel,
                cosmic,
                app: String::new(),
                title: String::new(),
                front: false,
                full: false,
                id: windows.count as isize,
                used: 0,
            });
        }
    }

    event_created_child!(Window, ExtForeignToplevelListV1, [
        ext_foreign_toplevel_list_v1::EVT_TOPLEVEL_OPCODE => (ExtForeignToplevelHandleV1, Extra)
    ]);
}

impl Dispatch2<ExtForeignToplevelHandleV1, Window> for Extra {
    fn event(
        &self,
        window: &mut Window,
        handle: &ExtForeignToplevelHandleV1,
        event: ext_foreign_toplevel_handle_v1::Event,
        _: &Connection,
        _: &QueueHandle<Window>,
    ) {
        use ext_foreign_toplevel_handle_v1::Event;
        let windows = &mut window.windows;
        match event {
            Event::AppId { app_id } => {
                if let Some(other) = windows.of(handle) {
                    other.app = app_id;
                }
            }
            // Titles change often, and only calls look at them.
            Event::Title { title } => {
                if let Some(other) = windows.of(handle) {
                    other.title = title;
                }
                return window.listed();
            }
            Event::Closed => {
                if let Some(cosmic) = windows.of(handle).and_then(|other| other.cosmic.take()) {
                    cosmic.destroy();
                }
                windows.all.retain(|other| other.handle != *handle);
                window.gone(handle);
                handle.destroy();
            }
            _ => return,
        }
        window.fronted();
    }
}

impl Dispatch2<ZcosmicToplevelHandleV1, Window> for Extra {
    fn event(
        &self,
        window: &mut Window,
        handle: &ZcosmicToplevelHandleV1,
        event: zcosmic_toplevel_handle_v1::Event,
        _: &Connection,
        _: &QueueHandle<Window>,
    ) {
        let zcosmic_toplevel_handle_v1::Event::State { state } = event else {
            return;
        };
        let is = |what: State| {
            (state.as_chunks::<4>().0.iter()).any(|state| u32::from_ne_bytes(*state) == what as u32)
        };
        let (front, full) = (is(State::Activated), is(State::Fullscreen));
        let windows = &mut window.windows;
        let other = (windows.all.iter_mut()).find(|other| other.cosmic.as_ref() == Some(handle));
        if let Some(other) = other {
            if front && !other.front {
                windows.count += 1;
                other.used = windows.count;
            }
            other.front = front;
            other.full = full;
            window.fronted();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::same;

    #[test]
    fn an_app_is_known_by_either_name() {
        assert!(same("org.gnome.Fractal", "org.gnome.Fractal"));
        assert!(same("org.gnome.Fractal", "fractal"));
        assert!(same("firefox", "Firefox"));
        assert!(same("firefox", "firefox.desktop"));
        assert!(!same("org.gnome.Fractal", "gnome"));
        assert!(!same("", ""));
    }
}

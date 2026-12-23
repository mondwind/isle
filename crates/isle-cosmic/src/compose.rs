// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 zickrian

//! Input methods: languages typed with one, and emoji pickers and dictation that write as one, reach the field that is
//! typed in.

use smithay_client_toolkit::dispatch2::Dispatch2;
use smithay_client_toolkit::reexports::client::globals::GlobalList;
use smithay_client_toolkit::reexports::client::protocol::wl_seat::WlSeat;
use smithay_client_toolkit::reexports::client::{Connection, Proxy, QueueHandle};
use wayland_protocols::wp::text_input::zv3::client::zwp_text_input_manager_v3::ZwpTextInputManagerV3;
use wayland_protocols::wp::text_input::zv3::client::zwp_text_input_v3::{
    self, ChangeCause, ContentHint, ContentPurpose, ZwpTextInputV3,
};

use crate::canvas::Rect;
use crate::island::{Key, Now};
use crate::window::{Extra, Window};

#[derive(Default)]
pub struct Compose {
    manager: Option<ZwpTextInputManagerV3>,
    input: Option<ZwpTextInputV3>,
    /// The keyboard is on one of the island's windows.
    entered: bool,
    /// Where the caret is, as the input method was last told; none: nothing is typed.
    caret: Option<[i32; 4]>,
    /// What it wrote and what it is still composing, until it says that is all.
    wrote: String,
    composes: String,
}

impl Compose {
    pub fn new(globals: &GlobalList, qh: &QueueHandle<Window>) -> Self {
        Self {
            manager: globals.bind(qh, 1..=1, Extra).ok(),
            ..Self::default()
        }
    }

    pub fn seat(&mut self, seat: &WlSeat, qh: &QueueHandle<Window>) {
        if self.input.is_none()
            && let Some(manager) = &self.manager
        {
            self.input = Some(manager.get_text_input(seat, qh, Extra));
        }
    }

    /// The caret of the field typed in is there now; none: nothing is typed in.
    pub fn follow(&mut self, caret: Option<Rect>) {
        let Some(input) = self.input.as_ref().filter(|_| self.entered) else {
            return;
        };
        let caret = caret.map(|at| [at.x, at.y, at.w.max(1.0), at.h].map(|v| v.round() as i32));
        if caret == self.caret {
            return;
        }
        match caret {
            Some([x, y, w, h]) => {
                if self.caret.is_none() {
                    input.enable();
                    input.set_content_type(ContentHint::None, ContentPurpose::Normal);
                    input.set_text_change_cause(ChangeCause::Other);
                }
                input.set_cursor_rectangle(x, y, w, h);
            }
            None => input.disable(),
        }
        input.commit();
        self.caret = caret;
    }
}

impl Dispatch2<ZwpTextInputManagerV3, Window> for Extra {
    fn event(
        &self,
        _: &mut Window,
        _: &ZwpTextInputManagerV3,
        _: <ZwpTextInputManagerV3 as Proxy>::Event,
        _: &Connection,
        _: &QueueHandle<Window>,
    ) {
    }
}

impl Dispatch2<ZwpTextInputV3, Window> for Extra {
    fn event(
        &self,
        window: &mut Window,
        _: &ZwpTextInputV3,
        event: zwp_text_input_v3::Event,
        _: &Connection,
        _: &QueueHandle<Window>,
    ) {
        use zwp_text_input_v3::Event;
        match event {
            Event::Enter { surface } => {
                window.compose.entered = window.ours(&surface);
                window.compose.caret = None;
            }
            Event::Leave { .. } => {
                let compose = &mut window.compose;
                let input = compose.input.as_ref();
                if let Some(input) = input.filter(|_| compose.caret.is_some()) {
                    input.disable();
                    input.commit();
                }
                (compose.entered, compose.caret) = (false, None);
                window.island.composes(String::new());
            }
            Event::PreeditString { text, .. } => window.compose.composes = text.unwrap_or_default(),
            Event::CommitString { text } => window.compose.wrote = text.unwrap_or_default(),
            Event::Done { .. } => {
                let compose = &mut window.compose;
                let wrote = std::mem::take(&mut compose.wrote);
                let composes = std::mem::take(&mut compose.composes);
                if !wrote.is_empty() {
                    window.island.key(Key::Typed(wrote), &Now::read());
                }
                window.island.composes(composes);
            }
            _ => return,
        }
        window.changed();
    }
}

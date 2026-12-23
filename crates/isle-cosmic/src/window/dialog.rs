// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 zickrian

//! The Settings window: a window like any other, its frame COSMIC's, what is in it `prefs`'.

use std::collections::HashMap;

use smithay_client_toolkit::shell::xdg::window::{
    Window as Toplevel, WindowConfigure, WindowDecorations, WindowHandler,
};
use wayland_protocols::wp::fractional_scale::v1::client::wp_fractional_scale_v1::WpFractionalScaleV1;

use super::*;
use crate::clipboard::Put;
use crate::model::Catalog;
use crate::prefs::{Ask, Job, LEAST, Prefs, SIZE};
use crate::settings::Notices;

/// What COSMIC knows the window's app by: its desktop file.
const APP: &str = "io.github.zickrian.isle.Settings";

pub(super) struct Dialog {
    toplevel: Toplevel,
    prefs: Prefs,
    size: (u32, u32),
    scale: f32,
    viewport: Option<WpViewport>,
    fraction: Option<WpFractionalScaleV1>,
    buffers: Vec<(Buffer, (i32, i32))>,
    /// COSMIC said how large it is.
    ready: bool,
    stale: bool,
    /// A frame is on its way to the display.
    waits: bool,
    typed_into: bool,
}

impl Drop for Dialog {
    fn drop(&mut self) {
        if let Some(fraction) = &self.fraction {
            fraction.destroy();
        }
        if let Some(viewport) = &self.viewport {
            viewport.destroy();
        }
    }
}

impl Dialog {
    pub fn is(&self, surface: &wl_surface::WlSurface) -> bool {
        self.toplevel.wl_surface() == surface
    }

    pub fn has(&self, fraction: &WpFractionalScaleV1) -> bool {
        self.fraction.as_ref() == Some(fraction)
    }

    pub fn whole_scales(&self) -> bool {
        self.fraction.is_none()
    }

    pub fn rescale(&mut self, scale: f32) {
        if self.scale != scale {
            self.scale = scale;
            (self.stale, self.waits) = (true, false);
        }
    }

    pub fn shown(&mut self) {
        self.waits = false;
    }

    /// The keyboard came, or went.
    pub fn focus(&mut self, on: bool) {
        self.typed_into = on;
        if on {
            // Something may have changed the settings meanwhile.
            self.prefs.read();
        }
        self.stale = true;
    }

    /// What each AI's plan allows, and whether there can be glass.
    pub fn knows(&mut self, models: &HashMap<String, Catalog>, blurs: bool) {
        if self.prefs.models != *models || self.prefs.blurs != blurs {
            self.prefs.blurs = blurs;
            self.prefs.models.clone_from(models);
            self.stale = true;
        }
    }

    pub fn typed_into(&self) -> bool {
        self.typed_into
    }

    /// Whether the pointer is in it.
    pub fn pointed(&self) -> bool {
        self.prefs.pointed()
    }

    pub fn over(&self) -> Over {
        if self.prefs.over() {
            Over::Button
        } else {
            Over::Nothing
        }
    }
}

impl Window {
    /// Opens Settings, or brings it to the front.
    pub(super) fn open_dialog(&mut self) {
        if self.dialog.is_some() {
            if let Some(seat) = self.seats.seats().next() {
                self.windows.raise(&[APP.into()], &seat);
            }
            return;
        }
        let (Some(shell), Some(path)) = (&self.xdg, Settings::path()) else {
            warn!("no Settings window: this desktop has no windows");
            return;
        };
        let surface = self.compositor.create_surface(&self.qh);
        let viewport =
            (self.viewporter.as_ref()).map(|porter| porter.get_viewport(&surface, &self.qh, Extra));
        let fraction = (self.scales.as_ref())
            .filter(|_| viewport.is_some())
            .map(|scales| scales.get_fractional_scale(&surface, &self.qh, Extra));
        let toplevel = shell.create_window(surface, WindowDecorations::RequestServer, &self.qh);
        toplevel.set_title("Isle Settings");
        toplevel.set_app_id(APP);
        toplevel.set_min_size(Some(LEAST));
        toplevel.commit();
        self.dialog = Some(Dialog {
            toplevel,
            prefs: Prefs::new(path),
            size: SIZE,
            scale: 1.0,
            viewport,
            fraction,
            buffers: Vec::new(),
            ready: false,
            stale: true,
            waits: false,
            typed_into: false,
        });
    }

    pub(super) fn dialog_pointer(&mut self, event: &PointerEvent) {
        let Some(dialog) = &mut self.dialog else {
            return;
        };
        let at = (event.position.0 as f32, event.position.1 as f32);
        let mut ask = None;
        match &event.kind {
            PointerEventKind::Leave { .. } => {
                dialog.prefs.point(None);
                if let Some(pointer) = &mut self.pointer {
                    pointer.over = None;
                }
            }
            PointerEventKind::Enter { serial } => {
                dialog.prefs.point(Some(at));
                if let Some(pointer) = &mut self.pointer {
                    pointer.entered = *serial;
                    // Not what it is over: its shape is to be set.
                    pointer.over = Some(Over::Words);
                }
            }
            PointerEventKind::Motion { .. } => dialog.prefs.point(Some(at)),
            PointerEventKind::Press { button: LEFT, .. } => {
                dialog.prefs.point(Some(at));
                ask = dialog.prefs.press();
            }
            PointerEventKind::Press { .. } | PointerEventKind::Release { .. } => {}
            PointerEventKind::Axis { vertical, .. } => {
                let clicks = vertical.value120 as f32 / 120.0 + vertical.discrete as f32;
                dialog.prefs.scroll(if clicks == 0.0 {
                    vertical.absolute as f32
                } else {
                    clicks * 2.0 * WHEEL
                });
            }
        }
        dialog.stale = true;
        self.asked(ask);
    }

    pub(super) fn dialog_key(&mut self, key: &Key) {
        if let Some(dialog) = &mut self.dialog {
            let ask = dialog.prefs.key(key);
            dialog.stale = true;
            self.asked(ask);
        }
    }

    fn asked(&mut self, ask: Option<Ask>) {
        match ask {
            None => {}
            // The island shows it at once.
            Some(Ask::Changed) => {
                self.reread();
                self.changed();
            }
            Some(Ask::Notices(isle)) => {
                if let Err(err) = Notices::choose(isle) {
                    warn!("COSMIC's notifications could not be set: {err}");
                }
            }
            Some(Ask::Call(interface, method, body)) => self.bus.call(interface, method, body),
            Some(Ask::Close) => self.dialog = None,
            Some(Ask::Do(Job::Report)) => {
                let said = self.said.clone();
                // It asks the service, git and the AIs' own programs.
                std::thread::spawn(move || said.send(Said::Report(crate::setup::report())).ok());
            }
            Some(Ask::Do(Job::Shortcuts)) => files::run(&["cosmic-settings", "keyboard"]),
            Some(Ask::Do(Job::Site)) => files::open("https://github.com/zickrian/isle"),
            Some(Ask::Do(_)) => {}
        }
    }

    /// The report is ready to paste.
    pub(super) fn reported(&mut self, report: String) {
        self.clipboard.put(Put::Text(report), &self.qh);
    }

    pub(super) fn draw_dialog(&mut self) {
        let Some(dialog) = &mut self.dialog else {
            return;
        };
        if !dialog.ready || dialog.waits || !dialog.stale {
            return;
        }
        dialog.stale = false;
        let Some(picture) = dialog.prefs.draw(dialog.size, dialog.scale) else {
            return;
        };
        let size = (picture.width() as i32, picture.height() as i32);
        dialog.buffers.retain(|(_, of)| *of == size);
        let free = (dialog.buffers.iter()).position(|(b, _)| self.pool.canvas(b).is_some());
        let index = match free {
            Some(index) => index,
            None => {
                let format = wl_shm::Format::Xrgb8888;
                match (self.pool).create_buffer(size.0, size.1, size.0 * 4, format) {
                    Ok((buffer, _)) => dialog.buffers.push((buffer, size)),
                    Err(err) => return warn!("no memory for Settings: {err}"),
                }
                dialog.buffers.len() - 1
            }
        };
        let buffer = &dialog.buffers[index].0;
        if let Some(pixels) = self.pool.canvas(buffer) {
            let from = picture.data().as_chunks::<4>().0;
            for (to, px) in pixels.as_chunks_mut::<4>().0.iter_mut().zip(from) {
                *to = [px[2], px[1], px[0], 255];
            }
        }
        let wl = dialog.toplevel.wl_surface();
        if let Err(err) = buffer.attach_to(wl) {
            return warn!("Settings could not be shown: {err}");
        }
        wl.damage_buffer(0, 0, size.0, size.1);
        match &dialog.viewport {
            Some(viewport) => viewport.set_destination(dialog.size.0 as i32, dialog.size.1 as i32),
            None => wl.set_buffer_scale(dialog.scale as i32),
        }
        wl.frame(&self.qh, FrameCallbackData(wl.clone()));
        dialog.waits = true;
        dialog.toplevel.commit();
    }
}

impl WindowHandler for Window {
    fn request_close(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &Toplevel) {
        self.dialog = None;
    }

    fn configure(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &Toplevel,
        configure: WindowConfigure,
        _: u32,
    ) {
        if let Some(dialog) = &mut self.dialog {
            let (wide, tall) = configure.new_size;
            dialog.size = (
                wide.map_or(dialog.size.0, |v| v.get()).max(1),
                tall.map_or(dialog.size.1, |v| v.get()).max(1),
            );
            (dialog.ready, dialog.stale, dialog.waits) = (true, true, false);
        }
    }
}

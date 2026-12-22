// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 zickrian

//! Files dragged onto the island, and off its shelf into any app.

use smithay_client_toolkit::data_device_manager::data_device::{DataDevice, DataDeviceHandler};
use smithay_client_toolkit::data_device_manager::data_offer::{DataOfferHandler, DragOffer};
use smithay_client_toolkit::data_device_manager::data_source::{DataSourceHandler, DragSource};
use smithay_client_toolkit::data_device_manager::{DataDeviceManagerState, WritePipe};
use smithay_client_toolkit::reexports::client::globals::GlobalList;
use smithay_client_toolkit::reexports::client::protocol::wl_data_device::WlDataDevice;
use smithay_client_toolkit::reexports::client::protocol::wl_data_device_manager::DndAction;
use smithay_client_toolkit::reexports::client::protocol::wl_data_source::WlDataSource;
use smithay_client_toolkit::reexports::client::protocol::wl_seat::WlSeat;
use smithay_client_toolkit::reexports::client::protocol::wl_surface::WlSurface;
use smithay_client_toolkit::reexports::client::{Connection, QueueHandle};
use smithay_client_toolkit::shm::slot::Buffer;

use crate::bus::Said;
use crate::clipboard::{Put, URIS, give, read_all, uris};
use crate::window::Window;

/// A list of files longer than this is none.
const LIST_BYTES: usize = 512 * 1024;

#[derive(Default)]
pub struct Drags {
    manager: Option<DataDeviceManagerState>,
    device: Option<DataDevice>,
    out: Option<Out>,
}

/// The files on their way out of the island.
struct Out {
    /// Dropped, the drag ends.
    _source: DragSource,
    icon: Option<(WlSurface, Buffer)>,
    uris: Vec<String>,
}

impl Drop for Out {
    fn drop(&mut self) {
        if let Some((surface, _)) = &self.icon {
            surface.destroy();
        }
    }
}

impl Drags {
    pub fn new(globals: &GlobalList, qh: &QueueHandle<Window>) -> Self {
        Self {
            manager: DataDeviceManagerState::bind(globals, qh).ok(),
            ..Self::default()
        }
    }

    pub fn seat(&mut self, seat: &WlSeat, qh: &QueueHandle<Window>) {
        if self.device.is_none() {
            let manager = self.manager.as_ref();
            self.device = manager.map(|manager| manager.get_data_device(qh, seat));
        }
    }

    /// Drags `uris` out of `from`, where the pointer was pressed at `serial`; whether that could be.
    pub fn start(
        &mut self,
        uris: Vec<String>,
        from: &WlSurface,
        icon: Option<(WlSurface, Buffer)>,
        serial: u32,
        qh: &QueueHandle<Window>,
    ) -> bool {
        let (Some(manager), Some(device)) = (&self.manager, &self.device) else {
            return false;
        };
        let source = manager.create_drag_and_drop_source(qh, [URIS], DndAction::Copy);
        source.start_drag(
            device,
            from,
            icon.as_ref().map(|(surface, _)| surface),
            serial,
        );
        if let Some((surface, buffer)) = &icon
            && buffer.attach_to(surface).is_ok()
        {
            // Drawn at twice its size.
            surface.set_buffer_scale(2);
            surface.damage_buffer(0, 0, i32::MAX, i32::MAX);
            surface.commit();
        }
        self.out = Some(Out {
            _source: source,
            icon,
            uris,
        });
        true
    }

    fn offer(&self) -> Option<DragOffer> {
        self.device.as_ref()?.data().drag_offer()
    }
}

impl DataDeviceHandler for Window {
    fn enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlDataDevice,
        _: f64,
        _: f64,
        surface: &WlSurface,
    ) {
        let Some(offer) = self.drags.offer() else {
            return;
        };
        let files = offer.with_mime_types(|kinds| kinds.iter().any(|kind| kind == URIS));
        let takes = files && self.takes_drag(surface) && self.dragged_over(true);
        offer.accept_mime_type(offer.serial, takes.then(|| URIS.to_owned()));
        let action = if takes {
            DndAction::Copy
        } else {
            DndAction::empty()
        };
        offer.set_actions(action, action);
    }

    fn leave(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataDevice) {
        self.dragged_over(false);
    }

    fn motion(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataDevice, _: f64, _: f64) {}

    fn selection(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataDevice) {}

    fn drop_performed(&mut self, conn: &Connection, _: &QueueHandle<Self>, _: &WlDataDevice) {
        let Some(offer) = self.drags.offer() else {
            return;
        };
        let (said, conn) = (self.said(), conn.clone());
        let pipe = offer.receive(URIS.into());
        std::thread::spawn(move || {
            conn.flush().ok();
            let list = pipe.ok().and_then(|pipe| read_all(pipe.into(), LIST_BYTES));
            let files = uris(&String::from_utf8_lossy(&list.unwrap_or_default()), URIS);
            offer.finish();
            offer.destroy();
            conn.flush().ok();
            said.send(Said::Dropped(files)).ok();
        });
    }
}

impl DataOfferHandler for Window {
    fn source_actions(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &mut DragOffer,
        _: DndAction,
    ) {
    }

    fn selected_action(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &mut DragOffer,
        _: DndAction,
    ) {
    }
}

impl DataSourceHandler for Window {
    fn accept_mime(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlDataSource,
        _: Option<String>,
    ) {
    }

    fn send_request(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlDataSource,
        kind: String,
        to: WritePipe,
    ) {
        if let Some(out) = &self.drags.out {
            give(Put::Files(out.uris.clone()), kind, to.into());
        }
    }

    fn cancelled(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataSource) {
        self.drags.out = None;
        self.drag_over();
    }

    fn dnd_dropped(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataSource) {}

    fn dnd_finished(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataSource) {
        self.drags.out = None;
        self.drag_over();
    }

    fn action(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataSource, _: DndAction) {}
}

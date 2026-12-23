// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 zickrian

//! The island's window on COSMIC: a layer over the panel (wlr-layer-shell), as large as the open island and see-through
//! round it. Only the island itself takes the pointer; everything beside it goes to what is behind.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use anyhow::Context;
use log::warn;
use smithay_client_toolkit::compositor::{
    CompositorHandler, CompositorState, FrameCallbackData, Region,
};
use smithay_client_toolkit::dispatch2::Dispatch2;
use smithay_client_toolkit::output::{OutputHandler, OutputState};
use smithay_client_toolkit::reexports::calloop::channel::{Event, Sender, channel};
use smithay_client_toolkit::reexports::calloop::timer::{TimeoutAction, Timer};
use smithay_client_toolkit::reexports::calloop::{EventLoop, LoopHandle};
use smithay_client_toolkit::reexports::calloop_wayland_source::WaylandSource;
use smithay_client_toolkit::reexports::client::globals::registry_queue_init;
use smithay_client_toolkit::reexports::client::protocol::{
    wl_keyboard, wl_output, wl_pointer, wl_seat, wl_shm, wl_surface,
};
use smithay_client_toolkit::reexports::client::{Connection, Proxy, QueueHandle, WEnum};
use smithay_client_toolkit::registry::{ProvidesRegistryState, RegistryState};
use smithay_client_toolkit::seat::keyboard::{
    KeyEvent, KeyboardHandler, Keysym, Modifiers, RawModifiers,
};
use smithay_client_toolkit::seat::pointer::cursor_shape::CursorShapeManager;
use smithay_client_toolkit::seat::pointer::{PointerEvent, PointerEventKind, PointerHandler};
use smithay_client_toolkit::seat::{Capability, SeatHandler, SeatState};
use smithay_client_toolkit::shell::WaylandSurface;
use smithay_client_toolkit::shell::wlr_layer::{
    Anchor, KeyboardInteractivity, Layer, LayerShell, LayerShellHandler, LayerSurface,
    LayerSurfaceConfigure, SurfaceKind,
};
use smithay_client_toolkit::shell::xdg::XdgShell;
use smithay_client_toolkit::shm::slot::{Buffer, SlotPool};
use smithay_client_toolkit::shm::{Shm, ShmHandler};
use smithay_client_toolkit::{delegate_dispatch2, delegate_registry, registry_handlers};
use wayland_protocols::ext::background_effect::v1::client::ext_background_effect_manager_v1::{
    self, ExtBackgroundEffectManagerV1,
};
use wayland_protocols::ext::background_effect::v1::client::ext_background_effect_surface_v1::ExtBackgroundEffectSurfaceV1;
use wayland_protocols::ext::data_control::v1::client::ext_data_control_manager_v1::ExtDataControlManagerV1;
use wayland_protocols::ext::foreign_toplevel_list::v1::client::ext_foreign_toplevel_handle_v1::ExtForeignToplevelHandleV1;
use wayland_protocols::ext::idle_notify::v1::client::ext_idle_notification_v1::{
    self, ExtIdleNotificationV1,
};
use wayland_protocols::ext::idle_notify::v1::client::ext_idle_notifier_v1::ExtIdleNotifierV1;
use wayland_protocols::ext::image_capture_source::v1::client::ext_foreign_toplevel_image_capture_source_manager_v1::ExtForeignToplevelImageCaptureSourceManagerV1;
use wayland_protocols::ext::image_capture_source::v1::client::ext_image_capture_source_v1::ExtImageCaptureSourceV1;
use wayland_protocols::ext::image_copy_capture::v1::client::ext_image_copy_capture_manager_v1::ExtImageCopyCaptureManagerV1;
use wayland_protocols::wp::cursor_shape::v1::client::wp_cursor_shape_device_v1::{
    Shape as Cursor, WpCursorShapeDeviceV1,
};
use wayland_protocols::wp::fractional_scale::v1::client::wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1;
use wayland_protocols::wp::fractional_scale::v1::client::wp_fractional_scale_v1::{
    self, WpFractionalScaleV1,
};
use wayland_protocols::wp::viewporter::client::wp_viewport::WpViewport;
use wayland_protocols::wp::viewporter::client::wp_viewporter::WpViewporter;
use wayland_protocols_misc::zwp_virtual_keyboard_v1::client::zwp_virtual_keyboard_manager_v1::ZwpVirtualKeyboardManagerV1;
use wayland_protocols_misc::zwp_virtual_keyboard_v1::client::zwp_virtual_keyboard_v1::ZwpVirtualKeyboardV1;
use wayland_protocols_wlr::layer_shell::v1::client::zwlr_layer_shell_v1::Layer as WlrLayer;

use crate::bus::{self, Bus, Said};
use crate::canvas::Rect;
use crate::capture::Capture;
use crate::clipboard::{Clipboard, is_terminal};
use crate::compose::Compose;
use crate::drag::Drags;
use crate::files;
use crate::island::{Button, Face, HEIGHT, Island, Key, Keyboard, Now, Over, View, WIDTH, Want};
use crate::mics;
use crate::monitor::Reader;
use crate::overlap::zcosmic_overlap_notification_v1::{self, ZcosmicOverlapNotificationV1};
use crate::overlap::zcosmic_overlap_notify_v1::ZcosmicOverlapNotifyV1;
use crate::protocols::toplevel_info::zcosmic_toplevel_info_v1::ZcosmicToplevelInfoV1;
use crate::protocols::toplevel_management::zcosmic_toplevel_manager_v1::ZcosmicToplevelManagerV1;
use crate::settings::{CosmicClock, Places, Settings};
use crate::windows::Windows;
use dialog::Dialog;

mod dialog;

/// Time for the window in front to get the keyboard back before pasting.
const PASTE_AFTER: Duration = Duration::from_millis(150);
/// Without a key or the pointer for this long, nobody is there: the bars rest and reminders wait.
const IDLE_MS: u32 = 60_000;
/// And this long, no app is in use any more.
const AWAY_MS: u32 = 300_000;
/// A click of the wheel scrolls a list this far (px).
const WHEEL: f32 = 40.0;
/// The mouse's buttons (linux/input-event-codes.h).
const LEFT: u32 = 0x110;
const RIGHT: u32 = 0x111;
const MIDDLE: u32 = 0x112;

/// Shows the island until the session ends.
pub fn run() -> anyhow::Result<()> {
    let wayland = Connection::connect_to_env().context("no Wayland display")?;
    let (globals, queue) = registry_queue_init(&wayland)?;
    let qh = queue.handle();
    let mut events: EventLoop<Window> = EventLoop::try_new()?;
    WaylandSource::new(wayland, queue)
        .insert(events.handle())
        .map_err(|err| anyhow::anyhow!("{err}"))?;

    let compositor = CompositorState::bind(&globals, &qh)?;
    let layers = LayerShell::bind(&globals, &qh)
        .context("this desktop has no layer shell; Isle's window is for COSMIC")?;
    let shm = Shm::bind(&globals, &qh)?;
    let pool = SlotPool::new((WIDTH * HEIGHT) as usize * 4, &shm)?;
    let extra = globals.bind(&qh, 1..=1, Extra).ok();
    let blurs = globals.bind(&qh, 1..=1, Extra).ok();
    let viewporter: Option<WpViewporter> = globals.bind(&qh, 1..=1, Extra).ok();
    let idle = globals.bind(&qh, 1..=1, Extra).ok();
    let overlaps = globals.bind(&qh, 1..=1, Extra).ok();
    let windows = Windows::new(&globals, &qh);
    let capture = Capture::new(&globals, &qh);
    let cursors = CursorShapeManager::bind(&globals, &qh).ok();

    let (said, heard) = channel();
    let bus = bus::start(said.clone())?;
    let compose = Compose::new(&globals, &qh);
    let clipboard = Clipboard::new(&globals, &qh, said.clone());
    let drags = Drags::new(&globals, &qh);
    mics::start(said.clone());
    events
        .handle()
        .insert_source(heard, |event, (), window: &mut Window| {
            if let Event::Msg(said) = event {
                match said {
                    Said::Toggle(page) => {
                        window.reread();
                        window.toggle(page);
                    }
                    Said::Settings => window.open_dialog(),
                    Said::Report(report) => window.reported(report),
                    said => window.island.hear(said, &Now::read()),
                }
                window.changed();
            }
        })
        .map_err(|err| anyhow::anyhow!("{err}"))?;

    let settings = Settings::path()
        .map(|path| Settings::load(&path))
        .unwrap_or_default();
    let mut window = Window {
        registry: RegistryState::new(&globals),
        seats: SeatState::new(&globals, &qh),
        outputs: OutputState::new(&globals, &qh),
        events: events.handle(),
        compositor,
        layers,
        shm,
        pool,
        scales: extra,
        blurs,
        viewporter,
        idle_notifier: idle,
        idle: None,
        away: None,
        windows,
        capture,
        clipboard,
        compose,
        typed_into: false,
        xdg: XdgShell::bind(&globals, &qh).ok(),
        dialog: None,
        reader: Arc::default(),
        drags,
        said,
        overlaps,
        cursors,
        qh,
        bus,
        places: settings.places(),
        unsettled: false,
        island: Island::new(settings.clone(), CosmicClock::load(), &Now::read()),
        settings,
        surfaces: Vec::new(),
        home: 0,
        probe: None,
        keyboard: None,
        pointer: None,
        pointer_seat: None,
        pressed_at: 0,
        modifiers: Modifiers::default(),
        next: None,
    };
    window.settle();
    loop {
        let wait = window
            .next
            .map(|at| at.saturating_duration_since(Instant::now()));
        events.dispatch(wait, &mut window)?;
        window.turn();
    }
}

/// A frame the display hasn't taken after this long is one it won't: the island is out of sight.
const UNSEEN_AFTER: Duration = Duration::from_millis(400);

/// COSMIC tells which display is in use within this long, or the island opens where it is.
const PROBE_FOR: Duration = Duration::from_millis(250);

/// A window this near the panel (px) reaches it, COSMIC's gap between them included; without a panel, one that comes
/// under the island does. One this far from the middle is beside it.
const REACHES: i32 = 12;
const TALL: i32 = 30;
const BESIDE: i32 = 60;
/// How deep the screen's edge brings a hidden island back (px): the panel's height, or this without one.
const EDGE: i32 = 2;

/// The island on one display: its surface and what goes with it.
struct Surface {
    /// None: COSMIC chose the display.
    output: Option<wl_output::WlOutput>,
    face: Face,
    /// The panels seen where the island is, by COSMIC's names for them.
    panels: HashSet<String>,
    /// Where the panels at the top end, and which windows are where, both in the window.
    ends: HashMap<String, i32>,
    windows: Vec<(ExtForeignToplevelHandleV1, [i32; 4])>,
    /// A panel came after the island, so over it: the island is to be put back on top.
    raise: bool,
    /// The one this takes the place of, there until this is drawn: the island never blinks.
    before: Option<Box<Surface>>,
    /// Something changed since it was last drawn.
    stale: bool,
    /// When it next changes by itself.
    next: Option<Instant>,
    layer: LayerSurface,
    viewport: Option<WpViewport>,
    fraction: Option<WpFractionalScaleV1>,
    blur: Option<ExtBackgroundEffectSurfaceV1>,
    /// Where what is behind is blurred.
    blurred: Vec<[i32; 4]>,
    overlap: Option<ZcosmicOverlapNotificationV1>,
    /// COSMIC said how large it is: it can be drawn.
    ready: bool,
    scale: f32,
    buffers: Vec<Drawn>,
    /// What of the window was last shown (device px).
    shown: [u32; 4],
    input: Option<[i32; 4]>,
    keyboard: Keyboard,
    /// A frame is on its way to the display; the next waits for it. None comes while the island is out of sight.
    waits: bool,
    /// Since when it waits.
    since: Instant,
}

impl Surface {
    /// Whether a window reaches up to the closed island: maximized, tiled, or moved up there.
    fn under(&self) -> bool {
        let panel = self.ends.values().max().copied().unwrap_or(0);
        let least = (panel + REACHES).max(TALL);
        let middle = WIDTH as i32 / 2;
        self.windows
            .iter()
            .any(|(_, [x, y, w, _])| *y <= least && *x < middle + BESIDE && x + w > middle - BESIDE)
    }

    /// Over a fullscreen app, or below it again.
    fn lift(&mut self, over: bool) {
        self.face.over = over;
        let layer = if over { Layer::Overlay } else { Layer::Top };
        self.layer.set_layer(layer);
        self.layer.commit();
        self.waits = false;
        self.stale = true;
    }

    /// When it is given up as out of sight, if it waits.
    fn unseen(&self) -> Option<Instant> {
        self.waits.then(|| self.since + UNSEEN_AFTER)
    }
}

/// A dot nobody sees, put where COSMIC puts what names no display: on the one in use. The island opens there.
struct Probe {
    layer: LayerSurface,
    buffer: Option<Buffer>,
    page: String,
    until: Instant,
}

/// A buffer, and what of it isn't see-through.
struct Drawn {
    buffer: Buffer,
    part: [u32; 4],
    size: (i32, i32),
}

pub struct Window {
    registry: RegistryState,
    seats: SeatState,
    outputs: OutputState,
    events: LoopHandle<'static, Window>,
    /// The keyboard is the island's.
    typed_into: bool,
    xdg: Option<XdgShell>,
    /// Isle's settings, while they are open.
    dialog: Option<Dialog>,
    /// Reads the computer's use, off this thread.
    reader: Arc<Mutex<Reader>>,
    compositor: CompositorState,
    layers: LayerShell,
    shm: Shm,
    pool: SlotPool,
    scales: Option<WpFractionalScaleManagerV1>,
    blurs: Option<ExtBackgroundEffectManagerV1>,
    viewporter: Option<WpViewporter>,
    idle_notifier: Option<ExtIdleNotifierV1>,
    idle: Option<ExtIdleNotificationV1>,
    /// Tells once nobody has been there for minutes.
    away: Option<ExtIdleNotificationV1>,
    pub windows: Windows,
    pub capture: Capture,
    pub clipboard: Clipboard,
    pub compose: Compose,
    pub drags: Drags,
    said: Sender<Said>,
    overlaps: Option<ZcosmicOverlapNotifyV1>,
    cursors: Option<CursorShapeManager>,
    qh: QueueHandle<Window>,
    bus: Bus,
    settings: Settings,
    pub island: Island,
    places: Places,
    /// A display went: whether the island is still where it is to be is looked at next.
    unsettled: bool,
    /// One on each display the island is on.
    surfaces: Vec<Surface>,
    /// Which of them is the island itself: the one that opens. The others are its copies.
    home: usize,
    probe: Option<Probe>,
    keyboard: Option<wl_keyboard::WlKeyboard>,
    pointer: Option<Pointer>,
    pointer_seat: Option<wl_seat::WlSeat>,
    /// The last press's serial: a drag starts from it.
    pressed_at: u32,
    modifiers: Modifiers,
    /// When something is due, or the island next changes by itself.
    next: Option<Instant>,
}

struct Pointer {
    pointer: wl_pointer::WlPointer,
    shape: Option<WpCursorShapeDeviceV1>,
    entered: u32,
    over: Option<Over>,
}

impl Window {
    /// The island on `output`, or on the display in use.
    fn surface(&self, output: Option<wl_output::WlOutput>, face: Face) -> Surface {
        let surface = self.compositor.create_surface(&self.qh);
        let viewport = self
            .viewporter
            .as_ref()
            .map(|porter| porter.get_viewport(&surface, &self.qh, Extra));
        // Without a viewport the surface can't be drawn at a scale between two whole ones.
        let fraction = self
            .scales
            .as_ref()
            .filter(|_| viewport.is_some())
            .map(|scales| scales.get_fractional_scale(&surface, &self.qh, Extra));
        let blur = (self.blurs.as_ref())
            .map(|blurs| blurs.get_background_effect(&surface, &self.qh, Extra));
        // Below a fullscreen app, over the panel.
        let layer = self.layers.create_layer_surface(
            &self.qh,
            surface,
            Layer::Top,
            Some("isle"),
            output.as_ref(),
        );
        layer.set_anchor(Anchor::TOP);
        // At the screen's very top, whatever room the panel keeps for itself.
        layer.set_exclusive_zone(-1);
        layer.set_size(WIDTH as u32, HEIGHT as u32);
        layer.set_keyboard_interactivity(KeyboardInteractivity::None);
        // Nothing to press until it is drawn.
        if let Ok(region) = Region::new(&self.compositor) {
            layer.set_input_region(Some(region.wl_region()));
        }
        layer.commit();
        Surface {
            output,
            face,
            panels: HashSet::new(),
            ends: HashMap::new(),
            windows: Vec::new(),
            raise: false,
            before: None,
            stale: true,
            next: None,
            layer,
            viewport,
            fraction,
            blur,
            blurred: Vec::new(),
            overlap: None,
            ready: false,
            scale: 1.0,
            buffers: Vec::new(),
            shown: [0; 4],
            input: None,
            keyboard: Keyboard::None,
            waits: false,
            since: Instant::now(),
        }
    }

    /// Has the island on the displays it is to be on, no more and no fewer.
    fn settle(&mut self) {
        let outputs: Vec<_> = self.outputs.outputs().collect();
        let named = |name: &str| {
            outputs.iter().find(|output| {
                let info = self.outputs.info(output);
                info.and_then(|info| info.name).as_deref() == Some(name)
            })
        };
        let wanted: Vec<Option<wl_output::WlOutput>> = match &self.places {
            _ if outputs.is_empty() => Vec::new(),
            Places::All => outputs.iter().cloned().map(Some).collect(),
            // One unplugged: better elsewhere than nowhere.
            Places::Name(name) => vec![named(name).cloned()],
            Places::Active => vec![None],
        };
        for index in (0..self.surfaces.len()).rev() {
            if !wanted.contains(&self.surfaces[index].output) {
                self.remove(index);
            }
        }
        for output in wanted {
            if self.surfaces.iter().all(|s| s.output != output) {
                let face = Face::new(&self.settings, &Now::read());
                let surface = self.surface(output, face);
                self.surfaces.push(surface);
            }
        }
    }

    fn remove(&mut self, index: usize) {
        self.surfaces.remove(index);
        if index == self.home {
            self.leave();
            self.home = 0;
        } else if index < self.home {
            self.home -= 1;
        }
    }

    /// The island closes where it is.
    fn leave(&mut self) {
        let now = Now::read();
        self.island.point(None, &now);
        self.island.close(&now);
        self.changed();
    }

    /// Puts a surface in the place of the one at `index`: of two on one layer the later is on top, and one that names no
    /// display goes to the one in use.
    fn renew(&mut self, index: usize) {
        let old = &mut self.surfaces[index];
        let (output, face) = (old.output.take(), Face::new(&self.settings, &Now::read()));
        let face = std::mem::replace(&mut old.face, face);
        // COSMIC tells the new one of every panel there is: those the old one knew are under it now, and no reason to
        // put yet another on top.
        let panels = std::mem::take(&mut old.panels);
        let new = self.surface(output, face);
        let mut old = std::mem::replace(&mut self.surfaces[index], new);
        let new = &mut self.surfaces[index];
        new.panels = panels;
        new.before = if old.buffers.is_empty() {
            old.before.take()
        } else {
            Some(Box::new(old))
        };
    }

    /// The copy at `index` becomes the island, which closes where it was; not while it is written in, unless
    /// `pressed`. Whether the island is there now.
    fn come(&mut self, index: usize, pressed: bool) -> bool {
        if index != self.home {
            if self.island.kept() && !pressed {
                return false;
            }
            self.leave();
            self.home = index;
        }
        true
    }

    /// From the keyboard: closes, or opens on the display in use.
    fn toggle(&mut self, page: String) {
        let opens = self.island.view() != View::Open;
        if opens && self.outputs.outputs().nth(1).is_some() {
            if self.surfaces.len() > 1 {
                return self.probe(page);
            }
            if self.surfaces.first().is_some_and(|s| s.output.is_none()) {
                self.renew(0);
            }
        }
        self.island.hear(Said::Toggle(page), &Now::read());
    }

    fn probe(&mut self, page: String) {
        let surface = self.compositor.create_surface(&self.qh);
        let layer = self.layers.create_layer_surface(
            &self.qh,
            surface,
            Layer::Background,
            Some("isle-probe"),
            None,
        );
        layer.set_anchor(Anchor::TOP);
        layer.set_exclusive_zone(-1);
        layer.set_size(1, 1);
        if let Ok(region) = Region::new(&self.compositor) {
            layer.set_input_region(Some(region.wl_region()));
        }
        layer.commit();
        self.probe = Some(Probe {
            layer,
            buffer: None,
            page,
            until: Instant::now() + PROBE_FOR,
        });
    }

    /// The probe is on `output`, or nobody said where: the island opens.
    fn probed(&mut self, output: Option<&wl_output::WlOutput>) {
        let Some(probe) = self.probe.take() else {
            return;
        };
        let there = output.and_then(|output| {
            self.surfaces
                .iter()
                .position(|s| s.output.as_ref() == Some(output))
        });
        if let Some(index) = there {
            self.come(index, true);
        }
        self.island.hear(Said::Toggle(probe.page), &Now::read());
        self.changed();
    }

    /// Settings are read again as the island is reached for: a change shows without watching any file.
    fn reread(&mut self) {
        self.settings = Settings::path()
            .map(|path| Settings::load(&path))
            .unwrap_or_default();
        self.island
            .set(self.settings.clone(), CosmicClock::load(), &Now::read());
        let places = self.settings.places();
        if places != self.places {
            self.places = places;
            self.settle();
        }
    }

    pub fn changed(&mut self) {
        for surface in &mut self.surfaces {
            surface.stale = true;
        }
    }

    /// Does what is due and draws what changed.
    fn turn(&mut self) {
        let now = Now::read();
        if std::mem::take(&mut self.unsettled) {
            self.settle();
        }
        if self.probe.as_ref().is_some_and(|p| p.until <= now.steady) {
            self.probed(None);
        }
        if self.island.due(&now).is_some_and(|at| at <= now.steady) {
            self.changed();
        }
        self.island.tick(&now);
        // Under a panel that came later; but not taken from under someone's hands.
        if self.island.view() == View::Closed {
            for index in 0..self.surfaces.len() {
                if self.surfaces[index].raise {
                    self.renew(index);
                }
            }
        }
        // Nobody sees what no display takes.
        let unseen = |s: &Surface| s.unseen().is_some_and(|at| at <= now.steady);
        // Over a fullscreen app it can still come, for what there is to say.
        let comes = self.settings.alerts_over_fullscreen && self.windows.fullscreen();
        let says = self.island.view();
        for (index, surface) in self.surfaces.iter_mut().enumerate() {
            let shows = says == View::Alert || (says != View::Closed && index == self.home);
            if comes && shows && !surface.face.over && unseen(surface) {
                surface.lift(true);
            } else if surface.face.over && !shows && surface.face.away(now.steady) {
                surface.lift(false);
            }
        }
        let gone = |s: &Surface| unseen(s) && (s.face.over || !comes);
        let covered = !self.surfaces.is_empty() && self.surfaces.iter().all(gone);
        if self.island.cover(covered, &now) {
            self.changed();
        }
        let mut next = self.island.due(&now);
        let probe = self.probe.as_ref().map(|probe| probe.until);
        for index in 0..self.surfaces.len() {
            let surface = &mut self.surfaces[index];
            if !surface.ready || surface.waits {
                let out = surface.unseen().filter(|at| *at > now.steady);
                next = next.into_iter().chain(out).min();
                continue;
            }
            if surface.stale || surface.next.is_some_and(|at| at <= now.steady) {
                self.draw(index, &now);
            }
            next = next.into_iter().chain(self.surfaces[index].next).min();
        }
        (self.capture).follow(self.island.watches(), &self.windows, &self.qh);
        self.capture.turn(now.steady, &self.shm, &self.qh);
        let picture = self.capture.due();
        self.next = next.into_iter().chain(probe).chain(picture).min();
        if let Some(dialog) = &mut self.dialog {
            dialog.knows(&self.island.model.models, self.island.blurs);
        }
        self.draw_dialog();
        self.compose.follow(self.island.caret());
        self.keyboard_mode();
        self.point();
        for call in self.island.calls() {
            self.bus.call(call.interface, call.method, call.body);
        }
        for want in self.island.wants() {
            self.want(want);
        }
        if self.island.chimes() {
            chime();
        }
    }

    fn draw(&mut self, index: usize, now: &Now) {
        let itself = index == self.home;
        let surface = &mut self.surfaces[index];
        let scale = surface.scale;
        surface.face.under = surface.under();
        let (bounds, next) = self.island.draw(&mut surface.face, itself, scale, now);
        // With `frame`, the display's next one draws it on.
        surface.stale = next.frame;
        surface.next = next.at;
        let size = (
            (WIDTH * scale).round() as i32,
            (HEIGHT * scale).round() as i32,
        );
        let part = device(bounds, scale, size);
        surface.buffers.retain(|drawn| drawn.size == size);
        let free = surface
            .buffers
            .iter()
            .position(|drawn| self.pool.canvas(&drawn.buffer).is_some());
        let index = match free {
            Some(index) => index,
            None => {
                let format = wl_shm::Format::Argb8888;
                match self.pool.create_buffer(size.0, size.1, size.0 * 4, format) {
                    Ok((buffer, pixels)) => {
                        pixels.fill(0);
                        surface.buffers.push(Drawn {
                            buffer,
                            part: [0; 4],
                            size,
                        });
                        surface.buffers.len() - 1
                    }
                    Err(err) => {
                        warn!("no memory for the island's picture: {err}");
                        surface.next = Some(now.steady + Duration::from_secs(1));
                        return;
                    }
                }
            }
        };
        let drawn = &mut surface.buffers[index];
        if let Some(pixels) = self.pool.canvas(&drawn.buffer) {
            let part = union(drawn.part, part);
            surface
                .face
                .put(pixels, size.0 as usize * 4, part, self.island.smoke());
        }
        drawn.part = part;
        let wl = surface.layer.wl_surface();
        if let Err(err) = drawn.buffer.attach_to(wl) {
            warn!("the island could not be shown: {err}");
        }
        let [l, t, r, b] = union(surface.shown, part).map(|v| v as i32);
        wl.damage_buffer(l, t, r - l, b - t);
        surface.shown = part;
        match &surface.viewport {
            Some(viewport) => viewport.set_destination(WIDTH as i32, HEIGHT as i32),
            None => wl.set_buffer_scale(scale as i32),
        }
        let deep = match (surface.face.tucked(), surface.face.over) {
            (false, _) => bounds.bottom().ceil() as i32,
            // The app's own.
            (true, true) => 0,
            (true, false) => surface.ends.values().max().copied().unwrap_or(0).max(EDGE),
        };
        let input = [
            bounds.x.floor() as i32,
            // The very edge too, also over a pill's gap: a pointer thrown to the top reaches it.
            0,
            bounds.right().ceil() as i32,
            deep,
        ];
        if surface.input != Some(input)
            && let Ok(region) = Region::new(&self.compositor)
        {
            region.add(input[0], input[1], input[2] - input[0], input[3] - input[1]);
            surface.layer.set_input_region(Some(region.wl_region()));
            surface.input = Some(input);
        }
        let behind = if self.island.smoke().is_some() {
            surface.face.whole(scale)
        } else {
            Vec::new()
        };
        if surface.blurred != behind
            && let Some(blur) = &surface.blur
        {
            let region = Region::new(&self.compositor)
                .ok()
                .filter(|_| !behind.is_empty());
            if let Some(region) = &region {
                for [x, y, w, h] in &behind {
                    region.add(*x, *y, *w, *h);
                }
            }
            blur.set_blur_region(region.as_ref().map(|region| region.wl_region()));
            surface.blurred = behind;
        }
        wl.frame(&self.qh, FrameCallbackData(wl.clone()));
        surface.waits = true;
        surface.since = now.steady;
        surface.layer.commit();
        surface.before = None;
        // COSMIC answers for a window it shows, not for one still to come.
        if surface.overlap.is_none()
            && let SurfaceKind::Wlr(shell) = surface.layer.kind()
        {
            surface.overlap = self
                .overlaps
                .as_ref()
                .map(|overlaps| overlaps.notify_on_overlap(shell, &self.qh, Extra));
        }
    }

    fn keyboard_mode(&mut self) {
        for (index, surface) in self.surfaces.iter_mut().enumerate() {
            let wanted = if index == self.home {
                self.island.keyboard()
            } else {
                Keyboard::None
            };
            if !surface.ready || surface.keyboard == wanted {
                continue;
            }
            let gives_up = index == self.home && wanted == Keyboard::None;
            surface.keyboard = wanted;
            surface.layer.set_keyboard_interactivity(match wanted {
                Keyboard::None => KeyboardInteractivity::None,
                Keyboard::Click => KeyboardInteractivity::OnDemand,
                Keyboard::Now => KeyboardInteractivity::Exclusive,
            });
            surface.layer.commit();
            // COSMIC takes the keyboard from no layer by itself: the window behind would hear nothing until clicked.
            let seat = self.seats.seats().next();
            if let Some(seat) = seat.filter(|_| gives_up && self.typed_into) {
                self.windows.refocus(&seat);
            }
        }
    }

    fn want(&mut self, want: Want) {
        // Files may be on a slow disk: they are read elsewhere.
        let elsewhere = |work: Box<dyn FnOnce() -> Said + Send>| {
            let said = self.said.clone();
            std::thread::spawn(move || said.send(work()).ok());
        };
        match want {
            Want::Raise(apps) => {
                if let Some(seat) = self.seats.seats().next() {
                    self.windows.raise(&apps, &seat);
                }
            }
            Want::Put(put) => self.clipboard.put(put, &self.qh),
            Want::Paste => {
                let paste = Timer::from_duration(PASTE_AFTER);
                let done = self.events.insert_source(paste, |_, (), window| {
                    if let Some(app) = window.windows.front() {
                        window.clipboard.paste(is_terminal(app), &window.qh);
                    }
                    TimeoutAction::Drop
                });
                if let Err(err) = done {
                    warn!("nothing could be pasted: {err}");
                }
            }
            Want::Preview(uri) => elsewhere(Box::new(move || {
                let picture = files::preview(&uri);
                Said::Preview(uri, picture)
            })),
            Want::Save(uri) => elsewhere(Box::new(move || {
                Said::Saved(files::save(&uri).map_err(|err| err.to_string()))
            })),
            Want::Open(uri) => files::open(&uri),
            Want::Drag(uri) => self.drag_out(uri),
            Want::Settings => self.open_dialog(),
            Want::Show(id) => {
                if let Some(seat) = self.seats.seats().next() {
                    self.windows.show(id, &seat);
                }
            }
            Want::Sample(wanted, anew) => {
                let reader = self.reader.clone();
                std::thread::spawn({
                    let said = self.said.clone();
                    move || {
                        let mut reader = reader.lock().unwrap_or_else(PoisonError::into_inner);
                        said.send(Said::Sampled(reader.sample(wanted, anew))).ok();
                    }
                });
            }
            Want::Selected(id) => {
                let read = self.clipboard.selection(id);
                elsewhere(Box::new(move || Said::Selected(read())));
            }
            Want::Mute(on) => mics::mute(on),
            Want::Make(id, does) => {
                if let Some(seat) = self.seats.seats().next() {
                    self.windows.make(id, does, &seat);
                }
            }
            Want::Do(id, deed) => elsewhere(Box::new(move || Said::Did(id, deed.carry_out()))),
        }
    }

    /// `uri` is dragged out of the island, its picture under the pointer.
    fn drag_out(&mut self, uri: String) {
        let icon = self
            .island
            .preview(&uri)
            .and_then(|picture| self.drag_icon(&picture));
        let from = self
            .surfaces
            .get(self.home)
            .map(|s| s.layer.wl_surface().clone());
        let started = from.is_some_and(|from| {
            self.drags
                .start(vec![uri], &from, icon, self.pressed_at, &self.qh)
        });
        if !started {
            self.island.dragged(&Now::read());
        }
    }

    fn drag_icon(
        &mut self,
        picture: &tiny_skia::Pixmap,
    ) -> Option<(wl_surface::WlSurface, Buffer)> {
        let (w, h) = (picture.width() as i32, picture.height() as i32);
        let format = wl_shm::Format::Argb8888;
        let (buffer, pixels) = self.pool.create_buffer(w, h, w * 4, format).ok()?;
        for (to, from) in pixels
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip(picture.pixels())
        {
            *to = [from.blue(), from.green(), from.red(), from.alpha()];
        }
        Some((self.compositor.create_surface(&self.qh), buffer))
    }

    /// Files are dragged over the island or off it, or dropped on it.
    pub fn dragged_over(&mut self, over: bool) -> bool {
        if over {
            self.reread();
        }
        let takes = self.island.drag(over, &Now::read());
        self.changed();
        takes
    }

    pub fn drag_over(&mut self) {
        self.island.dragged(&Now::read());
        self.changed();
    }

    pub fn said(&self) -> Sender<Said> {
        self.said.clone()
    }

    /// Whether a drag over `surface` is over the island, which comes there.
    pub fn takes_drag(&mut self, surface: &wl_surface::WlSurface) -> bool {
        match self.which(surface) {
            Some(index) => self.come(index, true),
            None => false,
        }
    }

    /// A window closed: COSMIC doesn't say that it left the island.
    pub fn gone(&mut self, window: &ExtForeignToplevelHandleV1) {
        for surface in &mut self.surfaces {
            surface.windows.retain(|(other, _)| other != window);
            surface.stale |= surface.under() != surface.face.under;
        }
    }

    /// Another window may be in front now.
    pub fn fronted(&mut self) {
        self.island.front(self.windows.front(), &Now::read());
        self.listed();
    }

    /// A window came, went, or goes by another name.
    pub fn listed(&mut self) {
        self.island.windows(self.windows.list(), &Now::read());
    }

    /// The call's window looks like this now.
    pub fn pictured(&mut self, picture: Option<Arc<tiny_skia::Pixmap>>) {
        self.island.pictured(picture);
        self.changed();
    }

    /// The scale of the display the island is on.
    pub fn scale(&self) -> f32 {
        self.surfaces.get(self.home).map_or(1.0, |s| s.scale)
    }

    /// The pointer's shape, as what is under it asks.
    fn point(&mut self) {
        let over = match &self.dialog {
            Some(dialog) if dialog.pointed() => dialog.over(),
            _ => self.island.over(),
        };
        if let Some(pointer) = &mut self.pointer
            && let Some(shape) = &pointer.shape
            && pointer.over.is_some_and(|before| before != over)
        {
            pointer.over = Some(over);
            shape.set_shape(
                pointer.entered,
                match over {
                    Over::Nothing => Cursor::Default,
                    Over::Button => Cursor::Pointer,
                    Over::Words => Cursor::Text,
                },
            );
        }
    }

    fn which(&self, surface: &wl_surface::WlSurface) -> Option<usize> {
        self.surfaces
            .iter()
            .position(|s| s.layer.wl_surface() == surface)
    }

    /// Whether `surface` is the island itself, not a copy.
    pub fn ours(&self, surface: &wl_surface::WlSurface) -> bool {
        self.which(surface) == Some(self.home)
    }

    fn pressed(&mut self, event: KeyEvent) {
        if let Some(key) = key(&event, &self.modifiers) {
            if self.dialog.as_ref().is_some_and(Dialog::typed_into) {
                return self.dialog_key(&key);
            }
            self.island.key(key, &Now::read());
            self.changed();
        }
    }

    fn rescale(&mut self, which: impl Fn(&Surface) -> bool, scale: f32) {
        if let Some(surface) = self.surfaces.iter_mut().find(|s| which(s))
            && surface.scale != scale
        {
            surface.scale = scale;
            // The display's next frame would come at the old one.
            surface.waits = false;
            surface.stale = true;
        }
    }
}

/// `rect` in device pixels, its edges whole, inside a window `size` large.
fn device(rect: Rect, scale: f32, size: (i32, i32)) -> [u32; 4] {
    let within = |v: f32, most: i32| v.clamp(0.0, most as f32) as u32;
    [
        within((rect.x * scale).floor() - 1.0, size.0),
        within((rect.y * scale).floor() - 1.0, size.1),
        within((rect.right() * scale).ceil() + 1.0, size.0),
        within((rect.bottom() * scale).ceil() + 1.0, size.1),
    ]
}

fn union(a: [u32; 4], b: [u32; 4]) -> [u32; 4] {
    let empty = |r: [u32; 4]| r[2] <= r[0] || r[3] <= r[1];
    if empty(a) {
        return b;
    }
    if empty(b) {
        return a;
    }
    [
        a[0].min(b[0]),
        a[1].min(b[1]),
        a[2].max(b[2]),
        a[3].max(b[3]),
    ]
}

/// What `event` is to the island; none for one it leaves alone.
fn key(event: &KeyEvent, held: &Modifiers) -> Option<Key> {
    let (word, extend) = (held.ctrl, held.shift);
    Some(match event.keysym {
        Keysym::Escape => Key::Escape,
        Keysym::Return | Keysym::KP_Enter => Key::Enter,
        Keysym::Tab if held.ctrl => Key::Page(!held.shift),
        Keysym::ISO_Left_Tab => Key::Page(false),
        Keysym::Tab => Key::Page(true),
        Keysym::Page_Down if held.ctrl => Key::Page(true),
        Keysym::Page_Up if held.ctrl => Key::Page(false),
        Keysym::Left | Keysym::KP_Left => Key::Left { word, extend },
        Keysym::Right | Keysym::KP_Right => Key::Right { word, extend },
        Keysym::Up | Keysym::KP_Up => Key::Up,
        Keysym::Down | Keysym::KP_Down => Key::Down,
        Keysym::Home | Keysym::KP_Home => Key::Home { extend },
        Keysym::End | Keysym::KP_End => Key::End { extend },
        Keysym::BackSpace => Key::Backspace { word },
        Keysym::Delete | Keysym::KP_Delete => Key::Delete { word },
        Keysym::a | Keysym::A if held.ctrl => Key::All,
        sym if held.ctrl => {
            let digit = sym.key_char()?.to_digit(10)?.checked_sub(1)?;
            Key::Tab(digit as usize)
        }
        _ if held.alt || held.logo => return None,
        _ => {
            let text = event.utf8.as_ref()?;
            if text.is_empty() || text.chars().any(char::is_control) {
                return None;
            }
            Key::Typed(text.clone())
        }
    })
}

/// The desktop's own "complete" sound, played by PipeWire; without either, nothing.
fn chime() {
    const SOUND: &str = "/usr/share/sounds/freedesktop/stereo/complete.oga";
    std::thread::spawn(|| {
        let played = std::process::Command::new("pw-play")
            .args(["--media-role", "Notification", SOUND])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();
        if let Err(err) = played {
            log::debug!("no chime: {err}");
        }
    });
}

impl CompositorHandler for Window {
    fn scale_factor_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        surface: &wl_surface::WlSurface,
        factor: i32,
    ) {
        // Only where COSMIC gives no finer one.
        if let Some(dialog) = self.dialog.as_mut().filter(|d| d.is(surface)) {
            if dialog.whole_scales() {
                dialog.rescale(factor as f32);
            }
            return;
        }
        self.rescale(
            |s| s.layer.wl_surface() == surface && s.fraction.is_none(),
            factor as f32,
        );
    }

    fn transform_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: wl_output::Transform,
    ) {
    }

    fn frame(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        surface: &wl_surface::WlSurface,
        _: u32,
    ) {
        if let Some(index) = self.which(surface) {
            self.surfaces[index].waits = false;
        } else if let Some(dialog) = self.dialog.as_mut().filter(|d| d.is(surface)) {
            dialog.shown();
        }
    }

    fn surface_enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        surface: &wl_surface::WlSurface,
        output: &wl_output::WlOutput,
    ) {
        if (self.probe.as_ref()).is_some_and(|probe| probe.layer.wl_surface() == surface) {
            self.probed(Some(output));
        }
    }

    fn surface_leave(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: &wl_output::WlOutput,
    ) {
    }
}

impl OutputHandler for Window {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.outputs
    }

    fn new_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {
        self.settle();
    }

    fn update_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}

    fn output_destroyed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        output: wl_output::WlOutput,
    ) {
        if let Some(index) = (self.surfaces.iter()).position(|s| s.output.as_ref() == Some(&output))
        {
            self.remove(index);
        }
        self.unsettled = true;
    }
}

impl LayerShellHandler for Window {
    /// Its display went. One that named none moves to another, now or once there is one.
    fn closed(&mut self, _: &Connection, _: &QueueHandle<Self>, layer: &LayerSurface) {
        let Some(index) = self.which(layer.wl_surface()) else {
            return;
        };
        self.unsettled |= self.surfaces[index].output.is_none();
        self.remove(index);
    }

    fn configure(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        layer: &LayerSurface,
        _: LayerSurfaceConfigure,
        _: u32,
    ) {
        if let Some(index) = self.which(layer.wl_surface()) {
            self.surfaces[index].ready = true;
            self.surfaces[index].stale = true;
        } else if let Some(probe) = self.probe.as_mut().filter(|probe| probe.layer == *layer)
            && probe.buffer.is_none()
            && let Ok((buffer, pixels)) = self.pool.create_buffer(1, 1, 4, wl_shm::Format::Argb8888)
        {
            pixels.fill(0);
            let surface = layer.wl_surface();
            if buffer.attach_to(surface).is_ok() {
                surface.damage_buffer(0, 0, 1, 1);
                layer.commit();
                probe.buffer = Some(buffer);
            }
        }
    }
}

impl SeatHandler for Window {
    fn seat_state(&mut self) -> &mut SeatState {
        &mut self.seats
    }

    fn new_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}

    fn new_capability(
        &mut self,
        _: &Connection,
        qh: &QueueHandle<Self>,
        seat: wl_seat::WlSeat,
        capability: Capability,
    ) {
        match capability {
            Capability::Keyboard if self.keyboard.is_none() => {
                let repeat = Box::new(|window: &mut Window, _: &wl_keyboard::WlKeyboard, event| {
                    window.pressed(event);
                });
                let events = self.events.clone();
                match self
                    .seats
                    .get_keyboard_with_repeat(qh, &seat, None, events, repeat)
                {
                    Ok(keyboard) => self.keyboard = Some(keyboard),
                    Err(err) => warn!("no keyboard for the island: {err}"),
                }
            }
            Capability::Pointer if self.pointer.is_none() => {
                match self.seats.get_pointer(qh, &seat) {
                    Ok(pointer) => {
                        let shape = self
                            .cursors
                            .as_ref()
                            .map(|cursors| cursors.get_shape_device(&pointer, qh));
                        self.pointer = Some(Pointer {
                            pointer,
                            shape,
                            entered: 0,
                            over: None,
                        });
                        self.pointer_seat = Some(seat.clone());
                    }
                    Err(err) => warn!("no pointer for the island: {err}"),
                }
            }
            _ => {}
        }
        self.clipboard.seat(&seat, qh);
        self.compose.seat(&seat, qh);
        self.drags.seat(&seat, qh);
        if self.idle.is_none() {
            self.idle = self
                .idle_notifier
                .as_ref()
                .map(|notifier| notifier.get_idle_notification(IDLE_MS, &seat, qh, Extra));
            self.away = self
                .idle_notifier
                .as_ref()
                .map(|notifier| notifier.get_idle_notification(AWAY_MS, &seat, qh, Extra));
        }
    }

    fn remove_capability(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: wl_seat::WlSeat,
        capability: Capability,
    ) {
        match capability {
            Capability::Keyboard => {
                if let Some(keyboard) = self.keyboard.take() {
                    keyboard.release();
                }
            }
            Capability::Pointer => {
                if let Some(Pointer { pointer, shape, .. }) = self.pointer.take() {
                    if let Some(shape) = shape {
                        shape.destroy();
                    }
                    pointer.release();
                }
                self.island.point(None, &Now::read());
            }
            _ => {}
        }
    }

    fn remove_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}
}

impl KeyboardHandler for Window {
    fn enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        surface: &wl_surface::WlSurface,
        _: u32,
        _: &[u32],
        _: &[Keysym],
    ) {
        if self.ours(surface) {
            self.typed_into = true;
            self.island.focus(true, &Now::read());
            self.changed();
        } else if let Some(dialog) = self.dialog.as_mut().filter(|d| d.is(surface)) {
            dialog.focus(true);
        }
    }

    fn leave(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        surface: &wl_surface::WlSurface,
        _: u32,
    ) {
        if self.ours(surface) {
            self.typed_into = false;
            self.island.focus(false, &Now::read());
            self.changed();
        } else if let Some(dialog) = self.dialog.as_mut().filter(|d| d.is(surface)) {
            dialog.focus(false);
        }
    }

    fn press_key(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: u32,
        event: KeyEvent,
    ) {
        self.pressed(event);
    }

    fn repeat_key(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: u32,
        event: KeyEvent,
    ) {
        self.pressed(event);
    }

    fn release_key(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: u32,
        _: KeyEvent,
    ) {
    }

    fn update_modifiers(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: u32,
        modifiers: Modifiers,
        _: RawModifiers,
        _: u32,
    ) {
        self.modifiers = modifiers;
    }
}

impl PointerHandler for Window {
    fn pointer_frame(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_pointer::WlPointer,
        events: &[PointerEvent],
    ) {
        for event in events {
            if self.dialog.as_ref().is_some_and(|d| d.is(&event.surface)) {
                self.dialog_pointer(event);
                continue;
            }
            let Some(index) = self.which(&event.surface) else {
                continue;
            };
            let goes = matches!(event.kind, PointerEventKind::Leave { .. });
            let pressed = matches!(event.kind, PointerEventKind::Press { .. });
            if let (PointerEventKind::Enter { serial }, Some(pointer)) =
                (&event.kind, &mut self.pointer)
            {
                pointer.entered = *serial;
            }
            if index != self.home && (goes || !self.come(index, pressed)) {
                continue;
            }
            let at = (event.position.0 as f32, event.position.1 as f32);
            match &event.kind {
                PointerEventKind::Enter { .. } => {
                    if let Some(pointer) = &mut self.pointer {
                        // Not what it is over: its shape is to be set.
                        pointer.over = Some(Over::Words);
                    }
                    self.reread();
                    self.island.point(Some(at), &Now::read());
                }
                PointerEventKind::Leave { .. } => {
                    if let Some(pointer) = &mut self.pointer {
                        pointer.over = None;
                    }
                    self.island.point(None, &Now::read());
                }
                PointerEventKind::Motion { .. } => self.island.point(Some(at), &Now::read()),
                PointerEventKind::Press { button, serial, .. } => {
                    self.pressed_at = *serial;
                    let button = match *button {
                        LEFT => Button::Left,
                        MIDDLE => Button::Middle,
                        RIGHT => Button::Right,
                        _ => continue,
                    };
                    // A press may be the first heard of the pointer here.
                    self.island.point(Some(at), &Now::read());
                    self.island.press(button, &Now::read());
                }
                PointerEventKind::Release { button: LEFT, .. } => {
                    self.island.release(&Now::read());
                }
                PointerEventKind::Release { .. } => {}
                PointerEventKind::Axis { vertical, .. } => {
                    let clicks = vertical.value120 as f32 / 120.0 + vertical.discrete as f32;
                    let by = if clicks == 0.0 {
                        vertical.absolute as f32
                    } else {
                        clicks * WHEEL
                    };
                    self.island.scroll(by, clicks != 0.0, &Now::read());
                }
            }
            self.changed();
        }
    }
}

impl ShmHandler for Window {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm
    }
}

/// The objects smithay-client-toolkit has no handler for.
pub struct Extra;

/// Those that say nothing.
macro_rules! silent {
    ($($object:ty),* $(,)?) => {
        $(impl Dispatch2<$object, Window> for Extra {
            fn event(
                &self,
                _: &mut Window,
                _: &$object,
                _: <$object as Proxy>::Event,
                _: &Connection,
                _: &QueueHandle<Window>,
            ) {
            }
        })*
    };
}

silent!(
    ExtForeignToplevelImageCaptureSourceManagerV1,
    ExtImageCaptureSourceV1,
    ExtImageCopyCaptureManagerV1,
    WpFractionalScaleManagerV1,
    WpViewporter,
    WpViewport,
    ExtBackgroundEffectSurfaceV1,
    ExtIdleNotifierV1,
    ExtDataControlManagerV1,
    ZwpVirtualKeyboardManagerV1,
    ZwpVirtualKeyboardV1,
    ZcosmicToplevelInfoV1,
    ZcosmicToplevelManagerV1,
    ZcosmicOverlapNotifyV1,
);

impl Dispatch2<ExtBackgroundEffectManagerV1, Window> for Extra {
    fn event(
        &self,
        window: &mut Window,
        _: &ExtBackgroundEffectManagerV1,
        event: ext_background_effect_manager_v1::Event,
        _: &Connection,
        _: &QueueHandle<Window>,
    ) {
        use ext_background_effect_manager_v1::{Capability, Event};
        if let Event::Capabilities { flags } = event {
            let blur = flags.into_result().unwrap_or(Capability::empty());
            window.island.blurs = blur.contains(Capability::Blur);
            window.changed();
        }
    }
}

impl Dispatch2<WpFractionalScaleV1, Window> for Extra {
    fn event(
        &self,
        window: &mut Window,
        object: &WpFractionalScaleV1,
        event: wp_fractional_scale_v1::Event,
        _: &Connection,
        _: &QueueHandle<Window>,
    ) {
        if let wp_fractional_scale_v1::Event::PreferredScale { scale } = event {
            // In 120ths.
            if let Some(dialog) = window.dialog.as_mut().filter(|d| d.has(object)) {
                return dialog.rescale(scale as f32 / 120.0);
            }
            window.rescale(
                |s| s.fraction.as_ref() == Some(object),
                scale as f32 / 120.0,
            );
        }
    }
}

impl Dispatch2<ExtIdleNotificationV1, Window> for Extra {
    fn event(
        &self,
        window: &mut Window,
        object: &ExtIdleNotificationV1,
        event: ext_idle_notification_v1::Event,
        _: &Connection,
        _: &QueueHandle<Window>,
    ) {
        let idle = matches!(event, ext_idle_notification_v1::Event::Idled);
        if window.away.as_ref() == Some(object) {
            return window.island.away(idle, &Now::read());
        }
        window.island.rest(idle, &Now::read());
        window.changed();
    }
}

impl Dispatch2<ZcosmicOverlapNotificationV1, Window> for Extra {
    fn event(
        &self,
        window: &mut Window,
        object: &ZcosmicOverlapNotificationV1,
        event: zcosmic_overlap_notification_v1::Event,
        _: &Connection,
        _: &QueueHandle<Window>,
    ) {
        use zcosmic_overlap_notification_v1::Event;
        let Some(surface) =
            (window.surfaces.iter_mut()).find(|s| s.overlap.as_ref() == Some(object))
        else {
            return;
        };
        match event {
            Event::LayerEnter {
                identifier,
                namespace,
                exclusive,
                layer: WEnum::Value(WlrLayer::Top),
                y,
                width,
                height,
                ..
            } if exclusive != 0 || namespace == "Panel" => {
                // One at a side is taller than wide.
                if y < height && width > height {
                    surface.ends.insert(identifier.clone(), y + height);
                }
                surface.raise |= surface.panels.insert(identifier);
            }
            Event::LayerLeave { identifier } => {
                surface.panels.remove(&identifier);
                surface.ends.remove(&identifier);
            }
            Event::ToplevelEnter {
                toplevel,
                x,
                y,
                width,
                height,
            } => {
                surface.windows.retain(|(other, _)| *other != toplevel);
                surface.windows.push((toplevel, [x, y, width, height]));
            }
            Event::ToplevelLeave { toplevel } => {
                surface.windows.retain(|(other, _)| *other != toplevel);
            }
            _ => return,
        }
        surface.stale |= surface.under() != surface.face.under;
    }
}

impl Drop for Surface {
    fn drop(&mut self) {
        if let Some(overlap) = &self.overlap {
            overlap.destroy();
        }
        if let Some(blur) = &self.blur {
            blur.destroy();
        }
        if let Some(fraction) = &self.fraction {
            fraction.destroy();
        }
        if let Some(viewport) = &self.viewport {
            viewport.destroy();
        }
    }
}

delegate_registry!(Window);
delegate_dispatch2!(Window);

impl ProvidesRegistryState for Window {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry
    }

    registry_handlers![OutputState, SeatState];
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pressed(keysym: Keysym, utf8: Option<&str>, held: Modifiers) -> Option<Key> {
        let event = KeyEvent {
            time: 0,
            raw_code: 0,
            keysym,
            utf8: utf8.map(Into::into),
        };
        key(&event, &held)
    }

    #[test]
    fn keys_are_typed_or_move() {
        let none = Modifiers::default();
        let ctrl = Modifiers { ctrl: true, ..none };
        let logo = Modifiers { logo: true, ..none };
        assert_eq!(
            pressed(Keysym::e, Some("e"), none),
            Some(Key::Typed("e".into()))
        );
        assert_eq!(pressed(Keysym::e, Some("e"), logo), None);
        assert_eq!(pressed(Keysym::e, Some("\u{5}"), ctrl), None);
        assert_eq!(pressed(Keysym::_2, Some("2"), ctrl), Some(Key::Tab(1)));
        assert_eq!(pressed(Keysym::_0, Some("0"), ctrl), None);
        assert_eq!(pressed(Keysym::Shift_L, None, none), None);
        assert_eq!(
            pressed(Keysym::BackSpace, Some("\u{8}"), ctrl),
            Some(Key::Backspace { word: true })
        );
    }

    #[test]
    fn what_is_drawn_stays_in_the_window() {
        let part = device(Rect::new(-3.0, 0.0, 900.0, 30.2), 1.5, (1200, 564));
        assert_eq!(part, [0, 0, 1200, 47]);
        assert_eq!(union([0; 4], part), part);
        assert_eq!(union([5, 5, 10, 60], [7, 0, 20, 9]), [5, 0, 20, 60]);
    }
}

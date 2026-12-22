// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 zickrian

//! The island's window on COSMIC: a layer over the panel (wlr-layer-shell), as large as the open island and see-through
//! round it. Only the island itself takes the pointer; everything beside it goes to what is behind.

use std::collections::HashSet;
use std::time::{Duration, Instant};

use anyhow::Context;
use log::warn;
use smithay_client_toolkit::compositor::{
    CompositorHandler, CompositorState, FrameCallbackData, Region,
};
use smithay_client_toolkit::dispatch2::Dispatch2;
use smithay_client_toolkit::output::{OutputHandler, OutputState};
use smithay_client_toolkit::reexports::calloop::channel::{Event, channel};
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
use smithay_client_toolkit::shm::slot::{Buffer, SlotPool};
use smithay_client_toolkit::shm::{Shm, ShmHandler};
use smithay_client_toolkit::{delegate_dispatch2, delegate_registry, registry_handlers};
use wayland_protocols::ext::idle_notify::v1::client::ext_idle_notification_v1::{
    self, ExtIdleNotificationV1,
};
use wayland_protocols::ext::idle_notify::v1::client::ext_idle_notifier_v1::ExtIdleNotifierV1;
use wayland_protocols::wp::cursor_shape::v1::client::wp_cursor_shape_device_v1::{
    Shape as Cursor, WpCursorShapeDeviceV1,
};
use wayland_protocols::wp::fractional_scale::v1::client::wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1;
use wayland_protocols::wp::fractional_scale::v1::client::wp_fractional_scale_v1::{
    self, WpFractionalScaleV1,
};
use wayland_protocols::wp::viewporter::client::wp_viewport::WpViewport;
use wayland_protocols::wp::viewporter::client::wp_viewporter::WpViewporter;
use wayland_protocols_wlr::layer_shell::v1::client::zwlr_layer_shell_v1::Layer as WlrLayer;

use crate::bus::{self, Bus, Said};
use crate::canvas::Rect;
use crate::island::{Button, HEIGHT, Island, Key, Keyboard, Now, Over, View, WIDTH};
use crate::overlap::zcosmic_overlap_notification_v1::{self, ZcosmicOverlapNotificationV1};
use crate::overlap::zcosmic_overlap_notify_v1::ZcosmicOverlapNotifyV1;
use crate::settings::{CosmicClock, Settings};

/// Without a key or the pointer for this long, nobody is there: the bars rest and reminders wait.
const IDLE_MS: u32 = 60_000;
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
    let viewporter: Option<WpViewporter> = globals.bind(&qh, 1..=1, Extra).ok();
    let idle = globals.bind(&qh, 1..=1, Extra).ok();
    let overlaps = globals.bind(&qh, 1..=1, Extra).ok();
    let cursors = CursorShapeManager::bind(&globals, &qh).ok();

    let (said, heard) = channel();
    let bus = bus::start(said)?;
    events
        .handle()
        .insert_source(heard, |event, (), window: &mut Window| {
            if let Event::Msg(said) = event {
                if matches!(said, Said::Toggle(_)) {
                    window.reread();
                }
                window.island.hear(said, &Now::read());
                window.changed();
            }
        })
        .map_err(|err| anyhow::anyhow!("{err}"))?;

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
        viewporter,
        idle_notifier: idle,
        idle: None,
        overlaps,
        panels: HashSet::new(),
        raise: false,
        cursors,
        qh,
        bus,
        island: Island::new(
            Settings::path()
                .map(|path| Settings::load(&path))
                .unwrap_or_default(),
            CosmicClock::load(),
            &Now::read(),
        ),
        surface: None,
        keyboard: None,
        pointer: None,
        pointer_seat: None,
        modifiers: Modifiers::default(),
        stale: true,
        next: None,
    };
    window.open_surface();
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

/// The island's surface and what goes with it.
struct Surface {
    layer: LayerSurface,
    viewport: Option<WpViewport>,
    fraction: Option<WpFractionalScaleV1>,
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

/// A buffer, and what of it isn't see-through.
struct Drawn {
    buffer: Buffer,
    part: [u32; 4],
    size: (i32, i32),
}

struct Window {
    registry: RegistryState,
    seats: SeatState,
    outputs: OutputState,
    events: LoopHandle<'static, Window>,
    compositor: CompositorState,
    layers: LayerShell,
    shm: Shm,
    pool: SlotPool,
    scales: Option<WpFractionalScaleManagerV1>,
    viewporter: Option<WpViewporter>,
    idle_notifier: Option<ExtIdleNotifierV1>,
    idle: Option<ExtIdleNotificationV1>,
    overlaps: Option<ZcosmicOverlapNotifyV1>,
    /// The panels seen where the island is, by COSMIC's names for them.
    panels: HashSet<String>,
    /// A panel came after the island, so over it: the island is to be put back on top.
    raise: bool,
    cursors: Option<CursorShapeManager>,
    qh: QueueHandle<Window>,
    bus: Bus,
    island: Island,
    surface: Option<Surface>,
    keyboard: Option<wl_keyboard::WlKeyboard>,
    pointer: Option<Pointer>,
    pointer_seat: Option<wl_seat::WlSeat>,
    modifiers: Modifiers,
    /// Something changed since the island was last drawn.
    stale: bool,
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
    /// COSMIC puts it on the display in use.
    fn open_surface(&mut self) {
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
        // Below a fullscreen app, over the panel.
        let layer =
            self.layers
                .create_layer_surface(&self.qh, surface, Layer::Top, Some("isle"), None);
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
        self.surface = Some(Surface {
            layer,
            viewport,
            fraction,
            overlap: None,
            ready: false,
            scale: 1.0,
            buffers: Vec::new(),
            shown: [0; 4],
            input: None,
            keyboard: Keyboard::None,
            waits: false,
            since: Instant::now(),
        });
    }

    /// Settings are read again as the island is reached for: a change shows without watching any file.
    fn reread(&mut self) {
        let settings = Settings::path().map(|path| Settings::load(&path));
        self.island
            .set(settings.unwrap_or_default(), CosmicClock::load());
    }

    fn changed(&mut self) {
        self.stale = true;
    }

    /// Does what is due and draws what changed.
    fn turn(&mut self) {
        let now = Now::read();
        self.island.tick(&now);
        // Of two windows on one layer the later is on top: a new one goes over the panel. Not under someone's hands.
        if self.raise && self.island.view() == View::Closed {
            self.raise = false;
            self.surface = None;
            self.open_surface();
        }
        let waits = self.surface.as_ref().is_none_or(|s| !s.ready || s.waits);
        // Nobody sees what no display takes.
        let out = self
            .surface
            .as_ref()
            .filter(|s| s.waits)
            .map(|s| s.since + UNSEEN_AFTER);
        self.island
            .cover(out.is_some_and(|at| at <= now.steady), &now);
        let due = self.next.is_none_or(|at| at <= now.steady);
        self.stale |= due;
        if waits {
            let out = out.filter(|at| *at > now.steady);
            self.next = self.island.due(&now).into_iter().chain(out).min();
        } else if self.stale {
            self.next = self.draw(&now);
        }
        self.keyboard_mode();
        self.point();
        for call in self.island.calls() {
            self.bus.call(call.interface, call.method, call.body);
        }
        if self.island.chimes() {
            chime();
        }
    }

    fn draw(&mut self, now: &Now) -> Option<Instant> {
        let surface = self.surface.as_mut()?;
        let scale = surface.scale;
        let (bounds, next) = self.island.draw(scale, now);
        self.stale = false;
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
                        return Some(now.steady + Duration::from_secs(1));
                    }
                }
            }
        };
        let drawn = &mut surface.buffers[index];
        if let Some(pixels) = self.pool.canvas(&drawn.buffer) {
            self.island
                .put(pixels, size.0 as usize * 4, union(drawn.part, part));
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
        let input = [
            bounds.x.floor() as i32,
            // The very edge too, also over a pill's gap: a pointer thrown to the top reaches it.
            0,
            bounds.right().ceil() as i32,
            bounds.bottom().ceil() as i32,
        ];
        if surface.input != Some(input)
            && let Ok(region) = Region::new(&self.compositor)
        {
            region.add(input[0], input[1], input[2] - input[0], input[3] - input[1]);
            surface.layer.set_input_region(Some(region.wl_region()));
            surface.input = Some(input);
        }
        wl.frame(&self.qh, FrameCallbackData(wl.clone()));
        surface.waits = true;
        surface.since = now.steady;
        surface.layer.commit();
        // COSMIC answers for a window it shows, not for one still to come.
        if surface.overlap.is_none()
            && let SurfaceKind::Wlr(shell) = surface.layer.kind()
        {
            surface.overlap = self
                .overlaps
                .as_ref()
                .map(|overlaps| overlaps.notify_on_overlap(shell, &self.qh, Extra));
        }
        if next.frame {
            // The display's next frame draws it on.
            self.stale = true;
            return self.island.due(now);
        }
        next.at
    }

    fn keyboard_mode(&mut self) {
        let wanted = self.island.keyboard();
        let Some(surface) = self.surface.as_mut().filter(|s| s.ready) else {
            return;
        };
        if surface.keyboard == wanted {
            return;
        }
        surface.keyboard = wanted;
        surface.layer.set_keyboard_interactivity(match wanted {
            Keyboard::None => KeyboardInteractivity::None,
            Keyboard::Click => KeyboardInteractivity::OnDemand,
            Keyboard::Now => KeyboardInteractivity::Exclusive,
        });
        surface.layer.commit();
    }

    /// The pointer's shape, as what is under it asks.
    fn point(&mut self) {
        let over = self.island.over();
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

    fn ours(&self, surface: &wl_surface::WlSurface) -> bool {
        self.surface
            .as_ref()
            .is_some_and(|s| s.layer.wl_surface() == surface)
    }

    fn pressed(&mut self, event: KeyEvent) {
        if let Some(key) = key(&event, &self.modifiers) {
            self.island.key(key, &Now::read());
            self.changed();
        }
    }

    fn rescale(&mut self, scale: f32) {
        if let Some(surface) = &mut self.surface
            && surface.scale != scale
        {
            surface.scale = scale;
            // The display's next frame would come at the old one.
            surface.waits = false;
            self.stale = true;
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
        if self.ours(surface) && self.surface.as_ref().is_some_and(|s| s.fraction.is_none()) {
            self.rescale(factor as f32);
        }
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
        if let Some(ours) = self
            .surface
            .as_mut()
            .filter(|s| s.layer.wl_surface() == surface)
        {
            ours.waits = false;
        }
    }

    fn surface_enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: &wl_output::WlOutput,
    ) {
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
        if self.surface.is_none() {
            self.open_surface();
        }
    }

    fn update_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}

    fn output_destroyed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
}

impl LayerShellHandler for Window {
    /// Its display went: it moves to another, now or once there is one.
    fn closed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &LayerSurface) {
        self.surface = None;
        self.island.point(None, &Now::read());
        self.island.close(&Now::read());
        if self.outputs.outputs().next().is_some() {
            self.open_surface();
        }
    }

    fn configure(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &LayerSurface,
        _: LayerSurfaceConfigure,
        _: u32,
    ) {
        if let Some(surface) = &mut self.surface {
            surface.ready = true;
        }
        self.changed();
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
        if self.idle.is_none() {
            self.idle = self
                .idle_notifier
                .as_ref()
                .map(|notifier| notifier.get_idle_notification(IDLE_MS, &seat, qh, Extra));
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
            self.island.focus(true, &Now::read());
            self.changed();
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
            self.island.focus(false, &Now::read());
            self.changed();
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
            if !self.ours(&event.surface) {
                continue;
            }
            let at = (event.position.0 as f32, event.position.1 as f32);
            match &event.kind {
                PointerEventKind::Enter { serial } => {
                    if let Some(pointer) = &mut self.pointer {
                        pointer.entered = *serial;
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
                PointerEventKind::Press { button, .. } => {
                    let button = match *button {
                        LEFT => Button::Left,
                        MIDDLE => Button::Middle,
                        RIGHT => Button::Right,
                        _ => continue,
                    };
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
struct Extra;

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
    WpFractionalScaleManagerV1,
    WpViewporter,
    WpViewport,
    ExtIdleNotifierV1,
    ZcosmicOverlapNotifyV1,
);

impl Dispatch2<WpFractionalScaleV1, Window> for Extra {
    fn event(
        &self,
        window: &mut Window,
        _: &WpFractionalScaleV1,
        event: wp_fractional_scale_v1::Event,
        _: &Connection,
        _: &QueueHandle<Window>,
    ) {
        if let wp_fractional_scale_v1::Event::PreferredScale { scale } = event {
            // In 120ths.
            window.rescale(scale as f32 / 120.0);
        }
    }
}

impl Dispatch2<ExtIdleNotificationV1, Window> for Extra {
    fn event(
        &self,
        window: &mut Window,
        _: &ExtIdleNotificationV1,
        event: ext_idle_notification_v1::Event,
        _: &Connection,
        _: &QueueHandle<Window>,
    ) {
        let idle = matches!(event, ext_idle_notification_v1::Event::Idled);
        window.island.rest(idle, &Now::read());
        window.changed();
    }
}

impl Dispatch2<ZcosmicOverlapNotificationV1, Window> for Extra {
    fn event(
        &self,
        window: &mut Window,
        _: &ZcosmicOverlapNotificationV1,
        event: zcosmic_overlap_notification_v1::Event,
        _: &Connection,
        _: &QueueHandle<Window>,
    ) {
        use zcosmic_overlap_notification_v1::Event;
        match event {
            Event::LayerEnter {
                identifier,
                namespace,
                exclusive,
                layer: WEnum::Value(WlrLayer::Top),
                ..
            } if exclusive != 0 || namespace == "Panel" => {
                window.raise |= window.panels.insert(identifier);
            }
            Event::LayerLeave { identifier } => {
                window.panels.remove(&identifier);
            }
            _ => {}
        }
    }
}

impl Drop for Surface {
    fn drop(&mut self) {
        if let Some(overlap) = &self.overlap {
            overlap.destroy();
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

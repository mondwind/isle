// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 zickrian

//! A window's picture, live and small, for the Call page: asked of COSMIC only while the page is open, and neither
//! kept nor sent anywhere.

use std::sync::Arc;
use std::time::{Duration, Instant};

use isle_core::call::{PREVIEW_HEIGHT, cover, preview_width};
use log::debug;
use smithay_client_toolkit::dispatch2::Dispatch2;
use smithay_client_toolkit::reexports::client::globals::GlobalList;
use smithay_client_toolkit::reexports::client::protocol::wl_shm::Format;
use smithay_client_toolkit::reexports::client::{Connection, QueueHandle, WEnum};
use smithay_client_toolkit::shm::Shm;
use smithay_client_toolkit::shm::slot::{Buffer, SlotPool};
use tiny_skia::{Pixmap, PremultipliedColorU8};
use wayland_protocols::ext::image_capture_source::v1::client::ext_foreign_toplevel_image_capture_source_manager_v1::ExtForeignToplevelImageCaptureSourceManagerV1 as Sources;
use wayland_protocols::ext::image_capture_source::v1::client::ext_image_capture_source_v1::ExtImageCaptureSourceV1;
use wayland_protocols::ext::image_copy_capture::v1::client::ext_image_copy_capture_frame_v1::{
    self, ExtImageCopyCaptureFrameV1, FailureReason,
};
use wayland_protocols::ext::image_copy_capture::v1::client::ext_image_copy_capture_manager_v1::{
    ExtImageCopyCaptureManagerV1, Options,
};
use wayland_protocols::ext::image_copy_capture::v1::client::ext_image_copy_capture_session_v1::{
    self, ExtImageCopyCaptureSessionV1,
};

use crate::window::{Extra, Window};
use crate::windows::Windows;

/// Ten pictures a second.
const EVERY: Duration = Duration::from_millis(100);
/// Four bytes a pixel: blue first, or red first.
const XRGB: [Format; 2] = [Format::Xrgb8888, Format::Argb8888];
const XBGR: [Format; 2] = [Format::Xbgr8888, Format::Abgr8888];

/// Where COSMIC can take a window's picture.
#[derive(Default)]
pub struct Capture {
    makers: Option<(Sources, ExtImageCopyCaptureManagerV1)>,
    taking: Option<Taking>,
}

/// One window's pictures, taken over and over.
struct Taking {
    window: isize,
    source: ExtImageCaptureSourceV1,
    session: ExtImageCopyCaptureSessionV1,
    size: (u32, u32),
    formats: Vec<Format>,
    /// COSMIC said what it needs.
    ready: bool,
    pool: Option<(SlotPool, Buffer)>,
    red_first: bool,
    frame: Option<ExtImageCopyCaptureFrameV1>,
    /// This one shows something new.
    fresh: bool,
    next: Option<Instant>,
}

impl Drop for Taking {
    fn drop(&mut self) {
        if let Some(frame) = &self.frame {
            frame.destroy();
        }
        self.session.destroy();
        self.source.destroy();
    }
}

impl Capture {
    pub fn new(globals: &GlobalList, qh: &QueueHandle<Window>) -> Self {
        let sources = globals.bind(qh, 1..=1, Extra).ok();
        let copies = globals.bind(qh, 1..=1, Extra).ok();
        Self {
            makers: sources.zip(copies),
            taking: None,
        }
    }

    /// Takes `window`'s picture from now on, or none's.
    pub fn follow(&mut self, window: Option<isize>, windows: &Windows, qh: &QueueHandle<Window>) {
        if self.taking.as_ref().map(|taking| taking.window) == window {
            return;
        }
        self.taking = None;
        let Some((sources, copies)) = &self.makers else {
            return;
        };
        if let Some(window) = window
            && let Some(handle) = windows.handle(window)
        {
            let source = sources.create_source(handle, qh, Extra);
            let session = copies.create_session(&source, Options::empty(), qh, Extra);
            self.taking = Some(Taking {
                window,
                source,
                session,
                size: (0, 0),
                formats: Vec::new(),
                ready: false,
                pool: None,
                red_first: false,
                frame: None,
                fresh: false,
                next: None,
            });
        }
    }

    /// When the next one is to be taken.
    pub fn due(&self) -> Option<Instant> {
        self.taking.as_ref()?.next
    }

    /// Takes the next one if it is time.
    pub fn turn(&mut self, now: Instant, shm: &Shm, qh: &QueueHandle<Window>) {
        if self.due().is_some_and(|at| at <= now)
            && let Some(taking) = &mut self.taking
        {
            taking.next = None;
            taking.take(shm, qh);
        }
    }
}

impl Taking {
    fn take(&mut self, shm: &Shm, qh: &QueueHandle<Window>) {
        if !self.ready || self.frame.is_some() {
            return;
        }
        let (w, h) = (self.size.0 as i32, self.size.1 as i32);
        let new = self.pool.is_none();
        if new {
            let known = [XRGB, XBGR].concat();
            let Some(format) = known.into_iter().find(|f| self.formats.contains(f)) else {
                return debug!("COSMIC takes no picture of windows Isle can read");
            };
            self.red_first = XBGR.contains(&format);
            let made = SlotPool::new((w * h * 4).max(4) as usize, shm).map(|mut pool| {
                let made = pool.create_buffer(w, h, w * 4, format);
                let buffer = made.map(|(buffer, _)| buffer);
                buffer.map(|buffer| (pool, buffer))
            });
            match made {
                Ok(Ok(made)) => self.pool = Some(made),
                _ => return debug!("no memory for the call's picture"),
            }
        }
        if let Some((_, buffer)) = &self.pool {
            let frame = self.session.create_frame(qh, Extra);
            frame.attach_buffer(buffer.wl_buffer());
            if new {
                frame.damage_buffer(0, 0, w, h);
            }
            frame.capture();
            self.fresh = new;
            self.frame = Some(frame);
        }
    }

    /// The picture taken, as the page shows it at `scale`; none when it shows what the last one did.
    fn picture(&mut self, scale: f32) -> Option<Arc<Pixmap>> {
        let (pool, buffer) = self.pool.as_mut().filter(|_| self.fresh)?;
        let pixels = pool.canvas(buffer)?;
        small(pixels, self.red_first, self.size, scale).map(Arc::new)
    }
}

/// A window of `size` in the preview's shape at `scale`; `pixels` as the display has them.
fn small(pixels: &[u8], red_first: bool, size: (u32, u32), scale: f32) -> Option<Pixmap> {
    let (w, h) = (f64::from(size.0), f64::from(size.1));
    let (wide, tall) = (preview_width(Some((w, h))), PREVIEW_HEIGHT);
    let mut picture = Pixmap::new(
        (wide * f64::from(scale)).round() as u32,
        (tall * f64::from(scale)).round() as u32,
    )?;
    let [left, top, right, bottom] = cover([0.0, 0.0, w, h], wide / tall);
    let columns = picture.width() as usize;
    let (dx, dy) = (
        (right - left) / columns as f64,
        (bottom - top) / f64::from(picture.height()),
    );
    // As many looks into each pixel's part of the window as keep words from flickering.
    let looks = (dx.ceil() as usize).clamp(1, 4);
    let offsets = |from: f64, step: f64, at: usize, most: u32| {
        let by = step / looks as f64;
        (0..looks).map(move |look| {
            let to = from + step * at as f64 + by * (look as f64 + 0.5);
            (to as usize).min(most as usize - 1)
        })
    };
    for (i, pixel) in picture.pixels_mut().iter_mut().enumerate() {
        let mut sum = [0u32; 3];
        for y in offsets(top, dy, i / columns, size.1) {
            for x in offsets(left, dx, i % columns, size.0) {
                let at = (y * size.0 as usize + x) * 4;
                let from = pixels.get(at..at + 3)?;
                for (sum, part) in sum.iter_mut().zip(from) {
                    *sum += u32::from(*part);
                }
            }
        }
        let [a, g, b] = sum.map(|sum| (sum / (looks * looks) as u32) as u8);
        let (r, b) = if red_first { (a, b) } else { (b, a) };
        *pixel = PremultipliedColorU8::from_rgba(r, g, b, 255)?;
    }
    Some(picture)
}

impl Dispatch2<ExtImageCopyCaptureSessionV1, Window> for Extra {
    fn event(
        &self,
        window: &mut Window,
        session: &ExtImageCopyCaptureSessionV1,
        event: ext_image_copy_capture_session_v1::Event,
        _: &Connection,
        _: &QueueHandle<Window>,
    ) {
        use ext_image_copy_capture_session_v1::Event;
        let Some(taking) = &mut window.capture.taking else {
            return;
        };
        if taking.session != *session {
            return;
        }
        match event {
            Event::BufferSize { width, height } => {
                // Told anew each time the window is resized.
                if std::mem::take(&mut taking.ready) {
                    taking.formats.clear();
                }
                taking.size = (width, height);
            }
            Event::ShmFormat {
                format: WEnum::Value(format),
            } => taking.formats.push(format),
            Event::Done => {
                taking.ready = taking.size.0 > 0 && taking.size.1 > 0;
                taking.pool = None;
                taking.next = Some(Instant::now());
            }
            Event::Stopped => {
                taking.ready = false;
                taking.next = None;
                window.pictured(None);
            }
            _ => {}
        }
    }
}

impl Dispatch2<ExtImageCopyCaptureFrameV1, Window> for Extra {
    fn event(
        &self,
        window: &mut Window,
        frame: &ExtImageCopyCaptureFrameV1,
        event: ext_image_copy_capture_frame_v1::Event,
        _: &Connection,
        _: &QueueHandle<Window>,
    ) {
        use ext_image_copy_capture_frame_v1::Event;
        let scale = window.scale();
        let Some(taking) = &mut window.capture.taking else {
            return;
        };
        if taking.frame.as_ref() != Some(frame) {
            return;
        }
        match event {
            Event::Damage { .. } => taking.fresh = true,
            Event::Ready => {
                taking.frame = None;
                taking.next = Some(Instant::now() + EVERY);
                let picture = taking.picture(scale);
                frame.destroy();
                if picture.is_some() {
                    window.pictured(picture);
                }
            }
            Event::Failed { reason } => {
                taking.frame = None;
                frame.destroy();
                // With another size it is told to be done again.
                if reason != WEnum::Value(FailureReason::BufferConstraints) {
                    debug!("no picture of the call: {reason:?}");
                    window.pictured(None);
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::small;

    #[test]
    fn a_window_is_shown_by_its_middle_in_its_colours() {
        // 400 × 100: too wide, so its sides go. Blue there, red in the middle.
        let mut pixels = Vec::new();
        for i in 0..400 * 100 {
            let red = (50..350).contains(&(i % 400));
            pixels.extend(if red { [0, 0, 200, 0] } else { [200, 0, 0, 0] });
        }
        let picture = small(&pixels, false, (400, 100), 1.5).unwrap();
        assert_eq!((picture.width(), picture.height()), (342, 192));
        assert!(
            picture
                .pixels()
                .iter()
                .all(|p| (p.red(), p.alpha()) == (200, 255))
        );
        assert!(small(&pixels[..99], false, (400, 100), 1.0).is_none());
    }
}

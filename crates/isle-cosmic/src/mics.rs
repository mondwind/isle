// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 zickrian

//! Who holds the microphone, and whether it is muted, as the sound server tells of each change (PulseAudio's protocol,
//! which PipeWire speaks). Nothing is recorded, and nothing asked while nothing changes.

use std::ffi::{CStr, CString};
use std::io::BufReader;
use std::os::unix::net::UnixStream;
use std::time::{Duration, Instant};

use anyhow::Context;
use log::debug;
use pulseaudio::protocol::{
    self, AuthParams, ChannelVolume, Command, CommandReply, GetSinkInfo, GetSourceInfo,
    MAX_VERSION, Prop, Props, SetDeviceMuteParams, SetDeviceVolumeParams, SinkInfo, SourceInfo,
    SourceOutputInfo, SourceOutputInfoList, SubscriptionMask, Volume,
};
use smithay_client_toolkit::reexports::calloop::channel::Sender;

use crate::bus::Said;
use crate::deeds::Level;

const DEFAULT: &CStr = c"@DEFAULT_SOURCE@";
const SPEAKER: &CStr = c"@DEFAULT_SINK@";
/// Without a sound server it is looked for again, ever less often.
const AGAIN: Duration = Duration::from_secs(2);
const AT_MOST: Duration = Duration::from_secs(120);

/// An app's recording.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Recording {
    pub index: u32,
    /// The names it goes by: the app's id, its name, its icon and its program, those it gives.
    pub names: Vec<String>,
    /// What the app calls itself.
    pub name: String,
}

/// The default microphone, and every recording of any.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Mics {
    pub recordings: Vec<Recording>,
    pub muted: bool,
}

/// A connection to the sound server.
struct Server {
    socket: BufReader<UnixStream>,
    version: u16,
    sent: u32,
}

impl Server {
    fn connect() -> anyhow::Result<Self> {
        let path = pulseaudio::socket_path_from_env().context("no sound server")?;
        let mut server = Self {
            socket: BufReader::new(UnixStream::connect(path)?),
            version: MAX_VERSION,
            sent: 0,
        };
        let cookie = pulseaudio::cookie_path_from_env()
            .and_then(|path| std::fs::read(path).ok())
            .unwrap_or_default();
        let answer: protocol::AuthReply = server.ask(&Command::Auth(AuthParams {
            version: MAX_VERSION,
            supports_shm: false,
            supports_memfd: false,
            cookie,
        }))?;
        server.version = MAX_VERSION.min(answer.version);
        let mut props = Props::new();
        props.set(Prop::ApplicationName, c"Isle");
        let _: protocol::SetClientNameReply = server.ask(&Command::SetClientName(props))?;
        Ok(server)
    }

    fn send(&mut self, command: &Command) -> anyhow::Result<()> {
        let sent = self.sent;
        self.sent += 1;
        protocol::write_command_message(self.socket.get_mut(), sent, command, self.version)?;
        Ok(())
    }

    fn ask<T: CommandReply>(&mut self, command: &Command) -> anyhow::Result<T> {
        self.send(command)?;
        let (_, answer) = protocol::read_reply_message(&mut self.socket, self.version)?;
        Ok(answer)
    }

    fn tell(&mut self, command: &Command) -> anyhow::Result<()> {
        self.send(command)?;
        protocol::read_ack_message(&mut self.socket)?;
        Ok(())
    }

    fn mics(&mut self) -> anyhow::Result<Mics> {
        let recordings: SourceOutputInfoList = self.ask(&Command::GetSourceOutputInfoList)?;
        // None without a microphone.
        let microphone = self.ask::<SourceInfo>(&Command::GetSourceInfo(GetSourceInfo {
            index: None,
            name: Some(DEFAULT.to_owned()),
        }));
        Ok(Mics {
            recordings: recordings.iter().filter_map(recording).collect(),
            muted: microphone.is_ok_and(|microphone| microphone.muted),
        })
    }
}

/// `info`, unless it records what a speaker plays (an equaliser), not a microphone.
fn recording(info: &SourceOutputInfo) -> Option<Recording> {
    let value = |name: &CStr| {
        let bytes = info.props.get_bytes(name)?;
        let text = String::from_utf8_lossy(bytes);
        let text = text.trim_end_matches('\0').trim();
        (!text.is_empty()).then(|| text.to_owned())
    };
    if value(c"stream.capture.sink").as_deref() == Some("true") {
        return None;
    }
    let name = value(c"application.name").unwrap_or_default();
    let names = [
        value(c"application.id"),
        Some(name.clone()),
        value(c"application.icon_name").filter(|icon| !icon.starts_with("audio-input")),
        value(c"application.process.binary"),
    ];
    Some(Recording {
        index: info.index,
        names: (names.into_iter().flatten())
            .filter(|name| !name.is_empty())
            .collect(),
        name,
    })
}

/// Tells of the microphone from now on.
pub fn start(said: Sender<Said>) {
    let watch = move || {
        let mut wait = AGAIN;
        loop {
            let since = Instant::now();
            match follow(&said) {
                Ok(()) => return,
                Err(err) => debug!("the microphone isn't told of: {err:#}"),
            }
            // The sound server went, and its recordings with it.
            if said.send(Said::Mics(Mics::default())).is_err() {
                return;
            }
            // One that was there comes back soon.
            wait = if since.elapsed() > AT_MOST {
                AGAIN
            } else {
                (wait * 2).min(AT_MOST)
            };
            std::thread::sleep(wait);
        }
    };
    if let Err(err) = std::thread::Builder::new().name("mics".into()).spawn(watch) {
        log::warn!("calls can't be found: {err}");
    }
}

/// Until the island goes; an error where the sound server does.
fn follow(said: &Sender<Said>) -> anyhow::Result<()> {
    // Changes come on one connection, answers on the other: neither has to be told from the other.
    let mut events = Server::connect()?;
    let mut server = Server::connect()?;
    let mask =
        SubscriptionMask::SOURCE | SubscriptionMask::SOURCE_OUTPUT | SubscriptionMask::SERVER;
    events.tell(&Command::Subscribe(mask))?;
    let mut last = None;
    loop {
        let mics = server.mics()?;
        if last.as_ref() != Some(&mics) {
            last = Some(mics.clone());
            if said.send(Said::Mics(mics)).is_err() {
                return Ok(());
            }
        }
        // Several come at once: they are looked at once.
        loop {
            protocol::read_command_message(&mut events.socket, events.version)?;
            if events.socket.buffer().is_empty() {
                break;
            }
        }
    }
}

/// Mutes the default microphone, for every app, or lets it be heard again.
pub fn mute(on: bool) {
    std::thread::spawn(move || {
        let done = Server::connect().and_then(|mut server| {
            server.tell(&Command::SetSourceMute(SetDeviceMuteParams {
                device_index: None,
                device_name: Some(CString::from(DEFAULT)),
                mute: on,
            }))
        });
        if let Err(err) = done {
            log::warn!("the microphone could not be muted: {err:#}");
        }
    });
}

/// Sets the default speaker's volume, at most 100%, its channels as far apart as they were; one that is muted is heard
/// again.
pub fn volume(level: Level) -> anyhow::Result<()> {
    let mut server = Server::connect()?;
    let speaker: SinkInfo = server.ask(&Command::GetSinkInfo(GetSinkInfo {
        index: None,
        name: Some(SPEAKER.to_owned()),
    }))?;
    server.tell(&Command::SetSinkVolume(SetDeviceVolumeParams {
        device_index: None,
        device_name: Some(SPEAKER.to_owned()),
        volume: moved(&speaker.cvolume, level),
    }))?;
    if speaker.muted {
        mute_speaker(&mut server, false)?;
    }
    Ok(())
}

/// Mutes the default speaker, or lets it be heard again.
pub fn mute_sound(on: bool) -> anyhow::Result<()> {
    mute_speaker(&mut Server::connect()?, on)
}

fn mute_speaker(server: &mut Server, on: bool) -> anyhow::Result<()> {
    server.tell(&Command::SetSinkMute(SetDeviceMuteParams {
        device_index: None,
        device_name: Some(SPEAKER.to_owned()),
        mute: on,
    }))
}

/// `volume` at `level`, by its loudest channel.
fn moved(volume: &ChannelVolume, level: Level) -> ChannelVolume {
    let norm = f64::from(Volume::NORM.as_u32());
    let loudest = volume.channels().iter().map(Volume::as_u32).max();
    let loudest = f64::from(loudest.unwrap_or(0));
    let to = match level {
        Level::To(percent) => percent / 100.0,
        Level::By(more) => loudest / norm + more / 100.0,
    };
    let to = to.clamp(0.0, 1.0) * norm;
    let mut all = ChannelVolume::empty();
    for channel in volume.channels() {
        let share = if loudest > 0.0 {
            f64::from(channel.as_u32()) / loudest
        } else {
            1.0
        };
        all.push(Volume::from_u32_clamped((to * share).round() as u32));
    }
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_channels_keep_their_balance() {
        let of = |all: [u32; 2]| {
            let mut volume = ChannelVolume::empty();
            for channel in all {
                volume.push(Volume::from_u32_clamped(channel));
            }
            volume
        };
        let raw = |volume: ChannelVolume| -> Vec<u32> {
            volume.channels().iter().map(Volume::as_u32).collect()
        };
        let half = of([0x8000, 0x4000]);
        assert_eq!(raw(moved(&half, Level::To(100.0))), [0x10000, 0x8000]);
        assert_eq!(raw(moved(&half, Level::By(25.0))), [0xc000, 0x6000]);
        assert_eq!(raw(moved(&half, Level::By(-90.0))), [0, 0]);
        // From silence both come back alike.
        assert_eq!(raw(moved(&of([0, 0]), Level::To(50.0))), [0x8000, 0x8000]);
    }
}

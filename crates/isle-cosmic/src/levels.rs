// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 zickrian

//! The volume and the display's brightness, as COSMIC's settings daemon tells of them: the sound's changes on its
//! socket (varlink, `com.system76.CosmicSettings.Audio`), the brightness on the session bus. Nothing is asked twice:
//! both come as they change.

use std::collections::HashMap;
use std::io::IoSliceMut;
use std::mem::MaybeUninit;
use std::os::fd::OwnedFd;
use std::path::PathBuf;
use std::time::Duration;

use anyhow::{Context, bail};
use futures_util::StreamExt;
use isle_core::osd::{self, Reading};
use log::{debug, warn};
use rustix::net::{RecvAncillaryBuffer, RecvAncillaryMessage, RecvFlags, recvmsg};
use serde::Deserialize;
use smithay_client_toolkit::reexports::calloop::channel::Sender;
use tokio::io::{AsyncReadExt, AsyncWriteExt, Interest};
use tokio::net::UnixStream;
use tokio::net::unix::pipe;
use zbus::fdo::{DBusProxy, PropertiesProxy};
use zbus::names::InterfaceName;
use zbus::proxy::CacheProperties;
use zbus::zvariant::Value;
use zbus::{Connection, MatchRule, MessageStream, message};

use crate::bus::Said;

const DAEMON: &str = "com.system76.CosmicSettingsDaemon";
const DAEMON_PATH: &str = "/com/system76/CosmicSettingsDaemon";
/// Without `parameters`: the daemon hangs up on empty ones.
const CALL: &[u8] = br#"{"method":"com.system76.CosmicSettings.Audio.RecvEventsV2"}"#;
/// One change is a line of text; more than this is none.
const LONGEST: usize = 256 * 1024;
/// The daemon takes its name on the bus a moment before or after its socket is there.
const TRIES: u32 = 5;

/// Follows both for as long as the bus is there, and again whenever the daemon starts anew.
pub async fn follow(bus: Connection, said: Sender<Said>) -> anyhow::Result<()> {
    let dbus = DBusProxy::new(&bus).await?;
    let mut owners = dbus
        .receive_name_owner_changed_with_args(&[(0, DAEMON)])
        .await?;
    let mut there = dbus.name_has_owner(DAEMON.try_into()?).await?;
    loop {
        let gone = async {
            while let Some(changed) = owners.next().await {
                if let Ok(args) = changed.args() {
                    return Some(args.new_owner().is_some());
                }
            }
            None
        };
        let work = async {
            if there {
                tokio::join!(sound(&said), light(&bus, &said));
            }
            std::future::pending::<()>().await
        };
        there = tokio::select! {
            now = gone => now.context("no more signals")?,
            () = work => there,
        };
    }
}

// The volume.

async fn sound(said: &Sender<Said>) {
    let mut wait = Duration::from_millis(250);
    for left in (0..TRIES).rev() {
        match listen(said).await {
            Ok(()) => debug!("COSMIC's sound service went away"),
            Err(err) if left == 0 => warn!("the volume can't be shown: {err:#}"),
            Err(err) => debug!("COSMIC's sound service isn't there yet: {err:#}"),
        }
        tokio::time::sleep(wait).await;
        wait *= 2;
    }
}

/// Tells of every change of the volume until the daemon goes.
async fn listen(said: &Sender<Said>) -> anyhow::Result<()> {
    // Held: the daemon may stop telling once it is closed.
    let (_socket, events) = subscribe().await?;
    let mut events = pipe::Receiver::from_owned_fd(events)?;
    let mut sound = Sound::default();
    let mut frame = Vec::new();
    loop {
        let Ok(length) = events.read_u32_le().await else {
            return Ok(());
        };
        let length = length as usize;
        if length > LONGEST {
            bail!("a change {length} bytes long");
        }
        frame.resize(length, 0);
        events.read_exact(&mut frame).await?;
        // What Isle has no use for (a device's profiles, an app's own sound) doesn't parse, and is left out.
        let Ok(change) = ron::de::from_bytes::<Change>(&frame) else {
            continue;
        };
        if let Some(reading) = sound.take(change) {
            said.send(Said::Level(reading)).ok();
        }
    }
}

/// Asks for the sound's changes: the daemon answers with a pipe they come through.
async fn subscribe() -> anyhow::Result<(UnixStream, OwnedFd)> {
    let runtime = std::env::var_os("XDG_RUNTIME_DIR").context("no XDG_RUNTIME_DIR")?;
    let mut socket =
        UnixStream::connect(PathBuf::from(runtime).join("com.system76.CosmicSettings"))
            .await
            .context("could not reach COSMIC's settings daemon")?;
    let mut call = CALL.to_vec();
    call.push(0);
    socket.write_all(&call).await?;
    let mut answer = Vec::new();
    let mut pipe = None;
    // One message, ended by a zero.
    while !answer.contains(&0) {
        let mut part = [0u8; 4096];
        let (length, fd) = socket
            .async_io(Interest::READABLE, || receive(&socket, &mut part))
            .await?;
        pipe = pipe.or(fd);
        if length == 0 || answer.len() > LONGEST {
            bail!("no answer");
        }
        answer.extend_from_slice(&part[..length]);
    }
    let answer = String::from_utf8_lossy(&answer);
    let pipe = pipe.with_context(|| format!("refused: {}", answer.trim_end_matches('\0')))?;
    Ok((socket, pipe))
}

/// What came on `socket`, and the first file handed over with it.
fn receive(socket: &UnixStream, into: &mut [u8]) -> std::io::Result<(usize, Option<OwnedFd>)> {
    let mut space = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(4))];
    let mut beside = RecvAncillaryBuffer::new(&mut space);
    let got = recvmsg(
        socket,
        &mut [IoSliceMut::new(into)],
        &mut beside,
        RecvFlags::CMSG_CLOEXEC,
    )?;
    let fd = beside
        .drain()
        .filter_map(|message| match message {
            RecvAncillaryMessage::ScmRights(files) => Some(files),
            _ => None,
        })
        .flatten()
        .next();
    Ok((got.bytes, fd))
}

/// What the daemon says of the sound, as far as Isle asks: outputs and inputs by their number.
#[derive(Debug, Deserialize)]
#[serde(tag = "t", content = "v")]
enum Change {
    DefaultSink(u32),
    Node(u32, Node),
    NodeMute(u32, bool),
    /// In percent; the balance is none of Isle's.
    NodeVolume(u32, u32, #[allow(dead_code)] Option<f32>),
    RemoveNode(u32),
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Node {
    description: String,
    device_profile_description: String,
}

#[derive(Debug, Default)]
struct Output {
    name: String,
    volume: Option<u32>,
    muted: Option<bool>,
}

/// The outputs, and which one is in use.
#[derive(Debug, Default)]
struct Sound {
    outputs: HashMap<u32, Output>,
    used: Option<u32>,
    /// The output, its volume and whether it was muted, as last known.
    last: Option<(u32, u32, bool)>,
}

impl Sound {
    /// Takes `change` in; the level to show, if the volume in use changed. Another output taken into use, and what is
    /// told at first, are none.
    fn take(&mut self, change: Change) -> Option<Reading> {
        match change {
            Change::DefaultSink(id) => self.used = Some(id),
            Change::Node(id, node) => {
                let name = if node.description.is_empty() {
                    node.device_profile_description
                } else {
                    node.description
                };
                self.outputs.entry(id).or_default().name = name;
            }
            Change::NodeMute(id, muted) => self.outputs.entry(id).or_default().muted = Some(muted),
            Change::NodeVolume(id, volume, _) => {
                self.outputs.entry(id).or_default().volume = Some(volume);
            }
            Change::RemoveNode(id) => {
                self.outputs.remove(&id);
            }
        }
        let id = self.used?;
        let output = self.outputs.get(&id)?;
        let now = (id, output.volume?, output.muted?);
        let before = self.last.replace(now)?;
        if before == now || before.0 != id {
            return None;
        }
        let (_, volume, muted) = now;
        let mut reading = osd::volume(volume as f32 / 100.0, muted, &output.name);
        // Louder than the output's own full: the bar is full, the figure says how much.
        if volume > 100 && !muted {
            reading.text = osd::percent(f64::from(volume));
        }
        Some(reading)
    }
}

// The brightness.

async fn light(bus: &Connection, said: &Sender<Said>) {
    if let Err(err) = follow_light(bus, said).await {
        warn!("the brightness can't be shown: {err:#}");
    }
}

async fn follow_light(bus: &Connection, said: &Sender<Said>) -> anyhow::Result<()> {
    let rule = MatchRule::builder()
        .msg_type(message::Type::Signal)
        .sender(DAEMON)?
        .path(DAEMON_PATH)?
        .interface("org.freedesktop.DBus.Properties")?
        .member("PropertiesChanged")?
        .build();
    let mut signals = MessageStream::for_match_rule(rule, bus, None).await?;
    let properties = PropertiesProxy::builder(bus)
        .destination(DAEMON)?
        .path(DAEMON_PATH)?
        .cache_properties(CacheProperties::No)
        .build()
        .await?;
    let ask = async |name: &str| {
        let value = properties
            .get(InterfaceName::try_from(DAEMON)?, name)
            .await?;
        anyhow::Ok(i32::try_from(value)?)
    };
    let mut light = Light {
        most: ask("MaxDisplayBrightness").await?,
        last: Some(ask("DisplayBrightness").await?),
    };
    while let Some(signal) = signals.next().await {
        let signal = signal?;
        let body = signal.body();
        let Ok((_, changed, _)) = body.deserialize::<(&str, HashMap<&str, Value>, Vec<&str>)>()
        else {
            continue;
        };
        let number = |name: &str| changed.get(name).and_then(|v| i32::try_from(v).ok());
        if let Some(reading) =
            light.take(number("MaxDisplayBrightness"), number("DisplayBrightness"))
        {
            said.send(Said::Level(reading)).ok();
        }
    }
    Ok(())
}

/// The built-in display's light, in its own steps.
#[derive(Debug)]
struct Light {
    most: i32,
    last: Option<i32>,
}

impl Light {
    /// The level to show, if it changed; another display's light taken over is none.
    fn take(&mut self, most: Option<i32>, now: Option<i32>) -> Option<Reading> {
        let other = most.is_some_and(|most| most != self.most);
        self.most = most.unwrap_or(self.most);
        if other {
            self.last = None;
        }
        // COSMIC gives a computer without one -1.
        let now = now.filter(|now| *now >= 0)?;
        let before = self.last.replace(now)?;
        if before == now || self.most <= 0 {
            return None;
        }
        let percent = (f64::from(now) / f64::from(self.most) * 100.0).round();
        Some(osd::brightness(percent.clamp(0.0, 100.0) as u8))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn told(sound: &mut Sound, ron: &str) -> Option<Reading> {
        sound.take(ron::from_str(ron).unwrap())
    }

    #[test]
    fn the_volume_in_use_is_told_as_it_changes() {
        let mut sound = Sound::default();
        // As the daemon writes them, the state first.
        let node = r#"(t:Node,v:(42,(name:"alsa_output.pci",description:"Speakers",
            device_profile_description:"Analog Stereo",device_id:Some(40),card_profile_device:Some(1),is_sink:true)))"#;
        for first in [
            node,
            "(t:NodeVolume,v:(42,40,None))",
            "(t:NodeMute,v:(42,false))",
            "(t:DefaultSink,v:42)",
            "(t:NodeVolume,v:(42,40,Some(0.5)))",
        ] {
            assert_eq!(told(&mut sound, first), None, "{first}");
        }
        let louder = told(&mut sound, "(t:NodeVolume,v:(42,45,None))").unwrap();
        assert_eq!(
            (louder.subtitle.as_str(), louder.text.as_str()),
            ("Speakers", "45%")
        );
        let muted = told(&mut sound, "(t:NodeMute,v:(42,true))").unwrap();
        assert_eq!(muted.text, "0%");
        told(&mut sound, "(t:NodeMute,v:(42,false))").unwrap();
        let past = told(&mut sound, "(t:NodeVolume,v:(42,130,None))").unwrap();
        assert_eq!((past.level, past.text.as_str()), (1.0, "130%"));
        // Another output's own, and taking it into use, are not the volume changing.
        assert_eq!(told(&mut sound, "(t:NodeVolume,v:(7,20,None))"), None);
        assert_eq!(told(&mut sound, "(t:NodeMute,v:(7,false))"), None);
        assert_eq!(told(&mut sound, "(t:DefaultSink,v:7)"), None);
        assert!(told(&mut sound, "(t:NodeVolume,v:(7,25,None))").is_some());
        assert_eq!(told(&mut sound, "(t:RemoveNode,v:7)"), None);
    }

    #[test]
    fn what_isle_has_no_use_for_is_left_out() {
        for other in ["(t:MonoAudio,v:true)", "(t:Unknown)", "DefaultSink(4)", ""] {
            assert!(ron::from_str::<Change>(other).is_err(), "{other}");
        }
    }

    #[test]
    fn the_brightness_is_told_as_it_changes() {
        let mut light = Light {
            most: 400,
            last: Some(200),
        };
        assert_eq!(light.take(None, Some(200)), None);
        assert_eq!(light.take(None, Some(220)).unwrap().text, "55%");
        assert_eq!(light.take(None, Some(-1)), None);
        // Another display's light: its first is where it stands.
        assert_eq!(light.take(Some(100), Some(80)), None);
        assert_eq!(light.take(None, Some(100)).unwrap().text, "100%");
    }
}

// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 zickrian

//! The island's side of D-Bus, on a thread of its own: isled's properties and signals come in, the island's calls go
//! out, and `isle-cosmic --open` reaches the island that runs.

use std::path::PathBuf;
use std::sync::Arc;

use anyhow::{Context, bail};
use futures_util::StreamExt;
use isle_core::agents;
use log::{debug, warn};
use smithay_client_toolkit::reexports::calloop::channel::Sender;
use tiny_skia::Pixmap;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use zbus::fdo::{DBusProxy, PropertiesProxy, RequestNameFlags, RequestNameReply};
use zbus::names::InterfaceName;
use zbus::proxy::CacheProperties;
use zbus::{Connection, MatchRule, Message, MessageStream, interface, message};

use crate::clipboard::Copied;
use crate::deeds::Outcome;
use crate::mics::Mics;

const DAEMON: &str = "io.github.zickrian.isle.Daemon";
const DAEMON_PATH: &str = "/io/github/zickrian/isle/Daemon";
/// The interfaces the island shows, before `io.github.zickrian.isle.`.
const INTERFACES: [&str; 12] = [
    "Media1",
    "Pomodoro1",
    "Todo1",
    "Calendar1",
    "Reminders1",
    "System1",
    "Usage1",
    "Clipboard1",
    "Shelf1",
    "Share1",
    "Agents1",
    "Assistant1",
];
const PREFIX: &str = "io.github.zickrian.isle.";

const OWN: &str = "io.github.zickrian.isle.Cosmic";
const OWN_PATH: &str = "/io/github/zickrian/isle/Cosmic";

/// What reaches the island.
#[derive(Debug, Clone)]
pub enum Said {
    /// Who holds the microphone, and whether it is muted.
    Mics(Mics),
    /// isled is there (its properties follow), or gone.
    Service(bool),
    /// A property: its interface (the last part), its name and its JSON.
    Property(String, String, String),
    PhaseFinished(String, String),
    System(String),
    /// The volume or the brightness changed.
    Level(isle_core::osd::Reading),
    /// An app's notification, where the island shows them.
    Note(crate::notes::Note),
    /// It was read elsewhere, or its app took it back.
    NoteGone(u32),
    /// A limit of an AI plan is nearly used up: whose, which, its share (%) and when it resets (ms since 1970).
    Limit(String, String, f64, i64),
    /// An AI agent waits or is done; asks a permission; or needs no answer any more.
    Agent(agents::Event),
    Asking(agents::Request),
    Withdrawn(String),
    /// An AI's hook is in (true) or out, or why not.
    Hooked(String, bool, Result<(), String>),
    /// The microphone's level as the assistant listens (0 to 1).
    Voice(f64),
    /// The assistant could not be asked, or not that: which request, and why.
    Unasked(u64, String),
    /// Something it did later on: what it says, and whether that is good.
    Notice(String, bool),
    /// The picked model of an AI isn't on its plan: whose, the plan, the model, and what answers instead.
    Switched(String, String, String, String),
    /// What came of an action of its, by the batch it is of.
    Did(u64, Outcome),
    /// The text selected, which the assistant asked for.
    Selected(String),
    /// How the computer is used.
    Sampled(crate::monitor::Sample),
    /// Something was copied.
    Copied(Copied),
    /// isled keeps the last text copied as this.
    Added(u64),
    /// A copy's whole text.
    Text(String),
    /// The copies that hold these words anywhere.
    Found(String, Vec<u64>),
    /// What a file on the shelf looks like.
    Preview(String, Option<Arc<Pixmap>>),
    /// Files were dropped on the island.
    Dropped(Vec<String>),
    /// A phone sent a file.
    Received(String),
    /// A file was saved, or why not.
    Saved(Result<PathBuf, String>),
    /// Open on a page ("" for the usual one), or close if it is open there.
    Toggle(String),
    /// Open Isle's settings.
    Settings,
    /// What a bug report says.
    Report(String),
}

/// An app that was in front: its id, its name, since when (ms since 1970) and for how long (ms).
pub type Stretch = (String, String, i64, i64);

/// What a call carries.
#[derive(Debug, Clone, PartialEq)]
pub enum Body {
    None,
    Flag(bool),
    Number(i64),
    Id(u64),
    Text(String),
    Texts(String, String),
    IdFlag(u64, bool),
    TextFlag(String, bool),
    /// Files, or a picture, and the app they were copied in.
    Uris(Vec<String>, String),
    Bytes(Vec<u8>, String),
    Files(Vec<String>),
    Note(u32),
    IdText(u64, String),
    /// A request to the assistant, by the island's own count of them: the words (none where it is to listen), what
    /// the island knows, and pictures.
    Request {
        count: u64,
        words: Option<String>,
        context: String,
        pictures: Vec<Vec<u8>>,
    },
    /// What the actions of a step did.
    Results(u64, String),
    Times(Vec<Stretch>),
}

/// A call to isled, or to COSMIC's notification service (`notes::SERVICE`).
#[derive(Debug, Clone, PartialEq)]
pub struct Call {
    pub interface: &'static str,
    pub method: &'static str,
    pub body: Body,
}

/// Sends the island's calls.
#[derive(Clone)]
pub struct Bus(UnboundedSender<Call>);

impl Bus {
    pub fn call(&self, interface: &'static str, method: &'static str, body: Body) {
        self.0
            .send(Call {
                interface,
                method,
                body,
            })
            .ok();
    }
}

/// Starts the bus's thread; what it hears goes to `said`. Fails when an island runs already.
pub fn start(said: Sender<Said>) -> anyhow::Result<Bus> {
    let (send, calls) = unbounded_channel();
    let (ready, started) = std::sync::mpsc::channel();
    std::thread::Builder::new()
        .name("bus".into())
        .spawn(move || {
            let runtime = match tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            {
                Ok(runtime) => runtime,
                Err(err) => {
                    ready.send(Err(err.into())).ok();
                    return;
                }
            };
            runtime.block_on(async move {
                match connect(said.clone()).await {
                    Ok(bus) => {
                        ready.send(Ok(())).ok();
                        // Each without the other, and the island without either.
                        let levels = crate::levels::follow(bus.clone(), said.clone());
                        tokio::spawn(async move {
                            if let Err(err) = levels.await {
                                warn!("the volume and the brightness can't be shown: {err:#}");
                            }
                        });
                        let notes = crate::notes::follow(said.clone());
                        tokio::spawn(async move {
                            if let Err(err) = notes.await {
                                warn!("notifications can't be shown: {err:#}");
                            }
                        });
                        if let Err(err) = run(&bus, &said, calls).await {
                            warn!("the session bus went away: {err}");
                        }
                    }
                    Err(err) => {
                        ready.send(Err(err)).ok();
                    }
                }
            });
        })?;
    started.recv().context("the bus's thread stopped")??;
    Ok(Bus(send))
}

/// `isle-cosmic --open [page]`: asks the island that runs.
pub fn toggle(page: &str) -> anyhow::Result<()> {
    ask("Toggle", &(page,))
}

/// `isle-cosmic --settings`: asks the island that runs, started first where none does.
pub fn settings() -> anyhow::Result<()> {
    if ask("Settings", &()).is_ok() {
        return Ok(());
    }
    crate::setup::start()?;
    // It is there once it has its name on the bus.
    for _ in 0..20 {
        std::thread::sleep(std::time::Duration::from_millis(250));
        if ask("Settings", &()).is_ok() {
            return Ok(());
        }
    }
    ask("Settings", &())
}

fn ask<B>(method: &str, body: &B) -> anyhow::Result<()>
where
    B: serde::Serialize + zbus::zvariant::DynamicType,
{
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(async {
            let bus = Connection::session().await?;
            bus.call_method(
                Some(OWN),
                OWN_PATH,
                Some("io.github.zickrian.isle.Cosmic1"),
                method,
                body,
            )
            .await
            .context("the island isn't running")?;
            Ok(())
        })
}

/// The island's own object.
struct Own(Sender<Said>);

#[interface(name = "io.github.zickrian.isle.Cosmic1")]
impl Own {
    /// Opens the island on `page` with the keyboard in it, or closes it when it is open there.
    fn toggle(&self, page: &str) -> zbus::fdo::Result<()> {
        if !matches!(page, "" | "assistant") && crate::pages::place(page).is_none() {
            return Err(zbus::fdo::Error::InvalidArgs(format!(
                "no page called `{page}`"
            )));
        }
        self.0.send(Said::Toggle(page.to_owned())).ok();
        Ok(())
    }

    /// Opens Isle's settings.
    fn settings(&self) {
        self.0.send(Said::Settings).ok();
    }
}

async fn connect(said: Sender<Said>) -> anyhow::Result<Connection> {
    let bus = zbus::connection::Builder::session()?
        .serve_at(OWN_PATH, Own(said))?
        .build()
        .await
        .context("could not connect to the session bus")?;
    let claimed = bus
        .request_name_with_flags(OWN, RequestNameFlags::DoNotQueue.into())
        .await?;
    if claimed != RequestNameReply::PrimaryOwner {
        bail!("Isle's island is already running");
    }
    Ok(bus)
}

async fn run(
    bus: &Connection,
    said: &Sender<Said>,
    mut calls: UnboundedReceiver<Call>,
) -> anyhow::Result<()> {
    let dbus = DBusProxy::new(bus).await?;
    let mut owners = dbus
        .receive_name_owner_changed_with_args(&[(0, DAEMON)])
        .await?;
    let rule = MatchRule::builder()
        .msg_type(message::Type::Signal)
        .sender(DAEMON)?
        .path(DAEMON_PATH)?
        .build();
    let mut signals = MessageStream::for_match_rule(rule, bus, None).await?;
    // Asked for by name, so D-Bus starts isled if it doesn't run yet.
    if let Err(err) = bus
        .call_method(
            Some("org.freedesktop.DBus"),
            "/org/freedesktop/DBus",
            Some("org.freedesktop.DBus"),
            "StartServiceByName",
            &(DAEMON, 0u32),
        )
        .await
    {
        warn!("Isle's service could not be started: {err}");
    }
    let there = dbus.name_has_owner(DAEMON.try_into()?).await?;
    service(bus, said, there).await;
    loop {
        tokio::select! {
            changed = owners.next() => {
                let Some(changed) = changed else { bail!("no more signals") };
                let there = changed.args()?.new_owner().is_some();
                service(bus, said, there).await;
            }
            signal = signals.next() => {
                let Some(signal) = signal else { bail!("no more signals") };
                if let Err(err) = hear(&signal?, said) {
                    debug!("a signal of isled's could not be read: {err}");
                }
            }
            call = calls.recv() => {
                let Some(call) = call else { return Ok(()) };
                // What was timed is in before anyone asks for it.
                if call.method == "Report" {
                    if let Err(err) = send(bus, said, &call).await {
                        warn!("the apps' times were not taken: {err}");
                    }
                    continue;
                }
                let (bus, said) = (bus.clone(), said.clone());
                // Each on its own: a slow player holds up nothing else.
                tokio::spawn(async move {
                    if let Err(err) = send(&bus, &said, &call).await {
                        warn!("{}.{} failed: {err}", call.interface, call.method);
                    }
                });
            }
        }
    }
}

/// isled came or went: what it says is read anew.
async fn service(bus: &Connection, said: &Sender<Said>, there: bool) {
    said.send(Said::Service(there)).ok();
    if !there {
        return;
    }
    for interface in INTERFACES {
        if let Err(err) = read(bus, said, interface).await {
            warn!("could not read {interface}: {err}");
        }
    }
}

/// Every property of one of isled's interfaces.
async fn read(bus: &Connection, said: &Sender<Said>, interface: &str) -> anyhow::Result<()> {
    let properties = PropertiesProxy::builder(bus)
        .destination(DAEMON)?
        .path(DAEMON_PATH)?
        .cache_properties(CacheProperties::No)
        .build()
        .await?;
    let name = format!("{PREFIX}{interface}");
    let all = properties
        .get_all(InterfaceName::try_from(name.as_str())?)
        .await?;
    for (name, value) in all {
        if let Ok(json) = String::try_from(value) {
            said.send(Said::Property(interface.to_owned(), name, json))
                .ok();
        }
    }
    Ok(())
}

fn hear(signal: &Message, said: &Sender<Said>) -> anyhow::Result<()> {
    let header = signal.header();
    let member = header.member().map(|m| m.as_str()).unwrap_or_default();
    let interface = header.interface().map(|i| i.as_str()).unwrap_or_default();
    match (interface.strip_prefix(PREFIX).unwrap_or(interface), member) {
        ("org.freedesktop.DBus.Properties", "PropertiesChanged") => {
            let body = signal.body();
            let (interface, changed, _): (
                String,
                std::collections::HashMap<String, zbus::zvariant::Value<'_>>,
                Vec<String>,
            ) = body.deserialize()?;
            let Some(interface) = interface.strip_prefix(PREFIX) else {
                return Ok(());
            };
            for (name, value) in changed {
                if let Ok(json) = String::try_from(value) {
                    said.send(Said::Property(interface.to_owned(), name, json))
                        .ok();
                }
            }
        }
        ("Pomodoro1", "PhaseFinished") => {
            let (finished, next) = signal.body().deserialize()?;
            said.send(Said::PhaseFinished(finished, next)).ok();
        }
        ("Usage1", "Alert") => {
            let (plan, limit, percent, resets) = signal.body().deserialize()?;
            said.send(Said::Limit(plan, limit, percent, resets)).ok();
        }
        ("Share1", "Received") => {
            said.send(Said::Received(signal.body().deserialize()?)).ok();
        }
        ("Agents1", "Event") => {
            let json: String = signal.body().deserialize()?;
            said.send(Said::Agent(serde_json::from_str(&json)?)).ok();
        }
        ("Agents1", "Asking") => {
            let json: String = signal.body().deserialize()?;
            said.send(Said::Asking(serde_json::from_str(&json)?)).ok();
        }
        ("Agents1", "Withdrawn") => {
            said.send(Said::Withdrawn(signal.body().deserialize()?))
                .ok();
        }
        ("Assistant1", "Level") => {
            said.send(Said::Voice(signal.body().deserialize()?)).ok();
        }
        ("Assistant1", "Notice") => {
            let (text, good) = signal.body().deserialize()?;
            said.send(Said::Notice(text, good)).ok();
        }
        ("Assistant1", "ModelSwitched") => {
            let (ai, plan, picked, used) = signal.body().deserialize()?;
            said.send(Said::Switched(ai, plan, picked, used)).ok();
        }
        ("System1", "Event") => {
            said.send(Said::System(signal.body().deserialize()?)).ok();
        }
        _ => {}
    }
    Ok(())
}

/// Makes `call` on a connection of its own, and waits for its end. For what isled does for anyone (tasks, events,
/// reminders, timers, players).
pub fn carry(call: &Call) -> Result<(), String> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|err| err.to_string())?;
    let made = runtime.block_on(async { pass(&Connection::session().await?, call).await });
    made.map(|_| ()).map_err(why)
}

/// Why a call failed, as isled put it.
fn why(err: zbus::Error) -> String {
    match err {
        zbus::Error::MethodError(_, Some(why), _) => why,
        err => err.to_string(),
    }
}

/// Makes `call`: the answer.
async fn pass(bus: &Connection, call: &Call) -> zbus::Result<Message> {
    if let Body::Note(id) = call.body {
        let path = "/org/freedesktop/Notifications";
        let to = Some(crate::notes::SERVICE);
        return bus.call_method(to, path, to, call.method, &(id,)).await;
    }
    let interface = format!("{PREFIX}{}", call.interface);
    macro_rules! call {
        ($body:expr) => {
            bus.call_method(
                Some(DAEMON),
                DAEMON_PATH,
                Some(interface.as_str()),
                call.method,
                $body,
            )
            .await
        };
    }
    match &call.body {
        Body::None => call!(&()),
        Body::Flag(on) => call!(&(on,)),
        Body::Number(n) => call!(&(n,)),
        Body::Id(id) => call!(&(id,)),
        Body::Text(text) => call!(&(text,)),
        Body::Texts(a, b) => call!(&(a, b)),
        Body::IdFlag(id, on) => call!(&(id, on)),
        Body::TextFlag(text, on) => call!(&(text, on)),
        Body::Uris(uris, app) => call!(&(uris, app)),
        Body::Bytes(bytes, app) => call!(&(bytes, app)),
        Body::Files(uris) => call!(&(uris,)),
        Body::Times(times) => call!(&(times,)),
        Body::Note(id) => call!(&(id,)),
        Body::IdText(id, text) => call!(&(id, text)),
        Body::Request {
            words,
            context,
            pictures,
            ..
        } => match words {
            None => call!(&(context,)),
            Some(words) if pictures.is_empty() => call!(&(words, context)),
            Some(words) => call!(&(words, pictures, context)),
        },
        Body::Results(step, results) => call!(&(step, results)),
    }
}

async fn send(bus: &Connection, said: &Sender<Said>, call: &Call) -> zbus::Result<()> {
    let answer = pass(bus, call).await;
    if let ("SetHooked", Body::TextFlag(ai, on)) = (call.method, &call.body) {
        let done = answer.map(|_| ()).map_err(why);
        said.send(Said::Hooked(ai.clone(), *on, done)).ok();
        return Ok(());
    }
    if let (Body::Request { count, .. }, Err(err)) = (&call.body, &answer) {
        let there = matches!(err, zbus::Error::MethodError(..));
        let words = if there {
            why(err.clone())
        } else {
            "Isle\u{2019}s service isn\u{2019}t running".into()
        };
        said.send(Said::Unasked(*count, words)).ok();
        return Ok(());
    }
    let answer = answer?;
    let answer = answer.body();
    let answer = match (call.interface, call.method, &call.body) {
        ("AppUsage1", "GetStats", _) | ("Share1", "Code", _) => Said::Property(
            call.interface.to_owned(),
            call.method.to_owned(),
            answer.deserialize()?,
        ),
        ("Clipboard1", "AddText", _) => Said::Added(answer.deserialize()?),
        ("Clipboard1", "GetText", _) => Said::Text(answer.deserialize()?),
        ("Clipboard1", "Search", Body::Text(words)) => {
            Said::Found(words.clone(), answer.deserialize()?)
        }
        _ => return Ok(()),
    };
    said.send(answer).ok();
    Ok(())
}

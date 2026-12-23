// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 zickrian

//! The processor's, memory's, graphics' and network's use, read from the kernel (GNOME's systemMonitor.js and
//! pages/system.js): only while the System page or its card on Home shows.

use std::collections::{HashMap, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::settings::Settings;

/// The first two samples come this close: a rate needs two.
pub const FIRST_GAP: Duration = Duration::from_millis(500);
/// The first waits for the page to slide in.
pub const SETTLES: Duration = Duration::from_millis(300);
/// What a graph spans.
pub const SPAN: Duration = Duration::from_secs(60);
/// The lowest rate (bytes/s) the network's graph scales to, so background chatter stays flat.
const FLOOR: f64 = 64.0 * 1024.0;
/// Two samples further apart (the computer slept) give no rate.
const APART: Duration = Duration::from_secs(20);
const CARDS: usize = 10;
const SENSORS: usize = 16;
/// The sensors that are the processor's own, best first.
const CPU_SENSORS: [&str; 9] = [
    "coretemp",
    "k10temp",
    "zenpower",
    "x86_pkg_temp",
    "cpu_thermal",
    "cpu-thermal",
    "soc_thermal",
    "cpuss0-thermal",
    "acpitz",
];

/// Which of them are wanted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Wanted {
    pub cpu: bool,
    pub memory: bool,
    pub gpu: bool,
    pub network: bool,
}

impl Wanted {
    pub fn of(settings: &Settings) -> Self {
        Self {
            cpu: settings.system_cpu,
            memory: settings.system_memory,
            gpu: settings.system_gpu,
            network: settings.system_network,
        }
    }

    pub fn any(self) -> bool {
        self.cpu || self.memory || self.gpu || self.network
    }
}

/// What one of them is at.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Level<T> {
    /// Its rate shows with the next sample.
    Soon,
    At(T),
    /// This computer doesn't tell it.
    Unsupported,
    Missing,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Sample {
    pub at: Instant,
    /// None of these: not wanted. Shares are 0 to 1, the memory in bytes (used, of), the network's rates in bytes/s.
    pub cpu: Option<Level<f64>>,
    pub cores: usize,
    pub degrees: Option<u32>,
    pub memory: Option<Level<(f64, f64)>>,
    pub gpu: Option<Level<f64>>,
    pub network: Option<Level<(f64, f64)>>,
}

// Reading.

#[derive(Debug, Clone, PartialEq)]
enum Gpu {
    /// AMD's: the share itself.
    Busy(PathBuf),
    /// Intel's: how long it slept (ms).
    Idle(PathBuf),
    Nvidia,
    /// Intel's without that: an estimate from what it runs at, its lowest and its highest.
    Frequency([PathBuf; 3]),
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Ticks {
    idle: u64,
    total: u64,
}

/// Remembers what the next sample's rates are measured from.
#[derive(Debug, Default)]
pub struct Reader {
    at: Option<Instant>,
    ticks: Option<Ticks>,
    traffic: HashMap<String, (u64, u64)>,
    slept: Option<(u64, Instant)>,
    /// Found once; none inside: looked for in vain.
    gpu: Option<Option<Gpu>>,
    sensor: Option<Option<PathBuf>>,
}

fn read(path: impl AsRef<Path>) -> Option<String> {
    fs::read_to_string(path).ok()
}

fn counter(path: impl AsRef<Path>) -> Option<u64> {
    read(path)?.trim().parse().ok()
}

/// The processors' ticks, all together: user, nice, system, idle, waiting…
fn ticks(stat: &str) -> Option<Ticks> {
    let line = stat.lines().find(|line| line.starts_with("cpu "))?;
    let fields: Vec<u64> = (line.split_whitespace().skip(1).take(8))
        .map(|field| field.parse().ok())
        .collect::<Option<_>>()?;
    let idle = fields.get(3)? + fields.get(4).unwrap_or(&0);
    let total = fields.iter().sum();
    (total > 0).then_some(Ticks { idle, total })
}

fn busy(before: Ticks, now: Ticks) -> Option<f64> {
    let total = now.total.checked_sub(before.total)?;
    let idle = now.idle.checked_sub(before.idle)?;
    (total > 0 && idle <= total).then(|| 1.0 - idle as f64 / total as f64)
}

/// Used, and all there is (bytes).
fn memory(info: &str) -> Option<(f64, f64)> {
    let of = |name: &str| -> Option<f64> {
        let line = info.lines().find_map(|line| line.strip_prefix(name))?;
        let kb: f64 = line.split_whitespace().next()?.parse().ok()?;
        Some(kb * 1024.0)
    };
    let (total, free) = (of("MemTotal:")?, of("MemAvailable:")?);
    (total > 0.0).then(|| ((total - free).max(0.0), total))
}

/// Loopbacks, bridges, containers' and VPNs' links: with them the traffic of the real one would count twice.
fn is_virtual(name: &str) -> bool {
    const STARTS: [&str; 26] = [
        "docker",
        "veth",
        "virbr",
        "br-",
        "tun",
        "tap",
        "wg",
        "tailscale",
        "zt",
        "podman",
        "cni",
        "flannel",
        "kube",
        "cali",
        "vnet",
        "vmnet",
        "vboxnet",
        "dummy",
        "ifb",
        "bond",
        "macvlan",
        "ipvlan",
        "vxlan",
        "geneve",
        "lo:",
        "sit",
    ];
    let bridge = (name.strip_prefix("br"))
        .is_some_and(|rest| rest.is_empty() || rest.starts_with(|c: char| c.is_ascii_digit()));
    name == "lo"
        || bridge
        || name.contains('.')
        || STARTS.iter().any(|start| name.starts_with(start))
}

/// What each real link received and sent since it came (bytes).
fn traffic(dev: &str) -> HashMap<String, (u64, u64)> {
    let of = |line: &str| {
        let (name, counts) = line.split_once(':')?;
        let counts: Vec<&str> = counts.split_whitespace().collect();
        let name = name.trim();
        let both = (counts.first()?.parse().ok()?, counts.get(8)?.parse().ok()?);
        (!name.is_empty() && !is_virtual(name)).then(|| (name.to_owned(), both))
    };
    dev.lines().filter_map(of).collect()
}

/// Bytes a second over the links there both times; one whose counters started over is left out.
fn rates(
    before: &HashMap<String, (u64, u64)>,
    now: &HashMap<String, (u64, u64)>,
    seconds: f64,
) -> Option<(f64, f64)> {
    let mut all = now.iter().filter_map(|(name, (down, up))| {
        let (was_down, was_up) = before.get(name)?;
        Some((down.checked_sub(*was_down)?, up.checked_sub(*was_up)?))
    });
    let first = all.next()?;
    let (down, up) = all.fold(first, |sum, one| (sum.0 + one.0, sum.1 + one.1));
    (seconds > 0.0).then(|| (down as f64 / seconds, up as f64 / seconds))
}

/// The load a frequency stands for: asleep none, its lowest a little, its highest all.
fn from_frequency(now: u64, low: u64, high: u64) -> Option<f64> {
    if high == 0 {
        return None;
    }
    let low = low.min(high);
    Some(match now {
        0 => 0.0,
        _ if high == low => (now as f64 / high as f64).min(1.0),
        _ => (now.saturating_sub(low) as f64 / (high - low) as f64).clamp(0.01, 1.0),
    })
}

fn nvidia() -> Option<f64> {
    let asks = [
        "--query-gpu=utilization.gpu",
        "--format=csv,noheader,nounits",
    ];
    let out = std::process::Command::new("nvidia-smi")
        .args(asks)
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    let share: f64 = text.lines().next()?.trim().parse().ok()?;
    out.status
        .success()
        .then(|| (share / 100.0).clamp(0.0, 1.0))
}

fn find_gpu() -> Option<Gpu> {
    let card = |i: usize, file: &str| PathBuf::from(format!("/sys/class/drm/card{i}/{file}"));
    let found = |file: &'static str| {
        (0..CARDS)
            .map(|i| card(i, file))
            .find(|path| counter(path).is_some())
    };
    if let Some(path) = found("device/gpu_busy_percent") {
        return Some(Gpu::Busy(path));
    }
    let sleeps = [
        "gt/gt0/rc6_residency_ms",
        "power/rc6_residency_ms",
        "device/tile0/gt0/gtidle/idle_residency_ms",
    ];
    if let Some(path) = sleeps.into_iter().find_map(found) {
        return Some(Gpu::Idle(path));
    }
    if Path::new("/proc/driver/nvidia/version").exists() {
        return Some(Gpu::Nvidia);
    }
    let files = ["gt_act_freq_mhz", "gt_min_freq_mhz", "gt_max_freq_mhz"];
    (0..CARDS)
        .map(|i| files.map(|file| card(i, file)))
        .find(|paths| paths.iter().all(|path| counter(path).is_some()))
        .map(Gpu::Frequency)
}

fn find_sensor() -> Option<PathBuf> {
    let among = |name: &str, reading: &str| {
        let names: Vec<(usize, String)> = (0..SENSORS)
            .filter_map(|i| Some((i, read(name.replace('#', &i.to_string()))?)))
            .collect();
        let own = CPU_SENSORS.iter().find_map(|wanted| {
            let is = |name: &str| name.trim().eq_ignore_ascii_case(wanted);
            names.iter().find(|(_, name)| is(name))
        });
        own.map(|(i, _)| PathBuf::from(reading.replace('#', &i.to_string())))
    };
    among(
        "/sys/class/hwmon/hwmon#/name",
        "/sys/class/hwmon/hwmon#/temp1_input",
    )
    .or_else(|| {
        among(
            "/sys/class/thermal/thermal_zone#/type",
            "/sys/class/thermal/thermal_zone#/temp",
        )
    })
}

impl Reader {
    /// `anew`: nothing was read for a while, so it gives no rates.
    pub fn sample(&mut self, wanted: Wanted, anew: bool) -> Sample {
        let at = Instant::now();
        if anew || self.at.is_none_or(|before| at - before > APART) {
            (self.at, self.ticks, self.slept) = (None, None, None);
            self.traffic.clear();
            // What wasn't there may be now.
            self.gpu = self.gpu.take().filter(Option::is_some);
            self.sensor = self.sensor.take().filter(Option::is_some);
        }
        let sample = Sample {
            at,
            cpu: wanted.cpu.then(|| self.cpu()),
            cores: std::thread::available_parallelism().map_or(1, usize::from),
            degrees: wanted.cpu.then(|| self.degrees()).flatten(),
            memory: wanted.memory.then(|| {
                let memory = read("/proc/meminfo").and_then(|info| memory(&info));
                memory.map_or(Level::Missing, Level::At)
            }),
            gpu: wanted.gpu.then(|| self.gpu()),
            network: wanted.network.then(|| self.network(at)),
        };
        self.at = Some(at);
        sample
    }

    fn cpu(&mut self) -> Level<f64> {
        let now = read("/proc/stat").and_then(|stat| ticks(&stat));
        let before = std::mem::replace(&mut self.ticks, now);
        match (before, now) {
            (_, None) => Level::Missing,
            (Some(before), Some(now)) => busy(before, now).map_or(Level::Soon, Level::At),
            (None, Some(_)) => Level::Soon,
        }
    }

    fn degrees(&mut self) -> Option<u32> {
        let path = self.sensor.get_or_insert_with(find_sensor).as_ref()?;
        let degrees = counter(path).map(|m| m.div_ceil(1000) as u32);
        // One that reads nothing, or more than silicon survives, isn't telling the truth.
        degrees.filter(|degrees| (1..150).contains(degrees))
    }

    fn network(&mut self, at: Instant) -> Level<(f64, f64)> {
        let now = traffic(&read("/proc/net/dev").unwrap_or_default());
        let seconds = self.at.map(|before| (at - before).as_secs_f64());
        let rates = seconds.and_then(|seconds| rates(&self.traffic, &now, seconds));
        let level = match rates {
            Some(rates) => Level::At(rates),
            None if now.is_empty() => Level::Missing,
            None => Level::Soon,
        };
        self.traffic = now;
        level
    }

    fn gpu(&mut self) -> Level<f64> {
        let Some(gpu) = self.gpu.get_or_insert_with(find_gpu).clone() else {
            return Level::Unsupported;
        };
        let share = match gpu {
            Gpu::Busy(path) => counter(path).map(|share| (share as f64 / 100.0).min(1.0)),
            Gpu::Idle(path) => counter(path).map(|slept| {
                let now = Instant::now();
                let before = self.slept.replace((slept, now));
                let share = before.and_then(|(was, at)| {
                    let passed = (now - at).as_secs_f64() * 1000.0;
                    let slept = slept.checked_sub(was)? as f64;
                    (passed > 0.0).then(|| (1.0 - slept / passed).clamp(0.0, 1.0))
                });
                share.unwrap_or(-1.0)
            }),
            Gpu::Nvidia => nvidia(),
            Gpu::Frequency([now, low, high]) => {
                (|| from_frequency(counter(now)?, counter(low)?, counter(high)?))()
            }
        };
        match share {
            Some(share) if share < 0.0 => Level::Soon,
            Some(share) => Level::At(share),
            None => {
                // The card went away: it is looked for again.
                (self.gpu, self.slept) = (None, None);
                Level::Missing
            }
        }
    }
}

// What the page shows.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Metric {
    Cpu,
    Memory,
    Gpu,
    Network,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Heat {
    #[default]
    Calm,
    Warm,
    Hot,
}

/// Amber from `warm`, red from `hot`.
fn heat(value: f64, warm: f64, hot: f64) -> Heat {
    match value {
        value if value >= hot => Heat::Hot,
        value if value >= warm => Heat::Warm,
        _ => Heat::Calm,
    }
}

/// A meter's colour at `share`.
pub fn load(share: f64) -> Heat {
    heat(share, 0.7, 0.9)
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Card {
    /// "—" while there is none.
    pub text: String,
    pub share: f64,
    pub detail: String,
    pub heat: Heat,
    pub live: bool,
    /// The last minute: shares, or the network's two rates.
    history: VecDeque<(Instant, [f64; 2])>,
}

/// The cards, kept while the page is away.
#[derive(Debug, Default)]
pub struct Board {
    cards: [Card; 4],
}

fn bytes(count: f64) -> String {
    let units = ["B", "KB", "MB", "GB", "TB"];
    let (mut value, mut unit) = (count.max(0.0), 0);
    while value >= 1024.0 && unit + 1 < units.len() {
        value /= 1024.0;
        unit += 1;
    }
    let digits = usize::from(unit > 0 && value < 100.0);
    format!("{value:.digits$} {}", units[unit])
}

/// "2.3 of 31.7 GB", the unit said once.
fn bytes_of(used: f64, total: f64) -> String {
    let whole = bytes(total);
    let unit = whole.split(' ').nth(1).unwrap_or_default();
    let power = ["B", "KB", "MB", "GB", "TB"]
        .iter()
        .position(|u| *u == unit);
    let value = used / 1024_f64.powi(power.unwrap_or(0) as i32);
    let digits = usize::from(value < 100.0);
    format!("{value:.digits$} of {whole}")
}

impl Board {
    pub fn card(&self, metric: Metric) -> &Card {
        &self.cards[metric as usize]
    }

    /// The page is back at `now`: away for longer than its graphs span, they start afresh.
    pub fn back(&mut self, now: Instant) {
        for card in &mut self.cards {
            let last = card.history.back().map(|(at, _)| *at);
            if last.is_some_and(|at| now.saturating_duration_since(at) > SPAN) {
                card.history.clear();
            }
        }
    }

    pub fn take(&mut self, sample: &Sample) {
        let at = sample.at;
        let percent = |share: f64| format!("{:.0}%", share * 100.0);
        if let Some(level) = sample.cpu {
            let cores = sample.cores;
            let mut detail = format!("{cores} {}", if cores == 1 { "core" } else { "cores" });
            let mut warm = Heat::Calm;
            if let Some(degrees) = sample.degrees {
                detail += &format!(" \u{b7} {degrees} \u{b0}C");
                warm = heat(f64::from(degrees), 80.0, 95.0);
            }
            let card = &mut self.cards[Metric::Cpu as usize];
            card.set(level, at, |share| (percent(share), share, [share, 0.0]));
            if level != Level::Missing {
                (card.detail, card.heat) = (detail, warm);
            }
        }
        if let Some(level) = sample.memory {
            let card = &mut self.cards[Metric::Memory as usize];
            card.set(level, at, |(used, total)| {
                (percent(used / total), used / total, [used / total, 0.0])
            });
            if let Level::At((used, total)) = level {
                card.detail = bytes_of(used, total);
            }
        }
        if let Some(level) = sample.gpu {
            let card = &mut self.cards[Metric::Gpu as usize];
            card.set(level, at, |share| (percent(share), share, [share, 0.0]));
        }
        if let Some(level) = sample.network {
            let card = &mut self.cards[Metric::Network as usize];
            card.set(level, at, |(down, up)| {
                (format!("\u{2193} {}/s", bytes(down)), 0.0, [down, up])
            });
            if let Level::At((_, up)) = level {
                card.detail = format!("\u{2191} {}/s", bytes(up));
            }
        }
    }
}

impl Card {
    fn set<T>(
        &mut self,
        level: Level<T>,
        at: Instant,
        says: impl Fn(T) -> (String, f64, [f64; 2]),
    ) {
        match level {
            Level::At(value) => {
                let (text, share, point) = says(value);
                (self.text, self.share, self.live) = (text, share, true);
                (self.detail, self.heat) = (String::new(), Heat::Calm);
                self.history.push_back((at, point));
                while (self.history.front()).is_some_and(|(first, _)| at - *first > SPAN) {
                    self.history.pop_front();
                }
            }
            // It keeps what it said when last shown until the second sample.
            Level::Soon if self.live => {}
            level => {
                *self = Self {
                    text: "\u{2014}".into(),
                    detail: match level {
                        Level::Missing => "Not available".into(),
                        Level::Unsupported => "Not supported".into(),
                        _ => String::new(),
                    },
                    ..Self::default()
                };
            }
        }
    }

    /// Its graph's line, or the second one: how far along the minute each point is and how high (0 to 1), the newest at
    /// 1. The network's lines share a scale, the busiest of either.
    pub fn line(&self, second: bool, network: bool) -> Vec<(f32, f32)> {
        let Some((newest, _)) = self.history.back() else {
            return Vec::new();
        };
        let all = self.history.iter();
        let peak = if network {
            all.clone()
                .flat_map(|(_, both)| both)
                .fold(FLOOR, |peak, rate| peak.max(*rate))
        } else {
            1.0
        };
        all.map(|(at, both)| {
            let ago = (*newest - *at).as_secs_f64() / SPAN.as_secs_f64();
            let high = (both[usize::from(second)] / peak).clamp(0.0, 1.0);
            ((1.0 - ago) as f32, high as f32)
        })
        .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_kernel_s_files_are_read() {
        let before = ticks("cpu  100 0 50 800 50 0 0 0 7 0\ncpu0 1 2 3 4\n").unwrap();
        let now = ticks("cpu  150 0 100 880 70 0 0 0 9 0\n").unwrap();
        assert_eq!(
            before,
            Ticks {
                idle: 850,
                total: 1000
            }
        );
        assert_eq!(busy(before, now), Some(0.5));
        assert_eq!(busy(now, before), None);
        assert_eq!(ticks("intr 5"), None);

        let info = "MemTotal:  1000 kB\nMemFree: 1 kB\nMemAvailable:   250 kB\n";
        assert_eq!(memory(info), Some((768_000.0, 1_024_000.0)));
        assert_eq!(memory("MemTotal: 1000 kB"), None);

        let dev = |down: u64| {
            traffic(&format!(
                "Inter-|   Receive\n face |bytes\n  lo: 9 0 0 0 0 0 0 0 9 0\n wlan0: {down} 1 0 0 0 0 0 0 500 1\n docker0: 7 0 0 0 0 0 0 0 7 0\n"
            ))
        };
        assert_eq!(dev(1).len(), 1);
        assert_eq!(rates(&dev(1000), &dev(3000), 2.0), Some((1000.0, 0.0)));
        assert_eq!(rates(&dev(3000), &dev(1000), 2.0), None);
        assert!(is_virtual("br0") && is_virtual("eth0.5") && !is_virtual("enp3s0"));

        assert_eq!(from_frequency(0, 300, 1300), Some(0.0));
        assert_eq!(from_frequency(800, 300, 1300), Some(0.5));
    }

    #[test]
    fn amounts_are_said_as_gnome_says_them() {
        assert_eq!(bytes(512.0), "512 B");
        assert_eq!(bytes(1536.0), "1.5 KB");
        assert_eq!(bytes(1024.0 * 1024.0 * 250.0), "250 MB");
        let gb = 1024.0 * 1024.0 * 1024.0;
        assert_eq!(bytes_of(2.3 * gb, 31.7 * gb), "2.3 of 31.7 GB");
        assert_eq!(bytes_of(0.4 * gb, 31.7 * gb), "0.4 of 31.7 GB");
    }

    #[test]
    fn a_card_keeps_its_minute_and_its_last_words() {
        let start = Instant::now();
        let sample = |secs: u64, cpu, network| Sample {
            at: start + Duration::from_secs(secs),
            cpu: Some(cpu),
            cores: 8,
            degrees: Some(96),
            memory: None,
            gpu: Some(Level::Unsupported),
            network: Some(network),
        };
        let mut board = Board::default();
        board.take(&sample(0, Level::Soon, Level::Soon));
        assert_eq!(board.card(Metric::Cpu).text, "\u{2014}");
        for secs in 1..90 {
            board.take(&sample(secs, Level::At(0.12), Level::At((2048.0, 1024.0))));
        }
        let cpu = board.card(Metric::Cpu);
        assert_eq!(cpu.text, "12%");
        assert_eq!(
            (cpu.detail.as_str(), cpu.heat),
            ("8 cores \u{b7} 96 \u{b0}C", Heat::Hot)
        );
        assert_eq!(cpu.line(false, false).len(), 61);
        assert_eq!(cpu.line(false, false)[0].0, 0.0);
        assert_eq!(board.card(Metric::Gpu).detail, "Not supported");
        let network = board.card(Metric::Network);
        assert_eq!(network.detail, "\u{2191} 1.0 KB/s");
        // Chatter stays flat.
        assert!(
            network
                .line(false, true)
                .iter()
                .all(|(_, high)| *high < 0.05)
        );
        board.take(&sample(90, Level::Soon, Level::Missing));
        assert_eq!(board.card(Metric::Cpu).text, "12%");
        assert!(!board.card(Metric::Network).live);
        board.back(start + Duration::from_secs(300));
        assert!(board.card(Metric::Cpu).line(false, false).is_empty());
    }

    #[test]
    fn this_computer_is_sampled() {
        let mut reader = Reader::default();
        let all = Wanted {
            cpu: true,
            memory: true,
            gpu: true,
            network: true,
        };
        let first = reader.sample(all, true);
        assert!(matches!(first.memory, Some(Level::At(_))));
        assert_eq!(first.cpu, Some(Level::Soon));
        std::thread::sleep(Duration::from_millis(50));
        assert!(matches!(reader.sample(all, false).cpu, Some(Level::At(_))));
        assert_eq!(reader.sample(Wanted { cpu: false, ..all }, false).cpu, None);
    }
}

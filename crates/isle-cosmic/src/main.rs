// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 zickrian

//! Isle's island on the COSMIC desktop: a window over the panel that shows what `isled` knows. The rules it shares
//! with the other front ends are in `isle-core`.

mod alerts;
mod bus;
mod canvas;
mod icons;
mod island;
mod levels;
mod model;
mod notes;
mod overlap;
mod pages;
mod pictures;
mod settings;
mod window;

const HELP: &str = "\
Isle's island on the COSMIC desktop.

Usage: isle-cosmic [--open [PAGE] | --notifications isle|cosmic | --version | --help]

Without an option it shows the island, until the session ends.

  --open [PAGE]  opens the island that runs, with the keyboard in it, or closes
                 it when it is open there: home, music, timer, reminders,
                 calendar or devices. For a shortcut in COSMIC Settings.
  --notifications isle|cosmic
                 who shows the apps' notifications as they come: the island, or
                 COSMIC as before. COSMIC lists them in its panel either way.
  --version      says which Isle this is
  --help         says this
";

fn main() -> anyhow::Result<()> {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn")).init();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    match args.as_slice() {
        [] => window::run(),
        ["--open"] => bus::toggle(""),
        ["--open", page] => bus::toggle(page),
        ["--notifications", "isle"] => settings::Notices::choose(true),
        ["--notifications", "cosmic"] => settings::Notices::choose(false),
        ["--version"] => {
            println!("isle-cosmic {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        ["--help"] => {
            print!("{HELP}");
            Ok(())
        }
        _ => {
            eprint!("{HELP}");
            std::process::exit(2);
        }
    }
}

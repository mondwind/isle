// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 zickrian

/// The icons the island draws, from the GNOME extension's own files.
macro_rules! icons {
    ($($name:literal)*) => {
        /// Every icon by its name, for the test that each can be drawn.
        #[cfg(test)]
        pub const ALL: &[&str] = &[$($name),*];

        /// The SVG of Isle's icon `name`.
        pub fn svg(name: &str) -> Option<&'static str> {
            match name {
                $($name => Some(include_str!(concat!("../../../gnome-extension/icons/isle-", $name, ".svg"))),)*
                _ => None,
            }
        }
    };
}

icons! {
    "home"
    "home-fill"
    "music"
    "music-fill"
    "timer"
    "timer-fill"
    "tasks"
    "tasks-fill"
    "calendar"
    "calendar-fill"
    "shelf"
    "shelf-fill"
    "clipboard"
    "text"
    "link"
    "send-symbolic"
    "stop-symbolic"
    "edit-symbolic"
    "sparkle-symbolic"
    "lock-symbolic"
    "terminal-symbolic"
    "image"
    "file"
    "search"
    "trash"
    "pin"
    "pin-fill"
    "save-symbolic"
    "smartphone-symbolic"
    "settings"
    "display-symbolic"
    "info-symbolic"
    "chevron-up-symbolic"
    "chevron-down-symbolic"
    "headphones"
    "headphones-fill"
    "bell"
    "bell-fill"
    "bell-off-fill"
    "apps"
    "apps-fill"
    "phone"
    "phone-fill"
    "mic-symbolic"
    "mic-off-symbolic"
    "open-symbolic"
    "gauge"
    "gauge-fill"
    "claude"
    "openai"
    "grok"
    "agy"
    "opencode"
    "qwen"
    "play-symbolic"
    "pause-symbolic"
    "forward-symbolic"
    "backward-symbolic"
    "lyrics"
    "lyrics-fill"
    "plus-symbolic"
    "minus-symbolic"
    "close-symbolic"
    "check-symbolic"
    "reset"
    "chevron-left-symbolic"
    "chevron-right-symbolic"
    "bolt"
    "battery-symbolic"
    "battery-low-symbolic"
    "wifi-off-symbolic"
    "wifi-symbolic"
    "bluetooth-symbolic"
    "headphones-symbolic"
    "mouse-symbolic"
    "keyboard-symbolic"
    "phone-symbolic"
    "gamepad-symbolic"
    "tablet-symbolic"
    "laptop-symbolic"
    "speaker-device-symbolic"
    "speaker-0-symbolic"
    "speaker-off-symbolic"
    "speaker-wave-1-symbolic"
    "speaker-wave-2-symbolic"
    "speaker-wave-3-symbolic"
    "sun-symbolic"
    "warning-symbolic"
    "update-symbolic"
}

/// A Bluetooth device's icon by the kind BlueZ gives it ("audio-headphones"), Bluetooth's own for one Isle has none for
/// (widgets.js's `deviceIcon`).
pub fn device(kind: &str) -> &'static str {
    let kinds = [
        ("audio-head", "headphones-symbolic"),
        ("audio", "speaker-device-symbolic"),
        ("input-mouse", "mouse-symbolic"),
        ("input-keyboard", "keyboard-symbolic"),
        ("input-gaming", "gamepad-symbolic"),
        ("input-tablet", "tablet-symbolic"),
        ("phone", "phone-symbolic"),
        ("computer", "laptop-symbolic"),
    ];
    kinds
        .iter()
        .find(|(start, _)| kind.starts_with(start))
        .map_or("bluetooth-symbolic", |(_, icon)| icon)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_can_be_read() {
        for name in ALL {
            let svg = svg(name).unwrap();
            assert!(
                resvg::usvg::Tree::from_str(
                    svg,
                    &resvg::usvg::Options::default(),
                    &resvg::usvg::Resolvers::default()
                )
                .is_ok(),
                "{name}"
            );
        }
    }

    #[test]
    fn devices_have_an_icon_of_their_kind() {
        assert_eq!(device("audio-headset"), "headphones-symbolic");
        assert_eq!(device("audio-card"), "speaker-device-symbolic");
        assert_eq!(device("printer"), "bluetooth-symbolic");
        assert!(svg(device("")).is_some());
    }
}

// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 zickrian

//! COSMIC's `zcosmic_overlap_notify_v1`, made from its description in `protocols/`: which windows are where the
//! island is.

#![allow(non_upper_case_globals, non_camel_case_types, clippy::all, unused)]

use smithay_client_toolkit::reexports::client as wayland_client;
use wayland_client::protocol::*;
use wayland_protocols::ext::foreign_toplevel_list::v1::client::*;
use wayland_protocols_wlr::layer_shell::v1::client::*;

pub mod __interfaces {
    use super::wayland_client;
    use wayland_client::backend as wayland_backend;
    use wayland_client::protocol::__interfaces::*;
    use wayland_protocols::ext::foreign_toplevel_list::v1::client::__interfaces::*;
    use wayland_protocols_wlr::layer_shell::v1::client::__interfaces::*;
    wayland_scanner::generate_interfaces!("./protocols/cosmic-overlap-notify-unstable-v1.xml");
}
use self::__interfaces::*;
use wayland_client::backend as wayland_backend;

wayland_scanner::generate_client_code!("./protocols/cosmic-overlap-notify-unstable-v1.xml");

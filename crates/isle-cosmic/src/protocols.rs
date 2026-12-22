// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 zickrian

//! COSMIC's list of windows, made from its description in `protocols/`: which there are, which is in front, and how
//! one is brought there. `zcosmic_workspace_v1` only because the list names it.

#![allow(non_upper_case_globals, non_camel_case_types, clippy::all, unused)]

macro_rules! protocol {
    ($name:ident, $file:literal, [$($($on:ident)::+),* $(,)?]) => {
        pub mod $name {
            use smithay_client_toolkit::reexports::client as wayland_client;
            use wayland_client::protocol::*;
            $(use $($on)::+::*;)*

            pub mod __interfaces {
                use smithay_client_toolkit::reexports::client as wayland_client;
                use wayland_client::backend as wayland_backend;
                use wayland_client::protocol::__interfaces::*;
                $(use $($on)::+::__interfaces::*;)*
                wayland_scanner::generate_interfaces!($file);
            }
            use self::__interfaces::*;
            use wayland_client::backend as wayland_backend;

            wayland_scanner::generate_client_code!($file);
        }
    };
}

protocol!(
    workspace,
    "./protocols/cosmic-workspace-unstable-v1.xml",
    []
);
protocol!(
    toplevel_info,
    "./protocols/cosmic-toplevel-info-unstable-v1.xml",
    [
        wayland_protocols::ext::foreign_toplevel_list::v1::client,
        wayland_protocols::ext::workspace::v1::client,
        crate::protocols::workspace,
    ]
);
protocol!(
    toplevel_management,
    "./protocols/cosmic-toplevel-management-unstable-v1.xml",
    [
        wayland_protocols::ext::foreign_toplevel_list::v1::client,
        wayland_protocols::ext::workspace::v1::client,
        crate::protocols::workspace,
        crate::protocols::toplevel_info,
    ]
);

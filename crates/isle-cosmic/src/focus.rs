// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 zickrian

//! Do Not Disturb kept in step with the focus timer (GNOME's `focusRules.js`): on as a session starts, off as it ends,
//! and left alone where its user turned it on, or off again.

use std::path::PathBuf;

use isle_core::pomodoro::{Phase, PomodoroView};

/// Whose Do Not Disturb is, by the session (its start, ms since 1970) it is about. Kept in a file: the island may start
/// anew during a session.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Claim {
    /// Its user's.
    #[default]
    None,
    /// Isle turned it on, and turns it off again.
    Isle(i64),
    /// Its user turned it off during this session: it stays off until the next.
    Declined(i64),
}

impl Claim {
    fn path() -> Option<PathBuf> {
        Some(dirs::state_dir()?.join("isle/cosmic-focus"))
    }

    pub fn load() -> Self {
        let text = Self::path().and_then(|path| std::fs::read_to_string(path).ok());
        text.map_or(Self::None, |text| Self::read(&text))
    }

    pub fn save(self) {
        let Some(path) = Self::path() else { return };
        let text = match self {
            Self::None => {
                std::fs::remove_file(path).ok();
                return;
            }
            Self::Isle(session) => format!("isle {session}\n"),
            Self::Declined(session) => format!("declined {session}\n"),
        };
        let folder = path.parent().map(std::fs::create_dir_all);
        if let Err(err) = folder
            .unwrap_or(Ok(()))
            .and_then(|()| std::fs::write(&path, text))
        {
            log::warn!("{} could not be written: {err}", path.display());
        }
    }

    fn read(text: &str) -> Self {
        let mut words = text.split_whitespace();
        let (who, session) = (words.next(), words.next().and_then(|ms| ms.parse().ok()));
        match (who, session) {
            (Some("isle"), Some(session)) => Self::Isle(session),
            (Some("declined"), Some(session)) => Self::Declined(session),
            _ => Self::None,
        }
    }

    /// What Do Not Disturb (`quiet` now) is to be, if anything else, and whose it is then.
    pub fn step(self, session: Option<i64>, quiet: bool) -> (Option<bool>, Self) {
        let Some(session) = session else {
            let ours = matches!(self, Self::Isle(_)) && quiet;
            return (ours.then_some(false), Self::None);
        };
        match self {
            Self::Declined(of) if of == session => (None, self),
            Self::Isle(of) if of == session && !quiet => (None, Self::Declined(session)),
            Self::Isle(_) if quiet => (None, Self::Isle(session)),
            _ if quiet => (None, Self::None),
            _ => (Some(true), Self::Isle(session)),
        }
    }
}

/// The focus session under way, by its start; paused part way it still is one, waiting to be started it isn't yet.
pub fn session(view: &PomodoroView) -> Option<i64> {
    if view.phase != Phase::Focus {
        return None;
    }
    let begun = view.running || view.remaining_ms < view.duration_ms;
    view.started_at_ms.or(begun.then_some(0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_session_is_quiet_and_gives_it_back() {
        let (does, claim) = Claim::None.step(Some(5), false);
        assert_eq!((does, claim), (Some(true), Claim::Isle(5)));
        assert_eq!(claim.step(Some(5), true), (None, claim));
        assert_eq!(claim.step(None, true), (Some(false), Claim::None));
    }

    #[test]
    fn what_its_user_did_stands() {
        // On before the session: theirs, during and after.
        assert_eq!(Claim::None.step(Some(5), true), (None, Claim::None));
        assert_eq!(Claim::None.step(None, true), (None, Claim::None));
        // Turned off during it: off until the next.
        let (does, claim) = Claim::Isle(5).step(Some(5), false);
        assert_eq!((does, claim), (None, Claim::Declined(5)));
        assert_eq!(claim.step(Some(5), false), (None, claim));
        assert_eq!(claim.step(Some(9), false), (Some(true), Claim::Isle(9)));
    }

    #[test]
    fn a_claim_is_read_as_written() {
        assert_eq!(Claim::read("isle 12\n"), Claim::Isle(12));
        assert_eq!(Claim::read("declined 7"), Claim::Declined(7));
        assert_eq!(Claim::read("isle"), Claim::None);
    }
}

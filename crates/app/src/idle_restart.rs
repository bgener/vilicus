//! When the window restarts itself into the build this computer's background part already runs:
//! once nobody has used the window for a while and nothing in it would be lost. And how the new
//! window opens, so that the change goes unnoticed.

use std::{path::Path, time::Duration};

use eframe::egui::Event;
use vilicus_build::BuildId;

/// Seconds without keyboard or mouse input in the window before it may restart itself.
pub const QUIET: f64 = 30.0;
/// Seconds until the next look while something keeps the window from restarting.
const LOOK_AGAIN: f64 = 5.0;

/// Tells the new window how to open ([`Reopen::to_env`]). Read by a newer build than the one that
/// set it: words may be added, and unknown ones are ignored. Never passed on (`child_env`).
pub const ENV: &str = "VILICUS_RESTART";

/// How a window that restarted itself was: the new one opens the same way.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Reopen {
    /// Another program had the keyboard: the new window must not take it.
    pub background: bool,
    pub minimized: bool,
    /// The feed was shown, not a session.
    pub feed: bool,
}

impl Reopen {
    pub fn to_env(self) -> String {
        let words = [
            (self.background, "background"),
            (self.minimized, "minimized"),
            (self.feed, "feed"),
        ];
        let set: Vec<&str> = words.iter().filter(|w| w.0).map(|w| w.1).collect();
        set.join(" ")
    }

    pub fn from_env(value: &str) -> Reopen {
        let has = |word| value.split_whitespace().any(|w| w == word);
        Reopen {
            background: has("background"),
            minimized: has("minimized"),
            feed: has("feed"),
        }
    }
}

/// What to do about a newer build now.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Next {
    /// Nothing to restart into, or it was tried.
    Nothing,
    /// Look again after this long.
    Wait(Duration),
    /// Nobody uses the window: restart.
    Ready,
}

/// Times are seconds on the window's steady clock.
#[derive(Default)]
pub struct IdleRestart {
    last_input: f64,
    /// The events counted that no frame has consumed yet: eframe hands a minimized window its
    /// old events again on every tick.
    counted: usize,
    not_before: f64,
    /// The build already tried: a file that failed its check isn't read again and again. The
    /// Restart button still tries.
    tried: Option<BuildId>,
}

/// Whether `event` is someone using the keyboard or the mouse.
fn is_input(event: &Event) -> bool {
    matches!(
        event,
        Event::Key { .. }
            | Event::Text(_)
            | Event::Copy
            | Event::Cut
            | Event::Paste(_)
            | Event::PasteImage(_)
            | Event::MiddleClickPaste { .. }
            | Event::Ime(_)
            | Event::PointerMoved(_)
            | Event::MouseMoved(_)
            | Event::PointerButton { .. }
            | Event::MouseWheel { .. }
            | Event::Zoom(_)
            | Event::Rotate(_)
            | Event::Touch { .. }
    )
}

impl IdleRestart {
    /// The window's events before each tick (`raw_input_hook`), with those no frame consumed.
    pub fn events(&mut self, events: &[Event], now: f64) {
        let count = events.iter().filter(|e| is_input(e)).count();
        if count > self.counted {
            self.used(now);
        }
        self.counted = count;
    }

    /// A frame was drawn: it consumed the events.
    pub fn drawn(&mut self) {
        self.counted = 0;
    }

    /// Someone used the window (also in ways that are no events, like its taskbar preview).
    pub fn used(&mut self, now: f64) {
        self.last_input = now;
    }

    /// Whether to restart into `newer` now. Once nobody has used the window for long enough,
    /// `in_use` says whether a restart would lose something, and the switch in `settings`
    /// (`helper.toml`) is read again. One that can't be read may be off: no restart.
    pub fn decide(
        &mut self,
        newer: Option<&BuildId>,
        now: f64,
        in_use: impl FnOnce() -> bool,
        settings: &Path,
    ) -> Next {
        let next = self.next(newer, now);
        let allowed = || vilicus_helper::config::auto_update(settings).unwrap_or(false);
        if next == Next::Ready && (in_use() || !allowed()) {
            return Next::Wait(self.postpone(now));
        }
        next
    }

    /// What the time without input alone says about the build `newer` than the window's.
    fn next(&self, newer: Option<&BuildId>, now: f64) -> Next {
        if newer.is_none() || newer == self.tried.as_ref() {
            return Next::Nothing;
        }
        let at = self.not_before.max(self.last_input + QUIET);
        if now < at {
            Next::Wait(Duration::from_secs_f64(at - now))
        } else {
            Next::Ready
        }
    }

    /// Something keeps the window open for now: when to look again.
    pub fn postpone(&mut self, now: f64) -> Duration {
        self.not_before = now + LOOK_AGAIN;
        Duration::from_secs_f64(LOOK_AGAIN)
    }

    /// The one automatic try for `build`.
    pub fn tried(&mut self, build: BuildId) {
        self.tried = Some(build);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{Key, Modifiers, PointerButton, Pos2};

    fn build(text: &str) -> BuildId {
        BuildId::parse(text).unwrap()
    }

    fn newer() -> BuildId {
        build("20261228T120000Z-bbbbbbb")
    }

    fn key() -> Event {
        Event::Key {
            key: Key::A,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        }
    }

    #[test]
    fn waits_for_thirty_seconds_without_input() {
        let mut idle = IdleRestart::default();
        idle.events(&[key()], 100.0);
        idle.drawn();
        let new = newer();
        assert_eq!(idle.next(None, 1000.0), Next::Nothing);
        assert_eq!(
            idle.next(Some(&new), 101.0),
            Next::Wait(Duration::from_secs(29))
        );
        assert_ne!(idle.next(Some(&new), 129.9), Next::Ready);
        assert_eq!(idle.next(Some(&new), 130.0), Next::Ready);
        // A new window has just been opened by someone.
        assert_ne!(
            IdleRestart::default().next(Some(&new), QUIET - 0.1),
            Next::Ready
        );
    }

    #[test]
    fn every_kind_of_input_starts_the_wait_again() {
        let button = |pressed| Event::PointerButton {
            pos: Pos2::ZERO,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        for event in [
            key(),
            Event::Text("a".into()),
            Event::Paste("a".into()),
            Event::Copy,
            Event::PointerMoved(Pos2::ZERO),
            button(true),
            button(false),
        ] {
            let mut idle = IdleRestart::default();
            idle.events(std::slice::from_ref(&event), 100.0);
            assert_ne!(idle.next(Some(&newer()), 129.0), Next::Ready, "{event:?}");
        }
        // Not input: the window redraws, or another one gets the keyboard.
        let mut idle = IdleRestart::default();
        idle.events(&[Event::WindowFocused(false), Event::PointerGone], 100.0);
        assert_eq!(idle.next(Some(&newer()), 100.0), Next::Ready);
    }

    #[test]
    fn a_minimized_windows_old_events_count_once() {
        let mut idle = IdleRestart::default();
        // No frame is drawn while minimized: the same events come again on every tick.
        for now in [100.0, 110.0, 129.0] {
            idle.events(&[key(), key()], now);
        }
        assert_eq!(idle.next(Some(&newer()), 130.0), Next::Ready);
        // One more event among them is new.
        idle.events(&[key(), key(), key()], 130.0);
        assert_ne!(idle.next(Some(&newer()), 131.0), Next::Ready);
        // After a frame, as many events as before are new ones.
        idle.drawn();
        idle.events(&[key()], 200.0);
        assert_ne!(idle.next(Some(&newer()), 201.0), Next::Ready);
    }

    #[test]
    fn looks_again_later_while_something_is_open() {
        let mut idle = IdleRestart::default();
        assert_eq!(idle.next(Some(&newer()), 40.0), Next::Ready);
        let wait = idle.postpone(40.0);
        assert_eq!(idle.next(Some(&newer()), 40.0), Next::Wait(wait));
        assert_eq!(
            idle.next(Some(&newer()), 40.0 + wait.as_secs_f64()),
            Next::Ready
        );
    }

    #[test]
    fn restarts_only_with_the_switch_on_and_nothing_to_lose() {
        let dir = tempfile::tempdir().unwrap();
        let settings = dir.path().join("helper.toml");
        let decide =
            |now, in_use| IdleRestart::default().decide(Some(&newer()), now, || in_use, &settings);
        let later = Next::Wait(Duration::from_secs_f64(LOOK_AGAIN));
        // No file yet: on by default.
        assert_eq!(decide(40.0, false), Next::Ready);
        assert_eq!(decide(40.0, true), later, "something would be lost");
        assert_ne!(decide(10.0, false), Next::Ready, "someone uses the window");
        vilicus_helper::config::set_auto_update(&settings, false).unwrap();
        assert_eq!(decide(40.0, false), later, "turned off");
        vilicus_helper::config::set_auto_update(&settings, true).unwrap();
        assert_eq!(decide(40.0, false), Next::Ready, "turned on again");
        std::fs::write(&settings, "auto_update = ").unwrap();
        assert_eq!(decide(40.0, false), later, "can't be read");
    }

    #[test]
    fn turning_the_switch_off_stops_a_restart_that_waits() {
        let dir = tempfile::tempdir().unwrap();
        let settings = dir.path().join("helper.toml");
        let mut idle = IdleRestart::default();
        let mut decide = |now, in_use| idle.decide(Some(&newer()), now, || in_use, &settings);
        assert_ne!(decide(40.0, true), Next::Ready);
        vilicus_helper::config::set_auto_update(&settings, false).unwrap();
        assert_ne!(decide(40.0 + LOOK_AGAIN, false), Next::Ready);
        vilicus_helper::config::set_auto_update(&settings, true).unwrap();
        assert_eq!(decide(40.0 + 2.0 * LOOK_AGAIN, false), Next::Ready);
    }

    #[test]
    fn tries_each_build_once() {
        let mut idle = IdleRestart::default();
        idle.tried(newer());
        assert_eq!(idle.next(Some(&newer()), 1000.0), Next::Nothing);
        let newest = build("20261228T130000Z-ccccccc");
        assert_eq!(idle.next(Some(&newest), 1000.0), Next::Ready);
    }

    #[test]
    fn the_new_window_reads_what_the_old_one_wrote() {
        for bits in 0..8 {
            let reopen = Reopen {
                background: bits & 1 != 0,
                minimized: bits & 2 != 0,
                feed: bits & 4 != 0,
            };
            assert_eq!(Reopen::from_env(&reopen.to_env()), reopen);
        }
        assert_eq!(
            Reopen::from_env("later-word background"),
            Reopen {
                background: true,
                ..Default::default()
            }
        );
    }
}

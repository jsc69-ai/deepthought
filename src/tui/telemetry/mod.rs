//! Telemetrie-Ansicht.

use super::*;

pub(in crate::tui) const TELEMETRY_MIN_HEIGHT: u16 = 34;
/// Eine Spalte je Messung: reicht auch für sehr breite Terminals.
pub(in crate::tui) const TELEMETRY_HISTORY_LEN: usize = 512;

mod charts;
mod host;
mod router;
mod state;
mod threads;
mod view;
mod workers;

#[cfg(test)]
pub(in crate::tui) mod tests;

pub(in crate::tui) use self::charts::*;
pub(in crate::tui) use self::host::*;
pub(in crate::tui) use self::router::*;
pub(in crate::tui) use self::state::*;
pub(in crate::tui) use self::threads::*;
pub(in crate::tui) use self::view::*;
pub(in crate::tui) use self::workers::*;

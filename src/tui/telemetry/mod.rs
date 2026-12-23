//! Telemetrie-Ansicht.

use super::*;

pub(in crate::tui) const TELEMETRY_MIN_HEIGHT: u16 = 34;
pub(in crate::tui) const TELEMETRY_HISTORY_LEN: usize = 60;

mod charts;
mod host;
mod router;
mod state;
mod threads;
mod view;
mod workers;

#[cfg(test)]
mod tests;

pub(in crate::tui) use self::charts::*;
pub(in crate::tui) use self::host::*;
pub(in crate::tui) use self::router::*;
pub(in crate::tui) use self::state::*;
pub(in crate::tui) use self::threads::*;
pub(in crate::tui) use self::view::*;
pub(in crate::tui) use self::workers::*;

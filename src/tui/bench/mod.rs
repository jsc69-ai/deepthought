//! Benchmark-Ansicht: Tests auswählen, laufen lassen, letzte Ergebnisse ansehen.

use super::*;

mod keys;
mod mouse;
mod panel;
mod results;
mod state;
mod view;
mod workers;

#[cfg(test)]
pub(super) mod tests;

use self::panel::*;
pub(in crate::tui) use self::results::*;
pub(in crate::tui) use self::state::*;
pub(in crate::tui) use self::view::*;
pub(in crate::tui) use self::workers::*;

pub(super) const START_LABEL: &str = "Enter: Starten";
pub(super) const START_CANCEL_LABEL: &str = "Esc: Abbrechen";
pub(super) const SAVE_LABEL: &str = "y: Speichern";
pub(super) const DISCARD_LABEL: &str = "n: Verwerfen";

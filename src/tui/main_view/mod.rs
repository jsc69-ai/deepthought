//! Hauptfenster: Modellliste, Aktionen und Modellwechsel.

use super::*;

pub(in crate::tui) const CONFIRM_CANCEL_LABEL: &str = "n/Esc: Abbrechen";

mod keys;
mod layout;
mod live;
mod mouse;
mod operations;
mod scrollbar;
mod status;
mod view;

#[cfg(test)]
mod tests;

pub(in crate::tui) use self::layout::*;
use self::live::*;
pub(in crate::tui) use self::operations::*;
pub(in crate::tui) use self::status::*;
pub(in crate::tui) use self::view::*;

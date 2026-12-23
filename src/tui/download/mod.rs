//! HuggingFace-Suche, Auswahl und Download.

use super::*;

pub(in crate::tui) const DOWNLOAD_CONFIRM_LABEL: &str = "Enter: Download starten";
pub(in crate::tui) const DOWNLOAD_CANCEL_LABEL: &str = "Esc: Abbrechen";

mod confirm;
mod content;
mod events;
mod format;
mod keys;
mod mouse;
mod plan;
mod preview;
mod progress_content;
mod results;
mod search_content;
mod select_content;
mod state;
mod view;
mod workers;

#[cfg(test)]
mod tests;

pub(in crate::tui) use self::confirm::*;
pub(in crate::tui) use self::content::*;
pub(in crate::tui) use self::format::*;
use self::preview::*;
use self::progress_content::*;
pub(in crate::tui) use self::results::*;
use self::search_content::*;
pub(in crate::tui) use self::select_content::*;
pub(in crate::tui) use self::state::*;
pub(in crate::tui) use self::view::*;
pub(in crate::tui) use self::workers::*;

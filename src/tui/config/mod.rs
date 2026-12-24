//! Parameter aus `models.ini` und `opencode.jsonc` anzeigen und bearbeiten.

use super::*;

pub(in crate::tui) const EDIT_CONFIRM_LABEL: &str = "Enter: Bestätigen";
pub(in crate::tui) const EDIT_CANCEL_LABEL: &str = "Esc: Abbrechen";
pub(in crate::tui) const CONFIG_CONFIRM_LABEL: &str = "y/Enter: Schreiben";
pub(in crate::tui) const CONFIG_REMOVE_LABEL: &str = "y: Entfernen";
pub(in crate::tui) const PARAM_MOVE_LABEL: &str = "y: Verschieben";
pub(in crate::tui) const CONFIG_CONFIRM_CANCEL_LABEL: &str = "n/Esc: Abbrechen";

mod edit;
mod moving;
mod needs;
mod picker;
mod picker_view;
mod state;
mod view;

#[cfg(test)]
mod tests;

pub(in crate::tui) use self::edit::*;
pub(in crate::tui) use self::moving::*;
pub(in crate::tui) use self::needs::*;
pub(in crate::tui) use self::picker::*;
pub(in crate::tui) use self::picker_view::*;
pub(in crate::tui) use self::state::*;
pub(in crate::tui) use self::view::*;

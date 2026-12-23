//! Betriebsart: echter Router oder Simulation.

use super::*;

/// Anzeige anstelle der Router-URL im Simulationsmodus.
const SIMULATION_LABEL: &str = "Simulationsmodus";

/// Betriebsart von CLI und TUI.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RunMode {
    #[default]
    Live,
    Simulation,
}

impl RunMode {
    /// Router-Bezeichnung für die Anzeige.
    pub fn router_label(self, url: &str) -> String {
        match self {
            Self::Live => url.to_owned(),
            Self::Simulation => SIMULATION_LABEL.to_owned(),
        }
    }

    /// Wechselsperre für Laden/Entladen. Die Simulation schaltet nichts Echtes
    /// und belegt deshalb keine Sperre (`Ok(None)`).
    pub(crate) fn acquire_switch_lock(self) -> Result<Option<SwitchLock>, LockError> {
        match self {
            Self::Live => SwitchLock::acquire().map(Some),
            Self::Simulation => Ok(None),
        }
    }
}

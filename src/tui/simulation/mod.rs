//! Alles, worin sich die TUI in der Simulation (`--simulation`) vom echten Betrieb
//! unterscheidet: Beschriftungen, Meldungen und der Download.
//!
//! Die Ansichten fragen [`RunMode`], statt selbst zu verzweigen. Neue
//! Abweichungen gehören hierher.

use super::*;
use crate::hf::RemoteFile;
use crate::params::{ParamSpec, parse_llama_help};

mod transfer;

#[cfg(test)]
mod tests;

use self::transfer::*;

/// Texte der Download-Ansicht, die von der Betriebsart abhängen.
pub(super) struct DownloadTexts {
    /// Hinweis über dem Inhalt der Download-Ansicht.
    pub(super) banner: Option<&'static str>,
    pub(super) running_status: &'static str,
    pub(super) running_title: &'static str,
    pub(super) success: &'static str,
    pub(super) registration: &'static str,
    /// Rückfrage vor dem Beenden.
    pub(super) quit_warning: &'static str,
}

const LIVE_TEXTS: DownloadTexts = DownloadTexts {
    banner: None,
    running_status: "↓ DOWNLOAD",
    running_title: " Download läuft ",
    success: "Download erfolgreich und SHA256-verifiziert.",
    registration: "Registrierung: models.ini und opencode.jsonc wurden formatwahrend aktualisiert.",
    quit_warning: "Download läuft noch; die .part-Datei bleibt zum Fortsetzen erhalten.",
};

const SIMULATION_TEXTS: DownloadTexts = DownloadTexts {
    banner: Some(
        "Simulationsmodus: HuggingFace-Suche und Repository-Abfragen sind echt; der Download ist eine SIMULATION (keine Datei, keine Registrierung).",
    ),
    running_status: "↓ SIMULATION",
    running_title: " Simulation läuft ",
    success: "SIMULATION: Download erfolgreich simuliert (keine Datei, keine SHA256-Prüfung).",
    registration: "SIMULATION: Registrierung nur angezeigt; models.ini und opencode.jsonc wurden nicht geändert.",
    quit_warning: "SIMULATION: Der simulierte Download läuft noch.",
};

impl RunMode {
    pub(super) fn download_texts(self) -> &'static DownloadTexts {
        match self {
            Self::Live => &LIVE_TEXTS,
            Self::Simulation => &SIMULATION_TEXTS,
        }
    }

    /// Fenster- oder Dialogtitel.
    pub(super) fn title(self, base: &str) -> String {
        match self {
            Self::Live => base.to_owned(),
            Self::Simulation => format!("{base} (SIMULATION)"),
        }
    }

    /// Meldung nach dem Ändern oder Löschen; in der Simulation trifft das nur
    /// die Beispieldateien.
    pub(super) fn file_change_notice(self, message: String) -> String {
        match self {
            Self::Live => message,
            Self::Simulation => format!("SIMULATION (nur Beispieldateien): {message}"),
        }
    }

    pub(super) fn download_done_notice(self, model_id: &str, model_path: &str) -> String {
        match self {
            Self::Live => {
                format!("Download verifiziert und registriert: {model_id} ({model_path}).")
            }
            Self::Simulation => format!(
                "SIMULATION: Download von {model_id} simuliert ({model_path}); keine Datei geschrieben, nichts registriert."
            ),
        }
    }

    /// Meldung nach dem Neueinlesen der Modellliste.
    pub(super) fn reload_done_notice(self) -> &'static str {
        match self {
            Self::Live => "Modellliste des Routers neu eingelesen.",
            Self::Simulation => {
                "SIMULATION: Neueinlesen der Modellliste nur simuliert; der Bestand bleibt gleich."
            }
        }
    }

    /// Beispielliste statt der Ausgabe eines echten `llama-server`.
    pub(super) fn sample_llama_options(self) -> Option<Vec<ParamSpec>> {
        match self {
            Self::Live => None,
            Self::Simulation => Some(parse_llama_help(include_str!("llama_help.txt"))),
        }
    }

    /// VRAM-Bedarf eines Modells. Die Beispieldateien sind nur Platzhalter,
    /// deshalb stammt die Größe in der Simulation aus den Modelldaten.
    pub(super) fn vram_need(self, id: &str, local: &hf::LocalModel) -> Option<hf::VramNeed> {
        const CONTEXT: u64 = 1024 * 1024 * 1024;
        match self {
            Self::Live => hf::local_vram_need(local),
            Self::Simulation => {
                crate::simulation::simulated_model_bytes(id).map(|file_bytes| hf::VramNeed {
                    file_bytes,
                    required_bytes: file_bytes + CONTEXT + hf::VRAM_RESERVE,
                    with_context: true,
                })
            }
        }
    }

    /// Startet den Download-Worker; Fortschritt und Ergebnis kommen in beiden
    /// Fällen über dieselben Ereignisse.
    pub(super) fn spawn_download(
        self,
        sender: Sender<WorkerEvent>,
        seq: u64,
        plan: DownloadPlan,
        cancel: Arc<AtomicBool>,
        token: Option<String>,
    ) -> Result<(), String> {
        match self {
            Self::Live => spawn_hf_download(sender, seq, plan, cancel, token),
            Self::Simulation => spawn_simulated_download(sender, seq, plan, cancel),
        }
    }
}

//! Die simulierten Modelle: gemeinsame Grundlage für Router und Beispieldateien.

use super::*;

/// Kontextgröße in Beispieldateien und Telemetrie.
pub(super) const SIMULATED_CONTEXT: u64 = 16384;

pub(super) struct ModelSpec {
    /// Model-ID; zugleich Ordnername, damit das Löschen wie im echten Betrieb geht.
    pub(super) id: &'static str,
    pub(super) aliases: &'static [&'static str],
    pub(super) name: &'static str,
    pub(super) initial_state: ModelState,
    /// Platzhalterdateien; die erste ist das Modell, `mmproj-*` der Projektor.
    pub(super) files: &'static [&'static str],
}

pub(super) const MODELS: [ModelSpec; 3] = [
    ModelSpec {
        id: "sim-qwen3-8b",
        aliases: &["qwen"],
        name: "Qwen3 8B (Simulation)",
        initial_state: ModelState::Unloaded,
        files: &["sim-qwen3-8b-Q4_K_M.gguf"],
    },
    ModelSpec {
        id: "sim-llama-70b",
        aliases: &["llama"],
        name: "Llama 70B (Simulation)",
        initial_state: ModelState::Unloaded,
        files: &[
            "sim-llama-70b-Q4_K_M-00001-of-00002.gguf",
            "sim-llama-70b-Q4_K_M-00002-of-00002.gguf",
        ],
    },
    ModelSpec {
        id: "sim-gemma-27b",
        aliases: &[],
        name: "Gemma 27B (Simulation)",
        initial_state: ModelState::Downloaded,
        files: &["sim-gemma-27b-Q5_K_M.gguf", "mmproj-sim-gemma-27b.gguf"],
    },
];

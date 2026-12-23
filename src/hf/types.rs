//! Datentypen für Suche, Dateilisten, Fortschritt und Downloadplan.

use super::*;

/// Zugangsbeschränkung eines Repositories.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Gate {
    /// Zugang sofort nach Zustimmung auf der Webseite.
    Auto,
    /// Der Anbieter gibt jeden Zugang von Hand frei.
    Manual,
    /// Beschränkt, ohne Angabe der Art.
    Unspecified,
}

/// Repository-Metadaten aus der HuggingFace-Suche. Alles außer `id` ist
/// optional; leere Werte bedeuten „keine Angabe“.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RepoSummary {
    pub id: String,
    pub pipeline_tag: Option<String>,
    pub library_name: Option<String>,
    pub tags: Vec<String>,
    pub downloads: Option<u64>,
    pub likes: Option<u64>,
    pub gated: Option<Gate>,
    pub private: bool,
    pub author: Option<String>,
    pub architecture: Option<String>,
    /// Anzahl der Modellparameter.
    pub parameters: Option<u64>,
    /// Ein Wert je Repository; einzelne Dateien können abweichen.
    pub context_length: Option<u64>,
    /// Ob die Chat-Vorlage Tools vorsieht; `None` ohne Vorlage.
    pub supports_tools: Option<bool>,
    /// Quantisierungen laut Dateinamen, sortiert und ohne Dubletten.
    pub quantizations: Vec<String>,
    pub has_mmproj: bool,
    /// MTP laut Dateinamen, eingebaut oder als eigene Datei.
    pub has_mtp: bool,
    pub license: Option<String>,
    pub languages: Vec<String>,
    pub base_models: Vec<String>,
    pub downloads_all_time: Option<u64>,
    /// Datum als `JJJJ-MM-TT`.
    pub created: Option<String>,
    pub modified: Option<String>,
}

impl RepoSummary {
    /// Kompakte Kurzinfo für die Trefferliste.
    pub fn short_info(&self) -> String {
        let mut parts = Vec::new();
        if let Some(library) = &self.library_name {
            parts.push(library.clone());
        }
        if let Some(pipeline) = &self.pipeline_tag {
            parts.push(pipeline.clone());
        }
        if self.gated.is_some() {
            parts.push("gated".to_owned());
        }
        if self.private {
            parts.push("privat".to_owned());
        }
        if let Some(downloads) = self.downloads {
            parts.push(format!("{downloads} Downloads"));
        }
        if let Some(likes) = self.likes {
            parts.push(format!("{likes} Likes"));
        }
        if !self.tags.is_empty() {
            let tags = self
                .tags
                .iter()
                .take(4)
                .cloned()
                .collect::<Vec<_>>()
                .join(", ");
            parts.push(format!("Tags: {tags}"));
        }
        parts.join(" · ")
    }
}

/// Eine Datei im Repository samt Größe und optionaler SHA256-Prüfsumme.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteFile {
    /// Pfad im Repository (nur einfache Dateinamen im Wurzelverzeichnis).
    pub path: String,
    /// Dateiname ohne Verzeichnisanteile.
    pub file_name: String,
    pub size: u64,
    pub sha256: Option<String>,
}

/// Ob und womit mehrere Token vorhergesagt werden (MTP, schnellere Antworten).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum MtpChoice {
    #[default]
    Off,
    /// Die Schichten stecken in der Modelldatei.
    BuiltIn,
    /// Eigene Datei neben dem Modell.
    File(RemoteFile),
}

impl MtpChoice {
    pub fn file(&self) -> Option<&RemoteFile> {
        match self {
            Self::File(file) => Some(file),
            Self::Off | Self::BuiltIn => None,
        }
    }
}

/// Zusammengefasste GGUF-Quantisierung (bei Shards als eine Auswahl).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Quantization {
    /// Anzeigename ohne `.gguf` und ohne Shard-Suffix.
    pub name: String,
    /// Dateien in Shard-Reihenfolge (bei Einzeldatei genau eine).
    pub files: Vec<RemoteFile>,
    pub total_size: u64,
    pub shards: u32,
    /// Enthält eigene MTP-Schichten.
    pub built_in_mtp: bool,
}

impl Quantization {
    pub fn first_file(&self) -> Option<&RemoteFile> {
        self.files.first()
    }
}

/// Dateiliste eines Repositories: Quantisierungen und optionale Zusatzdateien.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepoFiles {
    pub repo: String,
    pub quantizations: Vec<Quantization>,
    /// Optionale mmproj-Dateien, getrennt von den Quantisierungen.
    pub mmproj_files: Vec<RemoteFile>,
    /// Separate MTP-Dateien, kleinste zuerst.
    pub mtp_files: Vec<RemoteFile>,
    pub hf_context_length: Option<u64>,
    /// Kopf der ersten Quantisierung samt Repository-Pfad der gelesenen Datei.
    pub header: Option<(String, Box<GgufHeader>)>,
}

impl RepoFiles {
    /// Mögliche MTP-Einstellungen für `quant`, die empfohlene zuerst: eingebaut,
    /// dann separate Dateien, zuletzt aus.
    pub fn mtp_options(&self, quant: &Quantization) -> Vec<MtpChoice> {
        let built_in = quant.built_in_mtp.then_some(MtpChoice::BuiltIn);
        built_in
            .into_iter()
            .chain(self.mtp_files.iter().cloned().map(MtpChoice::File))
            .chain([MtpChoice::Off])
            .collect()
    }

    /// `wanted`, falls für `quant` möglich, sonst die empfohlene Einstellung.
    pub fn mtp_choice(&self, quant: &Quantization, wanted: Option<&MtpChoice>) -> MtpChoice {
        let mut options = self.mtp_options(quant);
        match wanted {
            Some(wanted) if options.contains(wanted) => wanted.clone(),
            _ => options.swap_remove(0),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Preflight,
    Downloading,
    Verifying,
    Registering,
}

impl Phase {
    pub fn label(self) -> &'static str {
        match self {
            Self::Preflight => "Vorprüfung",
            Self::Downloading => "Download",
            Self::Verifying => "Prüfung",
            Self::Registering => "Registrierung",
        }
    }
}

/// Fortschritt eines laufenden Downloads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DownloadProgress {
    pub phase: Phase,
    /// Nullbasierter Index der aktuellen Datei.
    pub file_index: usize,
    pub file_count: usize,
    pub file_name: String,
    pub file_done: u64,
    pub file_total: u64,
    pub overall_done: u64,
    pub overall_total: u64,
}

/// Fehler eines Downloads mit Phase und Ursache (ohne Token/Dateiinhalte).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DownloadError {
    pub phase: Phase,
    pub message: String,
}

impl DownloadError {
    pub(super) fn new(phase: Phase, message: impl Into<String>) -> Self {
        Self {
            phase,
            message: message.into(),
        }
    }
}

impl std::fmt::Display for DownloadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "Fehler in Phase {}: {}",
            self.phase.label(),
            self.message
        )
    }
}

/// Erfolgreich geprüfte und registrierte Dateien.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DownloadOutcome {
    pub model_id: String,
    pub display_name: String,
    pub model_path: PathBuf,
    pub mmproj_path: Option<PathBuf>,
    pub verified_files: Vec<PathBuf>,
    /// Hinweis zur Router-Nutzung; DeepThought startet den Router nicht neu.
    pub router_hint: String,
}

/// Konkreter Download- und Registrierungsplan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DownloadPlan {
    pub repo: String,
    pub model_id: String,
    pub display_name: String,
    pub context_limit: u64,
    pub output_limit: u64,
    pub models_dir: PathBuf,
    pub models_ini: PathBuf,
    pub opencode_jsonc: PathBuf,
    /// Provider-Schlüssel in `opencode.jsonc` (`/provider/<Name>/models/<ID>`).
    pub opencode_provider: String,
    /// Quantisierungsdateien in Shard-Reihenfolge.
    pub files: Vec<RemoteFile>,
    pub mmproj: Option<RemoteFile>,
    pub mtp: MtpChoice,
}

impl DownloadPlan {
    pub fn all_files(&self) -> Vec<&RemoteFile> {
        self.files
            .iter()
            .chain(self.mmproj.iter())
            .chain(self.mtp.file())
            .collect()
    }

    pub fn target_dir(&self) -> PathBuf {
        self.models_dir.join(&self.model_id)
    }
}

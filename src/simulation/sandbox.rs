//! Wegwerf-Verzeichnis mit Beispieldateien.

use super::*;

/// Wegwerf-Verzeichnis mit Beispiel-`models.ini`, -`opencode.jsonc` und
/// Platzhalterdateien für die TUI im Simulationsmodus.
///
/// Die TUI bearbeitet und löscht darin wirklich; echte Dateien werden nicht
/// berührt. Beim Verwerfen wird das Verzeichnis entfernt.
pub struct SimulationSandbox {
    pub(super) root: PathBuf,
}

impl SimulationSandbox {
    /// Legt das Verzeichnis unter dem temporären Systemverzeichnis an.
    pub fn create() -> io::Result<Self> {
        Self::create_in(&std::env::temp_dir())
    }

    pub(super) fn create_in(parent: &Path) -> io::Result<Self> {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|elapsed| elapsed.as_nanos())
            .unwrap_or_default();
        let root = parent.join(format!(
            "deepthought-simulation-{}-{nanos}",
            std::process::id()
        ));
        // Schlägt fehl, wenn der Pfad schon existiert: nie Vorhandenes übernehmen.
        fs::DirBuilder::new().mode(0o700).create(&root)?;
        let sandbox = Self { root };
        sandbox.populate()?;
        Ok(sandbox)
    }

    pub fn models_dir(&self) -> PathBuf {
        self.root.join("models")
    }

    pub fn opencode_jsonc(&self) -> PathBuf {
        self.root.join("opencode.jsonc")
    }

    fn populate(&self) -> io::Result<()> {
        let models_dir = self.models_dir();
        fs::create_dir(&models_dir)?;

        let mut ini = String::from(
            "; Beispieldatei des Simulationsmodus; wird beim Beenden gelöscht.\n\
             version = 1\n\n\
             [*]\n\
             n-gpu-layers = 99\n\
             flash-attn = on\n",
        );
        let mut entries = Vec::new();
        for ModelSpec {
            id, name, files, ..
        } in &MODELS
        {
            let dir = models_dir.join(id);
            fs::create_dir(&dir)?;
            for file in *files {
                fs::write(
                    dir.join(file),
                    "Simulationsmodus: keine echte GGUF-Datei.\n",
                )?;
            }
            ini.push_str(&format!(
                "\n[{id}]\nmodel = {}\nctx-size = {SIMULATED_CONTEXT}\ntemp = 0.7\n",
                dir.join(files[0]).display()
            ));
            if let Some(mmproj) = files.iter().find(|file| file.starts_with("mmproj")) {
                ini.push_str(&format!("mmproj = {}\n", dir.join(mmproj).display()));
            }
            entries.push(format!(
                "        \"{id}\": {{\n          \"name\": \"{name}\",\n          \"limit\": {{ \"context\": {SIMULATED_CONTEXT}, \"output\": 4096 }}\n        }}"
            ));
        }
        fs::write(models_dir.join("models.ini"), ini)?;

        let opencode = format!(
            "{{\n  // Beispieldatei des Simulationsmodus; wird beim Beenden gelöscht.\n  \"provider\": {{\n    \"DeepThought\": {{\n      \"name\": \"DeepThought (Simulation)\",\n      \"options\": {{ \"baseURL\": \"http://simulation.invalid/v1\" }},\n      \"models\": {{\n{}\n      }}\n    }}\n  }}\n}}\n",
            entries.join(",\n")
        );
        fs::write(self.opencode_jsonc(), opencode)
    }
}

impl Drop for SimulationSandbox {
    fn drop(&mut self) {
        // Aufräumen ohne Fehlerweg: liegen bleiben höchstens Beispieldateien.
        let _ = fs::remove_dir_all(&self.root);
    }
}

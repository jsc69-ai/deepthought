//! Geschätzter VRAM-Bedarf der eingetragenen Modelle.

use super::*;
use std::collections::BTreeMap;

pub(in crate::tui) type ModelNeeds = BTreeMap<String, hf::VramNeed>;

/// Liest Dateigrößen und GGUF-Köpfe im Hintergrund.
pub(in crate::tui) fn spawn_model_needs(
    sender: Sender<WorkerEvent>,
    seq: u64,
    mode: RunMode,
    models: Vec<(String, hf::LocalModel)>,
) -> Result<(), String> {
    spawn_worker("model-needs", "Speicherbedarf", move || {
        let needs = models
            .into_iter()
            .filter_map(|(id, local)| Some((id.clone(), mode.vram_need(&id, &local)?)))
            .collect();
        let _ = sender.send(WorkerEvent::ModelNeeds { seq, needs });
    })
}

impl ConfigState {
    /// Liefert nach jedem Einlesen der Dateien einmal, was zu schätzen ist.
    pub(in crate::tui) fn take_needs_request(&mut self) -> Option<(u64, LocalModels)> {
        if !std::mem::take(&mut self.needs_due) {
            return None;
        }
        self.needs_seq = self.needs_seq.wrapping_add(1);
        Some((self.needs_seq, self.local_models()))
    }

    pub(in crate::tui) fn apply_needs(&mut self, seq: u64, needs: ModelNeeds) {
        if seq == self.needs_seq {
            self.needs = needs;
        }
    }

    fn local_models(&self) -> LocalModels {
        let entries: Vec<&models_ini::Entry> = self
            .models
            .entries
            .iter()
            .filter_map(|entry| match entry {
                ConfigEntry::Models(entry) => Some(entry),
                ConfigEntry::Opencode(_) => None,
            })
            .collect();
        let value = |section: &str, names: &[&str]| {
            // Die Sektion des Modells geht vor `[*]`.
            [section, "*"].iter().find_map(|section| {
                entries
                    .iter()
                    .find(|entry| entry.section == *section && names.contains(&&*entry.key))
                    .and_then(|entry| entry.value.as_deref())
            })
        };
        let mut models: LocalModels = Vec::new();
        for entry in &entries {
            let id = &entry.section;
            if id == "*" || models.iter().any(|(known, _)| known == id) {
                continue;
            }
            let Some(local) = hf::LocalModel::from_options(|names| value(id, names)) else {
                continue;
            };
            models.push((id.clone(), local));
        }
        models
    }
}

type LocalModels = Vec<(String, hf::LocalModel)>;

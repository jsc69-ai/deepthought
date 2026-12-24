//! Entfernen eines Modells: Einträge in `models.ini` und `opencode.jsonc` sowie
//! die Dateien unter `<models_dir>/<Model-ID>/`.
//!
//! Gelöscht werden Dateien ausschließlich im Ordner `<models_dir>/<Model-ID>/`,
//! der genau so heißt wie die Model-ID (Layout des TUI-Downloads). Liegen die
//! Modelldateien woanders (etwa lose in `models_dir`), werden nur die Einträge
//! entfernt. Reihenfolge: Einträge zuerst (mit Rollback von `models.ini`), danach
//! die Dateien; Fehlschläge nennen Phase und Zustand und verschweigen nichts.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::app::{RouterBackend, Snapshot};
use crate::edit::{read_text, write_text_preserving_format};
use crate::hf;
use crate::{models_ini, opencode};

const INI_LABEL: &str = "models.ini";
const JSON_LABEL: &str = "opencode.jsonc";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemovalFile {
    pub path: PathBuf,
    pub size: u64,
}

/// Geprüfter Plan; enthält die gelesenen Dateiinhalte für die Prüfung auf
/// externe Änderungen vor der Ausführung.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemovalPlan {
    pub model_id: String,
    pub models_ini: PathBuf,
    pub opencode_jsonc: PathBuf,
    pub models_content: String,
    pub opencode_content: String,
    pub remove_ini_section: bool,
    /// Pointer der Modelleinträge in `opencode.jsonc` (je Provider).
    pub opencode_pointers: Vec<String>,
    /// Zu löschender Modellordner, falls vorhanden und sicher.
    pub model_dir: Option<PathBuf>,
    pub files: Vec<RemovalFile>,
    /// Hinweise, etwa warum keine Dateien gelöscht werden.
    pub notes: Vec<String>,
}

impl RemovalPlan {
    pub fn total_bytes(&self) -> u64 {
        self.files.iter().map(|file| file.size).sum()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RemovalOutcome {
    pub removed_ini_section: bool,
    pub removed_pointers: usize,
    pub removed_files: usize,
    pub removed_dir: bool,
    pub freed_bytes: u64,
    /// Nicht fatale Probleme (zum Beispiel nicht löschbare Dateien).
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemovalError {
    pub phase: &'static str,
    pub message: String,
}

impl std::fmt::Display for RemovalError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.phase, self.message)
    }
}

fn error(phase: &'static str, message: impl Into<String>) -> RemovalError {
    RemovalError {
        phase,
        message: message.into(),
    }
}

fn unescape(segment: &str) -> String {
    segment.replace("~1", "/").replace("~0", "~")
}

/// Pointer der Modelleinträge unterhalb von `/providers/*/models/<ID>` und
/// `/provider/*/models/<ID>`.
pub(crate) fn model_pointers(content: &str, model_id: &str) -> Result<Vec<String>, String> {
    let entries = opencode::list_entries(content, JSON_LABEL).map_err(|e| e.to_string())?;
    let mut pointers: Vec<String> = Vec::new();
    for entry in entries {
        let segments: Vec<&str> = entry.pointer.split('/').collect();
        if segments.len() >= 5
            && segments[0].is_empty()
            && matches!(segments[1], "providers" | "provider")
            && segments[3] == "models"
            && unescape(segments[4]) == model_id
        {
            let prefix = segments[..5].join("/");
            if !pointers.contains(&prefix) {
                pointers.push(prefix);
            }
        }
    }
    Ok(pointers)
}

/// Prüft den Modellordner und liefert dessen Dateien (nur reguläre Dateien).
fn inspect_model_dir(
    models_dir: &Path,
    model_id: &str,
) -> Result<Option<(PathBuf, Vec<RemovalFile>)>, String> {
    let root = fs::canonicalize(models_dir)
        .map_err(|e| format!("models_dir '{}' nicht lesbar: {e}", models_dir.display()))?;
    let candidate = root.join(model_id);
    let metadata = match fs::symlink_metadata(&candidate) {
        Ok(metadata) => metadata,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("Modellordner nicht lesbar: {e}")),
    };
    if metadata.file_type().is_symlink() || !metadata.is_dir() {
        return Err(format!(
            "'{}' ist kein regulärer Ordner (Link oder Datei); wird nicht gelöscht.",
            candidate.display()
        ));
    }
    let mut files = Vec::new();
    let entries =
        fs::read_dir(&candidate).map_err(|e| format!("Modellordner nicht lesbar: {e}"))?;
    for entry in entries {
        let entry = entry.map_err(|e| format!("Modellordner nicht lesbar: {e}"))?;
        let meta =
            fs::symlink_metadata(entry.path()).map_err(|e| format!("Datei nicht lesbar: {e}"))?;
        if !meta.is_file() {
            return Err(format!(
                "Modellordner '{}' enthält Unterordner oder Links; bitte manuell aufräumen.",
                candidate.display()
            ));
        }
        files.push(RemovalFile {
            path: entry.path(),
            size: meta.len(),
        });
    }
    files.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(Some((candidate, files)))
}

/// Löst einen Pfad auf; fehlt die Datei selbst, wird ihr Ordner aufgelöst.
fn resolved_path(path: &Path) -> Option<PathBuf> {
    fs::canonicalize(path).ok().or_else(|| {
        let parent = fs::canonicalize(path.parent()?).ok()?;
        Some(parent.join(path.file_name()?))
    })
}

/// Zeigt `value` in den Modellordner? `dir` ist aufgelöst, `value` stammt aus
/// `models.ini` und kann über Links führen (etwa ein verlinktes `models_dir`).
fn points_into(value: &str, dir: &Path) -> bool {
    let path = Path::new(value);
    path.is_absolute()
        && resolved_path(path)
            .as_deref()
            .unwrap_or(path)
            .starts_with(dir)
}

/// Könnte ein relativer Pfad eine Datei des Modellordners meinen? Er gilt ab dem
/// Arbeitsverzeichnis des Routers, das hier unbekannt ist. Deshalb genügt ein
/// gleicher Dateiname; im Zweifel wird nicht gelöscht.
fn may_point_into(value: &str, dir: &Path, files: &[RemovalFile]) -> bool {
    let path = Path::new(value);
    if path.is_absolute() {
        return false;
    }
    let same_name = path
        .file_name()
        .is_some_and(|name| files.iter().any(|file| file.path.file_name() == Some(name)));
    // Der Ordnername allein ist kein Dateiverweis (etwa `alias = <Model-ID>`).
    same_name
        || dir
            .parent()
            .and_then(|root| resolved_path(&root.join(path)))
            .is_some_and(|resolved| resolved != dir && resolved.starts_with(dir))
}

/// Baut und prüft den Löschplan. `active` ist wahr, wenn der Router das Modell
/// geladen hat oder gerade lädt.
pub fn plan_removal(
    model_id: &str,
    active: bool,
    models_dir: &Path,
    models_ini_path: &Path,
    opencode_path: &Path,
) -> Result<RemovalPlan, String> {
    if active {
        return Err(format!(
            "Modell '{model_id}' ist geladen oder wird geladen; bitte zuerst entladen."
        ));
    }
    if !hf::is_valid_model_id(model_id) {
        return Err(format!(
            "Model-ID '{model_id}' ist für das sichere Löschen nicht geeignet."
        ));
    }
    let models_content = read_text(models_ini_path, INI_LABEL).map_err(|e| e.to_string())?;
    let opencode_content = read_text(opencode_path, JSON_LABEL).map_err(|e| e.to_string())?;

    let has_section = models_ini::section_exists(&models_content, INI_LABEL, model_id)
        .map_err(|e| e.to_string())?;
    let pointers = model_pointers(&opencode_content, model_id)?;
    if !has_section && pointers.is_empty() {
        return Err(format!(
            "Für '{model_id}' gibt es weder einen Eintrag in models.ini noch in opencode.jsonc."
        ));
    }

    let mut notes = Vec::new();
    let mut model_dir = None;
    let mut files = Vec::new();
    if let Some((dir, found)) = inspect_model_dir(models_dir, model_id)? {
        // Verweist der Eintrag auf einen Pfad außerhalb des Modellordners?
        let model_value = if has_section {
            models_ini::get(&models_content, INI_LABEL, model_id, "model").ok()
        } else {
            None
        };
        let inside = model_value
            .as_deref()
            .is_none_or(|value| points_into(value, &dir));
        if !inside {
            notes.push(format!(
                "Der Eintrag verweist auf Dateien außerhalb von '{}'; es werden keine Dateien gelöscht.",
                dir.display()
            ));
        } else {
            // Andere Sektionen dürfen keine Dateien dieses Ordners verwenden.
            let entries =
                models_ini::list_entries(&models_content, INI_LABEL).map_err(|e| e.to_string())?;
            for entry in entries {
                if entry.section == model_id {
                    continue;
                }
                let Some(value) = &entry.value else {
                    continue;
                };
                if points_into(value, &dir) {
                    return Err(format!(
                        "Dateien in '{}' werden auch von Sektion '{}' verwendet.",
                        dir.display(),
                        entry.section
                    ));
                }
                if may_point_into(value, &dir, &found) {
                    return Err(format!(
                        "Sektion '{}' verweist bei '{}' mit einem relativen Pfad möglicherweise auf Dateien in '{}'; bitte dort einen absoluten Pfad eintragen.",
                        entry.section,
                        entry.key,
                        dir.display()
                    ));
                }
            }
            model_dir = Some(dir);
            files = found;
        }
    } else {
        notes.push(format!(
            "Kein Modellordner '{}/{}' vorhanden; es werden nur Einträge entfernt.",
            models_dir.display(),
            model_id
        ));
    }

    Ok(RemovalPlan {
        model_id: model_id.to_owned(),
        models_ini: models_ini_path.to_path_buf(),
        opencode_jsonc: opencode_path.to_path_buf(),
        models_content,
        opencode_content,
        remove_ini_section: has_section,
        opencode_pointers: pointers,
        model_dir,
        files,
        notes,
    })
}

/// Lehnt ab, wenn das Modell aktiv ist oder der Zustand nicht sicher bekannt ist.
fn ensure_inactive(snapshot: &Snapshot, model_id: &str) -> Result<(), RemovalError> {
    const PHASE: &str = "Zustandsprüfung";
    if snapshot.has_unknown_states() {
        return Err(error(
            PHASE,
            "Router meldet unbekannte Modellzustände; nichts wurde gelöscht.",
        ));
    }
    if snapshot
        .model(model_id)
        .is_some_and(|model| model.state.is_active())
    {
        return Err(error(
            PHASE,
            format!(
                "Modell '{model_id}' ist inzwischen geladen oder wird geladen; bitte zuerst entladen, nichts wurde gelöscht."
            ),
        ));
    }
    Ok(())
}

/// Fragt den Router unmittelbar vor dem Löschen erneut ab und führt den Plan nur
/// aus, wenn das Modell nachweislich nicht aktiv ist. Der Aufrufer hält dabei die
/// Wechselsperre, damit kein eigener Wechsel dazwischenkommt.
pub fn execute_removal_if_inactive<B: RouterBackend + ?Sized>(
    backend: &B,
    plan: &RemovalPlan,
) -> Result<RemovalOutcome, RemovalError> {
    let snapshot = backend.fetch_snapshot().map_err(|e| {
        error(
            "Zustandsprüfung",
            format!("Router-Status nicht abrufbar ({e}); nichts wurde gelöscht."),
        )
    })?;
    ensure_inactive(&snapshot, &plan.model_id)?;
    execute_removal(plan)
}

/// Führt den Plan aus. Nach einem Fehler in der Eintragsphase bleibt
/// `models.ini` unverändert (Rollback); Dateien werden erst danach gelöscht.
pub fn execute_removal(plan: &RemovalPlan) -> Result<RemovalOutcome, RemovalError> {
    let models_now =
        read_text(&plan.models_ini, INI_LABEL).map_err(|e| error("Prüfung", e.to_string()))?;
    let opencode_now =
        read_text(&plan.opencode_jsonc, JSON_LABEL).map_err(|e| error("Prüfung", e.to_string()))?;
    if models_now != plan.models_content || opencode_now != plan.opencode_content {
        return Err(error(
            "Prüfung",
            "models.ini oder opencode.jsonc wurde extern geändert; nichts wurde gelöscht.",
        ));
    }

    let mut updated_models = models_now.clone();
    if plan.remove_ini_section {
        updated_models = models_ini::remove_section(&models_now, INI_LABEL, &plan.model_id)
            .map_err(|e| error("Einträge", e.to_string()))?;
    }
    let mut updated_opencode = opencode_now.clone();
    for pointer in &plan.opencode_pointers {
        updated_opencode = opencode::unset(&updated_opencode, JSON_LABEL, pointer)
            .map_err(|e| error("Einträge", e.to_string()))?;
    }

    let mut outcome = RemovalOutcome::default();
    if updated_models != models_now {
        write_text_preserving_format(&plan.models_ini, INI_LABEL, &models_now, &updated_models)
            .map_err(|e| error("models.ini schreiben", e.to_string()))?;
        outcome.removed_ini_section = true;
    }
    if updated_opencode != opencode_now {
        if let Err(e) = write_text_preserving_format(
            &plan.opencode_jsonc,
            JSON_LABEL,
            &opencode_now,
            &updated_opencode,
        ) {
            let rollback = if outcome.removed_ini_section {
                match write_text_preserving_format(
                    &plan.models_ini,
                    INI_LABEL,
                    &updated_models,
                    &models_now,
                ) {
                    Ok(_) => "models.ini wurde zurückgesetzt.",
                    Err(_) => "models.ini konnte NICHT zurückgesetzt werden (Eintrag fehlt).",
                }
            } else {
                "models.ini war unverändert."
            };
            return Err(error(
                "opencode.jsonc schreiben",
                format!("{e} {rollback} Es wurden keine Dateien gelöscht."),
            ));
        }
        outcome.removed_pointers = plan.opencode_pointers.len();
    }

    if let Some(dir) = &plan.model_dir {
        // Frisch prüfen: keine Links, keine neuen Unterordner.
        match inspect_dir_again(dir) {
            Ok(files) => {
                for file in files {
                    match fs::remove_file(&file.path) {
                        Ok(()) => {
                            outcome.removed_files += 1;
                            outcome.freed_bytes += file.size;
                        }
                        Err(e) => outcome.warnings.push(format!(
                            "Datei '{}' nicht gelöscht: {e}",
                            file.path.display()
                        )),
                    }
                }
                match fs::remove_dir(dir) {
                    Ok(()) => outcome.removed_dir = true,
                    Err(e) => outcome
                        .warnings
                        .push(format!("Ordner '{}' nicht entfernt: {e}", dir.display())),
                }
            }
            Err(message) => outcome.warnings.push(message),
        }
    }
    Ok(outcome)
}

fn inspect_dir_again(dir: &Path) -> Result<Vec<RemovalFile>, String> {
    let metadata = fs::symlink_metadata(dir).map_err(|e| format!("Ordner nicht lesbar: {e}"))?;
    if metadata.file_type().is_symlink() || !metadata.is_dir() {
        return Err(format!(
            "'{}' ist kein regulärer Ordner mehr; Dateien bleiben.",
            dir.display()
        ));
    }
    let mut files = Vec::new();
    for entry in fs::read_dir(dir).map_err(|e| format!("Ordner nicht lesbar: {e}"))? {
        let entry = entry.map_err(|e| format!("Ordner nicht lesbar: {e}"))?;
        let meta =
            fs::symlink_metadata(entry.path()).map_err(|e| format!("Datei nicht lesbar: {e}"))?;
        if !meta.is_file() {
            return Err(format!(
                "'{}' enthält inzwischen Unterordner oder Links; Dateien bleiben.",
                dir.display()
            ));
        }
        files.push(RemovalFile {
            path: entry.path(),
            size: meta.len(),
        });
    }
    Ok(files)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{BackendError, ModelEntry, ModelState};
    use tempfile::TempDir;

    struct Setup {
        _dir: TempDir,
        models_dir: PathBuf,
        ini: PathBuf,
        json: PathBuf,
    }

    fn setup() -> Setup {
        let dir = TempDir::new().unwrap();
        let models_dir = dir.path().join("models");
        fs::create_dir_all(models_dir.join("alpha")).unwrap();
        fs::write(models_dir.join("alpha/alpha.gguf"), b"12345").unwrap();
        fs::write(models_dir.join("alpha/mmproj.gguf"), b"123").unwrap();
        fs::create_dir_all(models_dir.join("other")).unwrap();
        fs::write(models_dir.join("other/other.gguf"), b"9").unwrap();
        fs::write(models_dir.join("loose.gguf"), b"7").unwrap();
        let ini = models_dir.join("models.ini");
        fs::write(
            &ini,
            format!(
                "; kopf\n[*]\nc = 1\n\n[alpha]\nmodel = {m}/alpha/alpha.gguf\nmmproj = {m}/alpha/mmproj.gguf\n\n[other]\nmodel = {m}/other/other.gguf\n\n[loose]\nmodel = {m}/loose.gguf\n",
                m = models_dir.display()
            ),
        )
        .unwrap();
        let json = dir.path().join("opencode.jsonc");
        fs::write(
            &json,
            "{\n  // bleibt\n  \"providers\": {\n    \"P\": {\n      \"models\": {\n        \"alpha\": { \"name\": \"Alpha\" },\n        \"other\": { \"name\": \"Other\" }\n      }\n    }\n  },\n  \"provider\": { \"q\": { \"models\": { \"alpha\": { \"name\": \"A2\" } } } }\n}\n",
        )
        .unwrap();
        Setup {
            _dir: dir,
            models_dir,
            ini,
            json,
        }
    }

    #[test]
    fn plan_lists_entries_files_and_refuses_active_or_unknown() {
        let s = setup();
        assert!(
            plan_removal("alpha", true, &s.models_dir, &s.ini, &s.json)
                .unwrap_err()
                .contains("entladen")
        );
        assert!(plan_removal("nix", false, &s.models_dir, &s.ini, &s.json).is_err());
        assert!(plan_removal("../x", false, &s.models_dir, &s.ini, &s.json).is_err());
        let plan = plan_removal("alpha", false, &s.models_dir, &s.ini, &s.json).unwrap();
        assert!(plan.remove_ini_section);
        assert_eq!(
            plan.opencode_pointers,
            vec!["/providers/P/models/alpha", "/provider/q/models/alpha"]
        );
        assert_eq!(plan.files.len(), 2);
        assert_eq!(plan.total_bytes(), 8);
    }

    #[test]
    fn execute_removes_entries_then_files_and_keeps_others() {
        let s = setup();
        let plan = plan_removal("alpha", false, &s.models_dir, &s.ini, &s.json).unwrap();
        let outcome = execute_removal(&plan).unwrap();
        assert!(outcome.removed_ini_section && outcome.removed_dir);
        assert_eq!(outcome.removed_pointers, 2);
        assert_eq!(outcome.removed_files, 2);
        assert!(outcome.warnings.is_empty());
        assert!(!s.models_dir.join("alpha").exists());
        assert!(s.models_dir.join("other/other.gguf").exists());
        let ini = fs::read_to_string(&s.ini).unwrap();
        assert!(!ini.contains("[alpha]") && ini.contains("[other]") && ini.contains("; kopf"));
        let json = fs::read_to_string(&s.json).unwrap();
        assert!(
            !json.contains("\"alpha\"") && json.contains("\"other\"") && json.contains("// bleibt")
        );
    }

    #[test]
    fn loose_files_and_missing_dir_only_remove_entries() {
        let s = setup();
        let plan = plan_removal("loose", false, &s.models_dir, &s.ini, &s.json).unwrap();
        assert!(plan.files.is_empty() && plan.model_dir.is_none());
        assert!(!plan.notes.is_empty());
        execute_removal(&plan).unwrap();
        assert!(s.models_dir.join("loose.gguf").exists());
        assert!(!fs::read_to_string(&s.ini).unwrap().contains("[loose]"));
    }

    #[test]
    fn external_change_and_shared_files_abort_without_changes() {
        let s = setup();
        let plan = plan_removal("alpha", false, &s.models_dir, &s.ini, &s.json).unwrap();
        fs::write(&s.ini, format!("{}; extern\n", plan.models_content)).unwrap();
        let before = fs::read_to_string(&s.ini).unwrap();
        let error = execute_removal(&plan).unwrap_err();
        assert_eq!(error.phase, "Prüfung");
        assert_eq!(fs::read_to_string(&s.ini).unwrap(), before);
        assert!(s.models_dir.join("alpha/alpha.gguf").exists());

        let s = setup();
        let shared = format!(
            "{}\n[user]\nmodel = {}/alpha/alpha.gguf\n",
            fs::read_to_string(&s.ini).unwrap(),
            s.models_dir.display()
        );
        fs::write(&s.ini, shared).unwrap();
        let error = plan_removal("alpha", false, &s.models_dir, &s.ini, &s.json).unwrap_err();
        assert!(error.contains("'user'"));
    }

    #[test]
    fn shared_files_are_found_through_linked_models_dir() {
        let s = setup();
        let link = s.models_dir.with_file_name("link");
        std::os::unix::fs::symlink(&s.models_dir, &link).unwrap();
        let through_link = |name: &str| link.join("alpha").join(name).display().to_string();

        // Eigene Einträge über den Link zählen weiterhin zum Modellordner.
        fs::write(
            &s.ini,
            format!("[alpha]\nmodel = {}\n", through_link("alpha.gguf")),
        )
        .unwrap();
        let plan = plan_removal("alpha", false, &link, &s.ini, &s.json).unwrap();
        assert_eq!(plan.files.len(), 2);

        // Eine andere Sektion über den Link, auch wenn deren Datei fehlt.
        for shared in ["mmproj.gguf", "fehlt.gguf"] {
            fs::write(
                &s.ini,
                format!(
                    "[alpha]\nmodel = {}\n[user]\nmmproj = {}\n",
                    through_link("alpha.gguf"),
                    through_link(shared)
                ),
            )
            .unwrap();
            let error = plan_removal("alpha", false, &link, &s.ini, &s.json).unwrap_err();
            assert!(error.contains("'user'"), "{error}");
        }
    }

    #[test]
    fn relative_paths_of_other_sections_block_deletion_when_in_doubt() {
        let s = setup();
        let base = fs::read_to_string(&s.ini).unwrap();
        let plan_with = |extra: &str| {
            fs::write(&s.ini, format!("{base}\n[user]\n{extra}\n")).unwrap();
            plan_removal("alpha", false, &s.models_dir, &s.ini, &s.json)
        };
        for shared in [
            "model = alpha/alpha.gguf",
            "model = ./models/alpha/alpha.gguf",
            "model = ../irgendwo/alpha/alpha.gguf",
            "model = alpha.gguf",
            "mmproj = alpha/mmproj.gguf",
            "model = other/../alpha/fehlt.gguf",
        ] {
            let error = plan_with(shared).unwrap_err();
            assert!(
                error.contains("'user'") && error.contains("relativen Pfad"),
                "{shared}: {error}"
            );
        }
        // Andere Dateien und Werte ohne Dateibezug blockieren nicht.
        for unrelated in [
            "model = other/other.gguf",
            "alias = alpha",
            "temp = 0.7",
            "jinja =",
        ] {
            let plan = plan_with(unrelated).unwrap_or_else(|e| panic!("{unrelated}: {e}"));
            assert_eq!(plan.files.len(), 2, "{unrelated}");
        }
        assert!(s.models_dir.join("alpha/alpha.gguf").exists());
    }

    struct FixedStatus(Result<ModelState, BackendError>);

    impl RouterBackend for FixedStatus {
        fn fetch_snapshot(&self) -> Result<Snapshot, BackendError> {
            self.0.clone().map(|state| {
                Snapshot::new(vec![ModelEntry {
                    id: "alpha".to_owned(),
                    aliases: Vec::new(),
                    state,
                    failed: false,
                    exit_code: None,
                }])
            })
        }

        fn reload_models(&self) -> Result<Snapshot, BackendError> {
            unreachable!("Löschen liest nicht selbst neu ein")
        }

        fn load_model(&self, _model_id: &str) -> Result<(), BackendError> {
            unreachable!("Löschen lädt nie")
        }

        fn unload_model(&self, _model_id: &str) -> Result<(), BackendError> {
            unreachable!("Löschen entlädt nie")
        }
    }

    #[test]
    fn removal_rechecks_router_state_and_keeps_everything_unless_inactive() {
        let s = setup();
        let plan = plan_removal("alpha", false, &s.models_dir, &s.ini, &s.json).unwrap();
        for status in [
            Ok(ModelState::Loaded),
            Ok(ModelState::Loading),
            Ok(ModelState::Sleeping),
            Ok(ModelState::Unknown("neu".to_owned())),
            Err(BackendError::Timeout("test".to_owned())),
        ] {
            let error = execute_removal_if_inactive(&FixedStatus(status), &plan).unwrap_err();
            assert_eq!(error.phase, "Zustandsprüfung");
            assert!(error.message.contains("nichts wurde gelöscht"));
            assert!(s.models_dir.join("alpha/alpha.gguf").exists());
            assert_eq!(fs::read_to_string(&s.ini).unwrap(), plan.models_content);
        }
        execute_removal_if_inactive(&FixedStatus(Ok(ModelState::Unloaded)), &plan).unwrap();
        assert!(!s.models_dir.join("alpha").exists());
    }

    #[cfg(unix)]
    #[test]
    fn symlinks_and_subdirectories_are_never_followed_or_deleted() {
        let s = setup();
        fs::create_dir(s.models_dir.join("alpha/sub")).unwrap();
        let error = plan_removal("alpha", false, &s.models_dir, &s.ini, &s.json).unwrap_err();
        assert!(error.contains("Unterordner"));
        fs::remove_dir(s.models_dir.join("alpha/sub")).unwrap();
        fs::remove_dir_all(s.models_dir.join("alpha")).unwrap();
        std::os::unix::fs::symlink(s.models_dir.join("other"), s.models_dir.join("alpha")).unwrap();
        let error = plan_removal("alpha", false, &s.models_dir, &s.ini, &s.json).unwrap_err();
        assert!(error.contains("kein regulärer Ordner"));
        assert!(s.models_dir.join("other/other.gguf").exists());
    }
}

//! Simulierter Modell-Download für den Dummy-Modus (`--dummy`).
//!
//! Der Download lädt nichts herunter, prüft keine Prüfsummen, schreibt keine
//! Datei und ändert weder `models.ini` noch `opencode.jsonc`. Der Fortschritt
//! wird über wenige Sekunden auf 100 % hochgezählt, damit die Oberfläche
//! ausprobiert werden kann. Alle Meldungen kennzeichnen den Lauf als Simulation.

use super::*;
use crate::hf::RemoteFile;

/// Gesamtdauer der simulierten Übertragung.
pub(super) const SIMULATED_TRANSFER: Duration = Duration::from_secs(4);
/// Anzahl der Fortschrittsschritte während der Übertragung.
const TRANSFER_STEPS: u32 = 40;
const VERIFY_DURATION: Duration = Duration::from_millis(500);
const REGISTER_DURATION: Duration = Duration::from_millis(300);

/// Hinweis für die Ergebnisansicht und Meldungen.
pub(super) const SIMULATION_ROUTER_HINT: &str =
    "SIMULATION: Router nicht geändert; im echten Modus würde hier ein Neuladen empfohlen.";

/// Startet die Simulation in einem Hintergrundthread und meldet Fortschritt und Ergebnis
/// über denselben Kanal wie ein echter Download.
pub(super) fn spawn_simulated_download(
    sender: Sender<WorkerEvent>,
    seq: u64,
    plan: DownloadPlan,
    cancel: Arc<AtomicBool>,
) -> Result<(), String> {
    thread::Builder::new()
        .name("deepthought-sim-download".to_owned())
        .spawn(move || {
            let tick = SIMULATED_TRANSFER / TRANSFER_STEPS;
            let result = run_simulated_download(&plan, &cancel, tick, &mut |progress| {
                let _ = sender.send(WorkerEvent::HfProgress { seq, progress });
            });
            let _ = sender.send(WorkerEvent::HfFinished { seq, result });
        })
        .map(|_| ())
        .map_err(|error| format!("Simulation konnte nicht gestartet werden: {error}"))
}

/// Eigentlicher Ablauf; `tick` ist für Tests verkürzbar.
pub(super) fn run_simulated_download(
    plan: &DownloadPlan,
    cancel: &AtomicBool,
    tick: Duration,
    progress: &mut dyn FnMut(DownloadProgress),
) -> Result<DownloadOutcome, DownloadError> {
    let files = plan.all_files();
    let file_count = files.len();
    let overall_total: u64 = files.iter().map(|file| file.size).sum();
    let abort = || DownloadError {
        phase: HfPhase::Downloading,
        message: "Simulation abgebrochen; es wurde nichts geschrieben.".to_owned(),
    };

    let mut report = |phase: HfPhase,
                      overall_done: u64,
                      index: usize,
                      name: &str,
                      file_done: u64,
                      file_total: u64| {
        progress(DownloadProgress {
            phase,
            file_index: index,
            file_count,
            file_name: name.to_owned(),
            file_done,
            file_total,
            overall_done,
            overall_total,
        });
    };

    report(HfPhase::Preflight, 0, 0, "", 0, 0);
    for step in 1..=TRANSFER_STEPS {
        if cancel.load(Ordering::Relaxed) {
            return Err(abort());
        }
        let overall_done = overall_total * u64::from(step) / u64::from(TRANSFER_STEPS);
        let (index, name, file_done, file_total) = file_position(&files, overall_done);
        report(
            HfPhase::Downloading,
            overall_done,
            index,
            &name,
            file_done,
            file_total,
        );
        thread::sleep(tick);
    }

    if cancel.load(Ordering::Relaxed) {
        return Err(abort());
    }
    let last_index = file_count.saturating_sub(1);
    let last_name = files
        .last()
        .map(|file| file.file_name.clone())
        .unwrap_or_default();
    report(
        HfPhase::Verifying,
        overall_total,
        last_index,
        &last_name,
        0,
        0,
    );
    thread::sleep(VERIFY_DURATION);

    report(
        HfPhase::Registering,
        overall_total,
        last_index,
        &last_name,
        0,
        0,
    );
    thread::sleep(REGISTER_DURATION);

    let target_dir = plan.target_dir();
    let model_path = files
        .first()
        .map(|file| target_dir.join(&file.file_name))
        .unwrap_or_else(|| target_dir.clone());
    let mmproj_path = plan
        .mmproj
        .as_ref()
        .map(|file| target_dir.join(&file.file_name));
    let verified_files = files
        .iter()
        .map(|file| target_dir.join(&file.file_name))
        .collect();
    Ok(DownloadOutcome {
        model_id: plan.model_id.clone(),
        display_name: plan.display_name.clone(),
        model_path,
        mmproj_path,
        verified_files,
        router_hint: SIMULATION_ROUTER_HINT.to_owned(),
    })
}

/// Ordnet einem Gesamtfortschritt die aktuelle Datei und ihren Teilfortschritt zu.
fn file_position(files: &[&RemoteFile], overall_done: u64) -> (usize, String, u64, u64) {
    let mut before = 0;
    for (index, file) in files.iter().enumerate() {
        let end = before + file.size;
        if overall_done < end || index + 1 == files.len() {
            let file_done = overall_done.saturating_sub(before).min(file.size);
            return (index, file.file_name.clone(), file_done, file.size);
        }
        before = end;
    }
    (0, String::new(), 0, 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(name: &str, size: u64) -> RemoteFile {
        RemoteFile {
            path: name.to_owned(),
            file_name: name.to_owned(),
            size,
            sha256: None,
        }
    }

    fn plan() -> DownloadPlan {
        DownloadPlan {
            repo: "synthetic/repo".to_owned(),
            model_id: "sim-model".to_owned(),
            display_name: "Sim".to_owned(),
            context_limit: 4096,
            output_limit: 4096,
            models_dir: PathBuf::from("/simulation/models"),
            models_ini: PathBuf::from("/simulation/models.ini"),
            opencode_jsonc: PathBuf::from("/simulation/opencode.jsonc"),
            opencode_provider: "DeepThought".to_owned(),
            files: vec![file("a-00001.gguf", 60), file("a-00002.gguf", 40)],
            mmproj: Some(file("mmproj.gguf", 10)),
        }
    }

    #[test]
    fn simulated_download_reports_monotone_progress_to_100_percent() {
        let mut seen = Vec::new();
        let cancel = AtomicBool::new(false);
        let outcome =
            run_simulated_download(&plan(), &cancel, Duration::ZERO, &mut |p| seen.push(p))
                .expect("Simulation erfolgreich");

        let transfer: Vec<_> = seen
            .iter()
            .filter(|p| p.phase == HfPhase::Downloading)
            .collect();
        assert_eq!(transfer.len(), TRANSFER_STEPS as usize);
        assert!(
            transfer
                .windows(2)
                .all(|w| w[0].overall_done <= w[1].overall_done)
        );
        let last = transfer.last().unwrap();
        assert_eq!(last.overall_done, last.overall_total);
        assert_eq!(last.overall_total, 110);
        assert!(seen.iter().any(|p| p.phase == HfPhase::Registering));

        assert_eq!(outcome.model_id, "sim-model");
        assert_eq!(outcome.verified_files.len(), 3);
        assert!(outcome.router_hint.starts_with("SIMULATION"));
    }

    #[test]
    fn simulated_download_switches_file_at_boundary() {
        let files_owned = [file("a", 60), file("b", 40)];
        let files: Vec<&RemoteFile> = files_owned.iter().collect();
        assert_eq!(file_position(&files, 30), (0, "a".to_owned(), 30, 60));
        assert_eq!(file_position(&files, 60), (1, "b".to_owned(), 0, 40));
        assert_eq!(file_position(&files, 100), (1, "b".to_owned(), 40, 40));
    }

    #[test]
    fn cancel_before_start_writes_nothing_and_reports_error() {
        let cancel = AtomicBool::new(true);
        let error = run_simulated_download(&plan(), &cancel, Duration::ZERO, &mut |_| {})
            .expect_err("Abbruch");
        assert_eq!(error.phase, HfPhase::Downloading);
        assert!(error.message.contains("Simulation"));
    }
}

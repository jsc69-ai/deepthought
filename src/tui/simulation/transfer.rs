//! Simulierte Übertragung eines Modell-Downloads.
//!
//! Der Download lädt nichts herunter, prüft keine Prüfsummen, schreibt keine
//! Datei und ändert weder `models.ini` noch `opencode.jsonc`. Der Fortschritt
//! wird über wenige Sekunden auf 100 % hochgezählt, damit die Oberfläche
//! ausprobiert werden kann. Alle Meldungen kennzeichnen den Lauf als Simulation.

use super::*;

/// Gesamtdauer der simulierten Übertragung.
const SIMULATED_TRANSFER: Duration = Duration::from_secs(4);
/// Anzahl der Fortschrittsschritte während der Übertragung.
pub(super) const TRANSFER_STEPS: u32 = 40;
const VERIFY_DURATION: Duration = Duration::from_millis(500);
const REGISTER_DURATION: Duration = Duration::from_millis(300);

/// Hinweis für die Ergebnisansicht und Meldungen.
const SIMULATION_ROUTER_HINT: &str = "SIMULATION: Router nicht geändert; im echten Betrieb liest er jetzt seine Modellliste neu ein.";

/// Startet die Simulation in einem Hintergrundthread und meldet Fortschritt und Ergebnis
/// über denselben Kanal wie ein echter Download.
pub(super) fn spawn_simulated_download(
    sender: Sender<WorkerEvent>,
    seq: u64,
    plan: DownloadPlan,
    cancel: Arc<AtomicBool>,
) -> Result<(), String> {
    spawn_worker("sim-download", "Simulation", move || {
        let tick = SIMULATED_TRANSFER / TRANSFER_STEPS;
        let result = run_simulated_download(&plan, &cancel, tick, &mut |progress| {
            let _ = sender.send(WorkerEvent::HfProgress { seq, progress });
        });
        let _ = sender.send(WorkerEvent::HfFinished { seq, result });
    })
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
pub(super) fn file_position(files: &[&RemoteFile], overall_done: u64) -> (usize, String, u64, u64) {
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

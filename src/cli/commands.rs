//! Ausführung der Befehle, die den Router brauchen.

use super::*;

type CliManager<'a, B> = Manager<'a, B, SystemClock>;

pub(super) fn run_status<B: RouterBackend>(manager: &CliManager<'_, B>) -> u8 {
    match manager.status() {
        Ok(snapshot) if snapshot.has_unknown_states() => {
            eprintln!(
                "Status unbekannt: Router meldet unbekannte Modellzustände: {}",
                describe_unknown(&snapshot)
            );
            EXIT_STATUS_UNKNOWN
        }
        Ok(snapshot) => {
            print!("{}", format_inventory(&snapshot));
            EXIT_OK
        }
        Err(error) => {
            eprintln!("Status unbekannt: {error}");
            EXIT_STATUS_UNKNOWN
        }
    }
}

pub(super) fn run_switch<B: RouterBackend>(
    manager: &CliManager<'_, B>,
    mode: RunMode,
    model: &str,
) -> u8 {
    let _lock = match acquire_switch_lock(mode) {
        Ok(lock) => lock,
        Err(code) => return code,
    };

    match manager.switch(model) {
        Ok(SwitchOutcome::Switched {
            previous, target, ..
        }) => {
            let previous = previous
                .as_deref()
                .unwrap_or("kein Modell geladen")
                .to_owned();
            println!("Modellwechsel bestätigt: {target} ist geladen (vorher: {previous}).");
            EXIT_OK
        }
        Ok(SwitchOutcome::AlreadyLoaded { target, .. }) => {
            println!("{target} ist bereits geladen; nichts geändert.");
            EXIT_OK
        }
        Err(failure) => {
            print_failure(&failure);
            exit_code_for(&failure)
        }
    }
}

pub(super) fn run_unload<B: RouterBackend>(
    manager: &CliManager<'_, B>,
    mode: RunMode,
    model: &str,
) -> u8 {
    let _lock = match acquire_switch_lock(mode) {
        Ok(lock) => lock,
        Err(code) => return code,
    };

    match manager.unload(model) {
        Ok(UnloadOutcome::Unloaded { target, .. }) => {
            println!("Entladen bestätigt: {target} ist entladen.");
            EXIT_OK
        }
        Ok(UnloadOutcome::NotLoaded { target, .. }) => {
            println!("{target} ist nicht geladen; nichts geändert.");
            EXIT_OK
        }
        Err(failure) => {
            print_failure(&failure);
            exit_code_for(&failure)
        }
    }
}

pub(super) fn run_telemetry<B: RouterBackend + TelemetryBackend>(backend: &B) -> u8 {
    let mut host = SystemHostProbe;
    let mut collector = TelemetryCollector::new(backend, &mut host);
    match collector.collect() {
        Ok(snapshot) => {
            let color = std::io::stdout().is_terminal()
                && std::env::var_os("NO_COLOR").is_none()
                && std::env::var("TERM")
                    .map(|term| term != "dumb")
                    .unwrap_or(true);
            if color {
                print!("{}", format_telemetry_colored(&snapshot));
            } else {
                print!("{}", format_telemetry(&snapshot));
            }
            EXIT_OK
        }
        Err(error) => {
            eprintln!("Status unbekannt: {error}");
            EXIT_STATUS_UNKNOWN
        }
    }
}

pub(super) fn run_tui<B>(
    cli: &Cli,
    backend: Arc<B>,
    config: &Config,
    mode: RunMode,
    options: SwitchOptions,
) -> u8
where
    B: RouterBackend + TelemetryBackend + BenchBackend + Send + Sync + 'static,
{
    let tui_options = TuiOptions {
        router_url: mode.router_label(router_url(cli, config)),
        switch: options,
        refresh_interval: Duration::from_secs(5),
        telemetry_interval: Duration::from_secs(1),
        models_ini: config.models_ini_path(),
        opencode_jsonc: config.opencode_jsonc.clone(),
        llama_server: config.llama_server.clone(),
        benchmark_dir: config.benchmark_dir(),
        models_dir: config.models_dir.clone(),
        opencode_provider: config.opencode_provider_name(),
        hf_token: config.hf_token.clone(),
        mode,
    };
    match tui::run(backend, tui_options) {
        Ok(()) => EXIT_OK,
        Err(message) => {
            eprintln!("TUI-Fehler: {message}");
            EXIT_CONFIG
        }
    }
}

/// Holt die Wechselsperre der Betriebsart und meldet Fehler als Exitcode.
fn acquire_switch_lock(mode: RunMode) -> Result<Option<SwitchLock>, u8> {
    match mode.acquire_switch_lock() {
        Ok(lock) => Ok(lock),
        Err(LockError::Busy) => {
            eprintln!("Ein eigener Modellwechsel läuft bereits; nichts geändert.");
            Err(EXIT_SWITCH_IN_PROGRESS)
        }
        Err(LockError::Io(message)) => {
            eprintln!("Konfigurationsfehler: {message}");
            Err(EXIT_CONFIG)
        }
    }
}

//! Einstieg für `--simulation`: simulierter Router ohne Konfiguration.
//!
//! Es werden nie echte Pfade verwendet; `--config`, `--models-dir` und
//! API-Key-Quellen bleiben unbeachtet.

use super::runner::run_router_command;
use super::*;

pub(super) fn execute_simulation(cli: &Cli) -> u8 {
    if matches!(
        &cli.command,
        Command::Config | Command::Models { .. } | Command::Opencode { .. }
    ) {
        eprintln!(
            "--simulation ist für diesen Befehl nicht verfügbar: Der Simulationsmodus verwendet keine Konfigurationsdateien."
        );
        return EXIT_CONFIG;
    }

    // Nur die TUI braucht Dateien. Die Sandbox lebt bis zum Ende des Befehls
    // und räumt sich dann selbst auf.
    let sandbox = match &cli.command {
        Command::Tui => match SimulationSandbox::create() {
            Ok(sandbox) => Some(sandbox),
            Err(error) => {
                eprintln!(
                    "Simulationsmodus: Beispieldateien konnten nicht angelegt werden: {error}"
                );
                return EXIT_CONFIG;
            }
        },
        _ => None,
    };
    let config = Config {
        models_dir: sandbox.as_ref().map(SimulationSandbox::models_dir),
        opencode_jsonc: sandbox.as_ref().map(SimulationSandbox::opencode_jsonc),
        benchmark_dir: sandbox.as_ref().map(SimulationSandbox::benchmark_dir),
        ..Config::default()
    };

    run_router_command(
        cli,
        Arc::new(SimulatedRouter::new()),
        &config,
        RunMode::Simulation,
    )
}

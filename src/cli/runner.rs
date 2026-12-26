//! Einstieg und Befehlsverteilung.

use super::*;

pub fn run() -> ExitCode {
    let cli = match Cli::try_parse() {
        Ok(cli) => cli,
        Err(error) => {
            let code = error.exit_code();
            let _ = error.print();
            return ExitCode::from(u8::try_from(code).unwrap_or(EXIT_CONFIG));
        }
    };
    ExitCode::from(execute(cli))
}

pub(super) fn execute(cli: Cli) -> u8 {
    if let Command::Switch { model } | Command::Unload { model } = &cli.command
        && model.trim().is_empty()
    {
        eprintln!("Ungültiger Modellname: darf nicht leer sein.");
        return EXIT_CONFIG;
    }

    if matches!(&cli.command, Command::Tui) && !tui::terminal_is_interactive() {
        eprintln!("{}", tui::NOT_INTERACTIVE_MESSAGE);
        return EXIT_CONFIG;
    }

    if cli.simulation {
        return execute_simulation(&cli);
    }

    let mut config = match Config::load(cli.config.as_deref()) {
        Ok(config) => config,
        Err(message) => {
            eprintln!("Konfigurationsfehler: {message}");
            return EXIT_CONFIG;
        }
    };
    if let Some(raw) = &cli.models_dir {
        match crate::config::resolve_cli_path(raw) {
            Ok(path) => config.models_dir = Some(path),
            Err(message) => {
                eprintln!("Konfigurationsfehler: --models-dir: {message}");
                return EXIT_CONFIG;
            }
        }
    }

    if matches!(&cli.command, Command::Config) {
        print_config_summary(&config, &cli);
        return EXIT_OK;
    }

    if let Command::Models { command } = &cli.command {
        return execute_models(&config, command);
    }
    if let Command::Opencode { command } = &cli.command {
        return execute_opencode(&config, command);
    }

    let api_key = match resolve_api_key(&cli, &config) {
        Ok(key) => key,
        Err(message) => {
            eprintln!("Konfigurationsfehler: {message}");
            return EXIT_CONFIG;
        }
    };

    let router = match HttpRouter::new(
        router_url(&cli, &config),
        api_key,
        Duration::from_secs(cli.connect_timeout),
        Duration::from_secs(cli.request_timeout),
    ) {
        Ok(router) => router,
        Err(error) => {
            eprintln!("Konfigurationsfehler: {error}");
            return EXIT_CONFIG;
        }
    };

    run_router_command(&cli, Arc::new(router), &config, RunMode::Live)
}

/// Adresse des Routers: `--url`, dann `url` der Konfigurationsdatei, dann Standard.
pub(super) fn router_url<'a>(cli: &'a Cli, config: &'a Config) -> &'a str {
    cli.url
        .as_deref()
        .or(config.url.as_deref())
        .unwrap_or(DEFAULT_URL)
}

/// Führt Status, Wechsel, Entladen, Telemetrie und TUI gegen ein Backend aus.
pub(super) fn run_router_command<B>(
    cli: &Cli,
    backend: Arc<B>,
    config: &Config,
    mode: RunMode,
) -> u8
where
    B: RouterBackend + TelemetryBackend + BenchBackend + Send + Sync + 'static,
{
    let clock = SystemClock::new();
    let options = SwitchOptions {
        wait_timeout: Duration::from_secs(cli.wait_timeout),
        poll_interval: Duration::from_millis(cli.poll_interval_ms),
    };
    let manager = Manager::new(&*backend, &clock, options);

    match &cli.command {
        Command::Status => run_status(&manager),
        Command::Switch { model } => run_switch(&manager, mode, model),
        Command::Unload { model } => run_unload(&manager, mode, model),
        Command::Telemetry => run_telemetry(&*backend, mode),
        Command::Tui => run_tui(cli, Arc::clone(&backend), config, mode, options),
        Command::Config | Command::Models { .. } | Command::Opencode { .. } => {
            unreachable!("Konfigurationsbefehle werden vor dem Router-Zugriff behandelt")
        }
    }
}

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

    if cli.dummy {
        if matches!(
            &cli.command,
            Command::Config | Command::Models { .. } | Command::Opencode { .. }
        ) {
            eprintln!(
                "--dummy ist für diesen Befehl nicht verfügbar: Der Dummy-Modus verwendet keine Konfigurationsdateien."
            );
            return EXIT_CONFIG;
        }
        return run_router_command(&cli, Arc::new(DummyRouter::new()), &Config::default(), true);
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
        &cli.url,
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

    run_router_command(&cli, Arc::new(router), &config, false)
}

/// Führt Status, Wechsel, Entladen, Telemetrie und TUI gegen ein Backend aus.
///
/// Im Dummy-Modus entfällt die prozessübergreifende Wechselsperre, weil nichts
/// Echtes geschaltet wird.
fn run_router_command<B>(cli: &Cli, backend: Arc<B>, config: &Config, dummy: bool) -> u8
where
    B: RouterBackend + TelemetryBackend + Send + Sync + 'static,
{
    let router: &B = &backend;
    let clock = SystemClock::new();
    let options = SwitchOptions {
        wait_timeout: Duration::from_secs(cli.wait_timeout),
        poll_interval: Duration::from_millis(cli.poll_interval_ms),
    };

    match &cli.command {
        Command::Status => {
            let manager = Manager::new(router, &clock, options);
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
        Command::Switch { model } => {
            let _lock = match acquire_switch_lock(dummy) {
                Ok(lock) => lock,
                Err(code) => return code,
            };

            let manager = Manager::new(router, &clock, options);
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
        Command::Unload { model } => {
            let _lock = match acquire_switch_lock(dummy) {
                Ok(lock) => lock,
                Err(code) => return code,
            };

            let manager = Manager::new(router, &clock, options);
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
        Command::Telemetry => {
            let mut host = SystemHostProbe;
            let mut collector = TelemetryCollector::new(router, &mut host);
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
        Command::Tui => {
            let router_url = if dummy {
                DUMMY_URL.to_owned()
            } else {
                cli.url.clone()
            };
            let tui_options = TuiOptions {
                router_url,
                switch: options,
                refresh_interval: Duration::from_secs(5),
                telemetry_interval: Duration::from_secs(1),
                models_ini: config.models_ini_path(),
                opencode_jsonc: config.opencode_jsonc.clone(),
                models_dir: config.models_dir.clone(),
                opencode_provider: config.opencode_provider_name(),
                hf_token: config.hf_token.clone(),
                dummy,
            };
            match tui::run(Arc::clone(&backend), tui_options) {
                Ok(()) => EXIT_OK,
                Err(message) => {
                    eprintln!("TUI-Fehler: {message}");
                    EXIT_CONFIG
                }
            }
        }
        Command::Config | Command::Models { .. } | Command::Opencode { .. } => {
            unreachable!("Konfigurationsbefehle werden vor dem Router-Zugriff behandelt")
        }
    }
}

/// Holt die Wechselsperre; im Dummy-Modus gibt es keine Sperre (`Ok(None)`).
fn acquire_switch_lock(dummy: bool) -> Result<Option<SwitchLock>, u8> {
    if dummy {
        return Ok(None);
    }
    match SwitchLock::acquire() {
        Ok(lock) => Ok(Some(lock)),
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

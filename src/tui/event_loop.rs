//! Terminal-Ereignisschleife.

use super::*;

pub(super) fn run_loop<B>(
    terminal: &mut DefaultTerminal,
    backend: Arc<B>,
    options: TuiOptions,
) -> Result<(), String>
where
    B: RouterBackend + TelemetryBackend + Send + Sync + 'static,
{
    let (sender, receiver) = mpsc::channel();
    let mut state = TuiState::new();
    state.configure_files(options.models_ini.clone(), options.opencode_jsonc.clone());
    state.models_dir = options.models_dir.clone();
    state.dummy = options.dummy;
    state.opencode_provider = options.opencode_provider.clone();
    let refresh_interval = options.refresh_interval.max(Duration::from_secs(1));
    let telemetry_interval = options.telemetry_interval.max(Duration::from_millis(100));
    let mut next_auto_refresh = Instant::now() + refresh_interval;
    let mut next_telemetry_refresh = Instant::now();

    if let Some(seq) = state.begin_refresh()
        && let Err(message) =
            spawn_refresh(Arc::clone(&backend), sender.clone(), options.switch, seq)
    {
        state.fail_refresh_start(message);
    }

    loop {
        while let Ok(event) = receiver.try_recv() {
            let refresh_done = matches!(event, WorkerEvent::Refresh { .. });
            state.handle_worker_event(event);
            if refresh_done {
                next_auto_refresh = Instant::now() + refresh_interval;
            }
        }

        let now = Instant::now();
        if state.auto_refresh_allowed() && now >= next_auto_refresh {
            next_auto_refresh = now + refresh_interval;
            if let Some(seq) = state.begin_refresh()
                && let Err(message) =
                    spawn_refresh(Arc::clone(&backend), sender.clone(), options.switch, seq)
            {
                state.fail_refresh_start(message);
                next_auto_refresh = Instant::now() + refresh_interval;
            }
        }

        if state.telemetry_open()
            && !state.telemetry_refreshing
            && state.active_operation.is_none()
            && now >= next_telemetry_refresh
        {
            next_telemetry_refresh = now + telemetry_interval;
            if let Some(seq) = state.begin_telemetry_refresh()
                && let Err(message) = spawn_telemetry(Arc::clone(&backend), sender.clone(), seq)
            {
                state.fail_telemetry_start(message);
                next_telemetry_refresh = Instant::now() + telemetry_interval;
            }
        }

        terminal
            .draw(|frame| draw(frame, &mut state, &options.router_url))
            .map_err(|error| format!("Zeichnen fehlgeschlagen: {error}"))?;

        let timeout = if state.active_operation.is_some()
            || state.refreshing
            || state.telemetry_refreshing
            || state.download_worker_active()
        {
            WORKER_POLL_INTERVAL
        } else if state.confirm.is_some()
            || state.edit.is_some()
            || state.config_confirm.is_some()
            || state.download_open()
        {
            IDLE_POLL_INTERVAL
        } else {
            let next = if state.telemetry_open() {
                next_telemetry_refresh
            } else {
                next_auto_refresh
            };
            next.saturating_duration_since(Instant::now())
                .min(IDLE_POLL_INTERVAL)
        };

        let has_event = event::poll(timeout)
            .map_err(|error| format!("Terminalereignis fehlgeschlagen: {error}"))?;
        if !has_event {
            continue;
        }
        let terminal_event =
            event::read().map_err(|error| format!("Terminalereignis fehlgeschlagen: {error}"))?;
        let action = match terminal_event {
            Event::Key(key) => state.handle_key(key),
            Event::Mouse(mouse) => state.handle_mouse(mouse),
            _ => continue,
        };

        match action {
            UiAction::None => {}
            UiAction::Quit => break,
            UiAction::Refresh => {
                state.reload_config();
                if let Some(seq) = state.begin_refresh() {
                    next_auto_refresh = Instant::now() + refresh_interval;
                    if let Err(message) =
                        spawn_refresh(Arc::clone(&backend), sender.clone(), options.switch, seq)
                    {
                        state.fail_refresh_start(message);
                    }
                }
            }
            UiAction::TelemetryRefresh => {
                if let Some(seq) = state.begin_telemetry_refresh() {
                    next_telemetry_refresh = Instant::now() + telemetry_interval;
                    if let Err(message) = spawn_telemetry(Arc::clone(&backend), sender.clone(), seq)
                    {
                        state.fail_telemetry_start(message);
                    }
                }
            }
            UiAction::StartOperation(kind, target) => match SwitchLock::acquire() {
                Err(LockError::Busy) => {
                    state.set_notice_error(
                        "Ein eigener Modellwechsel läuft bereits; nichts geändert.",
                    );
                }
                Err(LockError::Io(message)) => {
                    state.set_notice_error(format!(
                        "Wechselsperre konnte nicht angelegt werden: {message}"
                    ));
                }
                Ok(lock) => {
                    let spawned = match kind {
                        OperationKind::Switch => spawn_switch(
                            Arc::clone(&backend),
                            sender.clone(),
                            options.switch,
                            target.clone(),
                            lock,
                        ),
                        OperationKind::Unload => spawn_unload(
                            Arc::clone(&backend),
                            sender.clone(),
                            options.switch,
                            target.clone(),
                            lock,
                        ),
                    };
                    match spawned {
                        Ok(()) => state.begin_operation(kind, target),
                        Err(message) => state.set_notice_error(message),
                    }
                }
            },
            UiAction::SaveConfig(edit) => state.save_config_edit(edit),
            UiAction::StartDownload(plan) => {
                let seq = state.download.bump_seq();
                let cancel = Arc::new(AtomicBool::new(false));
                let spawned = if options.dummy {
                    spawn_simulated_download(sender.clone(), seq, plan.clone(), cancel.clone())
                } else {
                    spawn_hf_download(
                        sender.clone(),
                        seq,
                        plan.clone(),
                        cancel.clone(),
                        options.hf_token.clone(),
                    )
                };
                match spawned {
                    Ok(()) => {
                        state.download.plan = Some(plan);
                        state.download.phase = DownloadUiPhase::Downloading;
                        state.download.cancel = Some(cancel);
                        state.download.cancel_requested = false;
                        state.download.progress = None;
                        state.download.error = None;
                        state.download.form_error = None;
                        state.download.outcome = None;
                    }
                    Err(message) => state.download.form_error = Some(message),
                }
            }
            UiAction::HfSearch { seq, query } => {
                if let Err(message) =
                    spawn_hf_search(sender.clone(), seq, query, options.hf_token.clone())
                {
                    state.download.error = Some(message);
                    state.download.phase = DownloadUiPhase::SearchInput;
                }
            }
            UiAction::HfList { seq, repo } => {
                if let Err(message) =
                    spawn_hf_repo(sender.clone(), seq, repo, options.hf_token.clone())
                {
                    state.download.error = Some(message);
                    state.download.phase = DownloadUiPhase::RepoResults;
                }
            }
            UiAction::HfPrepare {
                seq,
                repo,
                first_file,
                hf_default,
            } => {
                if let Err(message) = spawn_hf_prepare(
                    sender.clone(),
                    seq,
                    repo,
                    first_file,
                    hf_default,
                    options.hf_token.clone(),
                ) {
                    state.download.error = Some(message);
                    state.download.phase = DownloadUiPhase::SelectQuant;
                }
            }
        }
    }

    Ok(())
}

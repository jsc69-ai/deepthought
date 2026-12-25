//! Terminal-Ereignisschleife: zeichnen, auf Eingaben warten, Aktionen ausführen.

use super::*;
use crate::remove::RemovalPlan;

pub(super) fn run_loop<B>(
    terminal: &mut DefaultTerminal,
    backend: Arc<B>,
    options: TuiOptions,
) -> Result<(), String>
where
    B: RouterBackend + TelemetryBackend + BenchBackend + Send + Sync + 'static,
{
    let mut state = TuiState::new();
    state.configure_files(options.models_ini.clone(), options.opencode_jsonc.clone());
    state.models_dir = options.models_dir.clone();
    state.mode = options.mode;
    state.bench.dir = options.benchmark_dir.clone();
    state.colors = theme::ColorDepth::detect();
    state.opencode_provider = options.opencode_provider.clone();

    let (mut runtime, receiver) = Runtime::new(backend, options);
    runtime.refresh(&mut state);
    let mut held: Option<Event> = None;

    loop {
        while let Ok(event) = receiver.try_recv() {
            let refresh_done = matches!(event, WorkerEvent::Refresh { .. });
            state.handle_worker_event(event);
            if refresh_done {
                runtime.schedule_refresh();
            }
        }

        runtime.run_due_tasks(&mut state);

        terminal
            .draw(|frame| draw(frame, &mut state, &runtime.options.router_url))
            .map_err(|error| format!("Zeichnen fehlgeschlagen: {error}"))?;

        if held.is_none() {
            held = next_event(runtime.poll_timeout(&state))?;
        }
        // Wartende Eingaben gemeinsam abarbeiten: Ein Bild je Eingabe käme bei
        // schnellem Drehen am Mausrad nicht hinterher.
        for _ in 0..MAX_EVENTS_PER_FRAME {
            let Some(terminal_event) = held.take() else {
                break;
            };
            let action = match terminal_event {
                Event::Key(key) => state.handle_key(key),
                Event::Mouse(mouse) => state.handle_mouse(mouse),
                _ => UiAction::None,
            };
            if action == UiAction::Quit {
                return Ok(());
            }
            runtime.perform(&mut state, action);
            held = next_event(Duration::ZERO)?;
            if held.as_ref().is_some_and(needs_current_frame) {
                break;
            }
        }
    }
}

const MAX_EVENTS_PER_FRAME: usize = 64;

/// Nächste Eingabe innerhalb von `timeout`; bloße Mausbewegungen zählen nicht.
fn next_event(timeout: Duration) -> Result<Option<Event>, String> {
    let failed = |error: io::Error| format!("Terminalereignis fehlgeschlagen: {error}");
    let deadline = Instant::now() + timeout;
    while event::poll(deadline.saturating_duration_since(Instant::now())).map_err(failed)? {
        let event = event::read().map_err(failed)?;
        if !is_mouse_move(&event) {
            return Ok(Some(event));
        }
    }
    Ok(None)
}

fn is_mouse_move(event: &Event) -> bool {
    matches!(event, Event::Mouse(mouse) if mouse.kind == MouseEventKind::Moved)
}

/// Klicks treffen das, was zu sehen ist; davor muss das Bild also stimmen.
fn needs_current_frame(event: &Event) -> bool {
    match event {
        Event::Mouse(mouse) => matches!(mouse.kind, MouseEventKind::Down(_)),
        Event::Resize(..) => true,
        _ => false,
    }
}

/// Alles, was zum Starten von Workern gebraucht wird, samt Zeitplan der
/// automatischen Aktualisierungen.
struct Runtime<B> {
    backend: Arc<B>,
    sender: Sender<WorkerEvent>,
    options: TuiOptions,
    refresh_interval: Duration,
    telemetry_interval: Duration,
    next_auto_refresh: Instant,
    next_telemetry_refresh: Instant,
}

impl<B> Runtime<B>
where
    B: RouterBackend + TelemetryBackend + BenchBackend + Send + Sync + 'static,
{
    fn new(backend: Arc<B>, options: TuiOptions) -> (Self, mpsc::Receiver<WorkerEvent>) {
        let (sender, receiver) = mpsc::channel();
        let refresh_interval = options.refresh_interval.max(Duration::from_secs(1));
        let telemetry_interval = options.telemetry_interval.max(Duration::from_millis(100));
        let runtime = Self {
            backend,
            sender,
            options,
            refresh_interval,
            telemetry_interval,
            next_auto_refresh: Instant::now() + refresh_interval,
            next_telemetry_refresh: Instant::now(),
        };
        (runtime, receiver)
    }

    fn schedule_refresh(&mut self) {
        self.next_auto_refresh = Instant::now() + self.refresh_interval;
    }

    fn run_due_tasks(&mut self, state: &mut TuiState) {
        if state.reload.as_ref().is_some_and(|request| request.due)
            && !state.input_blocked()
            && !state.modal_open()
            && !state.bench.busy()
        {
            self.start_reload(state);
        }

        let now = Instant::now();
        if state.auto_refresh_allowed() && now >= self.next_auto_refresh {
            self.schedule_refresh();
            self.refresh(state);
        }

        if let Some((seq, models)) = state.config.take_needs_request() {
            // Ohne Schätzung fehlen nur die Balken; dafür keine Fehlermeldung.
            let _ = spawn_model_needs(self.sender.clone(), seq, state.mode, models);
        }

        if state.telemetry_visible()
            && !state.telemetry_refreshing
            && state.active_operation.is_none()
            && now >= self.next_telemetry_refresh
        {
            self.next_telemetry_refresh = now + self.telemetry_interval;
            self.refresh_telemetry(state);
        }
    }

    /// Wie lange höchstens auf eine Eingabe gewartet wird.
    fn poll_timeout(&self, state: &TuiState) -> Duration {
        if state.awaits_llama_options() || state.bench.waiting {
            FAST_POLL_INTERVAL
        } else if state.input_blocked()
            || state.refreshing
            || state.telemetry_refreshing
            || state.download_worker_active()
            || state.bench.busy()
        {
            WORKER_POLL_INTERVAL
        } else if state.modal_open() || !state.telemetry_visible() {
            IDLE_POLL_INTERVAL
        } else {
            let next = if state.telemetry_open() {
                self.next_telemetry_refresh
            } else {
                self.next_auto_refresh.min(self.next_telemetry_refresh)
            };
            next.saturating_duration_since(Instant::now())
                .min(IDLE_POLL_INTERVAL)
        }
    }

    fn refresh(&mut self, state: &mut TuiState) {
        let Some(seq) = state.begin_refresh() else {
            return;
        };
        if let Err(message) = spawn_refresh(
            Arc::clone(&self.backend),
            self.sender.clone(),
            self.options.switch,
            seq,
        ) {
            state.fail_refresh_start(message);
            self.schedule_refresh();
        }
    }

    fn refresh_telemetry(&mut self, state: &mut TuiState) {
        let Some(seq) = state.begin_telemetry_refresh() else {
            return;
        };
        self.next_telemetry_refresh = Instant::now() + self.telemetry_interval;
        let scope = state.telemetry_scope();
        let spawned = spawn_telemetry(Arc::clone(&self.backend), self.sender.clone(), seq, scope);
        if let Err(message) = spawned {
            state.fail_telemetry_start(message);
        }
    }

    fn perform(&mut self, state: &mut TuiState, action: UiAction) {
        match action {
            // `Quit` beendet die Schleife, bevor hier etwas geschieht.
            UiAction::None | UiAction::Quit => {}
            UiAction::Refresh => {
                state.reload_config();
                if state.bench.measuring() {
                    state.notice = Some(Notice::info(
                        "Der Modellstatus ist während der Geschwindigkeitsmessung pausiert.",
                    ));
                    return;
                }
                // Ein offenes Neueinlesen liefert den Bestand gleich mit.
                if state.retry_reload() {
                    return;
                }
                self.schedule_refresh();
                self.refresh(state);
            }
            UiAction::TelemetryRefresh => self.refresh_telemetry(state),
            UiAction::StartOperation(kind, target) => self.start_operation(state, kind, target),
            UiAction::LoadLlamaOptions => {
                let program = self.options.llama_server.clone();
                let sender = self.sender.clone();
                if let Err(message) = spawn_llama_options(sender, program, self.options.mode) {
                    state.apply_llama_options(Err(message));
                }
            }
            UiAction::MoveParam(request) => state.save_param_move(&request),
            UiAction::SaveConfig(edit) => state.save_config_edit(edit),
            UiAction::StartDelete(plan) => self.start_delete(state, plan),
            UiAction::BenchLoad => {
                if let Err(message) =
                    spawn_bench_load(self.sender.clone(), self.options.benchmark_dir.clone())
                {
                    state.bench.fail(message);
                }
            }
            UiAction::BenchPrepare => {
                if let Err(message) =
                    spawn_bench_prepare(Arc::clone(&self.backend), self.sender.clone())
                {
                    state.bench.fail(message);
                }
            }
            UiAction::StartBench(plan) => self.start_bench(state, plan),
            UiAction::SaveBench(rows) => state.save_bench(rows),
            UiAction::DeleteBench(rows) => state.delete_bench(rows),
            UiAction::StartDownload(plan) => self.start_download(state, plan),
            UiAction::HfSearch { seq, query } => {
                if let Err(message) = spawn_hf_search(
                    self.sender.clone(),
                    seq,
                    query,
                    self.options.hf_token.clone(),
                ) {
                    state.download.error = Some(message);
                    state.download.phase = DownloadUiPhase::SearchInput;
                }
            }
            UiAction::HfList {
                seq,
                repo,
                context_length,
            } => {
                if let Err(message) = spawn_hf_repo(
                    self.sender.clone(),
                    seq,
                    repo,
                    context_length,
                    self.options.hf_token.clone(),
                ) {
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
                    self.sender.clone(),
                    seq,
                    repo,
                    first_file,
                    hf_default,
                    self.options.hf_token.clone(),
                ) {
                    state.download.error = Some(message);
                    state.download.phase = DownloadUiPhase::SelectQuant;
                }
            }
        }
    }

    /// Holt die Wechselsperre der Betriebsart; `Err` enthält den Hinweistext.
    fn acquire_lock(&self) -> Result<Option<SwitchLock>, String> {
        self.options
            .mode
            .acquire_switch_lock()
            .map_err(|error| match error {
                LockError::Busy => {
                    "Ein eigener Modellwechsel läuft bereits; nichts geändert.".to_owned()
                }
                LockError::Io(message) => {
                    format!("Wechselsperre konnte nicht angelegt werden: {message}")
                }
            })
    }

    fn start_bench(&self, state: &mut TuiState, plan: BenchPlan) {
        let cancel = Arc::new(AtomicBool::new(false));
        // Mit Wechselsperre: Ein eigener Wechsel würde das Modell entladen.
        let spawned = self.acquire_lock().and_then(|lock| {
            spawn_bench(
                Arc::clone(&self.backend),
                self.sender.clone(),
                plan.clone(),
                Arc::clone(&cancel),
                lock,
            )
        });
        match spawned {
            Ok(()) => state.begin_bench(plan, cancel),
            Err(message) => state.bench.fail(message),
        }
    }

    fn start_delete(&self, state: &mut TuiState, plan: RemovalPlan) {
        let model_id = plan.model_id.clone();
        let spawned = self.acquire_lock().and_then(|lock| {
            spawn_delete(Arc::clone(&self.backend), self.sender.clone(), plan, lock)
        });
        match spawned {
            Ok(()) => state.begin_delete(model_id),
            Err(message) => state.set_notice_error(message),
        }
    }

    fn start_operation(&self, state: &mut TuiState, kind: OperationKind, target: String) {
        let lock = match self.acquire_lock() {
            Ok(lock) => lock,
            Err(message) => {
                state.set_notice_error(message);
                return;
            }
        };
        let spawned = spawn_operation(
            kind,
            Arc::clone(&self.backend),
            self.sender.clone(),
            self.options.switch,
            target.clone(),
            None,
            lock,
        );
        match spawned {
            Ok(()) => state.begin_operation(kind, target),
            Err(message) => state.set_notice_error(message),
        }
    }

    fn start_reload(&self, state: &mut TuiState) {
        let expected = state
            .reload
            .as_ref()
            .and_then(|request| request.expected.clone());
        let spawned = self.acquire_lock().and_then(|lock| {
            spawn_operation(
                OperationKind::Reload,
                Arc::clone(&self.backend),
                self.sender.clone(),
                self.options.switch,
                RELOAD_TARGET.to_owned(),
                expected,
                lock,
            )
        });
        match spawned {
            Ok(()) => state.begin_operation(OperationKind::Reload, RELOAD_TARGET.to_owned()),
            Err(message) => state.fail_reload(&message),
        }
    }

    fn start_download(&self, state: &mut TuiState, plan: DownloadPlan) {
        let seq = state.download.bump_seq();
        let cancel = Arc::new(AtomicBool::new(false));
        let spawned = self.options.mode.spawn_download(
            self.sender.clone(),
            seq,
            plan.clone(),
            cancel.clone(),
            self.options.hf_token.clone(),
        );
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
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tui::tests::*;

    /// Führt fällige Aufgaben aus und übernimmt das Ergebnis des Neueinlesens.
    fn run_reload(
        runtime: &mut Runtime<ScriptedBackend>,
        receiver: &mpsc::Receiver<WorkerEvent>,
        state: &mut TuiState,
    ) {
        runtime.run_due_tasks(state);
        assert!(state.input_blocked(), "Neueinlesen sollte laufen");
        while state.input_blocked() {
            let event = receiver
                .recv_timeout(Duration::from_secs(5))
                .expect("Ergebnis des Neueinlesens");
            state.handle_worker_event(event);
        }
    }

    #[test]
    fn only_clicks_and_resizing_wait_for_a_new_frame() {
        let event = |kind| Event::Mouse(mouse(kind, 1, 1));
        assert!(needs_current_frame(&event(MouseEventKind::Down(
            MouseButton::Left
        ))));
        assert!(needs_current_frame(&Event::Resize(80, 24)));
        for kind in [
            MouseEventKind::ScrollDown,
            MouseEventKind::Drag(MouseButton::Left),
            MouseEventKind::Up(MouseButton::Left),
        ] {
            assert!(!needs_current_frame(&event(kind)));
            assert!(!is_mouse_move(&event(kind)));
        }
        assert!(!needs_current_frame(&Event::Key(key(KeyCode::Down))));
        assert!(is_mouse_move(&event(MouseEventKind::Moved)));
    }

    #[test]
    fn due_reload_runs_once_and_refresh_retries_only_an_open_one() {
        // Simulation: ohne die echte, prozessübergreifende Wechselsperre.
        let options = TuiOptions {
            mode: RunMode::Simulation,
            ..TuiOptions::default()
        };
        let backend = Arc::new(ScriptedBackend::new(vec![snapshot_ab()]));
        let (mut runtime, receiver) = Runtime::new(backend, options);
        let mut state = state_with(snapshot_ab());
        state.mode = RunMode::Simulation;

        state.request_reload(None);
        run_reload(&mut runtime, &receiver, &mut state);
        assert!(state.reload.is_none());
        let notice = state.notice.as_ref().expect("Meldung");
        assert!(notice.text.starts_with("SIMULATION"), "{}", notice.text);
        runtime.run_due_tasks(&mut state);
        assert!(!state.input_blocked(), "kein zweites Neueinlesen");

        state.request_reload(None);
        state.fail_reload("Sperre belegt");
        runtime.run_due_tasks(&mut state);
        assert!(!state.input_blocked(), "nach Fehlschlag erst mit r");
        runtime.perform(&mut state, UiAction::Refresh);
        run_reload(&mut runtime, &receiver, &mut state);
        assert!(state.reload.is_none());
    }
}

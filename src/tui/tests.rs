//! Gemeinsame Testhelfer der TUI; die Tests selbst liegen je Modul in dessen `tests.rs`.

use super::*;
use crate::hf::RemoteFile;
use crate::telemetry::{RouterMetrics, SlotTelemetry, TelemetryBackend};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use std::fs;
use tempfile::TempDir;

pub(super) fn key(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
}

pub(super) fn mouse(kind: MouseEventKind, column: u16, row: u16) -> MouseEvent {
    MouseEvent {
        kind,
        column,
        row,
        modifiers: KeyModifiers::NONE,
    }
}

pub(super) fn click(column: u16, row: u16) -> MouseEvent {
    mouse(MouseEventKind::Down(MouseButton::Left), column, row)
}

pub(super) fn click_in(state: &mut TuiState, rect: Rect) -> UiAction {
    assert!(
        rect.width > 0 && rect.height > 0,
        "Klickfläche muss sichtbar sein"
    );
    let column = rect.x + rect.width / 2;
    let row = rect.y + rect.height / 2;
    state.handle_mouse(click(column, row))
}

pub(super) fn entry(id: &str, state: ModelState) -> ModelEntry {
    ModelEntry {
        id: id.to_owned(),
        aliases: Vec::new(),
        state,
        failed: false,
        exit_code: None,
    }
}

pub(super) fn snapshot_ab() -> Snapshot {
    Snapshot::new(vec![
        ModelEntry {
            aliases: vec!["alpha-alias".to_owned()],
            ..entry("alpha", ModelState::Loaded)
        },
        entry("beta", ModelState::Unloaded),
    ])
}

pub(super) fn state_with(snapshot: Snapshot) -> TuiState {
    let mut state = TuiState::new();
    let seq = state.begin_refresh().expect("Refresh sollte startbar sein");
    state.handle_worker_event(WorkerEvent::Refresh {
        seq,
        result: Ok(snapshot),
    });
    state
}

pub(super) fn render_buffer(
    state: &mut TuiState,
    width: u16,
    height: u16,
) -> ratatui::buffer::Buffer {
    let backend = TestBackend::new(width, height);
    let mut terminal = Terminal::new(backend).expect("TestBackend-Terminal");
    terminal
        .draw(|frame| draw(frame, state, "http://127.0.0.1:8080"))
        .expect("Zeichnen sollte klappen")
        .buffer
        .clone()
}

pub(super) fn render(state: &mut TuiState, width: u16, height: u16) -> String {
    let buffer = render_buffer(state, width, height);
    let mut text = String::new();
    for row in 0..buffer.area.height {
        for column in 0..buffer.area.width {
            let cell = buffer
                .cell((column, row))
                .expect("Zelle sollte im Puffer liegen");
            text.push_str(cell.symbol());
        }
        text.push('\n');
    }
    text
}

pub(super) fn write_models_ini(directory: &TempDir) -> PathBuf {
    let path = directory.path().join("models.ini");
    fs::write(
        &path,
        "[*]\nctx-size = 65536\napi-key = synthetisches-ini-geheimnis\n\n[alpha]\ntemp = 0.7\ntop-p = 0.95\n",
    )
    .expect("models.ini schreiben");
    path
}

pub(super) fn write_opencode_jsonc(directory: &TempDir) -> PathBuf {
    let path = directory.path().join("opencode.jsonc");
    fs::write(
        &path,
        r#"{
  // bleibt erhalten
  "providers": {
"DeepThought": {
  "models": {
    "alpha": {
      "name": "Alpha (lokal)",
      "limit": { "context": 32768, "output": 4096 },
      "apiKey": "synthetisches-json-geheimnis"
    },
    "beta": {
      "name": "Beta (lokal)"
    }
  }
}
  }
}
"#,
    )
    .expect("opencode.jsonc schreiben");
    path
}

pub(super) struct ScriptedBackend {
    snapshots: std::sync::Mutex<std::collections::VecDeque<Snapshot>>,
    last: std::sync::Mutex<Snapshot>,
}

impl ScriptedBackend {
    pub(super) fn new(snapshots: Vec<Snapshot>) -> Self {
        let last = snapshots.last().cloned().expect("mindestens ein Snapshot");
        Self {
            snapshots: std::sync::Mutex::new(snapshots.into()),
            last: std::sync::Mutex::new(last),
        }
    }
}

impl RouterBackend for ScriptedBackend {
    fn fetch_snapshot(&self) -> Result<Snapshot, BackendError> {
        let mut snapshots = self.snapshots.lock().expect("Snapshots");
        if let Some(next) = snapshots.pop_front() {
            *self.last.lock().expect("letzter Snapshot") = next.clone();
            Ok(next)
        } else {
            Ok(self.last.lock().expect("letzter Snapshot").clone())
        }
    }

    fn reload_models(&self) -> Result<Snapshot, BackendError> {
        self.fetch_snapshot()
    }

    fn load_model(&self, _model_id: &str) -> Result<(), BackendError> {
        Ok(())
    }

    fn unload_model(&self, _model_id: &str) -> Result<(), BackendError> {
        Ok(())
    }
}

impl BenchBackend for ScriptedBackend {
    fn running_model(&self) -> Result<Option<RunningModel>, BackendError> {
        Ok(None)
    }

    fn generate(
        &self,
        _request: &crate::bench::GenerateRequest<'_>,
        _progress: &mut crate::bench::OnProgress<'_>,
    ) -> Result<Option<crate::bench::Sample>, BackendError> {
        Ok(None)
    }
}

impl TelemetryBackend for ScriptedBackend {
    fn fetch_router_metrics(&self, _model_id: &str) -> Result<RouterMetrics, BackendError> {
        Ok(RouterMetrics::default())
    }

    fn fetch_slots(&self, _model_id: &str) -> Result<Vec<SlotTelemetry>, BackendError> {
        Ok(Vec::new())
    }
}

/// Führt eine Löschaktion wie die Ereignisschleife aus und übernimmt das Ergebnis.
pub(super) fn run_delete<B>(state: &mut TuiState, action: UiAction, backend: B)
where
    B: RouterBackend + Send + Sync + 'static,
{
    let UiAction::StartDelete(plan) = action else {
        panic!("Löschen sollte gestartet werden, war {action:?}");
    };
    let (sender, receiver) = mpsc::channel();
    let model_id = plan.model_id.clone();
    spawn_delete(Arc::new(backend), sender, plan, None).expect("Worker starten");
    state.begin_delete(model_id);
    let event = receiver
        .recv_timeout(Duration::from_secs(10))
        .expect("Ergebnis des Löschens");
    state.handle_worker_event(event);
}

pub(super) fn download_repo_summary() -> RepoSummary {
    RepoSummary {
        id: "owner/model".to_owned(),
        pipeline_tag: Some("text-generation".to_owned()),
        library_name: Some("gguf".to_owned()),
        tags: vec!["gguf".to_owned(), "chat".to_owned()],
        downloads: Some(1234),
        likes: Some(56),
        gated: Some(Gate::Manual),
        private: true,
        ..RepoSummary::default()
    }
}

pub(super) fn download_repo_files() -> RepoFiles {
    let sha_a = "a".repeat(64);
    let sha_b = "b".repeat(64);
    let sha_m = "c".repeat(64);
    RepoFiles {
        repo: "owner/model".to_owned(),
        quantizations: vec![Quantization {
            name: "model-Q4_K_M".to_owned(),
            files: vec![
                RemoteFile {
                    path: "model-Q4_K_M-00001-of-00002.gguf".to_owned(),
                    file_name: "model-Q4_K_M-00001-of-00002.gguf".to_owned(),
                    size: 100,
                    sha256: Some(sha_a),
                },
                RemoteFile {
                    path: "model-Q4_K_M-00002-of-00002.gguf".to_owned(),
                    file_name: "model-Q4_K_M-00002-of-00002.gguf".to_owned(),
                    size: 200,
                    sha256: Some(sha_b),
                },
            ],
            total_size: 300,
            shards: 2,
            built_in_mtp: false,
        }],
        mmproj_files: vec![RemoteFile {
            path: "mmproj-model-f16.gguf".to_owned(),
            file_name: "mmproj-model-f16.gguf".to_owned(),
            size: 50,
            sha256: Some(sha_m),
        }],
        mtp_files: Vec::new(),
        hf_context_length: Some(32768),
        header: None,
    }
}

pub(super) fn open_download_confirming(state: &mut TuiState) {
    assert_eq!(state.handle_key(key(KeyCode::Char('d'))), UiAction::None);
    for character in "qwen".chars() {
        assert_eq!(
            state.handle_key(key(KeyCode::Char(character))),
            UiAction::None
        );
    }
    let UiAction::HfSearch { seq, query } = state.handle_key(key(KeyCode::Enter)) else {
        panic!("Suche sollte gestartet werden");
    };
    assert_eq!(query, "qwen");
    state.handle_worker_event(WorkerEvent::HfSearch {
        seq,
        result: Ok(vec![download_repo_summary()]),
    });
    let UiAction::HfList { seq, repo, .. } = state.handle_key(key(KeyCode::Enter)) else {
        panic!("Repository sollte geladen werden");
    };
    assert_eq!(repo, "owner/model");
    state.handle_worker_event(WorkerEvent::HfRepo {
        seq,
        result: Ok(download_repo_files()),
    });
    assert_eq!(state.download.phase, DownloadUiPhase::SelectQuant);
    assert_eq!(state.handle_key(key(KeyCode::Char('m'))), UiAction::None);
    assert_eq!(state.download.selected_mmproj, Some(0));
    let UiAction::HfPrepare {
        seq,
        repo,
        first_file,
        hf_default,
    } = state.handle_key(key(KeyCode::Enter))
    else {
        panic!("Metadaten sollten vorbereitet werden");
    };
    assert_eq!(repo, "owner/model");
    assert_eq!(first_file, "model-Q4_K_M-00001-of-00002.gguf");
    assert_eq!(hf_default, Some(32768));
    state.handle_worker_event(WorkerEvent::HfPrepared {
        seq,
        result: Ok(131_072),
    });
    assert_eq!(state.download.phase, DownloadUiPhase::Confirming);
}

#[test]
fn row_stack_hands_out_rows_until_the_area_is_full() {
    let mut rows = RowStack::new(Rect::new(2, 5, 10, 4));
    assert_eq!(rows.take(1), Some(Rect::new(2, 5, 10, 1)));
    assert_eq!(rows.take(0), None);
    assert_eq!(rows.take(4), None);
    assert_eq!(rows.rest(), Some(Rect::new(2, 6, 10, 3)));
    assert_eq!(rows.take(1), None);
    assert_eq!(rows.rest(), None);
}

#[test]
fn wrapped_line_estimate_matches_the_rendered_paragraph() {
    let path = format!(
        "• Ordner /tmp/{}/modell (2 Datei(en), 84 B)",
        "x".repeat(70)
    );
    for text in [
        "kurz",
        "Das kann nicht rückgängig gemacht werden.",
        "eins  ·  zwei   drei Donaudampfschifffahrtsgesellschaft vier",
        path.as_str(),
    ] {
        for width in 5..100u16 {
            let mut terminal = Terminal::new(TestBackend::new(width, 40)).unwrap();
            let frame = terminal
                .draw(|frame| {
                    frame.render_widget(
                        Paragraph::new(text).wrap(Wrap { trim: true }),
                        frame.area(),
                    );
                })
                .unwrap();
            let used = (0..40)
                .filter(|&y| (0..width).any(|x| frame.buffer[(x, y)].symbol() != " "))
                .count();
            assert_eq!(
                estimate_wrapped_lines(text, width as usize),
                used,
                "Breite {width}: {text}"
            );
        }
    }
}

#[test]
fn footer_shows_every_hint_and_keeps_its_height_when_focus_changes() {
    for (width, height) in [(60, 24), (80, 24), (124, 34), (160, 40)] {
        let mut state = state_with(snapshot_ab());
        let text = render(&mut state, width, height);
        for hint in MODELS_HINTS.split("   ") {
            assert!(text.contains(hint), "{hint} fehlt bei {width}x{height}");
        }
        let before = UiLayout::compute(state.last_area, &state);
        state.handle_key(key(KeyCode::Tab));
        assert_eq!(UiLayout::compute(state.last_area, &state), before);
    }
    // Mindestgröße: eine Zeile, die Bereiche darüber behalten ihre Höhe.
    let mut state = state_with(snapshot_ab());
    render(&mut state, MIN_WIDTH, MIN_HEIGHT);
    let layout = UiLayout::compute(state.last_area, &state);
    assert_eq!(layout.footer_area.height, 1);
}

#[test]
fn moved_selection_stays_inside_the_list() {
    assert_eq!(moved_selection(KeyCode::Up, 0, 3), Some(0));
    assert_eq!(moved_selection(KeyCode::Char('j'), 2, 3), Some(2));
    assert_eq!(moved_selection(KeyCode::End, 0, 3), Some(2));
    assert_eq!(moved_selection(KeyCode::Down, 0, 0), Some(0));
    assert_eq!(moved_selection(KeyCode::Enter, 1, 3), None);
}

#[derive(Clone, Default)]
struct SharedOutput(Arc<std::sync::Mutex<Vec<u8>>>);

impl std::io::Write for SharedOutput {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[test]
fn mouse_capture_is_released_even_when_unwinding() {
    let output = SharedOutput::default();
    let result = std::panic::catch_unwind({
        let output = output.clone();
        move || {
            let _mouse = MouseCapture::enable(output).expect("Mauserfassung");
            // Wickelt wie ein Panic ab, ohne die Meldung auszugeben.
            std::panic::resume_unwind(Box::new(()));
        }
    });
    assert!(result.is_err());

    let mut expected = SharedOutput::default();
    ratatui::crossterm::execute!(expected, EnableMouse, DisableMouseCapture).unwrap();
    assert_eq!(*output.0.lock().unwrap(), *expected.0.lock().unwrap());
}

#[test]
fn wrapped_text_keeps_every_word_and_fits_the_width() {
    assert_eq!(wrap_text("eins zwei drei", 9), ["eins zwei", "drei"]);
    assert_eq!(wrap_text("ab Donaudampfer", 6), ["ab ", "Donaud", "ampfer"]);
    assert_eq!(wrap_text("\tx = 1\n\nEnde", 20), ["    x = 1", "", "Ende"]);
    assert_eq!(wrap_text("", 5), [""]);
    assert_eq!(wrap_text("日本語", 4), ["日本", "語"]);
    assert_eq!(wrap_text("a\u{1b}[31m", 20), ["a?[31m"]);
}

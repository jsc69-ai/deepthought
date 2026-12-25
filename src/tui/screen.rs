//! Ansichten der TUI hinter einer gemeinsamen Schnittstelle.
//!
//! Jede Vollbild-Ansicht (Hauptfenster, Telemetrie, Download) implementiert
//! [`Screen`] für Tastatur, Maus und Darstellung. Neue Ansichten werden als
//! weiterer Typ ergänzt und in [`TuiState::active_screen`] ausgewählt.

use super::*;

pub(super) trait Screen {
    fn handle_key(&self, state: &mut TuiState, key: KeyEvent, ctrl_c: bool) -> UiAction;
    fn handle_mouse(&self, state: &mut TuiState, mouse: MouseEvent) -> UiAction;
    fn draw(&self, frame: &mut Frame, area: Rect, state: &mut TuiState);
    /// Kurzer Zustand rechts in der Tab-Leiste.
    fn status(&self, state: &TuiState) -> (String, Style);
}

struct MainScreen;
struct TelemetryScreen;
struct DownloadScreen;
struct BenchScreen;

impl TuiState {
    pub(super) fn telemetry_open(&self) -> bool {
        self.view == ActiveView::Telemetry
    }

    pub(super) fn download_open(&self) -> bool {
        self.view == ActiveView::Download
    }

    /// Aktive Vollbild-Ansicht anhand des Zustands.
    pub(super) fn active_screen(&self) -> &'static dyn Screen {
        match self.view {
            ActiveView::Download => &DownloadScreen,
            ActiveView::Bench => &BenchScreen,
            ActiveView::Telemetry => &TelemetryScreen,
            ActiveView::Main => &MainScreen,
        }
    }
}

impl Screen for MainScreen {
    fn handle_key(&self, state: &mut TuiState, key: KeyEvent, ctrl_c: bool) -> UiAction {
        state.handle_main_key(key, ctrl_c)
    }

    fn handle_mouse(&self, state: &mut TuiState, mouse: MouseEvent) -> UiAction {
        state.handle_main_mouse(mouse)
    }

    fn draw(&self, frame: &mut Frame, area: Rect, state: &mut TuiState) {
        draw_main_view(frame, area, state);
    }

    fn status(&self, state: &TuiState) -> (String, Style) {
        (state.status_label(), theme::muted())
    }
}

impl Screen for TelemetryScreen {
    fn handle_key(&self, state: &mut TuiState, key: KeyEvent, ctrl_c: bool) -> UiAction {
        if ctrl_c {
            return UiAction::Quit;
        }
        match key.code {
            KeyCode::Esc | KeyCode::Char('t' | 'T') => state.switch_view(ActiveView::Main),
            KeyCode::Char('q' | 'Q') => UiAction::Quit,
            KeyCode::Char('r' | 'R') | KeyCode::F(5) => UiAction::TelemetryRefresh,
            _ => UiAction::None,
        }
    }

    fn handle_mouse(&self, _state: &mut TuiState, _mouse: MouseEvent) -> UiAction {
        UiAction::None
    }

    fn draw(&self, frame: &mut Frame, area: Rect, state: &mut TuiState) {
        draw_telemetry_view(frame, area, state);
    }

    fn status(&self, state: &TuiState) -> (String, Style) {
        if state.telemetry_error.is_some() {
            status_mark("● FEHLER", Color::Red)
        } else if state.telemetry.is_some() {
            status_mark("● LIVE", Color::Green)
        } else {
            status_mark("… LÄDT", Color::Yellow)
        }
    }
}

impl Screen for DownloadScreen {
    fn handle_key(&self, state: &mut TuiState, key: KeyEvent, ctrl_c: bool) -> UiAction {
        state.handle_download_key(&key, ctrl_c)
    }

    fn handle_mouse(&self, state: &mut TuiState, mouse: MouseEvent) -> UiAction {
        state.handle_download_mouse(mouse)
    }

    fn draw(&self, frame: &mut Frame, area: Rect, state: &mut TuiState) {
        draw_download_view(frame, area, state);
    }

    fn status(&self, state: &TuiState) -> (String, Style) {
        match state.download.phase {
            DownloadUiPhase::SearchInput
            | DownloadUiPhase::RepoResults
            | DownloadUiPhase::SelectQuant => status_mark("● BEREIT", Color::Green),
            DownloadUiPhase::Searching
            | DownloadUiPhase::LoadingRepo
            | DownloadUiPhase::Preparing => status_mark("… LÄDT", Color::Yellow),
            DownloadUiPhase::Confirming => status_mark("● BESTÄTIGUNG", Color::Yellow),
            DownloadUiPhase::Downloading => {
                status_mark(state.mode.download_texts().running_status, Color::Cyan)
            }
            DownloadUiPhase::Finished => match &state.download.outcome {
                Some(Ok(_)) => status_mark("● FERTIG", Color::Green),
                _ => status_mark("● FEHLER", Color::Red),
            },
        }
    }
}

impl Screen for BenchScreen {
    fn handle_key(&self, state: &mut TuiState, key: KeyEvent, ctrl_c: bool) -> UiAction {
        state.handle_bench_key(&key, ctrl_c)
    }

    fn handle_mouse(&self, state: &mut TuiState, mouse: MouseEvent) -> UiAction {
        state.handle_bench_mouse(mouse)
    }

    fn draw(&self, frame: &mut Frame, area: Rect, state: &mut TuiState) {
        draw_bench_view(frame, area, state);
    }

    fn status(&self, state: &TuiState) -> (String, Style) {
        if state.bench.busy() {
            status_mark("● LÄUFT", Color::Green)
        } else {
            status_mark("○ BEREIT", Color::Gray)
        }
    }
}

fn status_mark(text: &str, color: Color) -> (String, Style) {
    (text.to_owned(), theme::bold().fg(color))
}

pub(in crate::tui) fn draw(frame: &mut Frame, state: &mut TuiState, router_url: &str) {
    draw_screen(frame, state, router_url);
    theme::apply(frame.buffer_mut(), state.colors);
}

fn draw_screen(frame: &mut Frame, state: &mut TuiState, router_url: &str) {
    let area = frame.area();
    if area.width < MIN_WIDTH || area.height < MIN_HEIGHT {
        let mut text = format!(
            "Terminal zu klein (benötigt mindestens {MIN_WIDTH}x{MIN_HEIGHT}, aktuell {}x{}).",
            area.width, area.height
        );
        if state.input_blocked() {
            text.push_str(" Vorgang läuft; Terminal nicht schließen.");
        } else {
            text.push_str(" Bitte Fenster vergrößern; q beendet.");
        }
        draw_too_small(frame, area, text);
        return;
    }

    state.last_area = area;
    let screen = state.active_screen();
    let status = screen.status(state);
    draw_tab_bar(frame, area, state, router_url, status);
    screen.draw(frame, area, state);
    if state.quit_confirm {
        draw_quit_popup(frame, area, state);
    }
    // Über jeder Ansicht: das Neueinlesen folgt auch auf einen Download.
    if let Some(active) = &state.active_operation {
        draw_operation_popup(frame, area, active);
    }
}

impl TuiState {
    pub(in crate::tui) fn handle_mouse(&mut self, mouse: MouseEvent) -> UiAction {
        if matches!(mouse.kind, MouseEventKind::Up(MouseButton::Left)) {
            self.scrollbar_drag = None;
            return UiAction::None;
        }
        if self.input_blocked() {
            return UiAction::None;
        }
        if self.quit_confirm {
            return self.handle_quit_mouse(mouse);
        }
        if mouse.kind == MouseEventKind::Down(MouseButton::Left)
            && let Some(view) = self.tab_at(mouse.column, mouse.row)
        {
            return self.switch_view(view);
        }
        self.active_screen().handle_mouse(self, mouse)
    }

    pub(in crate::tui) fn handle_key(&mut self, key: KeyEvent) -> UiAction {
        if !matches!(key.kind, KeyEventKind::Press | KeyEventKind::Repeat) {
            return UiAction::None;
        }
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let ctrl_c = ctrl && matches!(key.code, KeyCode::Char('c' | 'C'));

        if self.input_blocked() {
            // Während eines laufenden Vorgangs nicht beenden und keine Eingaben annehmen.
            return UiAction::None;
        }
        if self.quit_confirm {
            return self.handle_quit_key(&key, ctrl_c);
        }
        if let Some(view) = self.tab_for_key(&key) {
            return self.switch_view(view);
        }
        match self.active_screen().handle_key(self, key, ctrl_c) {
            UiAction::Quit => self.request_quit(),
            action => action,
        }
    }
}

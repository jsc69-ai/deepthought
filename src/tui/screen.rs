//! Ansichten der TUI hinter einer gemeinsamen Schnittstelle.
//!
//! Jede Vollbild-Ansicht (Hauptfenster, Telemetrie, Download) implementiert
//! [`Screen`] für Tastatur, Maus und Darstellung. Neue Ansichten werden als
//! weiterer Typ ergänzt und in [`TuiState::active_screen`] ausgewählt.

use super::*;

pub(super) trait Screen {
    fn handle_key(&self, state: &mut TuiState, key: KeyEvent, ctrl_c: bool) -> UiAction;
    fn handle_mouse(&self, state: &mut TuiState, mouse: MouseEvent) -> UiAction;
    fn draw(&self, frame: &mut Frame, area: Rect, state: &mut TuiState, router_url: &str);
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

    fn draw(&self, frame: &mut Frame, area: Rect, state: &mut TuiState, router_url: &str) {
        draw_main_view(frame, area, state, router_url);
    }
}

impl Screen for TelemetryScreen {
    fn handle_key(&self, state: &mut TuiState, key: KeyEvent, ctrl_c: bool) -> UiAction {
        if ctrl_c {
            return UiAction::Quit;
        }
        match key.code {
            KeyCode::Esc | KeyCode::Char('t' | 'T') => {
                state.close_telemetry();
                UiAction::None
            }
            KeyCode::Char('q' | 'Q') => UiAction::Quit,
            KeyCode::Char('r' | 'R') | KeyCode::F(5) => UiAction::TelemetryRefresh,
            _ => UiAction::None,
        }
    }

    fn handle_mouse(&self, _state: &mut TuiState, _mouse: MouseEvent) -> UiAction {
        UiAction::None
    }

    fn draw(&self, frame: &mut Frame, area: Rect, state: &mut TuiState, router_url: &str) {
        draw_telemetry_view(frame, area, state, router_url);
    }
}

impl Screen for DownloadScreen {
    fn handle_key(&self, state: &mut TuiState, key: KeyEvent, ctrl_c: bool) -> UiAction {
        state.handle_download_key(&key, ctrl_c)
    }

    fn handle_mouse(&self, state: &mut TuiState, mouse: MouseEvent) -> UiAction {
        state.handle_download_mouse(mouse)
    }

    fn draw(&self, frame: &mut Frame, area: Rect, state: &mut TuiState, router_url: &str) {
        draw_download_view(frame, area, state, router_url);
    }
}

impl Screen for BenchScreen {
    fn handle_key(&self, state: &mut TuiState, key: KeyEvent, ctrl_c: bool) -> UiAction {
        state.handle_bench_key(&key, ctrl_c)
    }

    fn handle_mouse(&self, state: &mut TuiState, mouse: MouseEvent) -> UiAction {
        state.handle_bench_mouse(mouse)
    }

    fn draw(&self, frame: &mut Frame, area: Rect, state: &mut TuiState, router_url: &str) {
        draw_bench_view(frame, area, state, router_url);
    }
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
    state.active_screen().draw(frame, area, state, router_url);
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
        self.active_screen().handle_key(self, key, ctrl_c)
    }
}

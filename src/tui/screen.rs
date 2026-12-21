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

//! Tastatur im Hauptfenster.

use super::*;

impl TuiState {
    pub(in crate::tui) fn handle_main_key(&mut self, key: KeyEvent, ctrl_c: bool) -> UiAction {
        if self.delete_confirm.is_some() {
            return self.handle_delete_key(&key, ctrl_c);
        }
        if self.edit.is_some() {
            return self.handle_edit_key(&key, ctrl_c);
        }
        if self.config_confirm.is_some() {
            return self.handle_config_confirm_key(&key, ctrl_c);
        }

        if self.param_move.is_some() {
            return self.handle_move_key(&key, ctrl_c);
        }
        if self.picker.is_some() {
            return self.handle_picker_key(&key, ctrl_c);
        }
        if self.confirm.is_some() {
            return self.handle_confirm_key(&key, ctrl_c);
        }

        if ctrl_c {
            return UiAction::Quit;
        }
        match key.code {
            KeyCode::Char('q' | 'Q') | KeyCode::Esc => UiAction::Quit,
            KeyCode::Char('r' | 'R') | KeyCode::F(5) => UiAction::Refresh,
            KeyCode::Char('t' | 'T') => {
                self.open_telemetry();
                UiAction::TelemetryRefresh
            }
            // In den Parameterlisten entfernt Entf den Parameter, nicht das Modell.
            KeyCode::Delete if matches!(self.focus, Focus::LlamaParams | Focus::OpencodeParams) => {
                self.handle_focus_key(key)
            }
            KeyCode::Char('x' | 'X') | KeyCode::Delete => {
                self.request_delete();
                UiAction::None
            }
            KeyCode::Char('b' | 'B') => self.open_bench(),
            KeyCode::Char('d' | 'D') => {
                self.open_download();
                UiAction::None
            }
            KeyCode::Tab => {
                self.focus = self.focus.next();
                UiAction::None
            }
            KeyCode::BackTab => {
                self.focus = self.focus.previous();
                UiAction::None
            }
            _ => self.handle_focus_key(key),
        }
    }

    pub(in crate::tui) fn handle_focus_key(&mut self, key: KeyEvent) -> UiAction {
        match self.focus {
            Focus::Models => match key.code {
                KeyCode::Up | KeyCode::Char('k') => {
                    self.select_relative(-1);
                    UiAction::None
                }
                KeyCode::Down | KeyCode::Char('j') => {
                    self.select_relative(1);
                    UiAction::None
                }
                KeyCode::PageUp => {
                    self.select_relative(-10);
                    UiAction::None
                }
                KeyCode::PageDown => {
                    self.select_relative(10);
                    UiAction::None
                }
                KeyCode::Home => {
                    self.set_selection(0);
                    UiAction::None
                }
                KeyCode::End => {
                    let len = self
                        .snapshot
                        .as_ref()
                        .map(|snapshot| snapshot.models.len())
                        .unwrap_or(0);
                    self.set_selection(len.saturating_sub(1));
                    UiAction::None
                }
                KeyCode::Enter => self.request_operation(OperationKind::Switch),
                KeyCode::Char('u' | 'U') => self.request_operation(OperationKind::Unload),
                _ => UiAction::None,
            },
            Focus::LoadButton => match key.code {
                KeyCode::Enter | KeyCode::Char(' ') => {
                    self.request_operation(OperationKind::Switch)
                }
                KeyCode::Right | KeyCode::Down | KeyCode::Char('j') => {
                    self.focus = Focus::UnloadButton;
                    UiAction::None
                }
                _ => UiAction::None,
            },
            Focus::UnloadButton => match key.code {
                KeyCode::Enter | KeyCode::Char(' ') => {
                    self.request_operation(OperationKind::Unload)
                }
                KeyCode::Left | KeyCode::Up | KeyCode::Char('k') => {
                    self.focus = Focus::LoadButton;
                    UiAction::None
                }
                _ => UiAction::None,
            },
            Focus::LlamaParams => self.handle_param_key(key, true),
            Focus::OpencodeParams => self.handle_param_key(key, false),
        }
    }
}

//! Klicks und Mausrad im Hauptfenster.

use super::*;

impl TuiState {
    pub(in crate::tui) fn handle_main_mouse(&mut self, mouse: MouseEvent) -> UiAction {
        let area = self.last_area;
        if area.width < MIN_WIDTH || area.height < MIN_HEIGHT {
            return UiAction::None;
        }
        match mouse.kind {
            MouseEventKind::Down(MouseButton::Left) => {
                self.handle_mouse_click(mouse.column, mouse.row, area)
            }
            MouseEventKind::Drag(MouseButton::Left) if self.picker.is_some() => {
                self.handle_picker_drag(mouse.row, area);
                UiAction::None
            }
            MouseEventKind::Drag(MouseButton::Left) => self.handle_scrollbar_drag(mouse.row, area),
            MouseEventKind::ScrollUp => self.handle_mouse_scroll(mouse.column, mouse.row, area, -1),
            MouseEventKind::ScrollDown => {
                self.handle_mouse_scroll(mouse.column, mouse.row, area, 1)
            }
            _ => UiAction::None,
        }
    }

    pub(in crate::tui) fn handle_mouse_click(
        &mut self,
        column: u16,
        row: u16,
        area: Rect,
    ) -> UiAction {
        self.scrollbar_drag = None;
        // Ein offener Dialog fängt alle Klicks ab.
        if self.edit.is_some() {
            return self.handle_edit_click(column, row, area);
        }
        if let Some(action) = self.handle_delete_click(column, row, area) {
            return action;
        }
        if self.config_confirm.is_some() {
            return self.handle_config_confirm_click(column, row, area);
        }
        if self.param_move.is_some() {
            return self.handle_move_click(column, row, area);
        }
        if self.picker.is_some() {
            return self.handle_picker_click(column, row, area);
        }
        if self.confirm.is_some() {
            return self.handle_confirm_click(column, row, area);
        }

        let layout = UiLayout::compute(area, self);
        let (load_button, unload_button) = action_button_rects(layout.actions_area);
        if rect_contains(delete_button_rect(layout.actions_area), column, row) {
            self.request_delete();
        } else if rect_contains(load_button, column, row) {
            self.focus = Focus::LoadButton;
            return self.request_operation(OperationKind::Switch);
        } else if rect_contains(unload_button, column, row) {
            self.focus = Focus::UnloadButton;
            return self.request_operation(OperationKind::Unload);
        } else if self.handle_scrollbar_click(&layout, column, row) {
            // Der Scrollbalken liegt über der Liste und hat Vorrang.
        } else if rect_contains(layout.models_area, column, row) {
            self.handle_model_click(layout.models_area, column, row);
        } else if rect_contains(layout.llama_area, column, row) {
            return self.handle_param_click(Focus::LlamaParams, layout.llama_area, column, row);
        } else if rect_contains(layout.opencode_area, column, row) {
            return self.handle_param_click(
                Focus::OpencodeParams,
                layout.opencode_area,
                column,
                row,
            );
        }
        UiAction::None
    }

    fn handle_model_click(&mut self, list_area: Rect, column: u16, row: u16) {
        self.focus = Focus::Models;
        let model_count = self
            .snapshot
            .as_ref()
            .map(|snapshot| snapshot.models.len())
            .unwrap_or(0);
        if let Some(index) = table_row_at(list_area, self.table_state.offset(), column, row)
            && index < model_count
        {
            self.set_selected_index(index);
        }
    }

    pub(in crate::tui) fn handle_mouse_scroll(
        &mut self,
        column: u16,
        row: u16,
        area: Rect,
        delta: isize,
    ) -> UiAction {
        if self.picker.is_some() && self.edit.is_none() && self.config_confirm.is_none() {
            self.handle_picker_scroll(column, row, area, delta);
            return UiAction::None;
        }
        if let Some(edit) = &mut self.edit {
            edit.help_scroll = edit.help_scroll.saturating_add_signed(delta as i16 * 3);
            return UiAction::None;
        }
        if self.telemetry_open() || self.dialog_open() {
            return UiAction::None;
        }
        let layout = UiLayout::compute(area, self);
        if rect_contains(layout.models_area, column, row) {
            self.focus = Focus::Models;
            self.select_relative(delta);
        } else if rect_contains(layout.llama_area, column, row) {
            self.focus = Focus::LlamaParams;
            self.select_param_relative(delta, true);
        } else if rect_contains(layout.opencode_area, column, row) {
            self.focus = Focus::OpencodeParams;
            self.select_param_relative(delta, false);
        }
        UiAction::None
    }
}

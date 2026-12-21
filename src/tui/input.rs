//! Maus- und Scrollbar-Behandlung sowie Tastatureingabe des Hauptfensters.

use super::*;

impl TuiState {
    pub(super) fn handle_mouse(&mut self, mouse: MouseEvent) -> UiAction {
        if matches!(mouse.kind, MouseEventKind::Up(MouseButton::Left)) {
            self.scrollbar_drag = None;
            return UiAction::None;
        }
        if self.active_operation.is_some() {
            return UiAction::None;
        }
        self.active_screen().handle_mouse(self, mouse)
    }

    pub(super) fn handle_main_mouse(&mut self, mouse: MouseEvent) -> UiAction {
        let area = self.last_area;
        if area.width < MIN_WIDTH || area.height < MIN_HEIGHT {
            return UiAction::None;
        }
        match mouse.kind {
            MouseEventKind::Down(MouseButton::Left) => {
                self.handle_mouse_click(mouse.column, mouse.row, area)
            }
            MouseEventKind::Drag(MouseButton::Left) => self.handle_scrollbar_drag(mouse.row, area),
            MouseEventKind::ScrollUp => self.handle_mouse_scroll(mouse.column, mouse.row, area, -1),
            MouseEventKind::ScrollDown => {
                self.handle_mouse_scroll(mouse.column, mouse.row, area, 1)
            }
            _ => UiAction::None,
        }
    }

    pub(super) fn scrollbar_tracks(&self, layout: &UiLayout) -> [(Focus, Rect, usize); 3] {
        [
            (
                Focus::Models,
                layout.models_area,
                self.snapshot
                    .as_ref()
                    .map(|snapshot| snapshot.models.len())
                    .unwrap_or(0),
            ),
            (
                Focus::LlamaParams,
                layout.llama_area,
                self.llama_entries().len(),
            ),
            (
                Focus::OpencodeParams,
                layout.opencode_area,
                self.opencode_entries().len(),
            ),
        ]
    }

    pub(super) fn pane_offset(&self, pane: Focus) -> usize {
        match pane {
            Focus::Models => self.table_state.offset(),
            Focus::LlamaParams => self.llama_table_state.offset(),
            Focus::OpencodeParams => self.opencode_table_state.offset(),
            _ => 0,
        }
    }

    pub(super) fn apply_scrollbar_offset(
        &mut self,
        pane: Focus,
        offset: usize,
        total: usize,
        viewport: usize,
    ) {
        if viewport == 0 || total == 0 {
            return;
        }
        let max_offset = total.saturating_sub(viewport);
        let offset = offset.min(max_offset);
        let end = offset.saturating_add(viewport).min(total);

        match pane {
            Focus::Models => {
                *self.table_state.offset_mut() = offset;
                let selected = self.selected.min(total - 1);
                if selected < offset || selected >= end {
                    let next = if selected < offset {
                        offset
                    } else {
                        end.saturating_sub(1)
                    };
                    self.set_selected_index(next);
                } else {
                    self.table_state.select(Some(selected));
                }
            }
            Focus::LlamaParams => {
                *self.llama_table_state.offset_mut() = offset;
                let selected = self.llama_selected.min(total - 1);
                if selected < offset || selected >= end {
                    self.llama_selected = if selected < offset {
                        offset
                    } else {
                        end.saturating_sub(1)
                    };
                }
                self.llama_table_state.select(Some(self.llama_selected));
            }
            Focus::OpencodeParams => {
                *self.opencode_table_state.offset_mut() = offset;
                let selected = self.opencode_selected.min(total - 1);
                if selected < offset || selected >= end {
                    self.opencode_selected = if selected < offset {
                        offset
                    } else {
                        end.saturating_sub(1)
                    };
                }
                self.opencode_table_state
                    .select(Some(self.opencode_selected));
            }
            _ => {}
        }
    }

    pub(super) fn begin_scrollbar_drag(
        &mut self,
        pane: Focus,
        track_len: usize,
        viewport: usize,
        total: usize,
        click_index: usize,
        current_offset: usize,
    ) {
        let max_offset = total.saturating_sub(viewport);
        let (thumb_start, thumb_len) =
            scrollbar_thumb_bounds(track_len, viewport, total, current_offset);
        let grab_offset = if click_index >= thumb_start && click_index < thumb_start + thumb_len {
            click_index - thumb_start
        } else {
            let center = thumb_len / 2;
            let max_thumb_start = track_len.saturating_sub(thumb_len);
            let desired_start = click_index.saturating_sub(center).min(max_thumb_start);
            let offset =
                scrollbar_offset_for_thumb_start(track_len, thumb_len, max_offset, desired_start);
            self.apply_scrollbar_offset(pane, offset, total, viewport);
            click_index
                .saturating_sub(desired_start)
                .min(thumb_len.saturating_sub(1))
        };
        self.scrollbar_drag = Some(ScrollbarDrag { pane, grab_offset });
    }

    pub(super) fn handle_scrollbar_drag(&mut self, row: u16, area: Rect) -> UiAction {
        if self.edit.is_some()
            || self.config_confirm.is_some()
            || self.confirm.is_some()
            || self.delete_confirm.is_some()
        {
            self.scrollbar_drag = None;
            return UiAction::None;
        }
        let Some(drag) = self.scrollbar_drag else {
            return UiAction::None;
        };
        let layout = UiLayout::compute(area, self);
        let tracks = self.scrollbar_tracks(&layout);
        let Some((_, pane_area, total)) = tracks
            .iter()
            .find(|(pane, _, _)| *pane == drag.pane)
            .copied()
        else {
            self.scrollbar_drag = None;
            return UiAction::None;
        };
        let Some(scrollbar_area) = scrollbar_area_for_list(pane_area, total) else {
            self.scrollbar_drag = None;
            return UiAction::None;
        };
        let viewport = table_visible_rows(pane_area);
        let track_len = scrollbar_area.height as usize;
        let relative_row = if row < scrollbar_area.y {
            0
        } else {
            (row - scrollbar_area.y) as usize
        }
        .min(track_len.saturating_sub(1));
        let current_offset = self.pane_offset(drag.pane);
        let (_, thumb_len) = scrollbar_thumb_bounds(track_len, viewport, total, current_offset);
        let max_thumb_start = track_len.saturating_sub(thumb_len);
        let desired_start = relative_row
            .saturating_sub(drag.grab_offset)
            .min(max_thumb_start);
        let max_offset = total.saturating_sub(viewport);
        let offset =
            scrollbar_offset_for_thumb_start(track_len, thumb_len, max_offset, desired_start);
        self.apply_scrollbar_offset(drag.pane, offset, total, viewport);
        UiAction::None
    }
}

impl TuiState {
    pub(super) fn handle_mouse_click(&mut self, column: u16, row: u16, area: Rect) -> UiAction {
        self.scrollbar_drag = None;
        if self.edit.is_some() {
            let popup = edit_popup_area(area);
            let (confirm, cancel) =
                popup_button_rects(popup, EDIT_CONFIRM_LABEL, EDIT_CANCEL_LABEL);
            if rect_contains(confirm, column, row) {
                if let Some(edit) = self.edit.take() {
                    self.config_confirm = Some(edit);
                }
            } else if rect_contains(cancel, column, row) {
                self.edit = None;
            }
            return UiAction::None;
        }
        if self.handle_delete_click(column, row, area) {
            return UiAction::None;
        }
        if self.config_confirm.is_some() {
            let popup = config_confirm_popup_area(area);
            let (confirm, cancel) =
                popup_button_rects(popup, CONFIG_CONFIRM_LABEL, CONFIG_CONFIRM_CANCEL_LABEL);
            if rect_contains(confirm, column, row) {
                if let Some(edit) = self.config_confirm.take() {
                    return UiAction::SaveConfig(edit);
                }
            } else if rect_contains(cancel, column, row) {
                self.config_confirm = None;
            }
            return UiAction::None;
        }
        if let Some(dialog) = &self.confirm {
            let popup = confirm_popup_area(area);
            let (confirm, cancel) = popup_button_rects(
                popup,
                dialog.action.confirm_button_label(),
                CONFIRM_CANCEL_LABEL,
            );
            if rect_contains(confirm, column, row) {
                if let Some(dialog) = self.confirm.take() {
                    return UiAction::StartOperation(dialog.action, dialog.target);
                }
            } else if rect_contains(cancel, column, row) {
                self.confirm = None;
            }
            return UiAction::None;
        }

        let layout = UiLayout::compute(area, self);
        let (load_button, unload_button) = action_button_rects(layout.actions_area);
        if rect_contains(delete_button_rect(layout.actions_area), column, row) {
            self.request_delete();
            return UiAction::None;
        }
        if rect_contains(load_button, column, row) {
            self.focus = Focus::LoadButton;
            return self.request_operation(OperationKind::Switch);
        }
        if rect_contains(unload_button, column, row) {
            self.focus = Focus::UnloadButton;
            return self.request_operation(OperationKind::Unload);
        }

        let tracks = self.scrollbar_tracks(&layout);
        for (pane, pane_area, total) in tracks {
            let Some(scrollbar_area) = scrollbar_area_for_list(pane_area, total) else {
                continue;
            };
            if rect_contains(scrollbar_area, column, row) {
                self.focus = pane;
                let viewport = table_visible_rows(pane_area);
                let click_index = (row - scrollbar_area.y) as usize;
                let current_offset = self.pane_offset(pane);
                self.begin_scrollbar_drag(
                    pane,
                    scrollbar_area.height as usize,
                    viewport,
                    total,
                    click_index,
                    current_offset,
                );
                return UiAction::None;
            }
        }

        if rect_contains(layout.models_area, column, row) {
            self.focus = Focus::Models;
            let model_count = self
                .snapshot
                .as_ref()
                .map(|snapshot| snapshot.models.len())
                .unwrap_or(0);
            if let Some(index) =
                table_row_at(layout.models_area, self.table_state.offset(), column, row)
                && index < model_count
            {
                self.set_selected_index(index);
            }
            return UiAction::None;
        }

        if rect_contains(layout.llama_area, column, row) {
            let len = self.llama_entries().len();
            if let Some(index) = table_row_at(
                layout.llama_area,
                self.llama_table_state.offset(),
                column,
                row,
            ) && index < len
            {
                if self.focus == Focus::LlamaParams && self.llama_selected == index {
                    self.open_param_edit(Focus::LlamaParams);
                } else {
                    self.focus = Focus::LlamaParams;
                    self.select_param_index(index, true);
                }
            } else {
                self.focus = Focus::LlamaParams;
            }
            return UiAction::None;
        }

        if rect_contains(layout.opencode_area, column, row) {
            let len = self.opencode_entries().len();
            if let Some(index) = table_row_at(
                layout.opencode_area,
                self.opencode_table_state.offset(),
                column,
                row,
            ) && index < len
            {
                if self.focus == Focus::OpencodeParams && self.opencode_selected == index {
                    self.open_param_edit(Focus::OpencodeParams);
                } else {
                    self.focus = Focus::OpencodeParams;
                    self.select_param_index(index, false);
                }
            } else {
                self.focus = Focus::OpencodeParams;
            }
            return UiAction::None;
        }

        UiAction::None
    }

    pub(super) fn handle_mouse_scroll(
        &mut self,
        column: u16,
        row: u16,
        area: Rect,
        delta: isize,
    ) -> UiAction {
        if self.telemetry_open()
            || self.edit.is_some()
            || self.config_confirm.is_some()
            || self.confirm.is_some()
            || self.delete_confirm.is_some()
        {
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

    pub(super) fn handle_key(&mut self, key: KeyEvent) -> UiAction {
        if !matches!(key.kind, KeyEventKind::Press | KeyEventKind::Repeat) {
            return UiAction::None;
        }
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let ctrl_c = ctrl && matches!(key.code, KeyCode::Char('c' | 'C'));

        if self.active_operation.is_some() {
            // Während eines laufenden Vorgangs nicht beenden und keine Eingaben annehmen.
            return UiAction::None;
        }
        self.active_screen().handle_key(self, key, ctrl_c)
    }

    pub(super) fn handle_main_key(&mut self, key: KeyEvent, ctrl_c: bool) -> UiAction {
        if self.delete_confirm.is_some() {
            return self.handle_delete_key(&key, ctrl_c);
        }
        if self.edit.is_some() {
            return self.handle_edit_key(&key, ctrl_c);
        }
        if self.config_confirm.is_some() {
            return self.handle_config_confirm_key(&key, ctrl_c);
        }

        if self.confirm.is_some() {
            if ctrl_c || matches!(key.code, KeyCode::Esc | KeyCode::Char('n' | 'N')) {
                self.confirm = None;
                return UiAction::None;
            }
            if matches!(key.code, KeyCode::Char('y' | 'Y') | KeyCode::Enter)
                && let Some(dialog) = self.confirm.take()
            {
                return UiAction::StartOperation(dialog.action, dialog.target);
            }
            return UiAction::None;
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
            KeyCode::Char('x' | 'X') | KeyCode::Delete => {
                self.request_delete();
                UiAction::None
            }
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

    pub(super) fn handle_focus_key(&mut self, key: KeyEvent) -> UiAction {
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
                KeyCode::Down | KeyCode::Char('j') => {
                    self.focus = Focus::UnloadButton;
                    UiAction::None
                }
                _ => UiAction::None,
            },
            Focus::UnloadButton => match key.code {
                KeyCode::Enter | KeyCode::Char(' ') => {
                    self.request_operation(OperationKind::Unload)
                }
                KeyCode::Up | KeyCode::Char('k') => {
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

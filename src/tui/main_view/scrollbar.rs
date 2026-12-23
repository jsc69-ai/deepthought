//! Ziehen der Scrollbalken.

use super::*;

impl TuiState {
    pub(in crate::tui) fn scrollbar_tracks(&self, layout: &UiLayout) -> [(Focus, Rect, usize); 3] {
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

    pub(in crate::tui) fn pane_offset(&self, pane: Focus) -> usize {
        match pane {
            Focus::Models => self.table_state.offset(),
            Focus::LlamaParams => self.llama_table_state.offset(),
            Focus::OpencodeParams => self.opencode_table_state.offset(),
            _ => 0,
        }
    }

    pub(in crate::tui) fn apply_scrollbar_offset(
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

    pub(in crate::tui) fn begin_scrollbar_drag(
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

    pub(in crate::tui) fn handle_scrollbar_drag(&mut self, row: u16, area: Rect) -> UiAction {
        if self.dialog_open() {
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

    /// Klick auf einen Scrollbalken; `false`, wenn keiner getroffen wurde.
    pub(in crate::tui) fn handle_scrollbar_click(
        &mut self,
        layout: &UiLayout,
        column: u16,
        row: u16,
    ) -> bool {
        for (pane, pane_area, total) in self.scrollbar_tracks(layout) {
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
                return true;
            }
        }
        false
    }
}

//! Maus in der Benchmark-Ansicht.

use super::*;

/// Mausrad in Ergebnistabelle und Text.
const WHEEL_ROWS: isize = 3;

impl TuiState {
    pub(in crate::tui) fn handle_bench_mouse(&mut self, mouse: MouseEvent) -> UiAction {
        let area = self.last_area;
        if area.width < MIN_WIDTH || area.height < MIN_HEIGHT {
            return UiAction::None;
        }
        let (column, row) = (mouse.column, mouse.row);
        match mouse.kind {
            MouseEventKind::Down(MouseButton::Left) => self.handle_bench_click(column, row, area),
            MouseEventKind::Drag(MouseButton::Left) => {
                if let Some(focus) = self.bench.dragging {
                    self.drag_scrollbar(focus, &BenchLayout::compute(area), row);
                }
                UiAction::None
            }
            MouseEventKind::ScrollUp => self.scroll_bench(column, row, area, -1),
            MouseEventKind::ScrollDown => self.scroll_bench(column, row, area, 1),
            _ => UiAction::None,
        }
    }

    fn handle_bench_click(&mut self, column: u16, row: u16, area: Rect) -> UiAction {
        let hit = |rect: Rect| rect_contains(rect, column, row);
        self.bench.dragging = None;
        if self.bench.unsaved.is_some() {
            let (save, discard) =
                popup_button_rects(bench_popup_area(area), SAVE_LABEL, DISCARD_LABEL);
            if hit(save) {
                return self.save_unsaved();
            }
            if hit(discard) {
                self.bench.unsaved = None;
            }
            return UiAction::None;
        }
        if self.bench.start.is_some() {
            let (start, cancel) =
                popup_button_rects(bench_popup_area(area), START_LABEL, START_CANCEL_LABEL);
            if hit(start) {
                return self.confirm_bench();
            }
            if hit(cancel) {
                self.bench.start = None;
            }
            return UiAction::None;
        }

        if self.bench.delete.is_some() {
            let (delete, keep) =
                popup_button_rects(bench_popup_area(area), DELETE_LABEL, KEEP_LABEL);
            if hit(delete) {
                return self.confirm_delete_results();
            }
            if hit(keep) {
                self.bench.delete = None;
            }
            return UiAction::None;
        }

        self.sync_result_filter();
        self.bench.filter.typing = false;
        let layout = BenchLayout::compute(area);
        for (button, _, rect) in result_buttons(layout.results) {
            if hit(rect) {
                match button {
                    ResultButton::Model => self.bench.next_model_filter(),
                    ResultButton::Search => self.bench.start_search(),
                    ResultButton::Delete => self.bench.request_delete_results(false),
                    ResultButton::DeleteAll => self.bench.request_delete_results(true),
                }
                return UiAction::None;
            }
        }
        for button in option_buttons(layout.options, self.bench.busy()) {
            if hit(button.rect) {
                return self.press_bench_button(button.kind);
            }
        }
        let text = panel_scroll_area(layout.panel);
        let bars = [
            (
                BenchFocus::Results,
                layout.results,
                self.bench.filter.shown_count(),
            ),
            (BenchFocus::Text, text, self.bench.panel.total()),
        ];
        let bar = bars
            .into_iter()
            .find(|(_, list, total)| scrollbar_area_for_list(*list, *total).is_some_and(hit));
        if let Some((focus, ..)) = bar {
            self.bench.focus = focus;
            self.bench.dragging = Some(focus);
            self.drag_scrollbar(focus, &layout, row);
        } else if hit(layout.panel) {
            self.bench.focus = BenchFocus::Text;
        } else if hit(layout.tests) {
            self.bench.focus = BenchFocus::Tests;
            let (table, len) = self.bench.focused_table();
            let clicked = table_row_at(layout.tests, table.offset(), column, row)
                .filter(|index| *index < len);
            if let Some(index) = clicked {
                // Das Kästchen schaltet sofort, der Name erst beim zweiten Klick.
                let on_box = column < layout.tests.x + 6;
                let again = table.selected() == Some(index);
                table.select(Some(index));
                if on_box || again {
                    self.bench.toggle_test(index);
                }
            }
        } else if hit(layout.results) {
            self.bench.focus = BenchFocus::Results;
            let (table, len) = self.bench.focused_table();
            let clicked = table_row_at(layout.results, table.offset(), column, row)
                .filter(|index| *index < len);
            if clicked.is_some() {
                table.select(clicked);
            }
        }
        UiAction::None
    }

    fn press_bench_button(&mut self, button: BenchButton) -> UiAction {
        match button {
            BenchButton::FewerRuns => self.bench.change_runs(-1),
            BenchButton::MoreRuns => self.bench.change_runs(1),
            BenchButton::Shorter => self.bench.change_tokens(-1),
            BenchButton::Longer => self.bench.change_tokens(1),
            BenchButton::Kind => self.bench.switch_kind(),
            BenchButton::Start => return self.request_bench(),
            BenchButton::Cancel => self.cancel_bench(),
        }
        UiAction::None
    }

    fn drag_scrollbar(&mut self, focus: BenchFocus, layout: &BenchLayout, row: u16) {
        if focus == BenchFocus::Text {
            let list = panel_scroll_area(layout.panel);
            if let Some(offset) = scrollbar_jump(list, self.bench.panel.total(), row) {
                self.bench.panel.scroll_to(offset);
            }
            return;
        }
        let list = layout.results;
        if let Some(offset) = scrollbar_jump(list, self.bench.filter.shown_count(), row) {
            *self.bench.table_of(BenchFocus::Results).0 =
                TableState::new().with_offset(offset).with_selected(offset);
        }
    }

    fn scroll_bench(&mut self, column: u16, row: u16, area: Rect, delta: isize) -> UiAction {
        if self.bench.dialog_open() {
            return UiAction::None;
        }
        let layout = BenchLayout::compute(area);
        let bench = &mut self.bench;
        if rect_contains(layout.panel, column, row) {
            let offset = bench.panel.offset.saturating_add_signed(delta * WHEEL_ROWS);
            bench.panel.scroll_to(offset);
            return UiAction::None;
        }
        let (focus, step) = if rect_contains(layout.results, column, row) {
            (BenchFocus::Results, WHEEL_ROWS)
        } else if rect_contains(layout.tests, column, row) {
            (BenchFocus::Tests, 1)
        } else {
            return UiAction::None;
        };
        let (table, len) = bench.table_of(focus);
        if len > 0 {
            let index = table.selected().unwrap_or(0);
            table.select(Some(index.saturating_add_signed(delta * step).min(len - 1)));
        }
        UiAction::None
    }
}

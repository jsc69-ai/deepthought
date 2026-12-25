//! Tastatur der Benchmark-Ansicht.

use super::*;

impl TuiState {
    pub(in crate::tui) fn handle_bench_key(&mut self, key: &KeyEvent, ctrl_c: bool) -> UiAction {
        if self.bench.unsaved.is_some() {
            return match key.code {
                _ if ctrl_c => UiAction::Quit,
                KeyCode::Char('y' | 'Y') => self.save_unsaved(),
                KeyCode::Char('n' | 'N') => {
                    self.bench.unsaved = None;
                    UiAction::None
                }
                _ => UiAction::None,
            };
        }
        if self.bench.start.is_some() {
            return self.handle_start_key(key, ctrl_c);
        }
        if self.bench.delete.is_some() {
            match key.code {
                KeyCode::Char('y' | 'Y') => return self.confirm_delete_results(),
                KeyCode::Char('n' | 'N') | KeyCode::Esc => self.bench.delete = None,
                _ if ctrl_c => self.bench.delete = None,
                _ => {}
            }
            return UiAction::None;
        }
        self.sync_result_filter();
        if self.bench.filter.typing {
            self.bench.handle_search_key(key, ctrl_c);
            return UiAction::None;
        }
        if ctrl_c && !self.bench.busy() {
            return UiAction::Quit;
        }
        if ctrl_c || key.code == KeyCode::Esc {
            if self.bench.busy() {
                self.cancel_bench();
            } else {
                return self.switch_view(ActiveView::Main);
            }
            return UiAction::None;
        }
        if self.move_bench_selection(key.code) {
            return UiAction::None;
        }
        match key.code {
            KeyCode::Tab => {
                self.bench.focus = match self.bench.focus {
                    BenchFocus::Tests => BenchFocus::Text,
                    BenchFocus::Text => BenchFocus::Results,
                    BenchFocus::Results => BenchFocus::Tests,
                };
            }
            KeyCode::BackTab => {
                self.bench.focus = match self.bench.focus {
                    BenchFocus::Tests => BenchFocus::Results,
                    BenchFocus::Text => BenchFocus::Tests,
                    BenchFocus::Results => BenchFocus::Text,
                };
            }
            KeyCode::Char('p' | 'P') => self.bench.toggle_output(),
            KeyCode::Char('f' | 'F') => self.bench.next_model_filter(),
            KeyCode::Char('/') => self.bench.start_search(),
            KeyCode::Char('x') | KeyCode::Delete => self.bench.request_delete_results(false),
            KeyCode::Char('X') => self.bench.request_delete_results(true),
            KeyCode::Left | KeyCode::Right
                if self.bench.focus == BenchFocus::Text && self.bench.output_shown() =>
            {
                let next = key.code == KeyCode::Right;
                self.bench.change_reply(if next { 1 } else { -1 });
            }
            KeyCode::Char('q' | 'Q') => return UiAction::Quit,
            KeyCode::Char('b' | 'B') => return self.switch_view(ActiveView::Main),
            // Ab hier nur ohne laufenden Benchmark.
            _ if self.bench.busy() => {}
            KeyCode::Enter => return self.request_bench(),
            KeyCode::Char('r' | 'R') | KeyCode::F(5) => return self.reload_bench(),
            KeyCode::Char(' ') => {
                if let Some(index) = self.bench.list().table.selected() {
                    self.bench.focus = BenchFocus::Tests;
                    self.bench.toggle_test(index);
                }
            }
            KeyCode::Char('m' | 'M') => self.bench.switch_kind(),
            KeyCode::Char('a' | 'A') => self.bench.toggle_all(),
            KeyCode::Char('+') => self.bench.change_runs(1),
            KeyCode::Char('-') => self.bench.change_runs(-1),
            KeyCode::Right => self.bench.change_tokens(1),
            KeyCode::Left => self.bench.change_tokens(-1),
            _ => {}
        }
        UiAction::None
    }

    fn move_bench_selection(&mut self, code: KeyCode) -> bool {
        const PAGE: usize = 10;
        let bench = &mut self.bench;
        if bench.focus == BenchFocus::Text {
            let panel = &mut bench.panel;
            let target = match code {
                KeyCode::PageUp => Some(panel.offset.saturating_sub(panel.page())),
                KeyCode::PageDown => Some(panel.offset + panel.page()),
                code => moved_selection(code, panel.offset, panel.max_offset() + 1),
            };
            if let Some(target) = target {
                panel.scroll_to(target);
            }
            return target.is_some();
        }
        let (table, len) = bench.focused_table();
        let index = table.selected().unwrap_or(0);
        let target = match code {
            KeyCode::PageUp => Some(index.saturating_sub(PAGE)),
            KeyCode::PageDown => Some(index + PAGE),
            code => moved_selection(code, index, len),
        };
        let Some(target) = target else {
            return false;
        };
        if len > 0 {
            table.select(Some(target.min(len - 1)));
        }
        true
    }

    fn handle_start_key(&mut self, key: &KeyEvent, ctrl_c: bool) -> UiAction {
        if ctrl_c || key.code == KeyCode::Esc {
            self.bench.start = None;
            return UiAction::None;
        }
        match key.code {
            KeyCode::Enter => return self.confirm_bench(),
            KeyCode::Backspace => {
                self.bench.comment.pop();
            }
            KeyCode::Char(character)
                if !key
                    .modifiers
                    .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) =>
            {
                self.bench.comment.push(character);
            }
            _ => {}
        }
        self.count_replaced();
        UiAction::None
    }

    pub(super) fn save_unsaved(&mut self) -> UiAction {
        match self.bench.unsaved.take() {
            Some(unsaved) => UiAction::SaveBench(unsaved.rows),
            None => UiAction::None,
        }
    }
}

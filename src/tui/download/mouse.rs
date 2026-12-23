//! Maus in der Download-Ansicht.

use super::*;

impl TuiState {
    pub(in crate::tui) fn handle_download_mouse(&mut self, mouse: MouseEvent) -> UiAction {
        let area = self.last_area;
        if area.width < MIN_WIDTH || area.height < MIN_HEIGHT {
            return UiAction::None;
        }
        match mouse.kind {
            MouseEventKind::Down(MouseButton::Left) => {
                if self.download.phase == DownloadUiPhase::Confirming {
                    let popup = download_confirm_popup_area(area);
                    let (confirm, cancel) =
                        popup_button_rects(popup, DOWNLOAD_CONFIRM_LABEL, DOWNLOAD_CANCEL_LABEL);
                    if rect_contains(confirm, mouse.column, mouse.row) {
                        match self.build_download_plan() {
                            Ok(plan) => return UiAction::StartDownload(plan),
                            Err(message) => self.download.form_error = Some(message),
                        }
                    } else if rect_contains(cancel, mouse.column, mouse.row) {
                        self.download.phase = DownloadUiPhase::SelectQuant;
                        self.download.form_error = None;
                    }
                }
            }
            MouseEventKind::ScrollUp | MouseEventKind::ScrollDown => {
                let delta: isize = if mouse.kind == MouseEventKind::ScrollUp {
                    -1
                } else {
                    1
                };
                match self.download.phase {
                    DownloadUiPhase::RepoResults if !self.download.search_results.is_empty() => {
                        let len = self.download.search_results.len();
                        self.download.selected_result = self
                            .download
                            .selected_result
                            .saturating_add_signed(delta)
                            .min(len - 1);
                    }
                    DownloadUiPhase::SelectQuant => {
                        let len = self
                            .download
                            .repo_files
                            .as_ref()
                            .map(|files| files.quantizations.len())
                            .unwrap_or(0);
                        if len > 0 {
                            self.download.selected_quant = self
                                .download
                                .selected_quant
                                .saturating_add_signed(delta)
                                .min(len - 1);
                        }
                    }
                    _ => {}
                }
            }
            _ => {}
        }
        UiAction::None
    }
}

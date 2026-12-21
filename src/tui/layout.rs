//! Layoutberechnung und Hit-Testing.

use super::*;

pub(super) fn rect_contains(rect: Rect, column: u16, row: u16) -> bool {
    rect.width > 0
        && rect.height > 0
        && column >= rect.x
        && column < rect.x.saturating_add(rect.width)
        && row >= rect.y
        && row < rect.y.saturating_add(rect.height)
}

pub(super) fn table_row_at(area: Rect, offset: usize, column: u16, row: u16) -> Option<usize> {
    let inner_left = area.x.saturating_add(1);
    let inner_right = area.x.saturating_add(area.width).saturating_sub(1);
    let first_row = area.y.saturating_add(2);
    let last_row_exclusive = area.y.saturating_add(area.height).saturating_sub(1);
    if column < inner_left || column >= inner_right || row < first_row || row >= last_row_exclusive
    {
        return None;
    }
    Some(offset.saturating_add((row - first_row) as usize))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct UiLayout {
    pub(super) header_area: Rect,
    pub(super) status_area: Rect,
    pub(super) models_area: Rect,
    pub(super) actions_area: Rect,
    pub(super) info_area: Rect,
    pub(super) llama_area: Rect,
    pub(super) opencode_area: Rect,
    pub(super) notice_area: Rect,
    pub(super) footer_area: Rect,
}

impl UiLayout {
    pub(super) fn compute(area: Rect, state: &TuiState) -> Self {
        let notice_text = state
            .notice
            .as_ref()
            .map(|notice| notice.text.as_str())
            .unwrap_or("Bereit.");
        let inner_width = area.width.saturating_sub(2).max(1) as usize;
        let estimated_lines = estimate_wrapped_lines(notice_text, inner_width) + 1;
        let max_notice_height = area.height.saturating_sub(1 + 4 + 13 + 1).clamp(3, 10);
        let notice_height = (estimated_lines as u16 + 2).clamp(3, max_notice_height);

        let [
            header_area,
            status_area,
            main_area,
            notice_area,
            footer_area,
        ] = Layout::vertical([
            Constraint::Length(1),
            Constraint::Length(4),
            Constraint::Min(13),
            Constraint::Length(notice_height),
            Constraint::Length(1),
        ])
        .areas(area);
        let [left_area, right_area] =
            Layout::horizontal([Constraint::Percentage(40), Constraint::Percentage(60)])
                .areas(main_area);
        let [models_area, actions_area] =
            Layout::vertical([Constraint::Min(5), Constraint::Length(5)]).areas(left_area);
        let [info_area, llama_area, opencode_area] = Layout::vertical([
            Constraint::Length(5),
            Constraint::Min(4),
            Constraint::Min(4),
        ])
        .areas(right_area);
        Self {
            header_area,
            status_area,
            models_area,
            actions_area,
            info_area,
            llama_area,
            opencode_area,
            notice_area,
            footer_area,
        }
    }
}

pub(super) fn action_button_rects(actions_area: Rect) -> (Rect, Rect) {
    let x = actions_area.x.saturating_add(1);
    let width = actions_area.width.saturating_sub(2);
    let y = actions_area.y.saturating_add(1);
    (
        Rect::new(x, y, width, 1),
        Rect::new(x, y.saturating_add(1), width, 1),
    )
}

/// Schaltfläche „Löschen“ (dritte Zeile des Aktionsbereichs).
pub(super) fn delete_button_rect(actions_area: Rect) -> Rect {
    Rect::new(
        actions_area.x.saturating_add(1),
        actions_area.y.saturating_add(3),
        actions_area.width.saturating_sub(2),
        1,
    )
}

pub(super) fn popup_inner(popup: Rect) -> Rect {
    Rect::new(
        popup.x.saturating_add(1),
        popup.y.saturating_add(1),
        popup.width.saturating_sub(2),
        popup.height.saturating_sub(2),
    )
}

pub(super) fn confirm_popup_area(area: Rect) -> Rect {
    popup_area(area, 11)
}

pub(super) fn edit_popup_area(area: Rect) -> Rect {
    popup_area(area, 11)
}

pub(super) fn config_confirm_popup_area(area: Rect) -> Rect {
    popup_area(area, 12)
}

pub(super) fn popup_button_rects(
    popup: Rect,
    confirm_label: &str,
    cancel_label: &str,
) -> (Rect, Rect) {
    let inner = popup_inner(popup);
    let y = inner.y.saturating_add(inner.height.saturating_sub(1));
    let confirm_text = format!("[ {confirm_label} ]");
    let confirm_width = (confirm_text.chars().count() as u16).min(inner.width);
    let gap = 2u16.min(inner.width.saturating_sub(confirm_width));
    let cancel_x = inner.x.saturating_add(confirm_width).saturating_add(gap);
    let remaining = inner.x.saturating_add(inner.width).saturating_sub(cancel_x);
    let cancel_text = format!("[ {cancel_label} ]");
    let cancel_width = (cancel_text.chars().count() as u16).min(remaining);
    (
        Rect::new(inner.x, y, confirm_width, 1),
        Rect::new(cancel_x, y, cancel_width, 1),
    )
}

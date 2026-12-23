//! Aufteilung und Klickflächen des Hauptfensters.

use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::tui) struct UiLayout {
    pub(in crate::tui) header_area: Rect,
    pub(in crate::tui) status_area: Rect,
    pub(in crate::tui) models_area: Rect,
    pub(in crate::tui) actions_area: Rect,
    pub(in crate::tui) info_area: Rect,
    pub(in crate::tui) llama_area: Rect,
    pub(in crate::tui) opencode_area: Rect,
    pub(in crate::tui) notice_area: Rect,
    pub(in crate::tui) footer_area: Rect,
}

impl UiLayout {
    pub(in crate::tui) fn compute(area: Rect, state: &TuiState) -> Self {
        let notice_text = state
            .notice
            .as_ref()
            .map(|notice| notice.text.as_str())
            .unwrap_or("Bereit.");
        let inner_width = area.width.saturating_sub(2).max(1) as usize;
        let estimated_lines = estimate_wrapped_lines(notice_text, inner_width) + 1;
        // Immer nach dem längsten Hinweistext, damit nichts springt, wenn der
        // Fokus wechselt; bei Mindesthöhe bleibt es bei einer Zeile.
        let footer_height = (wrap_hints(MODELS_HINTS, area.width as usize).len() as u16)
            .min(area.height.saturating_sub(MIN_HEIGHT) + 1);
        let max_notice_height = area
            .height
            .saturating_sub(1 + 4 + 13 + footer_height)
            .clamp(3, 10);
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
            Constraint::Length(footer_height),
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

pub(in crate::tui) fn action_button_rects(actions_area: Rect) -> (Rect, Rect) {
    let x = actions_area.x.saturating_add(1);
    let width = actions_area.width.saturating_sub(2);
    let y = actions_area.y.saturating_add(1);
    (
        Rect::new(x, y, width, 1),
        Rect::new(x, y.saturating_add(1), width, 1),
    )
}

/// Schaltfläche „Löschen“ (dritte Zeile des Aktionsbereichs).
pub(in crate::tui) fn delete_button_rect(actions_area: Rect) -> Rect {
    Rect::new(
        actions_area.x.saturating_add(1),
        actions_area.y.saturating_add(3),
        actions_area.width.saturating_sub(2),
        1,
    )
}

pub(in crate::tui) fn confirm_popup_area(area: Rect) -> Rect {
    popup_area(area, 11)
}

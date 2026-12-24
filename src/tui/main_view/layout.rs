//! Aufteilung und Klickflächen des Hauptfensters.

use super::*;

/// Info-Bereich und beide Parameterlisten mit je einer Zeile.
const MAIN_MIN_HEIGHT: u16 = 13;
const LIVE_MAX_HEIGHT: u16 = 9;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::tui) struct UiLayout {
    pub(in crate::tui) header_area: Rect,
    pub(in crate::tui) status_area: Rect,
    /// Messwerte; Höhe 0, wenn der Platz fehlt.
    pub(in crate::tui) live_area: Rect,
    pub(in crate::tui) models_area: Rect,
    pub(in crate::tui) vram_area: Rect,
    pub(in crate::tui) actions_area: Rect,
    pub(in crate::tui) info_area: Rect,
    pub(in crate::tui) llama_area: Rect,
    pub(in crate::tui) opencode_area: Rect,
    pub(in crate::tui) notice_area: Rect,
    pub(in crate::tui) footer_area: Rect,
}

impl UiLayout {
    pub(in crate::tui) fn compute(area: Rect, state: &TuiState) -> Self {
        let width = area.width.max(1) as usize;
        // Immer nach dem längsten Hinweistext, damit nichts springt, wenn der
        // Fokus wechselt; bei Mindesthöhe bleibt es bei einer Zeile.
        let footer_height = (wrap_hints(MODELS_HINTS, width).len() as u16)
            .min(area.height.saturating_sub(MIN_HEIGHT) + 1);
        let status_height = estimate_wrapped_lines(&state.status_line(), width).min(3) as u16;
        // Meldungen gehen vor Messwerte; beide lassen den Listen ihre Mindesthöhe.
        let free = area
            .height
            .saturating_sub(1 + status_height + MAIN_MIN_HEIGHT + 1 + footer_height);
        let notice_height = (estimate_wrapped_lines(&state.notice_line(), width) as u16)
            .min(8)
            .clamp(1, free.max(1));
        let live_height = match free.saturating_sub(notice_height) {
            0..3 => 0,
            // Die andere Hälfte bekommen die Listen.
            height => (height / 2).clamp(3, LIVE_MAX_HEIGHT),
        };

        let [
            header_area,
            status_area,
            live_area,
            main_area,
            actions_area,
            notice_area,
            footer_area,
        ] = Layout::vertical([
            Constraint::Length(1),
            Constraint::Length(status_height),
            Constraint::Length(live_height),
            Constraint::Min(MAIN_MIN_HEIGHT),
            Constraint::Length(1),
            Constraint::Length(notice_height),
            Constraint::Length(footer_height),
        ])
        .areas(area);
        // Schmal brauchen die Parameter den Platz nötiger als die VRAM-Balken.
        let left_share = if area.width < 100 { 46 } else { 54 };
        let [left_area, right_area] =
            Layout::horizontal([Constraint::Percentage(left_share), Constraint::Fill(1)])
                .areas(main_area);
        let [models_area, vram_area] =
            Layout::vertical([Constraint::Min(5), Constraint::Length(3)]).areas(left_area);
        let [info_area, llama_area, opencode_area] = Layout::vertical([
            Constraint::Length(5),
            Constraint::Fill(3),
            Constraint::Fill(2),
        ])
        .areas(right_area);
        Self {
            header_area,
            status_area,
            live_area,
            models_area,
            vram_area,
            actions_area,
            info_area,
            llama_area,
            opencode_area,
            notice_area,
            footer_area,
        }
    }
}

/// Schaltflächen der Aktionszeile; davor bleibt je eine Spalte für `>`.
pub(super) const ACTION_LABELS: [&str; 3] = ["Laden/Wechseln", "Entladen", "Löschen (x)"];

fn action_rects(actions_area: Rect) -> [Rect; 3] {
    let mut x = actions_area.x;
    ACTION_LABELS.map(|label| {
        let width = label.chars().count() as u16 + 4;
        let rect = Rect::new(x + 1, actions_area.y, width, 1).intersection(actions_area);
        x += width + 2;
        rect
    })
}

pub(in crate::tui) fn action_button_rects(actions_area: Rect) -> (Rect, Rect) {
    let [load, unload, _] = action_rects(actions_area);
    (load, unload)
}

pub(in crate::tui) fn delete_button_rect(actions_area: Rect) -> Rect {
    let [_, _, delete] = action_rects(actions_area);
    delete
}

pub(in crate::tui) fn confirm_popup_area(area: Rect) -> Rect {
    popup_area(area, 11)
}

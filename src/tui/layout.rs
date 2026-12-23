//! Allgemeine Geometrie und Hit-Testing.

use super::*;

pub(in crate::tui) fn rect_contains(rect: Rect, column: u16, row: u16) -> bool {
    rect.width > 0
        && rect.height > 0
        && column >= rect.x
        && column < rect.x.saturating_add(rect.width)
        && row >= rect.y
        && row < rect.y.saturating_add(rect.height)
}

pub(in crate::tui) fn table_row_at(
    area: Rect,
    offset: usize,
    column: u16,
    row: u16,
) -> Option<usize> {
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

pub(in crate::tui) fn popup_inner(popup: Rect) -> Rect {
    Rect::new(
        popup.x.saturating_add(1),
        popup.y.saturating_add(1),
        popup.width.saturating_sub(2),
        popup.height.saturating_sub(2),
    )
}

pub(in crate::tui) fn popup_area(area: Rect, desired_height: u16) -> Rect {
    let width = area.width.saturating_sub(6).clamp(30, 78).min(area.width);
    let height = desired_height.min(area.height);
    area.centered(Constraint::Length(width), Constraint::Length(height))
}

pub(in crate::tui) fn popup_button_rects(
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

/// Vergibt die Zeilen einer Fläche von oben nach unten.
pub(in crate::tui) struct RowStack {
    area: Rect,
    used: u16,
}

impl RowStack {
    pub(in crate::tui) fn new(area: Rect) -> Self {
        Self { area, used: 0 }
    }

    /// Die nächsten `height` Zeilen; `None`, wenn sie nicht mehr ganz passen.
    pub(in crate::tui) fn take(&mut self, height: u16) -> Option<Rect> {
        if height == 0 || height > self.area.height - self.used {
            return None;
        }
        let row = Rect::new(
            self.area.x,
            self.area.y + self.used,
            self.area.width,
            height,
        );
        self.used += height;
        Some(row)
    }

    /// Alles, was noch frei ist.
    pub(in crate::tui) fn rest(&mut self) -> Option<Rect> {
        self.take(self.area.height - self.used)
    }
}

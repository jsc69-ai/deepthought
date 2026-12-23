//! Benannte Stile der TUI. Farben mit fester Bedeutung stehen nur hier;
//! Farben, die einen Bereich unterscheiden (CPU, GPU, Slots), bleiben dort.

use super::*;

fn fg(color: Color) -> Style {
    Style::new().fg(color)
}

pub(in crate::tui) fn bold() -> Style {
    Style::new().add_modifier(Modifier::BOLD)
}

/// Normaler Text auf Flächen mit eigener Farbe.
pub(in crate::tui) fn text() -> Style {
    fg(Color::White)
}

pub(in crate::tui) fn text_bold() -> Style {
    text().add_modifier(Modifier::BOLD)
}

/// Nebensächliches: Hinweise, Beschriftungen, leere Bereiche.
pub(in crate::tui) fn muted() -> Style {
    fg(Color::Gray)
}

/// Fehlende Werte in Diagrammen und Rastern.
pub(in crate::tui) fn faint() -> Style {
    fg(Color::DarkGray)
}

/// Überschriften, Eingaben und Fokus.
pub(in crate::tui) fn accent() -> Style {
    fg(Color::Cyan)
}

pub(in crate::tui) fn accent_bold() -> Style {
    accent().add_modifier(Modifier::BOLD)
}

pub(in crate::tui) fn warning() -> Style {
    fg(Color::Yellow)
}

pub(in crate::tui) fn warning_bold() -> Style {
    warning().add_modifier(Modifier::BOLD)
}

pub(in crate::tui) fn error() -> Style {
    fg(Color::Red)
}

pub(in crate::tui) fn error_bold() -> Style {
    error().add_modifier(Modifier::BOLD)
}

pub(in crate::tui) fn success() -> Style {
    fg(Color::Green)
}

pub(in crate::tui) fn success_bold() -> Style {
    success().add_modifier(Modifier::BOLD)
}

/// Ausgewählte Zeile und Programmname in Kopfzeilen.
pub(in crate::tui) fn highlight() -> Style {
    highlight_plain().add_modifier(Modifier::BOLD)
}

pub(in crate::tui) fn highlight_plain() -> Style {
    fg(Color::Black).bg(Color::Cyan)
}

/// Schaltflächen und das fokussierte Formularfeld.
pub(in crate::tui) fn button() -> Style {
    fg(Color::Black)
        .bg(Color::Yellow)
        .add_modifier(Modifier::BOLD)
}

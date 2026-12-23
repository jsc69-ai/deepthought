//! Terminalmodi, die auch bei einem Absturz zurückgesetzt werden müssen.

use super::*;

/// Schaltet die Mauserfassung ein und beim Verwerfen wieder aus – auch wenn ein
/// Panic den Stapel abbaut. Der Panic-Hook von `ratatui` setzt nur Rohmodus und
/// Alternativbildschirm zurück; die Maus bliebe sonst erfasst.
pub(in crate::tui) struct MouseCapture<W: io::Write> {
    out: W,
}

impl<W: io::Write> MouseCapture<W> {
    pub(in crate::tui) fn enable(mut out: W) -> io::Result<Self> {
        ratatui::crossterm::execute!(out, EnableMouseCapture)?;
        Ok(Self { out })
    }
}

impl<W: io::Write> Drop for MouseCapture<W> {
    fn drop(&mut self) {
        // Beim Aufräumen gibt es keinen sinnvollen Fehlerweg.
        let _ = ratatui::crossterm::execute!(self.out, DisableMouseCapture);
    }
}

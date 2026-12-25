//! Tab-Leiste, Wechsel der Ansicht und die Rückfrage vor dem Beenden.
//!
//! Läufe und Downloads arbeiten in Hintergrundthreads und laufen beim Wechseln
//! weiter; nur modale Dialoge und Vorgänge sperren die Tabs.

use super::*;

#[cfg(test)]
mod tests;

/// Reihenfolge der Leiste; Taste `1` wählt den ersten Tab.
const TABS: [(ActiveView, &str); 4] = [
    (ActiveView::Main, "Modelle"),
    (ActiveView::Telemetry, "Telemetrie"),
    (ActiveView::Download, "Download"),
    (ActiveView::Bench, "Benchmark"),
];
const APP_NAME: &str = " DeepThought ";
/// Ab hier passt neben die Tabs auch der Status der Ansicht.
const NAME_MIN_WIDTH: u16 = 102;
const DIGITS_MIN_WIDTH: u16 = 80;

const QUIT_LABEL: &str = "y: Beenden";
const STAY_LABEL: &str = "n/Esc: Weiterlaufen lassen";

struct Tab {
    view: ActiveView,
    label: String,
    rect: Rect,
}

fn tab_bar_area(area: Rect) -> Rect {
    Rect {
        height: area.height.min(1),
        ..area
    }
}

/// Tabs mit ihren Klickflächen. Welche Teile entfallen, hängt nur von der
/// Breite ab, damit nichts springt, wenn sich ein Fortschritt ändert.
fn tabs(bar: Rect, state: &TuiState) -> Vec<Tab> {
    let mut x = bar.x;
    if bar.width >= NAME_MIN_WIDTH {
        x += APP_NAME.len() as u16 + 1;
    }
    TABS.iter()
        .enumerate()
        .map(|(index, (view, name))| {
            let mut label = String::from(" ");
            if bar.width >= DIGITS_MIN_WIDTH {
                label.push_str(&format!("{} ", index + 1));
            }
            label.push_str(name);
            if let Some(badge) = state.tab_badge(*view) {
                label.push(' ');
                label.push_str(&badge);
            }
            label.push(' ');
            let width = label.chars().count() as u16;
            let rect = Rect::new(x, bar.y, width, 1).intersection(bar);
            x += width + 1;
            Tab {
                view: *view,
                label,
                rect,
            }
        })
        .collect()
}

pub(super) fn draw_tab_bar(
    frame: &mut Frame,
    area: Rect,
    state: &TuiState,
    router_url: &str,
    (status, style): (String, Style),
) {
    let bar = tab_bar_area(area);
    if bar.width >= NAME_MIN_WIDTH {
        frame.render_widget(styled_line(APP_NAME, theme::accent_bold()), bar);
    }
    let locked = state.tabs_locked();
    let mut end = bar.x;
    for tab in tabs(bar, state) {
        let style = if tab.view == state.view {
            // Unterstrichen, damit der aktive Tab auch ohne Farbe erkennbar ist.
            theme::highlight().add_modifier(Modifier::UNDERLINED)
        } else if locked {
            theme::muted().add_modifier(Modifier::DIM)
        } else {
            theme::chip()
        };
        frame.render_widget(styled_line(tab.label, style), tab.rect);
        end = tab.rect.right();
    }

    let free = usize::from(bar.right().saturating_sub(end + 1));
    let url = Span::styled(router_url.to_owned(), theme::muted());
    let status = Span::styled(status, style);
    let gap = || Span::raw(" · ");
    let mut choices = vec![Line::from(vec![url, gap(), status.clone()])];
    if state.mode == RunMode::Simulation {
        // Die Betriebsart bleibt auch schmal erkennbar.
        let short = Span::styled("SIM", theme::warning_bold());
        choices.push(Line::from(vec![short.clone(), gap(), status]));
        choices.push(Line::from(short));
    } else {
        choices.push(Line::from(status));
    }
    if let Some(line) = choices.into_iter().find(|line| line.width() <= free) {
        let width = line.width() as u16;
        let rect = Rect::new(bar.right() - width, bar.y, width, bar.height);
        frame.render_widget(line, rect);
    }
}

pub(super) fn draw_quit_popup(frame: &mut Frame, area: Rect, state: &TuiState) {
    let mut content: Vec<Line> = state
        .unfinished_work()
        .into_iter()
        .map(|text| styled_line(text, theme::warning_bold()))
        .collect();
    content.push(Line::default());
    content.push(Line::from(if state.registering() {
        "Gerade werden die Konfigurationsdateien geschrieben; Beenden ist gleich wieder möglich."
    } else if content.len() == 1 {
        "Alles ist fertig. DeepThought beenden?"
    } else {
        "Abbrechen und DeepThought beenden?"
    }));
    draw_dialog_popup(
        frame,
        quit_popup_area(area),
        "Beenden",
        content,
        QUIT_LABEL,
        STAY_LABEL,
    );
}

fn quit_popup_area(area: Rect) -> Rect {
    popup_area(area, 11)
}

impl TuiState {
    /// Fortschritt eines Hintergrundvorgangs oder sein noch nicht gesehenes Ende.
    fn tab_badge(&self, view: ActiveView) -> Option<String> {
        let (running, finished) = match view {
            ActiveView::Main | ActiveView::Telemetry => return None,
            ActiveView::Download => (self.download.badge(), self.download_finished),
            ActiveView::Bench => (self.bench.badge(), self.bench_finished),
        };
        running.or_else(|| finished.map(|ok| if ok { "✓" } else { "✗" }.to_owned()))
    }

    /// Vermerkt das Ende eines Vorgangs, dessen Tab gerade nicht offen ist.
    pub(super) fn mark_finished(&mut self, view: ActiveView, ok: bool) {
        let finished = (self.view != view).then_some(ok);
        match view {
            ActiveView::Download => self.download_finished = finished,
            ActiveView::Bench => self.bench_finished = finished,
            ActiveView::Main | ActiveView::Telemetry => {}
        }
    }

    /// In der sichtbaren Ansicht wartet ein Dialog auf eine Antwort.
    pub(super) fn modal_open(&self) -> bool {
        self.quit_confirm
            || match self.view {
                ActiveView::Main => self.dialog_open(),
                ActiveView::Telemetry => false,
                ActiveView::Download => self.download.phase == DownloadUiPhase::Confirming,
                ActiveView::Bench => self.bench.dialog_open(),
            }
    }

    pub(super) fn tabs_locked(&self) -> bool {
        self.input_blocked() || self.modal_open()
    }

    pub(super) fn switch_view(&mut self, view: ActiveView) -> UiAction {
        if self.view == view || self.tabs_locked() {
            return UiAction::None;
        }
        self.scrollbar_drag = None;
        self.bench.leave();
        match view {
            ActiveView::Main => self.show_main(),
            ActiveView::Telemetry => {
                self.open_telemetry();
                return UiAction::TelemetryRefresh;
            }
            ActiveView::Download => {
                self.view = ActiveView::Download;
                self.download_finished = None;
            }
            ActiveView::Bench => {
                self.bench_finished = None;
                return self.open_bench();
            }
        }
        UiAction::None
    }

    /// Tab einer Zifferntaste; im Suchfeld gehören Ziffern zum Text.
    pub(super) fn tab_for_key(&self, key: &KeyEvent) -> Option<ActiveView> {
        let typing = match self.view {
            ActiveView::Download => self.download.phase == DownloadUiPhase::SearchInput,
            ActiveView::Bench => self.bench.typing(),
            ActiveView::Main | ActiveView::Telemetry => false,
        };
        let KeyCode::Char(digit @ '1'..='4') = key.code else {
            return None;
        };
        if typing || self.tabs_locked() || !key.modifiers.is_empty() {
            return None;
        }
        Some(TABS[digit as usize - '1' as usize].0)
    }

    pub(super) fn tab_at(&self, column: u16, row: u16) -> Option<ActiveView> {
        tabs(tab_bar_area(self.last_area), self)
            .into_iter()
            .find(|tab| rect_contains(tab.rect, column, row))
            .map(|tab| tab.view)
    }

    /// Was beim Beenden verloren ginge.
    fn unfinished_work(&self) -> Vec<String> {
        let mut work = Vec::new();
        if self.bench.busy() {
            work.push("Benchmark läuft noch; seine Ergebnisse gehen verloren.".to_owned());
        }
        if self.bench.has_unsaved() {
            work.push("Benchmark-Ergebnisse sind noch nicht gespeichert.".to_owned());
        }
        if self.download.running() {
            work.push(self.mode.download_texts().quit_warning.to_owned());
        }
        work
    }

    /// Ein Abbruch könnte jetzt nur eine der beiden Dateien geändert lassen.
    fn registering(&self) -> bool {
        self.download.running()
            && self
                .download
                .progress
                .as_ref()
                .is_some_and(|progress| progress.phase == HfPhase::Registering)
    }

    /// Beendet sofort oder fragt nach, wenn noch etwas läuft.
    pub(super) fn request_quit(&mut self) -> UiAction {
        if self.unfinished_work().is_empty() {
            return UiAction::Quit;
        }
        self.quit_confirm = true;
        UiAction::None
    }

    fn confirm_quit(&mut self) -> UiAction {
        if self.registering() {
            return UiAction::None;
        }
        self.cancel_bench();
        self.request_download_cancel();
        UiAction::Quit
    }

    pub(super) fn handle_quit_key(&mut self, key: &KeyEvent, ctrl_c: bool) -> UiAction {
        match key.code {
            KeyCode::Char('y' | 'Y') => return self.confirm_quit(),
            KeyCode::Char('n' | 'N') | KeyCode::Esc => self.quit_confirm = false,
            _ if ctrl_c => self.quit_confirm = false,
            _ => {}
        }
        UiAction::None
    }

    pub(super) fn handle_quit_mouse(&mut self, mouse: MouseEvent) -> UiAction {
        if mouse.kind != MouseEventKind::Down(MouseButton::Left) {
            return UiAction::None;
        }
        let popup = quit_popup_area(self.last_area);
        let (quit, stay) = popup_button_rects(popup, QUIT_LABEL, STAY_LABEL);
        if rect_contains(quit, mouse.column, mouse.row) {
            return self.confirm_quit();
        }
        if rect_contains(stay, mouse.column, mouse.row) {
            self.quit_confirm = false;
        }
        UiAction::None
    }
}

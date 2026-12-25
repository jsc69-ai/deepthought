//! Rahmen der Download-Ansicht.

use super::*;

pub(in crate::tui) fn draw_download_view(frame: &mut Frame, area: Rect, state: &TuiState) {
    let download = &state.download;
    let [_tab_bar, body_area, footer_area] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Min(3),
        Constraint::Length(1),
    ])
    .areas(area);
    let footer_text = match download.phase {
        DownloadUiPhase::SearchInput => {
            "Text eingeben  ·  Enter: Suchen  ·  Esc: zurück  ·  Ctrl+C: Suche verwerfen"
        }
        DownloadUiPhase::Searching => {
            "Suche läuft ...  ·  Esc: Suche abbrechen  ·  Ctrl+C: schließen"
        }
        DownloadUiPhase::RepoResults => {
            "↑/↓ bzw. Mausrad: Treffer  ·  Enter: Repository wählen  ·  Esc: Suche"
        }
        DownloadUiPhase::LoadingRepo => {
            "Dateiliste wird geladen ...  ·  Esc: zurück  ·  Ctrl+C: schließen"
        }
        DownloadUiPhase::SelectQuant => {
            "↑/↓ bzw. Mausrad: Quantisierung  ·  m: mmproj  ·  t: MTP  ·  Enter: Weiter  ·  Esc: zurück"
        }
        DownloadUiPhase::Preparing => {
            "GGUF-Metadaten werden gelesen ...  ·  Esc: zurück  ·  Ctrl+C: schließen"
        }
        DownloadUiPhase::Confirming => {
            "↑/↓/Tab: Feld  ·  tippen/Backspace  ·  Ctrl+U: leeren  ·  Enter: Start  ·  Esc: zurück"
        }
        DownloadUiPhase::Downloading => {
            "Esc/q/Ctrl+C: Download abbrechen (.part bleibt)  ·  1-4: Ansicht, Download läuft weiter"
        }
        DownloadUiPhase::Finished => "Esc/Enter: Download-Ansicht schließen",
    };
    let phase_tag = match download.phase {
        DownloadUiPhase::Downloading => state.mode.download_texts().running_title,
        DownloadUiPhase::Finished => " Ergebnis ",
        DownloadUiPhase::Confirming => " Bestätigung ",
        _ => " HuggingFace ",
    };
    let footer = Line::from(vec![
        Span::styled(phase_tag, theme::highlight_plain()),
        Span::raw(format!("  {footer_text}")),
    ]);
    draw_footer(frame, footer_area, footer);

    let inner_height = body_area.height.saturating_sub(2) as usize;
    let inner_width = body_area.width.saturating_sub(2) as usize;
    let lines = download_content_lines(state, inner_height, inner_width);
    let border_color = match download.phase {
        DownloadUiPhase::Finished => match &download.outcome {
            Some(Ok(_)) => Color::Green,
            _ => Color::Red,
        },
        DownloadUiPhase::Confirming => Color::Yellow,
        _ => Color::Cyan,
    };
    let block = panel_block()
        .title(Span::styled(
            format!(" {} ", state.mode.title("HuggingFace Modell-Download")),
            Style::new().fg(border_color).add_modifier(Modifier::BOLD),
        ))
        .border_style(Style::new().fg(border_color));
    frame.render_widget(
        Paragraph::new(lines)
            .wrap(Wrap { trim: false })
            .block(block),
        body_area,
    );
    if download.phase == DownloadUiPhase::Confirming {
        draw_download_confirm_popup(frame, area, state);
    }
}

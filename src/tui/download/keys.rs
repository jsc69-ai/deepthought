//! Tastatur in der Download-Ansicht, je Phase eine Funktion.

use super::*;

impl TuiState {
    pub(in crate::tui) fn handle_download_key(&mut self, key: &KeyEvent, ctrl_c: bool) -> UiAction {
        match self.download.phase {
            DownloadUiPhase::SearchInput => self.key_search_input(key, ctrl_c),
            DownloadUiPhase::Searching => {
                self.key_while_waiting(key, ctrl_c, DownloadUiPhase::SearchInput)
            }
            DownloadUiPhase::RepoResults => self.key_repo_results(key, ctrl_c),
            DownloadUiPhase::LoadingRepo => {
                self.key_while_waiting(key, ctrl_c, DownloadUiPhase::RepoResults)
            }
            DownloadUiPhase::SelectQuant => self.key_select_quant(key, ctrl_c),
            DownloadUiPhase::Preparing => {
                self.key_while_waiting(key, ctrl_c, DownloadUiPhase::SelectQuant)
            }
            DownloadUiPhase::Confirming => self.key_confirming(key, ctrl_c),
            DownloadUiPhase::Downloading => self.key_downloading(key, ctrl_c),
            DownloadUiPhase::Finished => self.key_finished(key, ctrl_c),
        }
    }

    /// Während einer Abfrage: `Esc` verwirft sie und geht einen Schritt zurück.
    fn key_while_waiting(
        &mut self,
        key: &KeyEvent,
        ctrl_c: bool,
        back: DownloadUiPhase,
    ) -> UiAction {
        if ctrl_c {
            self.close_download_view();
        } else if matches!(key.code, KeyCode::Esc) {
            // Neue Nummer: die noch laufende Antwort wird ignoriert.
            self.download.bump_seq();
            self.download.phase = back;
            self.download.error = None;
        }
        UiAction::None
    }

    fn key_search_input(&mut self, key: &KeyEvent, ctrl_c: bool) -> UiAction {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let alt = key.modifiers.contains(KeyModifiers::ALT);
        if ctrl_c {
            self.close_download_view();
            return UiAction::None;
        }
        match key.code {
            KeyCode::Esc => return self.switch_view(ActiveView::Main),
            KeyCode::Enter => return self.start_download_search(),
            KeyCode::Backspace => {
                self.download.search_input.pop();
                self.download.error = None;
            }
            KeyCode::Char(character)
                if !ctrl
                    && !alt
                    && !character.is_control()
                    && self.download.search_input.chars().count() < 200 =>
            {
                self.download.search_input.push(character);
                self.download.error = None;
            }
            _ => {}
        }
        UiAction::None
    }

    fn key_repo_results(&mut self, key: &KeyEvent, ctrl_c: bool) -> UiAction {
        if ctrl_c {
            self.close_download_view();
            return UiAction::None;
        }
        if let Some(index) = moved_selection(
            key.code,
            self.download.selected_result,
            self.download.search_results.len(),
        ) {
            self.download.selected_result = index;
            return UiAction::None;
        }
        match key.code {
            KeyCode::Esc => {
                self.download.phase = DownloadUiPhase::SearchInput;
                self.download.error = None;
            }
            KeyCode::Enter => {
                let Some(summary) = self
                    .download
                    .search_results
                    .get(self.download.selected_result)
                else {
                    self.download.error = Some("Keine Treffer ausgewählt.".to_owned());
                    return UiAction::None;
                };
                let repo = summary.id.clone();
                let context_length = summary.context_length;
                let seq = self.download.bump_seq();
                self.download.repo = Some(repo.clone());
                self.download.phase = DownloadUiPhase::LoadingRepo;
                self.download.error = None;
                return UiAction::HfList {
                    seq,
                    repo,
                    context_length,
                };
            }
            _ => {}
        }
        UiAction::None
    }

    fn key_select_quant(&mut self, key: &KeyEvent, ctrl_c: bool) -> UiAction {
        if ctrl_c {
            self.close_download_view();
            return UiAction::None;
        }
        let quant_len = self
            .download
            .repo_files
            .as_ref()
            .map(|files| files.quantizations.len())
            .unwrap_or(0);
        if let Some(index) = moved_selection(key.code, self.download.selected_quant, quant_len) {
            self.download.selected_quant = index;
            self.download.error = None;
            return UiAction::None;
        }
        match key.code {
            KeyCode::Esc => {
                self.download.phase = DownloadUiPhase::RepoResults;
                self.download.error = None;
            }
            KeyCode::Char('t' | 'T') => self.cycle_mtp(1),
            KeyCode::Char('m' | 'M') => {
                let mmproj_len = self
                    .download
                    .repo_files
                    .as_ref()
                    .map(|files| files.mmproj_files.len())
                    .unwrap_or(0);
                self.download.selected_mmproj = match self.download.selected_mmproj {
                    None if mmproj_len > 0 => Some(0),
                    Some(index) if index + 1 < mmproj_len => Some(index + 1),
                    _ => None,
                };
                self.download.error = None;
                self.rank_quantizations();
            }
            KeyCode::Enter => {
                let Some(quant) = self.download.selected_quantization() else {
                    self.download.error = Some("Keine Quantisierung ausgewählt.".to_owned());
                    return UiAction::None;
                };
                let Some(first) = quant.first_file() else {
                    self.download.error = Some("Quantisierung enthält keine Datei.".to_owned());
                    return UiAction::None;
                };
                let Some(repo) = self.download.repo.clone() else {
                    return UiAction::None;
                };
                let first_file = first.path.clone();
                // Der Kopf dieser Datei ist schon gelesen: keine weitere Anfrage.
                let known_context = self
                    .download
                    .repo_files
                    .as_ref()
                    .and_then(|files| files.header.as_ref())
                    .filter(|(path, _)| *path == first_file)
                    .and_then(|(_, header)| header.context_length);
                if let Some(context_length) = known_context {
                    self.initialize_download_form(context_length);
                    return UiAction::None;
                }
                let hf_default = self
                    .download
                    .repo_files
                    .as_ref()
                    .and_then(|files| files.hf_context_length);
                let seq = self.download.bump_seq();
                self.download.phase = DownloadUiPhase::Preparing;
                self.download.error = None;
                return UiAction::HfPrepare {
                    seq,
                    repo,
                    first_file,
                    hf_default,
                };
            }
            _ => {}
        }
        UiAction::None
    }

    fn key_confirming(&mut self, key: &KeyEvent, ctrl_c: bool) -> UiAction {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let alt = key.modifiers.contains(KeyModifiers::ALT);
        if ctrl_c || matches!(key.code, KeyCode::Esc) {
            self.download.phase = DownloadUiPhase::SelectQuant;
            self.download.form_error = None;
            return UiAction::None;
        }
        match key.code {
            KeyCode::Tab | KeyCode::Down => {
                self.download.form_field = (self.download.form_field + 1) % DOWNLOAD_FORM_FIELDS;
            }
            KeyCode::BackTab | KeyCode::Up => {
                self.download.form_field =
                    (self.download.form_field + DOWNLOAD_FORM_FIELDS - 1) % DOWNLOAD_FORM_FIELDS;
            }
            KeyCode::Enter => match self.build_download_plan() {
                Ok(plan) => return UiAction::StartDownload(plan),
                Err(message) => {
                    self.download.form_error = Some(message);
                }
            },
            KeyCode::Left if self.download.form_field == MTP_FIELD => self.cycle_mtp(-1),
            KeyCode::Right | KeyCode::Char(' ') if self.download.form_field == MTP_FIELD => {
                self.cycle_mtp(1);
            }
            KeyCode::Backspace if self.download.form_field == MTP_FIELD => {
                self.set_mtp(hf::MtpChoice::Off);
            }
            KeyCode::Char(_) if self.download.form_field == MTP_FIELD => {}
            KeyCode::Left if self.download.form_field == MMPROJ_FIELD => {
                self.cycle_mmproj(-1);
            }
            KeyCode::Right if self.download.form_field == MMPROJ_FIELD => {
                self.cycle_mmproj(1);
            }
            KeyCode::Char(' ') if !ctrl && self.download.form_field == MMPROJ_FIELD => {
                self.cycle_mmproj(1);
            }
            KeyCode::Backspace if self.download.form_field == MMPROJ_FIELD => {
                self.download.form.mmproj.clear();
                self.download.form_error = None;
            }
            KeyCode::Char(_) if self.download.form_field == MMPROJ_FIELD => {}
            KeyCode::Backspace => {
                self.download.form.field_mut(self.download.form_field).pop();
                self.download.form_error = None;
            }
            KeyCode::Char('u' | 'U') if ctrl => {
                self.download
                    .form
                    .field_mut(self.download.form_field)
                    .clear();
                self.download.form_error = None;
            }
            KeyCode::Char(character) if !ctrl && !alt && !character.is_control() => {
                let field = self.download.form_field;
                let allowed = match field {
                    0 => character.is_ascii_alphanumeric() || matches!(character, '-' | '_' | '.'),
                    2 | 3 => character.is_ascii_digit(),
                    _ => true,
                };
                let max_len = match field {
                    0 => 128,
                    1 => 200,
                    2 | 3 => 20,
                    _ => 256,
                };
                if allowed {
                    let value = self.download.form.field_mut(field);
                    if value.chars().count() < max_len {
                        value.push(character);
                        self.download.form_error = None;
                    }
                }
            }
            _ => {}
        }
        UiAction::None
    }

    fn key_downloading(&mut self, key: &KeyEvent, ctrl_c: bool) -> UiAction {
        if ctrl_c || matches!(key.code, KeyCode::Esc | KeyCode::Char('q' | 'Q')) {
            self.request_download_cancel();
        }
        UiAction::None
    }

    fn key_finished(&mut self, key: &KeyEvent, ctrl_c: bool) -> UiAction {
        if ctrl_c
            || matches!(
                key.code,
                KeyCode::Esc | KeyCode::Enter | KeyCode::Char('q' | 'Q')
            )
        {
            self.close_download_view();
        }
        UiAction::None
    }
}

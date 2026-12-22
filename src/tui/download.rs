//! Download-Ansicht: Zustand, Eingabe, Planbildung und Worker.

use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum DownloadUiPhase {
    SearchInput,
    Searching,
    RepoResults,
    LoadingRepo,
    SelectQuant,
    Preparing,
    Confirming,
    Downloading,
    Finished,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct DownloadForm {
    pub(super) model_id: String,
    pub(super) display_name: String,
    pub(super) context_limit: String,
    pub(super) output_limit: String,
    pub(super) mmproj: String,
}

impl DownloadForm {
    pub(super) fn field(&self, index: usize) -> &str {
        match index {
            0 => &self.model_id,
            1 => &self.display_name,
            2 => &self.context_limit,
            3 => &self.output_limit,
            _ => &self.mmproj,
        }
    }

    pub(super) fn field_mut(&mut self, index: usize) -> &mut String {
        match index {
            0 => &mut self.model_id,
            1 => &mut self.display_name,
            2 => &mut self.context_limit,
            3 => &mut self.output_limit,
            _ => &mut self.mmproj,
        }
    }
}

pub(super) const DOWNLOAD_FORM_FIELDS: usize = 5;
/// Index des mmproj-Auswahlfelds im Bestätigungsformular.
pub(super) const MMPROJ_FIELD: usize = 4;

pub(super) struct DownloadState {
    pub(super) phase: DownloadUiPhase,
    pub(super) seq: u64,
    pub(super) search_input: String,
    pub(super) search_results: Vec<RepoSummary>,
    pub(super) selected_result: usize,
    pub(super) repo: Option<String>,
    pub(super) repo_files: Option<RepoFiles>,
    pub(super) selected_quant: usize,
    pub(super) selected_mmproj: Option<usize>,
    pub(super) form: DownloadForm,
    pub(super) form_field: usize,
    pub(super) form_error: Option<String>,
    pub(super) error: Option<String>,
    pub(super) progress: Option<DownloadProgress>,
    pub(super) plan: Option<DownloadPlan>,
    pub(super) outcome: Option<Result<DownloadOutcome, DownloadError>>,
    pub(super) cancel: Option<Arc<AtomicBool>>,
    pub(super) cancel_requested: bool,
}

impl DownloadState {
    pub(super) fn new() -> Self {
        Self {
            phase: DownloadUiPhase::SearchInput,
            seq: 0,
            search_input: String::new(),
            search_results: Vec::new(),
            selected_result: 0,
            repo: None,
            repo_files: None,
            selected_quant: 0,
            selected_mmproj: None,
            form: DownloadForm {
                model_id: String::new(),
                display_name: String::new(),
                context_limit: String::new(),
                output_limit: String::new(),
                mmproj: String::new(),
            },
            form_field: 0,
            form_error: None,
            error: None,
            progress: None,
            plan: None,
            outcome: None,
            cancel: None,
            cancel_requested: false,
        }
    }

    pub(super) fn bump_seq(&mut self) -> u64 {
        self.seq = self.seq.wrapping_add(1);
        self.seq
    }

    pub(super) fn selected_quantization(&self) -> Option<&Quantization> {
        self.repo_files
            .as_ref()
            .and_then(|files| files.quantizations.get(self.selected_quant))
    }

    pub(super) fn selected_mmproj_file(&self) -> Option<&hf::RemoteFile> {
        let index = self.selected_mmproj?;
        self.repo_files
            .as_ref()
            .and_then(|files| files.mmproj_files.get(index))
    }
}

impl TuiState {
    /// Wählt die nächste/vorherige mmproj-Datei (zyklisch inklusive „ohne“).
    pub(super) fn cycle_mmproj(&mut self, delta: i32) {
        let names: Vec<String> = self
            .download
            .repo_files
            .as_ref()
            .map(|files| {
                files
                    .mmproj_files
                    .iter()
                    .map(|file| file.file_name.clone())
                    .collect()
            })
            .unwrap_or_default();
        if names.is_empty() {
            return;
        }
        let current = names
            .iter()
            .position(|name| *name == self.download.form.mmproj)
            .map(|index| index as i32 + 1)
            .unwrap_or(0);
        let total = names.len() as i32 + 1;
        let next = (current + delta).rem_euclid(total);
        self.download.form.mmproj = if next == 0 {
            String::new()
        } else {
            names[(next - 1) as usize].clone()
        };
        self.download.form_error = None;
    }

    pub(super) fn open_download(&mut self) {
        self.scrollbar_drag = None;
        let seq = self.download.seq;
        self.view = ActiveView::Download;
        self.download = DownloadState::new();
        self.download.seq = seq;
    }

    pub(super) fn close_download_view(&mut self) {
        let seq = self.download.seq.wrapping_add(1);
        self.view = ActiveView::Main;
        self.download = DownloadState::new();
        self.download.seq = seq;
    }

    pub(super) fn download_worker_active(&self) -> bool {
        self.download_open()
            && matches!(
                self.download.phase,
                DownloadUiPhase::Searching
                    | DownloadUiPhase::LoadingRepo
                    | DownloadUiPhase::Preparing
                    | DownloadUiPhase::Downloading
            )
    }

    pub(super) fn initialize_download_form(&mut self, context_length: u64) {
        let Some(quant) = self.download.selected_quantization() else {
            self.download.phase = DownloadUiPhase::SelectQuant;
            self.download.error = Some("Keine Quantisierung ausgewählt.".to_owned());
            return;
        };
        let Some(first) = quant.first_file() else {
            self.download.phase = DownloadUiPhase::SelectQuant;
            self.download.error = Some("Quantisierung enthält keine Datei.".to_owned());
            return;
        };
        let model_id = hf::default_model_id(&first.file_name);
        let mmproj = self
            .download
            .selected_mmproj_file()
            .map(|file| file.file_name.clone())
            .unwrap_or_default();
        self.download.form = DownloadForm {
            model_id: model_id.clone(),
            display_name: model_id,
            context_limit: context_length.to_string(),
            output_limit: DEFAULT_OUTPUT_LIMIT.to_string(),
            mmproj,
        };
        self.download.form_field = 0;
        self.download.form_error = None;
        self.download.error = None;
        self.download.phase = DownloadUiPhase::Confirming;
    }

    pub(super) fn build_download_plan(&mut self) -> Result<DownloadPlan, String> {
        let repo = self
            .download
            .repo
            .clone()
            .ok_or_else(|| "Kein Repository ausgewählt.".to_owned())?;
        let Some(repo_files) = self.download.repo_files.clone() else {
            return Err("Keine Repository-Dateiliste geladen.".to_owned());
        };
        let quant = repo_files
            .quantizations
            .get(self.download.selected_quant)
            .cloned()
            .ok_or_else(|| "Keine Quantisierung ausgewählt.".to_owned())?;
        let model_id = self.download.form.model_id.clone();
        if !hf::is_valid_model_id(&model_id) {
            return Err(
                "Model-ID ist ungültig: erlaubt sind ASCII-Buchstaben/Ziffern sowie '-', '_' und '.' (Beginn alphanumerisch, kein '..', maximal 128 Zeichen)."
                    .to_owned(),
            );
        }
        let display_name = self.download.form.display_name.clone();
        hf::validate_display_name(&display_name)?;
        let context_limit = self
            .download
            .form
            .context_limit
            .trim()
            .parse::<u64>()
            .map_err(|_| "Kontextlimit muss eine ganze Zahl sein.".to_owned())?;
        let output_limit = self
            .download
            .form
            .output_limit
            .trim()
            .parse::<u64>()
            .map_err(|_| "Ausgabelimit muss eine ganze Zahl sein.".to_owned())?;
        hf::validate_limits(context_limit, output_limit)?;
        let mmproj_name = self.download.form.mmproj.trim();
        let mmproj = if mmproj_name.is_empty() {
            None
        } else {
            let Some(file) = repo_files
                .mmproj_files
                .iter()
                .find(|file| file.file_name == mmproj_name)
                .cloned()
            else {
                return Err(format!(
                    "mmproj-Datei '{mmproj_name}' ist im Repository nicht verfügbar (leer lassen für ohne mmproj)."
                ));
            };
            Some(file)
        };
        if self.dummy {
            // Simulation: keine Konfigurationspfade nötig, nichts wird gelesen oder geschrieben.
            return Ok(DownloadPlan {
                repo,
                model_id,
                display_name,
                context_limit,
                output_limit,
                models_dir: PathBuf::from("/simulation/models"),
                models_ini: PathBuf::from("/simulation/models.ini"),
                opencode_jsonc: PathBuf::from("/simulation/opencode.jsonc"),
                opencode_provider: self.opencode_provider.clone(),
                files: quant.files,
                mmproj,
            });
        }
        let models_dir = self
            .models_dir
            .as_ref()
            .ok_or_else(|| {
                "models_dir ist nicht konfiguriert (models_dir in config.toml oder --models-dir)."
                    .to_owned()
            })?
            .clone();
        let models_path = self.config.models.path.clone().ok_or_else(|| {
            "models_ini ist in der Tool-Konfiguration nicht konfiguriert.".to_owned()
        })?;
        let opencode_path = self.config.opencode.path.clone().ok_or_else(|| {
            "opencode_jsonc ist in der Tool-Konfiguration nicht konfiguriert.".to_owned()
        })?;
        let models_content =
            read_text(&models_path, "models.ini").map_err(|error| error.to_string())?;
        let opencode_content =
            read_text(&opencode_path, "opencode.jsonc").map_err(|error| error.to_string())?;
        let plan = DownloadPlan {
            repo,
            model_id,
            display_name,
            context_limit,
            output_limit,
            models_dir: hf::absolute_path(&models_dir),
            models_ini: hf::absolute_path(&models_path),
            opencode_jsonc: hf::absolute_path(&opencode_path),
            opencode_provider: self.opencode_provider.clone(),
            files: quant.files,
            mmproj,
        };
        hf::validate_download_plan(&plan, &models_content, &opencode_content)?;
        Ok(plan)
    }

    pub(super) fn request_download_cancel(&mut self) {
        if let Some(progress) = &self.download.progress
            && progress.phase == HfPhase::Registering
        {
            self.download.error =
                Some("Registrierung läuft bereits; Abbruch nicht mehr möglich.".to_owned());
            return;
        }
        if let Some(cancel) = &self.download.cancel {
            cancel.store(true, Ordering::Relaxed);
            self.download.cancel_requested = true;
        }
    }

    pub(super) fn start_download_search(&mut self) -> UiAction {
        let query = self.download.search_input.trim().to_owned();
        if query.is_empty() {
            self.download.error = Some("Suchbegriff darf nicht leer sein.".to_owned());
            return UiAction::None;
        }
        let seq = self.download.bump_seq();
        self.download.phase = DownloadUiPhase::Searching;
        self.download.error = None;
        self.download.search_results.clear();
        self.download.selected_result = 0;
        UiAction::HfSearch { seq, query }
    }

    pub(super) fn handle_download_key(&mut self, key: &KeyEvent, ctrl_c: bool) -> UiAction {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let alt = key.modifiers.contains(KeyModifiers::ALT);
        match self.download.phase {
            DownloadUiPhase::SearchInput => {
                if ctrl_c || matches!(key.code, KeyCode::Esc) {
                    self.close_download_view();
                    return UiAction::None;
                }
                match key.code {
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
            DownloadUiPhase::Searching => {
                if ctrl_c {
                    self.close_download_view();
                } else if matches!(key.code, KeyCode::Esc) {
                    self.download.seq = self.download.seq.wrapping_add(1);
                    self.download.phase = DownloadUiPhase::SearchInput;
                    self.download.error = None;
                }
                UiAction::None
            }
            DownloadUiPhase::RepoResults => {
                if ctrl_c {
                    self.close_download_view();
                    return UiAction::None;
                }
                match key.code {
                    KeyCode::Esc => {
                        self.download.phase = DownloadUiPhase::SearchInput;
                        self.download.error = None;
                    }
                    KeyCode::Up | KeyCode::Char('k') => {
                        self.download.selected_result =
                            self.download.selected_result.saturating_sub(1);
                    }
                    KeyCode::Down | KeyCode::Char('j') => {
                        if !self.download.search_results.is_empty() {
                            self.download.selected_result = (self.download.selected_result + 1)
                                .min(self.download.search_results.len() - 1);
                        }
                    }
                    KeyCode::Home => self.download.selected_result = 0,
                    KeyCode::End => {
                        self.download.selected_result =
                            self.download.search_results.len().saturating_sub(1);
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
                        let seq = self.download.bump_seq();
                        self.download.repo = Some(repo.clone());
                        self.download.phase = DownloadUiPhase::LoadingRepo;
                        self.download.error = None;
                        return UiAction::HfList { seq, repo };
                    }
                    _ => {}
                }
                UiAction::None
            }
            DownloadUiPhase::LoadingRepo => {
                if ctrl_c {
                    self.close_download_view();
                } else if matches!(key.code, KeyCode::Esc) {
                    self.download.seq = self.download.seq.wrapping_add(1);
                    self.download.phase = DownloadUiPhase::RepoResults;
                    self.download.error = None;
                }
                UiAction::None
            }
            DownloadUiPhase::SelectQuant => {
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
                match key.code {
                    KeyCode::Esc => {
                        self.download.phase = DownloadUiPhase::RepoResults;
                        self.download.error = None;
                    }
                    KeyCode::Up | KeyCode::Char('k') => {
                        self.download.selected_quant =
                            self.download.selected_quant.saturating_sub(1);
                        self.download.error = None;
                    }
                    KeyCode::Down | KeyCode::Char('j') => {
                        if quant_len > 0 {
                            self.download.selected_quant =
                                (self.download.selected_quant + 1).min(quant_len - 1);
                        }
                        self.download.error = None;
                    }
                    KeyCode::Home => {
                        self.download.selected_quant = 0;
                        self.download.error = None;
                    }
                    KeyCode::End => {
                        self.download.selected_quant = quant_len.saturating_sub(1);
                        self.download.error = None;
                    }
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
                    }
                    KeyCode::Enter => {
                        let Some(quant) = self.download.selected_quantization() else {
                            self.download.error =
                                Some("Keine Quantisierung ausgewählt.".to_owned());
                            return UiAction::None;
                        };
                        let Some(first) = quant.first_file() else {
                            self.download.error =
                                Some("Quantisierung enthält keine Datei.".to_owned());
                            return UiAction::None;
                        };
                        let Some(repo) = self.download.repo.clone() else {
                            return UiAction::None;
                        };
                        let first_file = first.path.clone();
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
            DownloadUiPhase::Preparing => {
                if ctrl_c {
                    self.close_download_view();
                } else if matches!(key.code, KeyCode::Esc) {
                    self.download.seq = self.download.seq.wrapping_add(1);
                    self.download.phase = DownloadUiPhase::SelectQuant;
                    self.download.error = None;
                }
                UiAction::None
            }
            DownloadUiPhase::Confirming => {
                if ctrl_c || matches!(key.code, KeyCode::Esc) {
                    self.download.phase = DownloadUiPhase::SelectQuant;
                    self.download.form_error = None;
                    return UiAction::None;
                }
                match key.code {
                    KeyCode::Tab | KeyCode::Down => {
                        self.download.form_field =
                            (self.download.form_field + 1) % DOWNLOAD_FORM_FIELDS;
                    }
                    KeyCode::BackTab | KeyCode::Up => {
                        self.download.form_field =
                            (self.download.form_field + DOWNLOAD_FORM_FIELDS - 1)
                                % DOWNLOAD_FORM_FIELDS;
                    }
                    KeyCode::Enter => match self.build_download_plan() {
                        Ok(plan) => return UiAction::StartDownload(plan),
                        Err(message) => {
                            self.download.form_error = Some(message);
                        }
                    },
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
                            0 => {
                                character.is_ascii_alphanumeric()
                                    || matches!(character, '-' | '_' | '.')
                            }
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
            DownloadUiPhase::Downloading => {
                if ctrl_c || matches!(key.code, KeyCode::Esc | KeyCode::Char('q' | 'Q')) {
                    self.request_download_cancel();
                }
                UiAction::None
            }
            DownloadUiPhase::Finished => {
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
    }
}

impl TuiState {
    pub(super) fn handle_download_mouse(&mut self, mouse: MouseEvent) -> UiAction {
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

pub(super) fn spawn_hf_search(
    sender: Sender<WorkerEvent>,
    seq: u64,
    query: String,
    token: Option<String>,
) -> Result<(), String> {
    thread::Builder::new()
        .name("deepthought-hf-search".to_owned())
        .spawn(move || {
            let result = (|| {
                let http = RealHfHttp::new()?;
                HfClient::new(http, token).search(&query)
            })();
            let _ = sender.send(WorkerEvent::HfSearch { seq, result });
        })
        .map(|_| ())
        .map_err(|error| format!("HuggingFace-Suche konnte nicht gestartet werden: {error}"))
}

pub(super) fn spawn_hf_repo(
    sender: Sender<WorkerEvent>,
    seq: u64,
    repo: String,
    token: Option<String>,
) -> Result<(), String> {
    thread::Builder::new()
        .name("deepthought-hf-repo".to_owned())
        .spawn(move || {
            let result = (|| {
                let http = RealHfHttp::new()?;
                HfClient::new(http, token).list_repo(&repo)
            })();
            let _ = sender.send(WorkerEvent::HfRepo { seq, result });
        })
        .map(|_| ())
        .map_err(|error| format!("Repository-Abfrage konnte nicht gestartet werden: {error}"))
}

pub(super) fn spawn_hf_prepare(
    sender: Sender<WorkerEvent>,
    seq: u64,
    repo: String,
    first_file: String,
    hf_default: Option<u64>,
    token: Option<String>,
) -> Result<(), String> {
    thread::Builder::new()
        .name("deepthought-hf-prepare".to_owned())
        .spawn(move || {
            let result = (|| {
                let http = RealHfHttp::new()?;
                let client = HfClient::new(http, token);
                Ok(client.resolve_context_length(&repo, &first_file, hf_default))
            })();
            let _ = sender.send(WorkerEvent::HfPrepared { seq, result });
        })
        .map(|_| ())
        .map_err(|error| format!("Metadatenabfrage konnte nicht gestartet werden: {error}"))
}

pub(super) fn spawn_hf_download(
    sender: Sender<WorkerEvent>,
    seq: u64,
    plan: DownloadPlan,
    cancel: Arc<AtomicBool>,
    token: Option<String>,
) -> Result<(), String> {
    thread::Builder::new()
        .name("deepthought-hf-download".to_owned())
        .spawn(move || {
            let result = (|| {
                let http = RealHfHttp::new().map_err(|message| DownloadError {
                    phase: HfPhase::Preflight,
                    message,
                })?;
                let client = HfClient::new(http, token);
                let mut progress = |progress: DownloadProgress| {
                    let _ = sender.send(WorkerEvent::HfProgress { seq, progress });
                };
                client.download_model(&plan, &cancel, &mut progress)
            })();
            let _ = sender.send(WorkerEvent::HfFinished { seq, result });
        })
        .map(|_| ())
        .map_err(|error| format!("Download konnte nicht gestartet werden: {error}"))
}

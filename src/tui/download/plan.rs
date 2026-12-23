//! Bestätigungsformular und Downloadplan.

use super::*;

impl TuiState {
    pub(in crate::tui) fn initialize_download_form(&mut self, context_length: u64) {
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

    pub(in crate::tui) fn build_download_plan(&mut self) -> Result<DownloadPlan, String> {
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
            mtp: self.download.mtp_choice(),
        };
        hf::validate_download_plan(&plan, &models_content, &opencode_content)?;
        Ok(plan)
    }
}

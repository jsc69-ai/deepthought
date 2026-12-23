//! Download mit Range-Resume, SHA256-Prüfung und anschließender Registrierung.

use super::*;

// ---------------------------------------------------------------------------
// Download mit Range-Resume, SHA256-Prüfung und Registrierung
// ---------------------------------------------------------------------------

pub(super) fn resolve_download_url(repo: &str, remote_path: &str) -> Result<Url, String> {
    let (owner, name) = split_repo_id(repo)?;
    let path_segments = validated_repo_segments(remote_path)?;
    let mut url = Url::parse(HF_BASE).map_err(|_| "HuggingFace-URL ungültig.".to_owned())?;
    let mut segments = url
        .path_segments_mut()
        .map_err(|_| "HuggingFace-URL ungültig.".to_owned())?;
    segments.extend([owner, name, "resolve", "main"]);
    for segment in path_segments {
        segments.push(segment);
    }
    drop(segments);
    Ok(url)
}

pub(super) fn parse_content_range_start(value: &str) -> Option<u64> {
    let rest = value.trim().strip_prefix("bytes ")?;
    let (start, _) = rest.split_once('-')?;
    start.trim().parse().ok()
}

pub(super) fn emit_progress(
    callback: &mut dyn FnMut(DownloadProgress),
    last: &mut Option<Instant>,
    progress: DownloadProgress,
    force: bool,
) {
    let now = Instant::now();
    if force
        || last.is_none_or(|previous| now.saturating_duration_since(previous) >= PROGRESS_INTERVAL)
    {
        *last = Some(now);
        callback(progress);
    }
}

pub(super) fn finish_hash(path: &Path, cancel: &AtomicBool) -> Result<Result<String, ()>, String> {
    let mut file = File::open(path).map_err(|error| {
        format!(
            "Datei '{}' kann nicht gelesen werden: {error}",
            path.display()
        )
    })?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; DOWNLOAD_CHUNK];
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Ok(Err(()));
        }
        let read = file.read(&mut buffer).map_err(|error| {
            format!(
                "Datei '{}' kann nicht gelesen werden: {error}",
                path.display()
            )
        })?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(Ok(format!("{:x}", hasher.finalize())))
}

pub(super) fn inspect_regular_file(
    path: &Path,
    phase: Phase,
    description: &str,
) -> Result<Option<u64>, DownloadError> {
    match fs::symlink_metadata(path) {
        Ok(metadata) => {
            if metadata.file_type().is_symlink() || !metadata.is_file() {
                return Err(DownloadError::new(
                    phase,
                    format!(
                        "{description} '{}' ist keine reguläre Datei.",
                        path.display()
                    ),
                ));
            }
            Ok(Some(metadata.len()))
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(DownloadError::new(
            phase,
            format!(
                "{description} '{}' kann nicht geprüft werden: {error}",
                path.display()
            ),
        )),
    }
}

impl<H: HfHttp> HfClient<H> {
    /// Lädt alle Dateien eines Plans herunter, verifiziert sie und registriert
    /// das Modell formatwahrend in `models.ini` und `opencode.jsonc`.
    ///
    /// Bricht der Benutzer ab, bleiben `.part`-Dateien für einen späteren
    /// Range-Resume erhalten. Der Router wird weder neu gestartet noch
    /// umgeladen.
    pub fn download_model(
        &self,
        plan: &DownloadPlan,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(DownloadProgress),
    ) -> Result<DownloadOutcome, DownloadError> {
        let models_content = read_text(&plan.models_ini, "models.ini")
            .map_err(|error| DownloadError::new(Phase::Preflight, error.to_string()))?;
        let opencode_content = read_text(&plan.opencode_jsonc, "opencode.jsonc")
            .map_err(|error| DownloadError::new(Phase::Preflight, error.to_string()))?;
        validate_download_plan(plan, &models_content, &opencode_content)
            .map_err(|message| DownloadError::new(Phase::Preflight, message))?;

        let target_dir = absolute_model_dir(plan);
        fs::create_dir_all(&target_dir).map_err(|error| {
            DownloadError::new(
                Phase::Downloading,
                format!(
                    "Zielordner '{}' kann nicht angelegt werden: {error}",
                    target_dir.display()
                ),
            )
        })?;
        let target_metadata = fs::symlink_metadata(&target_dir).map_err(|error| {
            DownloadError::new(
                Phase::Downloading,
                format!(
                    "Zielordner '{}' kann nicht geprüft werden: {error}",
                    target_dir.display()
                ),
            )
        })?;
        if target_metadata.file_type().is_symlink() || !target_metadata.is_dir() {
            return Err(DownloadError::new(
                Phase::Downloading,
                format!(
                    "Zielordner '{}' ist kein sicheres reguläres Verzeichnis.",
                    target_dir.display()
                ),
            ));
        }

        let all_files: Vec<&RemoteFile> = plan.files.iter().chain(plan.mmproj.iter()).collect();
        let total_bytes = all_files.iter().try_fold(0u64, |sum, file| {
            sum.checked_add(file.size).ok_or_else(|| {
                DownloadError::new(Phase::Preflight, "Gesamtgröße des Downloads läuft über.")
            })
        })?;
        let file_count = all_files.len();
        let mut completed_bytes = 0u64;
        let mut verified_files = Vec::new();
        let mut last_emit: Option<Instant> = None;

        for (index, file) in all_files.iter().enumerate() {
            let expected_sha = file.sha256.as_deref().ok_or_else(|| {
                DownloadError::new(
                    Phase::Preflight,
                    format!("Für '{}' fehlt die SHA256-Prüfsumme.", file.file_name),
                )
            })?;
            let final_path = target_dir.join(&file.file_name);
            let part_path = target_dir.join(format!("{}.part", file.file_name));

            let make_progress = |phase: Phase, file_done: u64| DownloadProgress {
                phase,
                file_index: index,
                file_count,
                file_name: file.file_name.clone(),
                file_done,
                file_total: file.size,
                overall_done: completed_bytes.saturating_add(file_done),
                overall_total: total_bytes,
            };

            if let Some(existing_len) =
                inspect_regular_file(&final_path, Phase::Verifying, "Vorhandene Datei")?
            {
                if existing_len != file.size {
                    return Err(DownloadError::new(
                        Phase::Verifying,
                        format!(
                            "Vorhandene Datei '{}' hat {} statt {} Bytes; nicht überschrieben.",
                            file.file_name, existing_len, file.size
                        ),
                    ));
                }
                emit_progress(
                    progress,
                    &mut last_emit,
                    make_progress(Phase::Verifying, file.size),
                    true,
                );
                let hash = finish_hash(&final_path, cancel)
                    .map_err(|message| DownloadError::new(Phase::Verifying, message))?;
                let actual = match hash {
                    Ok(hash) => hash,
                    Err(()) => {
                        return Err(DownloadError::new(
                            Phase::Verifying,
                            DOWNLOAD_CANCELLED_MESSAGE,
                        ));
                    }
                };
                if actual != expected_sha {
                    return Err(DownloadError::new(
                        Phase::Verifying,
                        format!(
                            "Vorhandene Datei '{}' hat eine abweichende SHA256-Prüfsumme; nicht überschrieben.",
                            file.file_name
                        ),
                    ));
                }
                if inspect_regular_file(&part_path, Phase::Verifying, "Vorhandene .part-Datei")?
                    .is_some()
                {
                    let _ = fs::remove_file(&part_path);
                }
                emit_progress(
                    progress,
                    &mut last_emit,
                    make_progress(Phase::Verifying, file.size),
                    true,
                );
                verified_files.push(final_path);
                completed_bytes = completed_bytes.saturating_add(file.size);
                continue;
            }

            let mut part_len =
                inspect_regular_file(&part_path, Phase::Downloading, "Vorhandene .part-Datei")?
                    .unwrap_or(0);
            if part_len > file.size {
                return Err(DownloadError::new(
                    Phase::Downloading,
                    format!(
                        ".part-Datei '{}' ist größer als die erwartete Dateigröße ({} statt {} Bytes).",
                        part_path.display(),
                        part_len,
                        file.size
                    ),
                ));
            }
            emit_progress(
                progress,
                &mut last_emit,
                make_progress(Phase::Downloading, part_len),
                true,
            );

            if part_len < file.size {
                let url = resolve_download_url(&plan.repo, &file.path)
                    .map_err(|message| DownloadError::new(Phase::Downloading, message))?;
                let range = (part_len > 0).then(|| format!("bytes={part_len}-"));
                let response = self
                    .send_follow(url.as_str(), range)
                    .map_err(|message| DownloadError::new(Phase::Downloading, message))?;
                let context = format!("Download von '{}'", file.file_name);
                if cancel.load(Ordering::Relaxed) {
                    return Err(DownloadError::new(
                        Phase::Downloading,
                        DOWNLOAD_CANCELLED_MESSAGE,
                    ));
                }
                if !matches!(response.status, 200 | 206) {
                    return Err(DownloadError::new(
                        Phase::Downloading,
                        status_message(&context, response.status),
                    ));
                }
                let mut reset = false;
                if response.status == 200 {
                    if part_len > 0 {
                        reset = true;
                        part_len = 0;
                        emit_progress(
                            progress,
                            &mut last_emit,
                            make_progress(Phase::Downloading, 0),
                            true,
                        );
                    }
                } else {
                    let start = response
                        .content_range
                        .as_deref()
                        .and_then(parse_content_range_start);
                    if start != Some(part_len) {
                        return Err(DownloadError::new(
                            Phase::Downloading,
                            format!(
                                "Unerwarteter Content-Range für '{}'; .part bleibt für Resume erhalten.",
                                file.file_name
                            ),
                        ));
                    }
                }

                let mut part_file = if reset || part_len == 0 {
                    OpenOptions::new()
                        .create(true)
                        .write(true)
                        .truncate(true)
                        .open(&part_path)
                } else {
                    OpenOptions::new().append(true).open(&part_path)
                }
                .map_err(|error| {
                    DownloadError::new(
                        Phase::Downloading,
                        format!(
                            ".part-Datei '{}' kann nicht geöffnet werden: {error}",
                            part_path.display()
                        ),
                    )
                })?;

                let mut file_done = part_len;
                let body = BodyReader::spawn(response.body).map_err(|error| {
                    DownloadError::new(
                        Phase::Downloading,
                        format!("Download konnte nicht gestartet werden: {error}"),
                    )
                })?;
                loop {
                    let data = match body.next(cancel) {
                        Ok(BodyChunk::Data(data)) => data,
                        Ok(BodyChunk::End) => break,
                        Ok(BodyChunk::Cancelled) => {
                            return Err(DownloadError::new(
                                Phase::Downloading,
                                DOWNLOAD_CANCELLED_MESSAGE,
                            ));
                        }
                        Err(error) => {
                            return Err(DownloadError::new(
                                Phase::Downloading,
                                format!(
                                    "Lesefehler bei '{}': {error}; .part bleibt für Resume erhalten.",
                                    file.file_name
                                ),
                            ));
                        }
                    };
                    if file_done.saturating_add(data.len() as u64) > file.size {
                        return Err(DownloadError::new(
                            Phase::Downloading,
                            format!(
                                "Server liefert für '{}' mehr Bytes als erwartet; .part bleibt erhalten.",
                                file.file_name
                            ),
                        ));
                    }
                    if let Err(error) = part_file.write_all(&data) {
                        return Err(DownloadError::new(
                            Phase::Downloading,
                            format!(
                                "Schreibfehler in '{}': {error}; .part bleibt für Resume erhalten.",
                                part_path.display()
                            ),
                        ));
                    }
                    file_done += data.len() as u64;
                    emit_progress(
                        progress,
                        &mut last_emit,
                        make_progress(Phase::Downloading, file_done),
                        false,
                    );
                }
                if let Err(error) = part_file.flush() {
                    return Err(DownloadError::new(
                        Phase::Downloading,
                        format!(
                            "Schreibfehler in '{}': {error}; .part bleibt für Resume erhalten.",
                            part_path.display()
                        ),
                    ));
                }
                drop(part_file);
                if file_done != file.size {
                    return Err(DownloadError::new(
                        Phase::Downloading,
                        format!(
                            "Download von '{}' unvollständig ({} von {} Bytes); .part bleibt für Resume erhalten.",
                            file.file_name, file_done, file.size
                        ),
                    ));
                }
            }

            emit_progress(
                progress,
                &mut last_emit,
                make_progress(Phase::Verifying, file.size),
                true,
            );
            let hash = finish_hash(&part_path, cancel)
                .map_err(|message| DownloadError::new(Phase::Verifying, message))?;
            let actual = match hash {
                Ok(hash) => hash,
                Err(()) => {
                    return Err(DownloadError::new(
                        Phase::Verifying,
                        DOWNLOAD_CANCELLED_MESSAGE,
                    ));
                }
            };
            if actual != expected_sha {
                let _ = fs::remove_file(&part_path);
                return Err(DownloadError::new(
                    Phase::Verifying,
                    format!(
                        "SHA256-Prüfsumme von '{}' weicht ab; .part wurde verworfen.",
                        file.file_name
                    ),
                ));
            }
            if inspect_regular_file(&final_path, Phase::Verifying, "Zieldatei")?.is_some() {
                return Err(DownloadError::new(
                    Phase::Verifying,
                    format!(
                        "Zieldatei '{}' erschien während des Downloads; nichts überschrieben.",
                        file.file_name
                    ),
                ));
            }
            fs::rename(&part_path, &final_path).map_err(|error| {
                DownloadError::new(
                    Phase::Verifying,
                    format!(
                        "Geprüfte Datei '{}' kann nicht atomar umbenannt werden: {error}",
                        file.file_name
                    ),
                )
            })?;
            emit_progress(
                progress,
                &mut last_emit,
                make_progress(Phase::Verifying, file.size),
                true,
            );
            verified_files.push(final_path);
            completed_bytes = completed_bytes.saturating_add(file.size);
        }

        if cancel.load(Ordering::Relaxed) {
            return Err(DownloadError::new(
                Phase::Downloading,
                DOWNLOAD_CANCELLED_MESSAGE,
            ));
        }
        emit_progress(
            progress,
            &mut last_emit,
            DownloadProgress {
                phase: Phase::Registering,
                file_index: file_count.saturating_sub(1),
                file_count,
                file_name: all_files
                    .last()
                    .map(|file| file.file_name.clone())
                    .unwrap_or_default(),
                file_done: all_files.last().map(|file| file.size).unwrap_or(0),
                file_total: all_files.last().map(|file| file.size).unwrap_or(0),
                overall_done: total_bytes,
                overall_total: total_bytes,
            },
            true,
        );

        let fresh_models = read_text(&plan.models_ini, "models.ini")
            .map_err(|error| DownloadError::new(Phase::Registering, error.to_string()))?;
        let fresh_opencode = read_text(&plan.opencode_jsonc, "opencode.jsonc")
            .map_err(|error| DownloadError::new(Phase::Registering, error.to_string()))?;
        if fresh_models != models_content || fresh_opencode != opencode_content {
            return Err(DownloadError::new(
                Phase::Registering,
                "models.ini oder opencode.jsonc wurde während des Downloads extern geändert; nichts geschrieben. Die Dateien bleiben erhalten: Download mit derselben Model-ID erneut starten, sie werden dann nur geprüft und registriert.",
            ));
        }
        validate_config_contents(plan, &fresh_models, &fresh_opencode)
            .map_err(|message| DownloadError::new(Phase::Registering, message))?;
        let (updated_models, updated_opencode) =
            build_registration_updates(plan, &fresh_models, &fresh_opencode)
                .map_err(|message| DownloadError::new(Phase::Registering, message))?;

        let changed_models =
            write_text_preserving_format(&plan.models_ini, "models.ini", &fresh_models, &updated_models)
                .map_err(|error| {
                    DownloadError::new(
                        Phase::Registering,
                        format!(
                            "models.ini konnte nicht geschrieben werden: {error}; opencode.jsonc nicht geschrieben."
                        ),
                    )
                })?;
        if let Err(error) = write_text_preserving_format(
            &plan.opencode_jsonc,
            "opencode.jsonc",
            &fresh_opencode,
            &updated_opencode,
        ) {
            let rollback = if changed_models {
                write_text_preserving_format(
                    &plan.models_ini,
                    "models.ini",
                    &updated_models,
                    &fresh_models,
                )
            } else {
                Ok(false)
            };
            let rollback_text = match rollback {
                Ok(_) => "models.ini wurde zurückgesetzt".to_owned(),
                Err(rollback_error) => {
                    format!("Achtung: Rollback von models.ini fehlgeschlagen ({rollback_error})")
                }
            };
            return Err(DownloadError::new(
                Phase::Registering,
                format!(
                    "opencode.jsonc konnte nicht geschrieben werden: {error}; {rollback_text}; heruntergeladene Dateien bleiben erhalten und werden bei erneutem Download mit derselben Model-ID wiederverwendet."
                ),
            ));
        }

        let model_path = model_entry_path(plan);
        let mmproj_path = mmproj_entry_path(plan);
        Ok(DownloadOutcome {
            model_id: plan.model_id.clone(),
            display_name: plan.display_name.clone(),
            model_path,
            mmproj_path,
            verified_files,
            router_hint:
                "Hinweis: Der Router wurde nicht neu gestartet oder umgeladen; die geänderte models.ini wird ggf. erst nach einem Neustart/Neuladen wirksam."
                    .to_owned(),
        })
    }
}

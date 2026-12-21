//! Parsen von Suchantworten und Repository-Bäumen inklusive Shard-Gruppierung.

use super::*;

pub(super) fn parse_search_response(text: &str) -> Result<Vec<RepoSummary>, String> {
    let value = parse_json(text, "HuggingFace-Suche")?;
    let array = value
        .as_array()
        .ok_or_else(|| "HuggingFace-Suche lieferte keine Trefferliste.".to_owned())?;
    let mut results = Vec::new();
    for item in array {
        let Some(id) = item.get("id").and_then(Value::as_str) else {
            continue;
        };
        if split_repo_id(id).is_err() {
            continue;
        }
        let string_value = |key: &str| {
            item.get(key)
                .and_then(Value::as_str)
                .filter(|value| !value.is_empty())
                .map(str::to_owned)
        };
        let tags = item
            .get("tags")
            .and_then(Value::as_array)
            .map(|tags| {
                tags.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default();
        let gated = match item.get("gated") {
            Some(Value::Bool(value)) => *value,
            Some(Value::String(value)) => !value.is_empty() && value != "false",
            _ => false,
        };
        let private = item
            .get("private")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        results.push(RepoSummary {
            id: id.to_owned(),
            pipeline_tag: string_value("pipeline_tag"),
            library_name: string_value("library_name"),
            tags,
            downloads: item.get("downloads").and_then(Value::as_u64),
            likes: item.get("likes").and_then(Value::as_u64),
            gated,
            private,
        });
    }
    Ok(results)
}

pub(super) fn parse_tree_files(tree: &Value, context: &str) -> Result<Vec<RemoteFile>, String> {
    let array = tree
        .as_array()
        .ok_or_else(|| format!("{context}: erwartete Dateiliste."))?;
    let mut files = Vec::new();
    let mut seen = BTreeSet::new();
    for item in array {
        let Some(path) = item.get("path").and_then(Value::as_str) else {
            continue;
        };
        if !path.to_ascii_lowercase().ends_with(".gguf") {
            continue;
        }
        let kind = item.get("type").and_then(Value::as_str).unwrap_or("file");
        if kind != "file" {
            continue;
        }
        let Some((remote_path, file_name)) = classify_tree_file_name(path)? else {
            // Versteckte Metadatenordner werden ignoriert; heruntergeladen und
            // flach nach `<models_dir>/<ID>/` abgelegt wird nur der Dateiname.
            continue;
        };
        if !seen.insert(file_name.to_owned()) {
            return Err(format!(
                "{context}: Dateiname '{file_name}' ist in mehreren Repository-Pfaden mehrdeutig."
            ));
        }
        let size = item
            .get("size")
            .and_then(Value::as_u64)
            .filter(|size| *size > 0)
            .ok_or_else(|| format!("{context}: Größe von '{file_name}' fehlt."))?;
        let lfs_sha = item
            .get("lfs")
            .and_then(|lfs| lfs.get("oid"))
            .and_then(Value::as_str)
            .and_then(normalize_sha256);
        let oid_sha = item
            .get("oid")
            .and_then(Value::as_str)
            .and_then(normalize_sha256);
        files.push(RemoteFile {
            path: remote_path.to_owned(),
            file_name: file_name.to_owned(),
            size,
            sha256: lfs_sha.or(oid_sha),
        });
    }
    Ok(files)
}

pub(super) fn normalize_sha256(value: &str) -> Option<String> {
    let value = value.trim().to_ascii_lowercase();
    let hex = value.strip_prefix("sha256:").unwrap_or(&value);
    (hex.len() == 64 && hex.chars().all(|character| character.is_ascii_hexdigit()))
        .then(|| hex.to_owned())
}

pub(super) fn unsafe_repo_path(path: &str) -> String {
    format!("Unsicherer oder nicht unterstützter GGUF-Dateiname: '{path}'.")
}

/// Prüft einen repository-relativen Pfad (optional mit Unterordnern) und
/// liefert die Segmente für die URL. Nur einfache Dateinamen werden später
/// flach in den Modellordner geschrieben.
pub(super) fn validated_repo_segments(path: &str) -> Result<Vec<&str>, String> {
    if path.is_empty() || path.contains('\\') || path.chars().any(char::is_control) {
        return Err(unsafe_repo_path(path));
    }
    let segments: Vec<&str> = path.split('/').collect();
    if segments
        .iter()
        .any(|segment| segment.is_empty() || *segment == "." || *segment == "..")
    {
        return Err(unsafe_repo_path(path));
    }
    let file_name = *segments.last().expect("Pfad hat mindestens ein Segment");
    validate_remote_file_name(file_name)?;
    Ok(segments)
}

pub(super) fn classify_tree_file_name(path: &str) -> Result<Option<(&str, &str)>, String> {
    let segments = validated_repo_segments(path)?;
    let file_name = *segments.last().expect("Pfad hat mindestens ein Segment");
    if segments[..segments.len() - 1]
        .iter()
        .any(|segment| segment.starts_with('.'))
    {
        return Ok(None);
    }
    Ok(Some((path, file_name)))
}

pub(super) fn validate_remote_file_name(path: &str) -> Result<&str, String> {
    if path.is_empty()
        || path.contains('/')
        || path.contains('\\')
        || path.chars().any(char::is_control)
        || path == "."
        || path == ".."
        || path.contains("..")
        || !path.to_ascii_lowercase().ends_with(".gguf")
        || path.starts_with('.')
    {
        return Err(format!(
            "Unsicherer oder nicht unterstützter GGUF-Dateiname: '{path}'."
        ));
    }
    Ok(path)
}

pub(super) fn parse_shard(file_name: &str) -> Option<(&str, u32, u32)> {
    if file_name.len() < 5 || !file_name.to_ascii_lowercase().ends_with(".gguf") {
        return None;
    }
    let stem = &file_name[..file_name.len() - 5];
    let (left, total_text) = stem.rsplit_once("-of-")?;
    let (base, index_text) = left.rsplit_once('-')?;
    if base.is_empty()
        || index_text.is_empty()
        || total_text.is_empty()
        || !index_text
            .chars()
            .all(|character| character.is_ascii_digit())
        || !total_text
            .chars()
            .all(|character| character.is_ascii_digit())
    {
        return None;
    }
    let index: u32 = index_text.parse().ok()?;
    let total: u32 = total_text.parse().ok()?;
    if total < 2 || index == 0 || index > total {
        return None;
    }
    Some((base, index, total))
}

pub(super) fn stem_without_gguf(file_name: &str) -> String {
    let lower = file_name.to_ascii_lowercase();
    if lower.ends_with(".gguf") {
        file_name[..file_name.len() - 5].to_owned()
    } else {
        file_name.to_owned()
    }
}

pub(super) fn group_repo_files(
    repo: &str,
    mut files: Vec<RemoteFile>,
    hf_context_length: Option<u64>,
) -> Result<RepoFiles, String> {
    files.sort_by(|left, right| left.file_name.cmp(&right.file_name));
    let mut mmproj_files = Vec::new();
    let mut single_quants = Vec::new();
    let mut shard_groups: BTreeMap<(String, u32), BTreeMap<u32, RemoteFile>> = BTreeMap::new();

    for file in files.drain(..) {
        if file.file_name.to_ascii_lowercase().contains("mmproj") {
            mmproj_files.push(file);
            continue;
        }
        if let Some((base, index, total)) = parse_shard(&file.file_name) {
            let group_name = base.to_owned();
            let group = shard_groups.entry((group_name.clone(), total)).or_default();
            if group.insert(index, file).is_some() {
                return Err(format!(
                    "Shard {index}/{total} der Gruppe '{group_name}' in {repo} ist mehrdeutig."
                ));
            }
        } else {
            let name = stem_without_gguf(&file.file_name);
            single_quants.push(Quantization {
                name,
                total_size: file.size,
                shards: 1,
                files: vec![file],
            });
        }
    }

    let mut quantizations = single_quants;
    for ((base, total), mut group) in shard_groups {
        if group.len() != total as usize {
            let found = group
                .keys()
                .map(u32::to_string)
                .collect::<Vec<_>>()
                .join(", ");
            return Err(format!(
                "Shard-Gruppe '{base}' in {repo} ist unvollständig (erwartet {total} Teile, gefunden: {found})."
            ));
        }
        let mut shard_files = Vec::with_capacity(total as usize);
        let mut total_size = 0u64;
        for index in 1..=total {
            let Some(file) = group.remove(&index) else {
                return Err(format!(
                    "Shard {index}/{total} der Gruppe '{base}' in {repo} fehlt."
                ));
            };
            total_size = total_size.saturating_add(file.size);
            shard_files.push(file);
        }
        quantizations.push(Quantization {
            name: base,
            files: shard_files,
            total_size,
            shards: total,
        });
    }
    quantizations.sort_by(|left, right| left.name.cmp(&right.name));
    if quantizations.is_empty() {
        return Err(format!(
            "Repository {repo} enthält keine GGUF-Quantisierung."
        ));
    }
    for pair in quantizations.windows(2) {
        if pair[0].name == pair[1].name {
            return Err(format!(
                "Quantisierungsname '{}' in {repo} ist mehrdeutig.",
                pair[0].name
            ));
        }
    }
    Ok(RepoFiles {
        repo: repo.to_owned(),
        quantizations,
        mmproj_files,
        hf_context_length,
    })
}

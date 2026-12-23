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
        results.push(parse_repo_summary(id, item));
    }
    Ok(results)
}

fn parse_repo_summary(id: &str, item: &Value) -> RepoSummary {
    let gguf = item.get("gguf");
    let card = item.get("cardData");
    let of = |parent: Option<&Value>, key: &str| non_empty_text(parent.and_then(|v| v.get(key)));
    let files = SiblingFiles::parse(item.get("siblings"));
    let license = of(card, "license").filter(|license| license != "other");
    RepoSummary {
        id: id.to_owned(),
        pipeline_tag: of(Some(item), "pipeline_tag"),
        library_name: of(Some(item), "library_name"),
        tags: text_list(item.get("tags")),
        downloads: item.get("downloads").and_then(Value::as_u64),
        likes: item.get("likes").and_then(Value::as_u64),
        gated: match item.get("gated") {
            Some(Value::Bool(true)) => Some(Gate::Unspecified),
            Some(Value::String(value)) => match value.as_str() {
                "" | "false" => None,
                "auto" => Some(Gate::Auto),
                "manual" => Some(Gate::Manual),
                _ => Some(Gate::Unspecified),
            },
            _ => None,
        },
        private: item
            .get("private")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        author: of(Some(item), "author"),
        architecture: of(gguf, "architecture"),
        parameters: positive_number(gguf.and_then(|gguf| gguf.get("total"))),
        context_length: positive_number(gguf.and_then(|gguf| gguf.get("context_length"))),
        // Nur das Ergebnis behalten; Vorlagen sind mehrere Kilobyte lang.
        supports_tools: of(gguf, "chat_template").map(|template| template.contains("tools")),
        quantizations: files.quantizations.into_iter().collect(),
        has_mmproj: files.has_mmproj,
        has_mtp: files.has_mtp,
        license: license
            .or_else(|| of(card, "license_name"))
            .or_else(|| of(card, "license")),
        languages: text_list(card.and_then(|card| card.get("language"))),
        base_models: item
            .get("baseModels")
            .and_then(|base| base.get("models"))
            .and_then(Value::as_array)
            .map(|models| {
                models
                    .iter()
                    .filter_map(|model| non_empty_text(model.get("id")))
                    .collect()
            })
            .unwrap_or_default(),
        downloads_all_time: item.get("downloadsAllTime").and_then(Value::as_u64),
        created: iso_date(item.get("createdAt")),
        modified: iso_date(item.get("lastModified")),
    }
}

fn non_empty_text(value: Option<&Value>) -> Option<String> {
    value
        .and_then(Value::as_str)
        .filter(|text| !text.is_empty())
        .map(str::to_owned)
}

/// Eine Liste von Texten oder ein einzelner Text; HuggingFace erlaubt beides.
fn text_list(value: Option<&Value>) -> Vec<String> {
    match value {
        Some(Value::Array(items)) => items
            .iter()
            .filter_map(|item| non_empty_text(Some(item)))
            .collect(),
        other => non_empty_text(other).into_iter().collect(),
    }
}

pub(super) fn positive_number(value: Option<&Value>) -> Option<u64> {
    value.and_then(Value::as_u64).filter(|number| *number > 0)
}

/// Datumsteil eines ISO-Zeitstempels.
fn iso_date(value: Option<&Value>) -> Option<String> {
    let date = value?.as_str()?.get(..10)?;
    let valid = date.char_indices().all(|(index, character)| match index {
        4 | 7 => character == '-',
        _ => character.is_ascii_digit(),
    });
    valid.then(|| date.to_owned())
}

/// Was sich aus den Dateinamen eines Treffers ablesen lässt.
#[derive(Default)]
struct SiblingFiles {
    quantizations: BTreeSet<String>,
    has_mmproj: bool,
    has_mtp: bool,
}

impl SiblingFiles {
    fn parse(siblings: Option<&Value>) -> Self {
        let mut files = Self::default();
        let paths = siblings.and_then(Value::as_array).into_iter().flatten();
        for path in paths.filter_map(|sibling| sibling.get("rfilename")?.as_str()) {
            let file_name = path.rsplit('/').next().unwrap_or(path);
            let lower = file_name.to_ascii_lowercase();
            if !lower.ends_with(".gguf") {
                continue;
            }
            if lower.contains("mmproj") {
                files.has_mmproj = true;
                continue;
            }
            files.has_mtp |= lower.contains("mtp") || is_mtp_file(path);
            if is_mtp_file(path) {
                continue;
            }
            let stem = match parse_shard(file_name) {
                Some((base, _, _)) => base.to_owned(),
                None => stem_without_gguf(file_name),
            };
            files.quantizations.extend(quantization_label(&stem));
        }
        files
    }
}

/// Übliche Bezeichnung der Quantisierung in einem Dateinamen, etwa `Q4_K_M`,
/// `IQ2_XS` oder `BF16`.
pub fn quantization_label(stem: &str) -> Option<String> {
    let upper = stem.to_ascii_uppercase();
    let starts = std::iter::once(0).chain(
        upper
            .match_indices(['-', '.', '_'])
            .map(|(index, _)| index + 1),
    );
    starts.rev().find_map(|start| {
        let label = upper[start..].split(['-', '.']).next()?;
        let quantized = ["IQ", "PQ", "TQ", "Q"].iter().any(|prefix| {
            label
                .strip_prefix(prefix)
                .is_some_and(|rest| rest.starts_with(|c: char| c.is_ascii_digit()))
        });
        (quantized || matches!(label, "F16" | "F32" | "BF16")).then(|| label.to_owned())
    })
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

/// Separate MTP-Datei: am Namen (`mtp-…`) oder am Ordner `MTP` erkennbar. Für
/// sich allein ist sie kein Modell.
pub(super) fn is_mtp_file(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    let mut segments = lower.rsplit('/');
    let name = segments.next().unwrap_or_default();
    name.starts_with("mtp-") || name.starts_with("mtp_") || segments.next() == Some("mtp")
}

pub(super) fn group_repo_files(
    repo: &str,
    mut files: Vec<RemoteFile>,
) -> Result<RepoFiles, String> {
    files.sort_by(|left, right| left.file_name.cmp(&right.file_name));
    let mut mmproj_files = Vec::new();
    let mut mtp_files: Vec<RemoteFile> = Vec::new();
    let mut single_quants = Vec::new();
    let mut shard_groups: BTreeMap<(String, u32), BTreeMap<u32, RemoteFile>> = BTreeMap::new();

    for file in files.drain(..) {
        if file.file_name.to_ascii_lowercase().contains("mmproj") {
            mmproj_files.push(file);
            continue;
        }
        if is_mtp_file(&file.path) {
            mtp_files.push(file);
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
                built_in_mtp: false,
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
            built_in_mtp: false,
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
    mtp_files.sort_by_key(|file| (file.size, file.file_name.len()));
    Ok(RepoFiles {
        repo: repo.to_owned(),
        quantizations,
        mmproj_files,
        mtp_files,
        hf_context_length: None,
        header: None,
    })
}

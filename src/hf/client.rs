//! `HfClient`: Suche, Repository-Dateilisten und GGUF-Metadaten.

use super::*;

/// Client mit optionalem HuggingFace-Token.
pub struct HfClient<H: HfHttp> {
    pub(super) http: H,
    pub(super) token: Option<String>,
}

impl<H: HfHttp> HfClient<H> {
    pub fn new(http: H, token: Option<String>) -> Self {
        Self { http, token }
    }

    pub(super) fn send_follow(
        &self,
        url: &str,
        range: Option<String>,
    ) -> Result<HfResponse, String> {
        let mut current = Url::parse(url).map_err(|_| "Ungültige HuggingFace-URL.".to_owned())?;
        for hop in 0..=MAX_REDIRECTS {
            if current.scheme() != "https" || current.host_str().is_none() {
                return Err("HuggingFace-Anfrage muss HTTPS verwenden.".to_owned());
            }
            // Der Token wird ausschließlich an den ursprünglichen Aufruf an
            // https://huggingface.co angehängt, nie an ein Weiterleitungsziel.
            let bearer = if hop == 0 && is_huggingface_url(&current) {
                self.token.clone()
            } else {
                None
            };
            let response = self.http.send(&HfRequest {
                url: current.to_string(),
                bearer,
                range: range.clone(),
            })?;
            if (300..400).contains(&response.status) {
                if response.status == 304 {
                    return Err("HuggingFace meldete HTTP 304 ohne nutzbaren Inhalt.".to_owned());
                }
                let location = response
                    .location
                    .as_deref()
                    .ok_or_else(|| "Weiterleitung ohne Ziel von HuggingFace.".to_owned())?;
                current = current
                    .join(location)
                    .map_err(|_| "Ungültiges Weiterleitungsziel von HuggingFace.".to_owned())?;
                continue;
            }
            return Ok(response);
        }
        Err("Zu viele Weiterleitungen von HuggingFace.".to_owned())
    }

    pub(super) fn get_text(
        &self,
        url: &str,
        context: &str,
        range: Option<String>,
    ) -> Result<String, String> {
        let response = self.send_follow(url, range)?;
        if response.status != 200 && response.status != 206 {
            return Err(status_message(context, response.status));
        }
        read_text_limited(response, context, JSON_RESPONSE_LIMIT)
    }

    /// Sucht GGUF-Repositories über die HuggingFace-Models-API. Alle Angaben
    /// zu den Treffern kommen aus dieser einen Anfrage.
    pub fn search(&self, query: &str) -> Result<Vec<RepoSummary>, String> {
        let query = query.trim();
        if query.is_empty() {
            return Err("Suchbegriff darf nicht leer sein.".to_owned());
        }
        let mut url = Url::parse(&format!("{HF_BASE}/api/models"))
            .map_err(|_| "HuggingFace-URL ungültig.".to_owned())?;
        url.query_pairs_mut()
            .append_pair("search", query)
            .append_pair("filter", "gguf")
            .append_pair("limit", &SEARCH_LIMIT.to_string())
            .extend_pairs(SEARCH_FIELDS.iter().map(|field| ("expand[]", field)));
        let text = self.get_text(url.as_str(), "HuggingFace-Suche", None)?;
        parse_search_response(&text)
    }

    /// Lädt die Dateiliste eines Repositories, gruppiert GGUF-Dateien und liest
    /// den Kopf der ersten. Die Metadaten-Anfrage folgt nur, wenn die Kontextlänge
    /// weder aus der Suche noch aus dem Kopf bekannt ist.
    pub fn list_repo(
        &self,
        repo: &str,
        known_context_length: Option<u64>,
    ) -> Result<RepoFiles, String> {
        let (owner, name) = split_repo_id(repo)?;
        let mut tree_url =
            Url::parse(HF_BASE).map_err(|_| "HuggingFace-URL ungültig.".to_owned())?;
        tree_url
            .path_segments_mut()
            .map_err(|_| "HuggingFace-URL ungültig.".to_owned())?
            .extend(["api", "models", owner, name, "tree", "main"]);
        tree_url.query_pairs_mut().append_pair("recursive", "true");
        let context = format!("Dateiliste von {repo}");
        let tree = self.fetch_tree(tree_url, &context)?;
        let remote_files = parse_tree_files(&tree, &context)?;

        let mut files = group_repo_files(repo, remote_files)?;
        // Der Modellaufbau ist für alle Quantisierungen gleich; ein Kopf genügt.
        let model = files
            .quantizations
            .first()
            .and_then(Quantization::first_file);
        if let Some(path) = model.map(|file| file.path.clone())
            && let Ok(header) = self.fetch_gguf_header(repo, &path)
        {
            files.header = Some((path, Box::new(header)));
        }
        mark_built_in_mtp(&mut files);
        let header_context = files
            .header
            .as_ref()
            .and_then(|(_, header)| header.context_length);
        files.hf_context_length = known_context_length
            .or(header_context)
            .or_else(|| self.fetch_repo_context_length(owner, name));
        Ok(files)
    }

    /// Kontextlänge aus den Repository-Metadaten; Fehler gelten als „unbekannt“.
    fn fetch_repo_context_length(&self, owner: &str, name: &str) -> Option<u64> {
        let mut url = Url::parse(HF_BASE).ok()?;
        url.path_segments_mut()
            .ok()?
            .extend(["api", "models", owner, name]);
        let text = self
            .get_text(url.as_str(), "Repository-Metadaten", None)
            .ok()?;
        let value: Value = serde_json::from_str(&text).ok()?;
        positive_number(value.get("gguf")?.get("context_length"))
    }

    /// Lädt alle Seiten einer Dateiliste. Eine unvollständige Liste wird nie
    /// zurückgegeben, sonst fehlten Quantisierungen oder Shards unbemerkt.
    fn fetch_tree(&self, first: Url, context: &str) -> Result<Value, String> {
        let mut entries = Vec::new();
        let mut url = first;
        for _ in 0..MAX_TREE_PAGES {
            let response = self.send_follow(url.as_str(), None)?;
            if response.status != 200 {
                return Err(status_message(context, response.status));
            }
            let next = response.link.as_deref().and_then(next_page_link);
            let text = read_text_limited(response, context, JSON_RESPONSE_LIMIT)?;
            let Value::Array(page) = parse_json(&text, context)? else {
                return Err(format!("{context}: erwartete Dateiliste."));
            };
            entries.extend(page);
            let Some(next) = next else {
                return Ok(Value::Array(entries));
            };
            url = url
                .join(&next)
                .ok()
                .filter(is_huggingface_url)
                .ok_or_else(|| format!("{context}: ungültiger Verweis auf die nächste Seite."))?;
        }
        Err(format!("{context}: zu viele Seiten."))
    }

    /// Ermittelt die Kontextlänge aus dem GGUF-Kopf mit HuggingFace- und
    /// Standard-Fallback. Metadatenfehler blockieren den Download nicht.
    pub fn resolve_context_length(
        &self,
        repo: &str,
        first_file_path: &str,
        hf_default: Option<u64>,
    ) -> u64 {
        self.fetch_gguf_header(repo, first_file_path)
            .ok()
            .and_then(|header| header.context_length)
            .or_else(|| hf_default.filter(|length| *length > 0))
            .unwrap_or(DEFAULT_CONTEXT_LENGTH)
    }

    /// Liest den GGUF-Kopf per HTTP-Range.
    pub fn fetch_gguf_header(&self, repo: &str, path: &str) -> Result<GgufHeader, String> {
        let (owner, name) = split_repo_id(repo)?;
        let path_segments = validated_repo_segments(path)?;
        let mut url = Url::parse(HF_BASE).map_err(|_| "HuggingFace-URL ungültig.".to_owned())?;
        let mut segments = url
            .path_segments_mut()
            .map_err(|_| "HuggingFace-URL ungültig.".to_owned())?;
        segments.extend([owner, name, "resolve", "main"]);
        for segment in path_segments {
            segments.push(segment);
        }
        drop(segments);
        let mut chunk = METADATA_CHUNK;
        loop {
            let range = format!("bytes=0-{}", chunk - 1);
            let response = self.send_follow(url.as_str(), Some(range))?;
            if response.status != 200 && response.status != 206 {
                return Err(status_message("GGUF-Metadaten", response.status));
            }
            if response.status == 206
                && response
                    .content_range
                    .as_deref()
                    .and_then(parse_content_range_start)
                    != Some(0)
            {
                return Err("GGUF-Metadaten: unerwarteter Content-Range-Bereich.".to_owned());
            }
            let mut body = response.body;
            let mut data = Vec::new();
            body.by_ref()
                .take(chunk)
                .read_to_end(&mut data)
                .map_err(|error| format!("GGUF-Metadaten konnten nicht gelesen werden: {error}"))?;
            match parse_gguf_header(&data) {
                GgufParse::Found(header) => return Ok(*header),
                GgufParse::NeedMore if chunk < METADATA_LIMIT => {
                    chunk = (chunk.saturating_mul(4)).min(METADATA_LIMIT);
                }
                GgufParse::NeedMore => {
                    return Err("GGUF-Metadaten sind für die Kontextlänge zu groß.".to_owned());
                }
                GgufParse::Invalid => {
                    return Err("GGUF-Kopfdaten sind ungültig.".to_owned());
                }
            }
        }
    }
}

/// Nennt ein Dateiname MTP, unterscheiden die Namen; sonst gilt der gelesene
/// Kopf für alle Quantisierungen.
fn mark_built_in_mtp(files: &mut RepoFiles) {
    let named = |quant: &Quantization| quant.name.to_ascii_lowercase().contains("mtp");
    let by_name = files.quantizations.iter().any(named);
    let in_header = files
        .header
        .as_ref()
        .is_some_and(|(_, header)| header.mtp_layers > 0);
    for quant in &mut files.quantizations {
        quant.built_in_mtp = if by_name { named(quant) } else { in_header };
    }
}

pub(super) fn is_huggingface_url(url: &Url) -> bool {
    url.scheme() == "https"
        && url.host_str() == Some(HF_HOST)
        && url.port_or_known_default() == Some(443)
        && url.username().is_empty()
        && url.password().is_none()
}

/// Ziel des Eintrags `rel="next"` aus einem `Link`-Header.
pub(super) fn next_page_link(header: &str) -> Option<String> {
    header.split(',').find_map(|entry| {
        let (target, parameters) = entry.trim().strip_prefix('<')?.split_once('>')?;
        parameters
            .split(';')
            .any(|parameter| matches!(parameter.trim(), "rel=\"next\"" | "rel=next"))
            .then(|| target.to_owned())
    })
}

pub(super) fn parse_json(text: &str, context: &str) -> Result<Value, String> {
    serde_json::from_str(text).map_err(|_| format!("{context}: ungültige JSON-Antwort."))
}

pub(super) fn read_text_limited(
    response: HfResponse,
    context: &str,
    limit: u64,
) -> Result<String, String> {
    let mut body = response.body;
    let mut bytes = Vec::new();
    body.by_ref()
        .take(limit.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|error| format!("{context} konnte nicht gelesen werden: {error}"))?;
    if bytes.len() as u64 > limit {
        return Err(format!("{context}: Antwort ist zu groß."));
    }
    String::from_utf8(bytes).map_err(|_| format!("{context}: Antwort ist kein gültiges UTF-8."))
}

pub(super) fn status_message(context: &str, status: u16) -> String {
    match status {
        401 | 403 => format!(
            "{context}: Zugriff verweigert (HTTP {status}); ggf. ist das Repository gated/privat und hf_token in config.toml nötig."
        ),
        404 => format!("{context}: nicht gefunden (HTTP 404)."),
        429 => format!("{context}: zu viele Anfragen (HTTP 429), bitte später erneut versuchen."),
        500..=599 => format!("{context}: HuggingFace meldet Serverfehler (HTTP {status})."),
        _ => format!("{context}: unerwartete HTTP-Antwort ({status})."),
    }
}

pub(super) fn split_repo_id(repo: &str) -> Result<(&str, &str), String> {
    let mut parts = repo.split('/');
    let (Some(owner), Some(name), None) = (parts.next(), parts.next(), parts.next()) else {
        return Err("Repository-ID muss die Form 'owner/name' haben.".to_owned());
    };
    if !valid_repo_segment(owner) || !valid_repo_segment(name) {
        return Err("Repository-ID enthält unzulässige Zeichen.".to_owned());
    }
    Ok((owner, name))
}

pub(super) fn valid_repo_segment(segment: &str) -> bool {
    !segment.is_empty()
        && segment != "."
        && segment != ".."
        && segment.chars().all(|character| {
            character.is_ascii_alphanumeric() || matches!(character, '-' | '_' | '.')
        })
}

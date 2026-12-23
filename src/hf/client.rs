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

    /// Sucht GGUF-Repositories über die HuggingFace-Models-API.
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
            .append_pair("limit", &SEARCH_LIMIT.to_string());
        let text = self.get_text(url.as_str(), "HuggingFace-Suche", None)?;
        parse_search_response(&text)
    }

    /// Lädt die Dateiliste eines Repositories und gruppiert GGUF-Dateien.
    pub fn list_repo(&self, repo: &str) -> Result<RepoFiles, String> {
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

        let mut info_url =
            Url::parse(HF_BASE).map_err(|_| "HuggingFace-URL ungültig.".to_owned())?;
        info_url
            .path_segments_mut()
            .map_err(|_| "HuggingFace-URL ungültig.".to_owned())?
            .extend(["api", "models", owner, name]);
        let hf_context_length = self
            .get_text(info_url.as_str(), "Repository-Metadaten", None)
            .ok()
            .and_then(|text| serde_json::from_str::<Value>(&text).ok())
            .and_then(|value| {
                value
                    .get("gguf")
                    .and_then(|gguf| gguf.get("context_length"))
                    .and_then(Value::as_u64)
                    .filter(|length| *length > 0)
            });

        group_repo_files(repo, remote_files, hf_context_length)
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
        self.fetch_gguf_context(repo, first_file_path)
            .ok()
            .flatten()
            .filter(|length| *length > 0)
            .or_else(|| hf_default.filter(|length| *length > 0))
            .unwrap_or(DEFAULT_CONTEXT_LENGTH)
    }

    /// Liest die Kontextlänge aus den GGUF-Metadaten per HTTP-Range.
    pub fn fetch_gguf_context(&self, repo: &str, path: &str) -> Result<Option<u64>, String> {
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
            match parse_gguf_context(&data) {
                GgufParse::Found(context) => return Ok(context),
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

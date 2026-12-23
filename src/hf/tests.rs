use super::*;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::collections::VecDeque;
use std::io::Cursor;
use std::sync::{Arc, Mutex};
use tempfile::TempDir;

#[derive(Debug, Clone, PartialEq, Eq)]
struct RecordedRequest {
    url: String,
    bearer: Option<String>,
    range: Option<String>,
}

struct FakeState {
    requests: Vec<RecordedRequest>,
    responses: VecDeque<Result<HfResponse, String>>,
}

struct FakeHttp {
    state: Arc<Mutex<FakeState>>,
    set_cancel: Option<Arc<AtomicBool>>,
    mutate_on_send: Option<(PathBuf, String)>,
}

impl HfHttp for FakeHttp {
    fn send(&self, request: &HfRequest) -> Result<HfResponse, String> {
        let mut state = self.state.lock().expect("Fake-Zustand");
        state.requests.push(RecordedRequest {
            url: request.url.clone(),
            bearer: request.bearer.clone(),
            range: request.range.clone(),
        });
        if let Some(cancel) = &self.set_cancel {
            cancel.store(true, Ordering::Relaxed);
        }
        if let Some((path, content)) = &self.mutate_on_send {
            fs::write(path, content).expect("Seiteneffekt schreiben");
        }
        state
            .responses
            .pop_front()
            .unwrap_or_else(|| Err("keine synthetische Antwort hinterlegt".to_owned()))
    }
}

fn fake_http(responses: Vec<Result<HfResponse, String>>) -> (FakeHttp, Arc<Mutex<FakeState>>) {
    let state = Arc::new(Mutex::new(FakeState {
        requests: Vec::new(),
        responses: responses.into(),
    }));
    (
        FakeHttp {
            state: Arc::clone(&state),
            set_cancel: None,
            mutate_on_send: None,
        },
        state,
    )
}

fn response(status: u16, body: Vec<u8>) -> HfResponse {
    HfResponse {
        status,
        content_length: Some(body.len() as u64),
        content_range: None,
        location: None,
        link: None,
        body: Box::new(Cursor::new(body)),
    }
}

fn range_response(status: u16, content_range: Option<&str>, body: Vec<u8>) -> HfResponse {
    HfResponse {
        status,
        content_length: Some(body.len() as u64),
        content_range: content_range.map(str::to_owned),
        location: None,
        link: None,
        body: Box::new(Cursor::new(body)),
    }
}

fn redirect(status: u16, location: &str) -> HfResponse {
    HfResponse {
        status,
        content_length: Some(0),
        content_range: None,
        location: Some(location.to_owned()),
        link: None,
        body: Box::new(Cursor::new(Vec::new())),
    }
}

fn sha256_hex(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn remote(name: &str, bytes: &[u8]) -> RemoteFile {
    RemoteFile {
        path: name.to_owned(),
        file_name: name.to_owned(),
        size: bytes.len() as u64,
        sha256: Some(sha256_hex(bytes)),
    }
}

fn plan_with_files(
    directory: &TempDir,
    files: Vec<RemoteFile>,
    mmproj: Option<RemoteFile>,
) -> DownloadPlan {
    DownloadPlan {
        repo: "owner/repo".to_owned(),
        model_id: "synthetic-model".to_owned(),
        display_name: "Synthetic Model".to_owned(),
        context_limit: 8192,
        output_limit: 4096,
        models_dir: directory.path().join("models"),
        models_ini: directory.path().join("models.ini"),
        opencode_jsonc: directory.path().join("opencode.jsonc"),
        opencode_provider: "llama".to_owned(),
        files,
        mmproj,
        mtp: MtpChoice::Off,
    }
}

fn write_registration_files(directory: &TempDir) -> (PathBuf, PathBuf) {
    let models_path = directory.path().join("models.ini");
    let opencode_path = directory.path().join("opencode.jsonc");
    fs::write(
        &models_path,
        "; models-kommentar\nversion = 1\n\n[*]\nctx-size = 65536\n\n[existing]\nmodel = /models/existing.gguf\n",
    )
    .expect("models.ini schreiben");
    fs::write(
        &opencode_path,
        r#"{
  // opencode-kommentar
  "provider": {
"llama": {
  "options": { "baseURL": "http://127.0.0.1:8080/v1" },
  "models": {
    "existing": { "name": "Existing" },
  },
},
  },
}
"#,
    )
    .expect("opencode.jsonc schreiben");
    (models_path, opencode_path)
}

fn query_pairs(url: &str) -> std::collections::BTreeMap<String, String> {
    Url::parse(url)
        .expect("URL")
        .query_pairs()
        .map(|(key, value)| (key.into_owned(), value.into_owned()))
        .collect()
}

#[test]
fn request_debug_redacts_bearer_token() {
    let request = HfRequest {
        url: "https://huggingface.co/api/models".to_owned(),
        bearer: Some("synthetischer-hf-token".to_owned()),
        range: Some("bytes=0-10".to_owned()),
    };
    let rendered = format!("{request:?}");
    assert!(rendered.contains("<redacted>"));
    assert!(!rendered.contains("synthetischer-hf-token"));
}

#[test]
fn search_uses_gguf_filter_and_parses_metadata() {
    let body = json!([
        {
            "id": "owner/model-a",
            "pipeline_tag": "text-generation",
            "library_name": "gguf",
            "tags": ["gguf", "chat"],
            "downloads": 1234,
            "likes": 56,
            "gated": "manual",
            "private": true
        },
        { "id": "ungueltig" }
    ]);
    let (http, state) = fake_http(vec![Ok(response(200, serde_json::to_vec(&body).unwrap()))]);
    let client = HfClient::new(http, Some("hf-geheim".to_owned()));
    let results = client.search("qwen4").expect("Suche");
    assert_eq!(results.len(), 1);
    let summary = &results[0];
    assert_eq!(summary.id, "owner/model-a");
    assert_eq!(summary.pipeline_tag.as_deref(), Some("text-generation"));
    assert_eq!(summary.library_name.as_deref(), Some("gguf"));
    assert_eq!(summary.tags, vec!["gguf", "chat"]);
    assert_eq!(summary.downloads, Some(1234));
    assert_eq!(summary.likes, Some(56));
    assert_eq!(summary.gated, Some(Gate::Manual));
    assert!(summary.private);
    let info = summary.short_info();
    assert!(info.contains("gguf"));
    assert!(info.contains("text-generation"));
    assert!(info.contains("gated"));
    assert!(info.contains("privat"));
    assert!(info.contains("1234 Downloads"));
    assert!(info.contains("56 Likes"));
    assert!(info.contains("Tags: gguf, chat"));

    let state = state.lock().unwrap();
    assert_eq!(state.requests.len(), 1);
    assert_eq!(state.requests[0].bearer.as_deref(), Some("hf-geheim"));
    let url = Url::parse(&state.requests[0].url).unwrap();
    assert_eq!(url.host_str(), Some("huggingface.co"));
    assert_eq!(url.path(), "/api/models");
    let pairs = query_pairs(&state.requests[0].url);
    assert_eq!(pairs.get("search").map(String::as_str), Some("qwen4"));
    assert_eq!(pairs.get("filter").map(String::as_str), Some("gguf"));
    assert_eq!(pairs.get("limit").map(String::as_str), Some("25"));
    let fields: Vec<String> = url
        .query_pairs()
        .filter(|(key, _)| key == "expand[]")
        .map(|(_, value)| value.into_owned())
        .collect();
    assert_eq!(fields, SEARCH_FIELDS);
}

#[test]
fn search_reads_all_details_from_one_response() {
    let body = json!([
        {
            "id": "owner/voll-GGUF",
            "author": "owner",
            "gated": "auto",
            "createdAt": "2025-10-31T02:50:31.000Z",
            "lastModified": "2025-11-01T03:21:00.000Z",
            "downloadsAllTime": 7608606,
            "gguf": {
                "total": 8190735360u64,
                "architecture": "qwen3vl",
                "context_length": 262144,
                "chat_template": "{%- if tools %}...{% endif %}"
            },
            "cardData": { "license": "other", "license_name": "frei", "language": ["de", "en"] },
            "baseModels": { "relation": "quantized", "models": [{ "id": "owner/voll" }] },
            "siblings": [
                { "rfilename": "README.md" },
                { "rfilename": "voll-Q4_K_M.gguf" },
                { "rfilename": "BF16/voll-BF16-00001-of-00002.gguf" },
                { "rfilename": "BF16/voll-BF16-00002-of-00002.gguf" },
                { "rfilename": "mmproj-voll-F16.gguf" },
                { "rfilename": "MTP/mtp-voll-Q8_0.gguf" }
            ]
        },
        { "id": "owner/leer" },
        {
            "id": "owner/falsche-typen",
            "gated": 1,
            "createdAt": "gestern",
            "lastModified": "ä2025-11-01",
            "gguf": "nein",
            "cardData": ["x"],
            "baseModels": null,
            "siblings": { "rfilename": "x.gguf" },
            "tags": 5,
            "downloads": "viele"
        }
    ]);
    let (http, state) = fake_http(vec![Ok(response(200, serde_json::to_vec(&body).unwrap()))]);
    let results = HfClient::new(http, None).search("voll").expect("Suche");
    assert_eq!(state.lock().unwrap().requests.len(), 1);
    assert_eq!(
        results[0],
        RepoSummary {
            id: "owner/voll-GGUF".to_owned(),
            gated: Some(Gate::Auto),
            author: Some("owner".to_owned()),
            architecture: Some("qwen3vl".to_owned()),
            parameters: Some(8_190_735_360),
            context_length: Some(262_144),
            supports_tools: Some(true),
            quantizations: vec!["BF16".to_owned(), "Q4_K_M".to_owned()],
            has_mmproj: true,
            has_mtp: true,
            license: Some("frei".to_owned()),
            languages: vec!["de".to_owned(), "en".to_owned()],
            base_models: vec!["owner/voll".to_owned()],
            downloads_all_time: Some(7_608_606),
            created: Some("2025-10-31".to_owned()),
            modified: Some("2025-11-01".to_owned()),
            ..RepoSummary::default()
        }
    );
    for (summary, id) in results[1..]
        .iter()
        .zip(["owner/leer", "owner/falsche-typen"])
    {
        let empty = RepoSummary {
            id: id.to_owned(),
            ..RepoSummary::default()
        };
        assert_eq!(*summary, empty);
    }
}

#[test]
fn quantization_labels_are_read_from_common_file_names() {
    for (stem, expected) in [
        ("Qwen3-8B-Q4_K_M", Some("Q4_K_M")),
        ("qwen3-8b.q8_0", Some("Q8_0")),
        ("model_iq2_xs", Some("IQ2_XS")),
        ("Inkling-2-Mini-UD-Q2_K_XL", Some("Q2_K_XL")),
        ("Ternary-Bonsai-2.5-27B-PQ2_0-mtp", Some("PQ2_0")),
        ("model-f16", Some("F16")),
        ("Qwen3-8B", None),
        ("größe-imatrix", None),
    ] {
        assert_eq!(quantization_label(stem).as_deref(), expected, "{stem}");
    }
}

#[test]
fn known_context_length_saves_the_metadata_request() {
    for (known, expected) in [(Some(8192), 8192), (None, 131_072)] {
        let (http, state) = fake_http(vec![
            Ok(tree_page(1..4, None)),
            Ok(range_response(206, Some("bytes 0-9/99"), synthetic_gguf())),
        ]);
        let files = HfClient::new(http, None)
            .list_repo("owner/repo", known)
            .expect("Dateiliste");
        assert_eq!(files.hf_context_length, Some(expected));
        let (path, header) = files.header.expect("Kopf");
        assert_eq!(path, "Q4/model-Q4-00001-of-00003.gguf");
        assert_eq!(header.architecture.as_deref(), Some("llama"));
        // Dateiliste und Kopf, sonst nichts.
        assert_eq!(state.lock().unwrap().requests.len(), 2);
    }
}

#[test]
fn gguf_header_reads_the_structure_and_skips_word_lists() {
    let mut data = b"GGUF".to_vec();
    data.extend_from_slice(&3u32.to_le_bytes());
    data.extend_from_slice(&0u64.to_le_bytes());
    data.extend_from_slice(&9u64.to_le_bytes());
    gguf_key_string(&mut data, "general.architecture", "misch");
    gguf_key_u32(&mut data, "misch.block_count", 2);
    gguf_key_u32(&mut data, "misch.expert_count", 8);
    gguf_key_u32(&mut data, "misch.nextn_predict_layers", 1);
    gguf_key_u32(&mut data, "misch.attention.head_count", 16);
    // Liste aus Wahrheitswerten: [true, false].
    gguf_string(&mut data, "misch.attention.recurrent_layers");
    data.extend_from_slice(&9u32.to_le_bytes());
    data.extend_from_slice(&7u32.to_le_bytes());
    data.extend_from_slice(&2u64.to_le_bytes());
    data.extend_from_slice(&[1, 0]);
    gguf_key_u32(&mut data, "misch.context_length", 32768);
    let structure = data.len();
    // Ab hier Wortliste, im gelesenen Stück abgeschnitten.
    gguf_string(&mut data, "tokenizer.ggml.tokens");
    data.extend_from_slice(&9u32.to_le_bytes());
    data.extend_from_slice(&8u32.to_le_bytes());
    data.extend_from_slice(&200_000u64.to_le_bytes());

    for end in [data.len(), structure + 3, structure] {
        let GgufParse::Found(header) = parse_gguf_header(&data[..end]) else {
            panic!("Aufbau ist bei {end} vollständig");
        };
        assert_eq!(
            *header,
            GgufHeader {
                architecture: Some("misch".to_owned()),
                context_length: Some(32768),
                block_count: Some(2),
                head_count: vec![16],
                recurrent_layers: vec![1, 0],
                expert_count: Some(8),
                mtp_layers: 1,
                ..GgufHeader::default()
            }
        );
        assert!(header.is_moe());
    }
}

#[test]
fn redirects_never_receive_token_and_insecure_targets_are_rejected() {
    let (http, state) = fake_http(vec![
        Ok(redirect(302, "https://cdn-lfs.example.invalid/blob")),
        Ok(response(200, b"ok".to_vec())),
    ]);
    let client = HfClient::new(http, Some("hf-geheim".to_owned()));
    let result = client
        .send_follow("https://huggingface.co/api/models", None)
        .expect("Redirect folgen");
    assert_eq!(result.status, 200);
    let state = state.lock().unwrap();
    assert_eq!(state.requests.len(), 2);
    assert_eq!(state.requests[0].bearer.as_deref(), Some("hf-geheim"));
    assert_eq!(state.requests[1].bearer, None);
    assert_eq!(
        state.requests[1].url,
        "https://cdn-lfs.example.invalid/blob"
    );

    let (http, state) = fake_http(vec![
        Ok(redirect(308, "https://huggingface.co/anderer/pfad")),
        Ok(response(200, b"ok".to_vec())),
    ]);
    let client = HfClient::new(http, Some("hf-geheim".to_owned()));
    client
        .send_follow("https://huggingface.co/api/models", None)
        .expect("Redirect auf gleichen Host");
    let state = state.lock().unwrap();
    assert_eq!(state.requests[0].bearer.as_deref(), Some("hf-geheim"));
    assert_eq!(
        state.requests[1].bearer, None,
        "auch ein Redirect auf HuggingFace darf den Token nicht erhalten"
    );

    let (http, state) = fake_http(vec![
        Ok(redirect(302, "http://huggingface.co/unsicher")),
        Ok(response(200, b"darf nicht gesendet werden".to_vec())),
    ]);
    let client = HfClient::new(http, Some("hf-geheim".to_owned()));
    let error = client
        .send_follow("https://huggingface.co/api/models", None)
        .expect_err("HTTP-Redirect muss abgelehnt werden");
    assert!(error.contains("HTTPS"));
    assert_eq!(state.lock().unwrap().requests.len(), 1);

    let (http, state) = fake_http(vec![Ok(response(200, b"ok".to_vec()))]);
    let client = HfClient::new(http, Some("hf-geheim".to_owned()));
    client
        .send_follow("https://huggingface.co:8443/api/models", None)
        .expect("Direkte Anfrage");
    assert_eq!(state.lock().unwrap().requests[0].bearer, None);
}

#[test]
fn list_repo_groups_shards_excludes_mmproj_and_reads_lfs_checksums() {
    let sha_a = "a".repeat(64);
    let sha_b = "b".repeat(64);
    let sha_c = "c".repeat(64);
    let sha_m = "d".repeat(64);
    let tree = json!([
        {
            "type": "file",
            "path": "model-Q4_K_M-00002-of-00002.gguf",
            "size": 200,
            "lfs": { "oid": format!("sha256:{sha_b}") }
        },
        {
            "type": "file",
            "path": "model-Q4_K_M-00001-of-00002.gguf",
            "size": 100,
            "lfs": { "oid": sha_a.clone() }
        },
        {
            "type": "file",
            "path": "model-Q8_0.gguf",
            "size": 300,
            "lfs": { "oid": format!("sha256:{}", sha_c.to_ascii_uppercase()) }
        },
        {
            "type": "file",
            "path": "mmproj-model-f16.gguf",
            "size": 50,
            "lfs": { "oid": sha_m.clone() }
        },
        {
            "type": "file",
            "path": "README.md",
            "size": 10
        },
        {
            "type": "directory",
            "path": "ordner.gguf"
        }
    ]);
    let (http, state) = fake_http(vec![
        Ok(response(200, serde_json::to_vec(&tree).unwrap())),
        Ok(response(404, Vec::new())),
        Ok(response(
            200,
            br#"{ "gguf": { "context_length": 32768 } }"#.to_vec(),
        )),
    ]);
    let client = HfClient::new(http, None);
    let files = client
        .list_repo("owner/repo", None)
        .expect("Repository-Dateien");
    assert_eq!(files.repo, "owner/repo");
    assert_eq!(files.hf_context_length, Some(32768));
    assert_eq!(files.quantizations.len(), 2);

    let sharded = &files.quantizations[0];
    assert_eq!(sharded.name, "model-Q4_K_M");
    assert_eq!(sharded.shards, 2);
    assert_eq!(sharded.total_size, 300);
    assert_eq!(sharded.files.len(), 2);
    assert_eq!(
        sharded.files[0].file_name,
        "model-Q4_K_M-00001-of-00002.gguf"
    );
    assert_eq!(sharded.files[0].sha256.as_deref(), Some(sha_a.as_str()));
    assert_eq!(
        sharded.files[1].file_name,
        "model-Q4_K_M-00002-of-00002.gguf"
    );
    assert_eq!(sharded.files[1].sha256.as_deref(), Some(sha_b.as_str()));

    let single = &files.quantizations[1];
    assert_eq!(single.name, "model-Q8_0");
    assert_eq!(single.shards, 1);
    assert_eq!(single.total_size, 300);
    assert_eq!(single.files[0].sha256.as_deref(), Some(sha_c.as_str()));

    assert_eq!(files.mmproj_files.len(), 1);
    assert_eq!(files.mmproj_files[0].file_name, "mmproj-model-f16.gguf");
    assert_eq!(
        files.mmproj_files[0].sha256.as_deref(),
        Some(sha_m.as_str())
    );

    let state = state.lock().unwrap();
    assert_eq!(state.requests.len(), 3);
    let tree_url = Url::parse(&state.requests[0].url).unwrap();
    assert_eq!(tree_url.path(), "/api/models/owner/repo/tree/main");
    let pairs: std::collections::BTreeMap<_, _> = tree_url.query_pairs().into_owned().collect();
    assert_eq!(pairs.get("recursive").map(String::as_str), Some("true"));
    // Mit `expand` liefert HuggingFace nur 50 statt 1000 Einträge je Seite.
    assert!(!pairs.contains_key("expand"));
    assert_eq!(
        Url::parse(&state.requests[2].url).unwrap().path(),
        "/api/models/owner/repo"
    );
}

#[test]
fn list_repo_rejects_incomplete_ambiguous_and_unsafe_files() {
    let sha = "a".repeat(64);
    let incomplete = json!([
        {
            "type": "file",
            "path": "model-00001-of-00002.gguf",
            "size": 10,
            "lfs": { "oid": sha.clone() }
        }
    ]);
    let (http, _) = fake_http(vec![
        Ok(response(200, serde_json::to_vec(&incomplete).unwrap())),
        Err("HF-Metadaten nicht verfügbar".to_owned()),
    ]);
    let error = HfClient::new(http, None)
        .list_repo("owner/repo", None)
        .expect_err("unvollständige Shards");
    assert!(error.contains("unvollständig"));

    let nested = json!([
        {
            "type": "file",
            "path": "unterordner/model.gguf",
            "size": 10,
            "lfs": { "oid": sha.clone() }
        },
        {
            "type": "file",
            "path": ".cache/model.gguf",
            "size": 10,
            "lfs": { "oid": sha.clone() }
        },
        {
            "type": "file",
            "path": "wurzel.gguf",
            "size": 10,
            "lfs": { "oid": sha.clone() }
        }
    ]);
    let (http, _) = fake_http(vec![
        Ok(response(200, serde_json::to_vec(&nested).unwrap())),
        Ok(response(200, b"{}".to_vec())),
    ]);
    let files = HfClient::new(http, None)
        .list_repo("owner/repo", None)
        .expect("verschachtelte GGUF-Dateien werden unterstützt");
    assert_eq!(files.quantizations.len(), 2);
    let nested_quant = files
        .quantizations
        .iter()
        .find(|quant| quant.name == "model")
        .expect("verschachtelte Quantisierung");
    assert_eq!(nested_quant.files[0].path, "unterordner/model.gguf");
    assert_eq!(nested_quant.files[0].file_name, "model.gguf");
    assert!(
        files
            .quantizations
            .iter()
            .any(|quant| quant.name == "wurzel")
    );
    assert!(
        files
            .quantizations
            .iter()
            .all(|quant| quant.files.iter().all(|file| !file.path.contains(".cache")))
    );

    let duplicate_nested_names = json!([
        {
            "type": "file",
            "path": "Q4/model.gguf",
            "size": 10,
            "lfs": { "oid": sha.clone() }
        },
        {
            "type": "file",
            "path": "Q8/model.gguf",
            "size": 10,
            "lfs": { "oid": sha.clone() }
        }
    ]);
    let (http, _) = fake_http(vec![
        Ok(response(
            200,
            serde_json::to_vec(&duplicate_nested_names).unwrap(),
        )),
        Ok(response(200, b"{}".to_vec())),
    ]);
    let error = HfClient::new(http, None)
        .list_repo("owner/repo", None)
        .expect_err("doppelter Basisname in Unterordnern");
    assert!(error.contains("mehrdeutig"));

    let traversal = json!([
        {
            "type": "file",
            "path": "../ausbruch.gguf",
            "size": 10,
            "lfs": { "oid": sha.clone() }
        }
    ]);
    let (http, _) = fake_http(vec![
        Ok(response(200, serde_json::to_vec(&traversal).unwrap())),
        Ok(response(200, b"{}".to_vec())),
    ]);
    let error = HfClient::new(http, None)
        .list_repo("owner/repo", None)
        .expect_err("Traversal");
    assert!(error.contains("Unsicherer"));

    let duplicate_names = json!([
        {
            "type": "file",
            "path": "foo.gguf",
            "size": 10,
            "lfs": { "oid": sha.clone() }
        },
        {
            "type": "file",
            "path": "foo-00001-of-00002.gguf",
            "size": 10,
            "lfs": { "oid": sha.clone() }
        },
        {
            "type": "file",
            "path": "foo-00002-of-00002.gguf",
            "size": 10,
            "lfs": { "oid": sha.clone() }
        }
    ]);
    let (http, _) = fake_http(vec![
        Ok(response(200, serde_json::to_vec(&duplicate_names).unwrap())),
        Ok(response(200, b"{}".to_vec())),
    ]);
    let error = HfClient::new(http, None)
        .list_repo("owner/repo", None)
        .expect_err("doppelter Quantisierungsname");
    assert!(error.contains("mehrdeutig"));

    let duplicate_entries = json!([
        {
            "type": "file",
            "path": "model.gguf",
            "size": 10,
            "lfs": { "oid": sha.clone() }
        },
        {
            "type": "file",
            "path": "model.gguf",
            "size": 10,
            "lfs": { "oid": sha }
        }
    ]);
    let (http, _) = fake_http(vec![
        Ok(response(
            200,
            serde_json::to_vec(&duplicate_entries).unwrap(),
        )),
        Ok(response(200, b"{}".to_vec())),
    ]);
    let error = HfClient::new(http, None)
        .list_repo("owner/repo", None)
        .expect_err("doppelter Dateiname");
    assert!(error.contains("mehrdeutig"));
}

fn gguf_string(out: &mut Vec<u8>, value: &str) {
    out.extend_from_slice(&(value.len() as u64).to_le_bytes());
    out.extend_from_slice(value.as_bytes());
}

fn gguf_key_string(out: &mut Vec<u8>, key: &str, value: &str) {
    gguf_string(out, key);
    out.extend_from_slice(&8u32.to_le_bytes());
    gguf_string(out, value);
}

fn gguf_key_u32(out: &mut Vec<u8>, key: &str, value: u32) {
    gguf_string(out, key);
    out.extend_from_slice(&4u32.to_le_bytes());
    out.extend_from_slice(&value.to_le_bytes());
}

fn synthetic_gguf() -> Vec<u8> {
    let mut data = Vec::new();
    data.extend_from_slice(b"GGUF");
    data.extend_from_slice(&3u32.to_le_bytes());
    data.extend_from_slice(&0u64.to_le_bytes());
    data.extend_from_slice(&4u64.to_le_bytes());
    gguf_key_string(&mut data, "general.architecture", "llama");
    gguf_key_u32(&mut data, "llama.context_length", 131_072);
    gguf_key_u32(&mut data, "llama.embedding_length", 4096);
    gguf_key_string(&mut data, "general.name", "Synthetic");
    data
}

#[test]
fn gguf_parser_reads_context_length_and_handles_truncation() {
    let data = synthetic_gguf();
    let GgufParse::Found(header) = parse_gguf_header(&data) else {
        panic!("Kopf sollte lesbar sein");
    };
    assert_eq!(header.architecture.as_deref(), Some("llama"));
    assert_eq!(header.context_length, Some(131_072));
    assert_eq!(header.embedding_length, Some(4096));
    assert!(!header.is_moe());
    for cut in [0, 2, 4, 8, 20, data.len() - 1] {
        assert_eq!(
            parse_gguf_header(&data[..cut]),
            GgufParse::NeedMore,
            "Präfix {cut} sollte NeedMore ergeben"
        );
    }
    assert_eq!(parse_gguf_header(b"NOPE"), GgufParse::Invalid);
    let mut wrong_version = data.clone();
    wrong_version[4..8].copy_from_slice(&9u32.to_le_bytes());
    assert_eq!(parse_gguf_header(&wrong_version), GgufParse::Invalid);
}

#[test]
fn fetch_gguf_header_retries_with_larger_range_and_resolve_falls_back() {
    let data = synthetic_gguf();
    let truncated = data[..data.len() - 8].to_vec();
    let (http, state) = fake_http(vec![
        Ok(range_response(206, Some("bytes 0-99/1000"), truncated)),
        Ok(range_response(
            206,
            Some(&format!("bytes 0-{}/{}", data.len() - 1, data.len())),
            data,
        )),
    ]);
    let client = HfClient::new(http, Some("hf-geheim".to_owned()));
    let context = client
        .fetch_gguf_header("owner/repo", "Q4_K_M/model.gguf")
        .expect("GGUF-Kopf")
        .context_length
        .expect("Kontextwert");
    assert_eq!(context, 131_072);
    let state = state.lock().unwrap();
    assert_eq!(state.requests.len(), 2);
    assert_eq!(
        state.requests[0].url,
        "https://huggingface.co/owner/repo/resolve/main/Q4_K_M/model.gguf"
    );
    assert_eq!(
        state.requests[0].range.as_deref(),
        Some(format!("bytes=0-{}", METADATA_CHUNK - 1).as_str())
    );
    assert_eq!(
        state.requests[1].range.as_deref(),
        Some(format!("bytes=0-{}", METADATA_CHUNK * 4 - 1).as_str())
    );
    assert_eq!(state.requests[0].bearer.as_deref(), Some("hf-geheim"));

    let (http, _) = fake_http(Vec::new());
    let client = HfClient::new(http, None);
    assert_eq!(
        client.resolve_context_length("owner/repo", "model.gguf", Some(16384)),
        16384
    );
    assert_eq!(
        client.resolve_context_length("owner/repo", "model.gguf", None),
        DEFAULT_CONTEXT_LENGTH
    );
    assert_eq!(
        client.resolve_context_length("owner/repo", "model.gguf", Some(0)),
        DEFAULT_CONTEXT_LENGTH
    );
}

#[test]
fn model_id_derivation_and_validation() {
    assert_eq!(
        default_model_id("model-Q4_K_M-00001-of-00002.gguf"),
        "model-Q4_K_M"
    );
    assert_eq!(
        default_model_id("Synthetic.Model.Q8_0.GGUF"),
        "Synthetic.Model.Q8_0"
    );
    assert_eq!(default_model_id("???.gguf"), "modell");
    for valid in ["a", "model-1", "model_1", "a.b", "A1"] {
        assert!(is_valid_model_id(valid), "{valid} sollte gültig sein");
    }
    for invalid in ["", "-start", ".start", "a/b", "a b", "a~b", "a..b", "ä"] {
        assert!(
            !is_valid_model_id(invalid),
            "{invalid} sollte ungültig sein"
        );
    }
}

const PROVIDER_ONLY: &str = r#"{"provider":{"llama":{}}}"#;

#[test]
fn plan_validation_rejects_duplicates_and_unsafe_values() {
    let missing_provider = {
        let directory = TempDir::new().unwrap();
        let plan = plan_with_files(&directory, vec![remote("model.gguf", b"x")], None);
        validate_download_plan(&plan, "", "{}").unwrap_err()
    };
    assert!(missing_provider.contains("Provider 'llama'"));

    let directory = TempDir::new().unwrap();
    let bytes = b"model bytes";
    let file = remote("model.gguf", bytes);
    let plan = plan_with_files(&directory, vec![file.clone()], None);
    validate_download_plan(&plan, "", PROVIDER_ONLY).expect("gültiger Plan");

    let duplicate_ini = "[synthetic-model]\nmodel = /alt\n";
    let error = validate_download_plan(&plan, duplicate_ini, PROVIDER_ONLY).unwrap_err();
    assert!(error.contains("bereits"));

    let duplicate_json = r#"{"provider":{"llama":{"models":{"synthetic-model":{"name":"Alt"}}}}}"#;
    let error = validate_download_plan(&plan, "", duplicate_json).unwrap_err();
    assert!(error.contains("bereits"));

    let mut invalid = plan.clone();
    invalid.model_id = "../ausbruch".to_owned();
    assert!(validate_download_plan(&invalid, "", PROVIDER_ONLY).is_err());

    let mut invalid = plan.clone();
    invalid.display_name = "Name\nZeile".to_owned();
    assert!(validate_download_plan(&invalid, "", PROVIDER_ONLY).is_err());

    let mut invalid = plan.clone();
    invalid.context_limit = 0;
    assert!(validate_download_plan(&invalid, "", PROVIDER_ONLY).is_err());

    let mut nested_source = plan.clone();
    nested_source.files[0].path = "unterordner/model.gguf".to_owned();
    validate_download_plan(&nested_source, "", PROVIDER_ONLY)
        .expect("verschachtelter Quellpfad mit sicherem Basisnamen");

    let mut invalid = plan.clone();
    invalid.files[0].path = "../ausbruch/model.gguf".to_owned();
    assert!(validate_download_plan(&invalid, "", PROVIDER_ONLY).is_err());

    let mut invalid = plan.clone();
    invalid.files[0].path = "unterordner/fremd.gguf".to_owned();
    let error = validate_download_plan(&invalid, "", PROVIDER_ONLY).unwrap_err();
    assert!(error.contains("abweichenden Ziel-Dateinamen"));

    let mut invalid = plan.clone();
    invalid.files[0].sha256 = None;
    let error = validate_download_plan(&invalid, "", PROVIDER_ONLY).unwrap_err();
    assert!(error.contains("SHA256"));

    let mut invalid = plan.clone();
    invalid.files[0].sha256 = Some("nicht-hex".to_owned());
    let error = validate_download_plan(&invalid, "", PROVIDER_ONLY).unwrap_err();
    assert!(error.contains("SHA256"));

    let mut duplicate_files = plan.clone();
    duplicate_files.files.push(file.clone());
    let error = validate_download_plan(&duplicate_files, "", PROVIDER_ONLY).unwrap_err();
    assert!(error.contains("mehrfach"));

    let target = absolute_model_dir(&plan);
    fs::create_dir_all(&target).unwrap();
    fs::write(target.join("model.gguf"), bytes).unwrap();
    validate_download_plan(&plan, "", PROVIDER_ONLY)
        .expect("vollständige Dateien werden beim Download geprüft und übernommen");

    fs::remove_file(target.join("model.gguf")).unwrap();
    fs::write(target.join("fremd.txt"), b"x").unwrap();
    let error = validate_download_plan(&plan, "", PROVIDER_ONLY).unwrap_err();
    assert!(error.contains("unerwartete Datei"));

    fs::remove_file(target.join("fremd.txt")).unwrap();
    fs::write(target.join("model.gguf.part"), b"teil").unwrap();
    validate_download_plan(&plan, "", PROVIDER_ONLY)
        .expect("Teil-Download darf fortgesetzt werden");
}

#[test]
fn download_resumes_part_reuses_verified_file_and_registers_format_preserving() {
    let directory = TempDir::new().expect("Tempdir");
    let (models_path, opencode_path) = write_registration_files(&directory);
    let file1_bytes = b"erster-teil-des-modells-und-noch-mehr-daten";
    let file2_bytes = b"zweite-datei-komplett";
    let mmproj_bytes = b"mmproj-datei";
    let mut file1 = remote("synthetic-model-Q4_K_M.gguf", file1_bytes);
    file1.path = "Q4_K_M/synthetic-model-Q4_K_M.gguf".to_owned();
    let file2 = remote("synthetic-model-Q5_K_M.gguf", file2_bytes);
    let mmproj = remote("mmproj-synthetic-f16.gguf", mmproj_bytes);
    let plan = plan_with_files(
        &directory,
        vec![file1.clone(), file2.clone()],
        Some(mmproj.clone()),
    );
    assert_eq!(plan.models_ini, models_path);
    assert_eq!(plan.opencode_jsonc, opencode_path);

    let target = absolute_model_dir(&plan);
    fs::create_dir_all(&target).unwrap();
    let prefix = &file1_bytes[..11];
    fs::write(target.join("synthetic-model-Q4_K_M.gguf.part"), prefix).unwrap();
    fs::write(target.join("mmproj-synthetic-f16.gguf"), mmproj_bytes).unwrap();
    fs::write(
        target.join("mmproj-synthetic-f16.gguf.part"),
        b"veralteter Teil",
    )
    .unwrap();

    let content_range = format!(
        "bytes {}-{}/{}",
        prefix.len(),
        file1_bytes.len() - 1,
        file1_bytes.len()
    );
    let (http, state) = fake_http(vec![
        Ok(range_response(
            206,
            Some(&content_range),
            file1_bytes[prefix.len()..].to_vec(),
        )),
        Ok(response(200, file2_bytes.to_vec())),
    ]);
    let client = HfClient::new(http, Some("hf-test-secret".to_owned()));
    let cancel = AtomicBool::new(false);
    let mut progress_events = Vec::new();
    let outcome = client
        .download_model(&plan, &cancel, &mut |progress| {
            progress_events.push(progress)
        })
        .expect("Download mit Registrierung");

    assert_eq!(outcome.model_id, "synthetic-model");
    assert_eq!(outcome.display_name, "Synthetic Model");
    assert_eq!(
        outcome.model_path,
        absolute_model_dir(&plan).join("synthetic-model-Q4_K_M.gguf")
    );
    assert_eq!(
        outcome.mmproj_path,
        Some(absolute_model_dir(&plan).join("mmproj-synthetic-f16.gguf"))
    );
    assert_eq!(outcome.verified_files.len(), 3);
    assert!(outcome.router_hint.contains("neu eingelesen"));
    assert!(
        progress_events
            .iter()
            .any(|event| event.phase == Phase::Downloading)
    );
    assert!(
        progress_events
            .iter()
            .any(|event| event.phase == Phase::Verifying)
    );
    assert!(
        progress_events
            .iter()
            .any(|event| event.phase == Phase::Registering)
    );

    assert_eq!(
        fs::read(target.join("synthetic-model-Q4_K_M.gguf")).unwrap(),
        file1_bytes
    );
    assert_eq!(
        fs::read(target.join("synthetic-model-Q5_K_M.gguf")).unwrap(),
        file2_bytes
    );
    assert_eq!(
        fs::read(target.join("mmproj-synthetic-f16.gguf")).unwrap(),
        mmproj_bytes
    );
    assert!(!target.join("synthetic-model-Q4_K_M.gguf.part").exists());
    assert!(!target.join("synthetic-model-Q5_K_M.gguf.part").exists());
    assert!(!target.join("mmproj-synthetic-f16.gguf.part").exists());

    {
        let state = state.lock().unwrap();
        assert_eq!(
            state.requests.len(),
            2,
            "vorhandenes mmproj wird nicht erneut geladen"
        );
        assert_eq!(
            state.requests[0].url,
            "https://huggingface.co/owner/repo/resolve/main/Q4_K_M/synthetic-model-Q4_K_M.gguf"
        );
        assert_eq!(
            state.requests[0].range.as_deref(),
            Some(format!("bytes={}-", prefix.len()).as_str())
        );
        assert_eq!(state.requests[0].bearer.as_deref(), Some("hf-test-secret"));
        assert_eq!(
            state.requests[1].url,
            "https://huggingface.co/owner/repo/resolve/main/synthetic-model-Q5_K_M.gguf"
        );
        assert_eq!(state.requests[1].range, None);
    }

    let models_content = fs::read_to_string(&models_path).unwrap();
    assert!(models_content.contains("; models-kommentar"));
    assert!(models_content.contains("ctx-size = 65536"));
    assert!(models_content.contains("[synthetic-model]"));
    let expected_model_path = outcome.model_path.to_string_lossy().into_owned();
    let expected_mmproj_path = outcome
        .mmproj_path
        .as_ref()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    assert_eq!(
        models_ini::get(&models_content, "models.ini", "synthetic-model", "model").unwrap(),
        expected_model_path
    );
    assert_eq!(
        models_ini::get(&models_content, "models.ini", "synthetic-model", "mmproj").unwrap(),
        expected_mmproj_path
    );
    assert_eq!(
        models_ini::get(&models_content, "models.ini", "existing", "model").unwrap(),
        "/models/existing.gguf"
    );

    let opencode_content = fs::read_to_string(&opencode_path).unwrap();
    assert!(opencode_content.contains("// opencode-kommentar"));
    assert!(opencode_content.contains("http://127.0.0.1:8080/v1"));
    let pointer = registration_pointer("/provider/llama", "synthetic-model");
    assert_eq!(
        opencode::get(
            &opencode_content,
            "opencode.jsonc",
            &format!("{pointer}/name")
        )
        .unwrap(),
        "Synthetic Model"
    );
    assert_eq!(
        opencode::get(
            &opencode_content,
            "opencode.jsonc",
            &format!("{pointer}/limit/context")
        )
        .unwrap(),
        "8192"
    );
    assert_eq!(
        opencode::get(
            &opencode_content,
            "opencode.jsonc",
            &format!("{pointer}/limit/output")
        )
        .unwrap(),
        "4096"
    );
    assert_eq!(
        opencode::get(
            &opencode_content,
            "opencode.jsonc",
            "/provider/llama/models/existing/name"
        )
        .unwrap(),
        "Existing"
    );
}

#[test]
fn download_reuses_matching_final_file_but_rejects_checksum_mismatch() {
    let directory = TempDir::new().unwrap();
    let (_models_path, _opencode_path) = write_registration_files(&directory);
    let existing_bytes = b"bereits-vollstaendig";
    let new_bytes = b"neu-zu-laden";
    let existing = remote("synthetic-model-1.gguf", existing_bytes);
    let new_file = remote("synthetic-model-2.gguf", new_bytes);
    let plan = plan_with_files(&directory, vec![existing.clone(), new_file.clone()], None);
    let target = absolute_model_dir(&plan);
    fs::create_dir_all(&target).unwrap();
    fs::write(target.join(&existing.file_name), existing_bytes).unwrap();

    let (http, state) = fake_http(vec![Ok(response(200, new_bytes.to_vec()))]);
    let client = HfClient::new(http, None);
    let cancel = AtomicBool::new(false);
    let outcome = client
        .download_model(&plan, &cancel, &mut |_| {})
        .expect("vorhandene Datei wird wiederverwendet");
    assert_eq!(outcome.verified_files.len(), 2);
    let state = state.lock().unwrap();
    assert_eq!(state.requests.len(), 1);
    assert_eq!(
        state.requests[0].url,
        "https://huggingface.co/owner/repo/resolve/main/synthetic-model-2.gguf"
    );
    drop(state);

    let directory = TempDir::new().unwrap();
    let (models_path, opencode_path) = write_registration_files(&directory);
    let original_models = fs::read_to_string(&models_path).unwrap();
    let original_opencode = fs::read_to_string(&opencode_path).unwrap();
    let existing = remote("synthetic-model-1.gguf", existing_bytes);
    let new_file = remote("synthetic-model-2.gguf", new_bytes);
    let plan = plan_with_files(&directory, vec![existing.clone(), new_file], None);
    let target = absolute_model_dir(&plan);
    fs::create_dir_all(&target).unwrap();
    let mut corrupted = existing_bytes.to_vec();
    corrupted[0] ^= 0xff;
    fs::write(target.join(&existing.file_name), &corrupted).unwrap();

    let (http, state) = fake_http(Vec::new());
    let client = HfClient::new(http, None);
    let cancel = AtomicBool::new(false);
    let error = client
        .download_model(&plan, &cancel, &mut |_| {})
        .expect_err("abweichende Prüfsumme");
    assert_eq!(error.phase, Phase::Verifying);
    assert!(error.to_string().contains("abweichende SHA256"));
    assert!(state.lock().unwrap().requests.is_empty());
    assert_eq!(fs::read_to_string(&models_path).unwrap(), original_models);
    assert_eq!(
        fs::read_to_string(&opencode_path).unwrap(),
        original_opencode
    );
    assert_eq!(
        fs::read(target.join(&existing.file_name)).unwrap(),
        corrupted
    );
}

#[test]
fn download_with_status_200_replaces_stale_part_and_verifies_hash() {
    let directory = TempDir::new().unwrap();
    let (models_path, opencode_path) = write_registration_files(&directory);
    let bytes = b"vollstaendiger-neuer-inhalt";
    let file = remote("synthetic-model.gguf", bytes);
    let plan = plan_with_files(&directory, vec![file.clone()], None);
    let target = absolute_model_dir(&plan);
    fs::create_dir_all(&target).unwrap();
    fs::write(target.join("synthetic-model.gguf.part"), b"alter-prefix").unwrap();

    let (http, _) = fake_http(vec![Ok(response(200, bytes.to_vec()))]);
    let client = HfClient::new(http, None);
    let cancel = AtomicBool::new(false);
    client
        .download_model(&plan, &cancel, &mut |_| {})
        .expect("Server ignoriert Range und liefert 200");
    assert_eq!(
        fs::read(target.join("synthetic-model.gguf")).unwrap(),
        bytes
    );
    assert!(!target.join("synthetic-model.gguf.part").exists());
    assert!(
        fs::read_to_string(&models_path)
            .unwrap()
            .contains("[synthetic-model]")
    );
    assert!(
        fs::read_to_string(&opencode_path)
            .unwrap()
            .contains("\"synthetic-model\"")
    );
}

#[test]
fn download_mismatch_removes_bad_part_and_does_not_register() {
    let directory = TempDir::new().unwrap();
    let (models_path, opencode_path) = write_registration_files(&directory);
    let original_models = fs::read_to_string(&models_path).unwrap();
    let original_opencode = fs::read_to_string(&opencode_path).unwrap();
    let expected = b"erwartete-modellbytes";
    let mut actual = expected.to_vec();
    actual[0] ^= 0xff;
    let file = remote("synthetic-model.gguf", expected);
    let plan = plan_with_files(&directory, vec![file], None);
    let target = absolute_model_dir(&plan);

    let (http, _) = fake_http(vec![Ok(response(200, actual))]);
    let client = HfClient::new(http, None);
    let cancel = AtomicBool::new(false);
    let error = client
        .download_model(&plan, &cancel, &mut |_| {})
        .expect_err("Hash-Mismatch");
    assert_eq!(error.phase, Phase::Verifying);
    assert!(error.to_string().contains("weicht ab"));
    assert!(!target.join("synthetic-model.gguf").exists());
    assert!(!target.join("synthetic-model.gguf.part").exists());
    assert_eq!(fs::read_to_string(&models_path).unwrap(), original_models);
    assert_eq!(
        fs::read_to_string(&opencode_path).unwrap(),
        original_opencode
    );
}

#[test]
fn download_cancel_keeps_part_and_skips_registration() {
    let directory = TempDir::new().unwrap();
    let (models_path, opencode_path) = write_registration_files(&directory);
    let original_models = fs::read_to_string(&models_path).unwrap();
    let original_opencode = fs::read_to_string(&opencode_path).unwrap();
    let bytes = b"modellinhalt-zum-abbrechen";
    let file = remote("synthetic-model.gguf", bytes);
    let plan = plan_with_files(&directory, vec![file], None);
    let target = absolute_model_dir(&plan);
    fs::create_dir_all(&target).unwrap();
    fs::write(target.join("synthetic-model.gguf.part"), b"prefix").unwrap();

    let cancel = Arc::new(AtomicBool::new(false));
    let state = Arc::new(Mutex::new(FakeState {
        requests: Vec::new(),
        responses: VecDeque::from([Ok(response(200, bytes.to_vec()))]),
    }));
    let http = FakeHttp {
        state,
        set_cancel: Some(Arc::clone(&cancel)),
        mutate_on_send: None,
    };
    let client = HfClient::new(http, None);
    let error = client
        .download_model(&plan, &cancel, &mut |_| {})
        .expect_err("Abbruch");
    assert_eq!(error.phase, Phase::Downloading);
    assert!(error.message.contains("abgebrochen"));
    assert!(cancel.load(Ordering::Relaxed));
    assert_eq!(
        fs::read(target.join("synthetic-model.gguf.part")).unwrap(),
        b"prefix"
    );
    assert!(!target.join("synthetic-model.gguf").exists());
    assert_eq!(fs::read_to_string(&models_path).unwrap(), original_models);
    assert_eq!(
        fs::read_to_string(&opencode_path).unwrap(),
        original_opencode
    );
}

#[test]
fn external_config_change_aborts_registration_without_overwriting() {
    let directory = TempDir::new().unwrap();
    let (models_path, opencode_path) = write_registration_files(&directory);
    let original_models = fs::read_to_string(&models_path).unwrap();
    let original_opencode = fs::read_to_string(&opencode_path).unwrap();
    let external = format!("{original_opencode}\n// extern geändert\n");
    let bytes = b"modellbytes";
    let file = remote("synthetic-model.gguf", bytes);
    let plan = plan_with_files(&directory, vec![file], None);

    let (mut http, _) = fake_http(vec![Ok(response(200, bytes.to_vec()))]);
    http.mutate_on_send = Some((opencode_path.clone(), external.clone()));
    let client = HfClient::new(http, None);
    let cancel = AtomicBool::new(false);
    let error = client
        .download_model(&plan, &cancel, &mut |_| {})
        .expect_err("externe Änderung");
    assert_eq!(error.phase, Phase::Registering);
    assert!(error.message.contains("extern geändert"));
    assert_eq!(fs::read_to_string(&models_path).unwrap(), original_models);
    assert_eq!(fs::read_to_string(&opencode_path).unwrap(), external);
    assert!(
        absolute_model_dir(&plan)
            .join("synthetic-model.gguf")
            .exists()
    );

    // Ein neuer Versuch registriert die fertige Datei, ohne sie erneut zu laden.
    let (http, state) = fake_http(Vec::new());
    HfClient::new(http, None)
        .download_model(&plan, &cancel, &mut |_| {})
        .expect("fertige Datei wird geprüft und registriert");
    assert!(state.lock().unwrap().requests.is_empty());
    let registered = fs::read_to_string(&opencode_path).unwrap();
    assert!(registered.contains("extern geändert") && registered.contains("synthetic-model"));
    assert!(
        fs::read_to_string(&models_path)
            .unwrap()
            .contains("[synthetic-model]")
    );
}

#[test]
fn registration_creation_supports_empty_ini_and_rejects_non_object_parent() {
    let directory = TempDir::new().unwrap();
    let bytes = b"modellbytes";
    let plan = plan_with_files(
        &directory,
        vec![remote("synthetic-model.gguf", bytes)],
        None,
    );
    assert!(
        build_registration_updates(&plan, "", "{}")
            .unwrap_err()
            .contains("Provider 'llama'")
    );
    let (models, opencode) = build_registration_updates(&plan, "", r#"{"provider":{"llama":{}}}"#)
        .expect("Registrierung aus leerer INI");
    assert_eq!(
        models_ini::get(&models, "models.ini", "synthetic-model", "model").unwrap(),
        model_entry_path(&plan).to_string_lossy()
    );
    assert_eq!(
        opencode::get(
            &opencode,
            "opencode.jsonc",
            &format!(
                "{}/name",
                registration_pointer("/provider/llama", "synthetic-model")
            )
        )
        .unwrap(),
        "Synthetic Model"
    );

    let error = build_registration_updates(&plan, "", r#"{"provider":{"llama":{"models":[]}}}"#)
        .expect_err("nicht-objektfähiger Pfad");
    assert!(error.contains("Objekt"), "unerwarteter Fehler: {error}");
}

#[test]
fn provider_resolves_under_providers_or_provider_and_never_creates_one() {
    let plural = r#"{"providers":{"DeepThought":{"models":{}}},"provider":{"llama":{}}}"#;
    assert_eq!(
        resolve_provider_pointer(plural, "DeepThought").unwrap(),
        "/providers/DeepThought"
    );
    assert_eq!(
        resolve_provider_pointer(plural, "llama").unwrap(),
        "/provider/llama"
    );
    let error = resolve_provider_pointer(plural, "fehlt").unwrap_err();
    assert!(error.contains("'fehlt'"));
    assert_eq!(
        registration_pointer("/providers/DeepThought", "a/b"),
        "/providers/DeepThought/models/a~1b"
    );
}

fn tree_page(range: std::ops::Range<u32>, link: Option<&str>) -> HfResponse {
    let entries: Vec<Value> = range
        .map(|index| {
            json!({
                "type": "file",
                "path": format!("Q4/model-Q4-{index:05}-of-00003.gguf"),
                "size": 10,
                "lfs": { "oid": "a".repeat(64) }
            })
        })
        .collect();
    HfResponse {
        link: link.map(str::to_owned),
        ..response(200, serde_json::to_vec(&entries).unwrap())
    }
}

#[test]
fn list_repo_follows_all_pages_and_rejects_foreign_page_links() {
    let next = "https://huggingface.co/api/models/owner/repo/tree/main?recursive=true&cursor=abc";
    let (http, state) = fake_http(vec![
        Ok(tree_page(1..3, Some(&format!("<{next}>; rel=\"next\"")))),
        Ok(tree_page(3..4, None)),
        Ok(response(200, b"{}".to_vec())),
    ]);
    let files = HfClient::new(http, Some("synthetisches-token".to_owned()))
        .list_repo("owner/repo", None)
        .expect("alle Seiten");
    assert_eq!(files.quantizations.len(), 1);
    assert_eq!(files.quantizations[0].shards, 3);
    assert_eq!(state.lock().unwrap().requests[1].url, next);

    for foreign in [
        "https://example.org/api?cursor=abc",
        "http://huggingface.co/x",
    ] {
        let (http, state) = fake_http(vec![Ok(tree_page(
            1..4,
            Some(&format!("<{foreign}>; rel=\"next\"")),
        ))]);
        let error = HfClient::new(http, Some("synthetisches-token".to_owned()))
            .list_repo("owner/repo", None)
            .unwrap_err();
        assert!(error.contains("nächste Seite"), "{error}");
        assert_eq!(state.lock().unwrap().requests.len(), 1);
    }
    assert_eq!(next_page_link("<https://a/b>; rel=\"prev\""), None);
}

/// Liefert einen Anfang und blockiert dann, bis der Test endet.
struct StalledBody {
    head: Option<Vec<u8>>,
    release: mpsc::Receiver<()>,
}

impl Read for StalledBody {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        if let Some(head) = self.head.take() {
            buffer[..head.len()].copy_from_slice(&head);
            return Ok(head.len());
        }
        let _ = self.release.recv();
        Ok(0)
    }
}

#[test]
fn cancel_works_while_the_connection_stalls_and_keeps_the_part_file() {
    let directory = TempDir::new().unwrap();
    write_registration_files(&directory);
    let plan = plan_with_files(
        &directory,
        vec![remote("synthetic-model.gguf", b"anfang-und-rest")],
        None,
    );
    let (_release, blocked) = mpsc::channel();
    let (http, _) = fake_http(vec![Ok(HfResponse {
        body: Box::new(StalledBody {
            head: Some(b"anfang".to_vec()),
            release: blocked,
        }),
        ..response(200, Vec::new())
    })]);
    let part = absolute_model_dir(&plan).join("synthetic-model.gguf.part");
    let cancel = Arc::new(AtomicBool::new(false));
    let (sender, finished) = mpsc::channel();
    let worker_cancel = Arc::clone(&cancel);
    std::thread::spawn(move || {
        let result = HfClient::new(http, None).download_model(&plan, &worker_cancel, &mut |_| {});
        let _ = sender.send(result);
    });
    let deadline = Instant::now() + Duration::from_secs(10);
    while fs::read(&part).unwrap_or_default() != b"anfang" {
        assert!(Instant::now() < deadline, "Anfang sollte geschrieben sein");
        std::thread::sleep(Duration::from_millis(5));
    }
    cancel.store(true, Ordering::Relaxed);
    let error = finished
        .recv_timeout(Duration::from_secs(5))
        .expect("Abbruch trotz hängender Verbindung")
        .unwrap_err();
    assert!(error.message.contains("abgebrochen"));
    assert_eq!(fs::read(&part).unwrap(), b"anfang");
}

#[test]
fn silent_connection_ends_with_an_error_instead_of_hanging() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/datei", listener.local_addr().unwrap());
    let (release, blocked) = mpsc::channel::<()>();
    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let _ = stream.read(&mut [0u8; 1024]);
        stream
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 100\r\n\r\nabc")
            .unwrap();
        let _ = blocked.recv();
    });
    let http = RealHfHttp::with_idle_timeout(Duration::from_millis(300)).unwrap();
    let mut response = http
        .send(&HfRequest {
            url,
            bearer: None,
            range: None,
        })
        .unwrap();
    let mut data = Vec::new();
    assert!(response.body.read_to_end(&mut data).is_err());
    assert_eq!(data, b"abc");
    drop(release);
    server.join().unwrap();
}

fn tree_with(paths: &[(&str, u64)]) -> HfResponse {
    let entries: Vec<Value> = paths
        .iter()
        .map(|(path, size)| {
            json!({ "type": "file", "path": path, "size": size, "lfs": { "oid": "a".repeat(64) } })
        })
        .collect();
    response(200, serde_json::to_vec(&entries).unwrap())
}

#[test]
fn separate_mtp_files_are_extras_and_preselected_smallest_first() {
    let (http, _) = fake_http(vec![
        Ok(tree_with(&[
            ("gemma-Q4_K_M.gguf", 6000),
            ("MTP/mtp-gemma-BF16.gguf", 800),
            ("MTP/kopf-Q8_0.gguf", 450),
            ("mtp-gemma.gguf", 440),
        ])),
        Ok(range_response(206, Some("bytes 0-9/99"), synthetic_gguf())),
    ]);
    let files = HfClient::new(http, None)
        .list_repo("owner/repo", None)
        .expect("Dateiliste");
    assert_eq!(files.quantizations.len(), 1, "MTP-Dateien sind kein Modell");
    let names: Vec<&str> = files
        .mtp_files
        .iter()
        .map(|file| file.file_name.as_str())
        .collect();
    assert_eq!(
        names,
        ["mtp-gemma.gguf", "kopf-Q8_0.gguf", "mtp-gemma-BF16.gguf"]
    );

    let quant = &files.quantizations[0];
    assert!(!quant.built_in_mtp);
    let chosen = |wanted: Option<&MtpChoice>| files.mtp_choice(quant, wanted);
    assert_eq!(chosen(None).file().unwrap().file_name, "mtp-gemma.gguf");
    assert_eq!(chosen(Some(&MtpChoice::Off)), MtpChoice::Off);
    // Eine unmögliche Wahl fällt auf die Empfehlung zurück.
    assert!(chosen(Some(&MtpChoice::BuiltIn)).file().is_some());
}

#[test]
fn built_in_mtp_follows_file_names_or_the_header() {
    let mut with_mtp = synthetic_gguf();
    with_mtp[16..24].copy_from_slice(&5u64.to_le_bytes());
    gguf_key_u32(&mut with_mtp, "llama.nextn_predict_layers", 1);
    let marks = |paths: &[(&str, u64)], header: Vec<u8>| {
        let (http, _) = fake_http(vec![
            Ok(tree_with(paths)),
            Ok(range_response(206, Some("bytes 0-9/99"), header)),
        ]);
        let files = HfClient::new(http, None)
            .list_repo("owner/repo", Some(1))
            .unwrap();
        let options = files.mtp_options(&files.quantizations[0]);
        let marks: Vec<bool> = files.quantizations.iter().map(|q| q.built_in_mtp).collect();
        (marks, options)
    };
    let (by_header, options) = marks(&[("a-Q4_0.gguf", 5), ("b-Q8_0.gguf", 9)], with_mtp.clone());
    assert_eq!(by_header, [true, true]);
    assert_eq!(options, [MtpChoice::BuiltIn, MtpChoice::Off]);
    let (by_name, _) = marks(&[("a-Q4_0-mtp.gguf", 5), ("b-Q4_0.gguf", 5)], with_mtp);
    assert_eq!(by_name, [true, false]);
    let (none, options) = marks(&[("a-Q4_0.gguf", 5)], synthetic_gguf());
    assert_eq!((none, options), (vec![false], vec![MtpChoice::Off]));
}

#[test]
fn mtp_file_is_verified_like_the_model_and_switched_on_in_models_ini() {
    let (model, draft) = (b"modell".as_slice(), b"vorhersage".as_slice());
    let ini_value = |directory: &TempDir, key: &str| {
        let content = fs::read_to_string(directory.path().join("models.ini")).unwrap();
        models_ini::get(&content, "models.ini", "synthetic-model", key).ok()
    };
    let run = |mtp: MtpChoice, bodies: Vec<&[u8]>| {
        let directory = TempDir::new().unwrap();
        write_registration_files(&directory);
        let plan = DownloadPlan {
            mtp,
            ..plan_with_files(
                &directory,
                vec![remote("synthetic-model.gguf", model)],
                None,
            )
        };
        let responses = bodies
            .into_iter()
            .map(|body| Ok(response(200, body.to_vec())));
        let (http, _) = fake_http(responses.collect());
        let cancel = AtomicBool::new(false);
        let result = HfClient::new(http, None).download_model(&plan, &cancel, &mut |_| {});
        (directory, plan, result)
    };
    let file = MtpChoice::File(remote("mtp-synthetic.gguf", draft));

    let (directory, plan, result) = run(file.clone(), vec![model, draft]);
    assert_eq!(result.expect("Download").verified_files.len(), 2);
    let path = mtp_entry_path(&plan).unwrap();
    assert_eq!(fs::read(&path).unwrap(), draft);
    assert_eq!(
        ini_value(&directory, "spec-type").as_deref(),
        Some("draft-mtp")
    );
    assert_eq!(
        ini_value(&directory, "model-draft"),
        Some(path.display().to_string())
    );

    let (directory, plan, result) = run(file, vec![model, b"verfaelsch"]);
    assert_eq!(result.unwrap_err().phase, Phase::Verifying);
    assert!(!mtp_entry_path(&plan).unwrap().exists());
    assert_eq!(ini_value(&directory, "model"), None, "nichts eingetragen");

    let (directory, _, result) = run(MtpChoice::BuiltIn, vec![model]);
    result.expect("Download");
    assert_eq!(
        ini_value(&directory, "spec-type").as_deref(),
        Some("draft-mtp")
    );
    assert_eq!(ini_value(&directory, "model-draft"), None);

    let (directory, _, result) = run(MtpChoice::Off, vec![model]);
    result.expect("Download");
    assert_eq!(ini_value(&directory, "spec-type"), None);
}

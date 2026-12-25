mod common;

use std::time::Duration;

use common::{StubResponse, StubServer};
use deepthought::app::{BackendError, ModelState, RouterBackend};
use deepthought::bench::{BenchBackend, GenerateRequest};
use deepthought::router::HttpRouter;
use deepthought::telemetry::TelemetryBackend;

const TEST_KEY: &str = "synthetic-secret-key";

fn router(base_url: &str, request_timeout: Duration) -> HttpRouter {
    HttpRouter::new(
        base_url,
        TEST_KEY.to_owned(),
        Duration::from_millis(500),
        request_timeout,
    )
    .expect("Test-Router sollte initialisierbar sein")
}

fn models_json(models: &str) -> String {
    format!(r#"{{"data":[{models}],"object":"list"}}"#)
}

#[test]
fn fetch_snapshot_parses_verified_b12977_fields_and_sends_bearer_auth() {
    let body = models_json(
        r#"{
            "id":"qwen-test",
            "aliases":["qwen-alias","q"],
            "tags":["chat"],
            "object":"model",
            "owned_by":"llamacpp",
            "created":123,
            "status":{"value":"loaded","args":["--model","x"]},
            "architecture":{"input_modalities":["text"],"output_modalities":["text"]},
            "source":"preset",
            "can_remove":false
        },
        {
            "id":"coder-test",
            "aliases":[],
            "status":{"value":"unloaded","args":[],"failed":true,"exit_code":7},
            "source":"preset"
        },
        {
            "id":"future-test",
            "aliases":[],
            "status":{"value":"future_state","args":[]},
            "source":"preset"
        }"#,
    );
    let stub = StubServer::start(vec![StubResponse::json(200, body)]);
    let client = router(&stub.base_url(), Duration::from_secs(1));

    let snapshot = client
        .fetch_snapshot()
        .expect("Statusabfrage sollte klappen");
    assert_eq!(snapshot.models.len(), 3);

    let qwen = snapshot.model("qwen-test").unwrap();
    assert_eq!(qwen.aliases, vec!["qwen-alias", "q"]);
    assert_eq!(qwen.state, ModelState::Loaded);
    assert!(!qwen.failed);
    assert_eq!(qwen.exit_code, None);

    let coder = snapshot.model("coder-test").unwrap();
    assert_eq!(coder.state, ModelState::Unloaded);
    assert!(coder.failed);
    assert_eq!(coder.exit_code, Some(7));

    let future = snapshot.model("future-test").unwrap();
    assert_eq!(future.state, ModelState::Unknown("future_state".to_owned()));
    assert!(snapshot.has_unknown_states());

    let requests = stub.requests();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].method, "GET");
    assert_eq!(requests[0].path, "/models");
    assert_eq!(
        requests[0].header("authorization"),
        Some("Bearer synthetic-secret-key")
    );
    assert!(requests[0].body.is_empty());
}

#[test]
fn load_and_unload_post_expected_paths_bodies_and_auth() {
    let stub = StubServer::start(vec![
        StubResponse::json(200, r#"{"success":true}"#),
        StubResponse::json(200, r#"{"success":true}"#),
    ]);
    let client = router(&stub.base_url(), Duration::from_secs(1));

    client
        .load_model("target-model")
        .expect("Laden sollte angenommen werden");
    client
        .unload_model("previous-model")
        .expect("Entladen sollte angenommen werden");

    let requests = stub.requests();
    assert_eq!(requests.len(), 2);

    assert_eq!(requests[0].method, "POST");
    assert_eq!(requests[0].path, "/models/load");
    assert_eq!(
        requests[0].json_body(),
        serde_json::json!({"model":"target-model"})
    );
    assert_eq!(
        requests[0].header("authorization"),
        Some("Bearer synthetic-secret-key")
    );
    assert!(
        requests[0]
            .header("content-type")
            .unwrap_or_default()
            .starts_with("application/json")
    );

    assert_eq!(requests[1].method, "POST");
    assert_eq!(requests[1].path, "/models/unload");
    assert_eq!(
        requests[1].json_body(),
        serde_json::json!({"model":"previous-model"})
    );
    assert_eq!(
        requests[1].header("authorization"),
        Some("Bearer synthetic-secret-key")
    );
}

#[test]
fn base_url_path_prefix_is_preserved() {
    let stub = StubServer::start(vec![StubResponse::json(200, models_json(""))]);
    let client = router(
        &format!("{}/llama/", stub.base_url()),
        Duration::from_secs(1),
    );

    let snapshot = client
        .fetch_snapshot()
        .expect("Bestand sollte gelesen werden");
    assert!(snapshot.models.is_empty());
    assert_eq!(stub.requests()[0].path, "/llama/models");
}

#[test]
fn reload_models_uses_the_reload_query_and_parses_like_a_snapshot() {
    let model = r#"{"id":"neu","aliases":[],"status":{"value":"unloaded","args":[]}}"#;
    let stub = StubServer::start(vec![
        StubResponse::json(200, models_json(model)),
        StubResponse::json(200, models_json(model)),
    ]);
    let client = router(&stub.base_url(), Duration::from_secs(1));

    let snapshot = client.reload_models().expect("Neueinlesen");
    assert_eq!(snapshot.models[0].id, "neu");
    client.fetch_snapshot().expect("Bestand");
    let requests = stub.requests();
    assert_eq!(requests[0].method, "GET");
    assert_eq!(requests[0].path, "/models?reload=1");
    assert_eq!(requests[1].path, "/models");
}

#[test]
fn http_error_uses_router_message_without_exposing_key() {
    let stub = StubServer::start(vec![StubResponse::json(
        500,
        r#"{"error":{"message":"Modelllimit erreicht","type":"server_error","code":500}}"#,
    )]);
    let client = router(&stub.base_url(), Duration::from_secs(1));

    let error = client.fetch_snapshot().unwrap_err();
    assert_eq!(
        error,
        BackendError::Http {
            status: 500,
            message: Some("Modelllimit erreicht".to_owned())
        }
    );
    let rendered = error.to_string();
    assert!(rendered.contains("HTTP 500"));
    assert!(rendered.contains("Modelllimit erreicht"));
    assert!(!rendered.contains(TEST_KEY));
}

#[test]
fn unauthorized_error_never_echoes_auth_response_body() {
    let stub = StubServer::start(vec![StubResponse::json(
        401,
        format!(
            r#"{{"error":{{"message":"Invalid API Key {TEST_KEY}","type":"authentication_error","code":401}}}}"#
        ),
    )]);
    let client = router(&stub.base_url(), Duration::from_secs(1));

    let error = client.fetch_snapshot().unwrap_err();
    assert_eq!(
        error,
        BackendError::Http {
            status: 401,
            message: Some("Authentifizierung fehlgeschlagen; API-Key prüfen.".to_owned())
        }
    );
    let rendered = error.to_string();
    assert!(!rendered.contains(TEST_KEY));
    assert!(!rendered.contains("Invalid API Key"));
}

#[test]
fn router_error_message_is_redacted_if_it_echoes_the_api_key() {
    let stub = StubServer::start(vec![StubResponse::json(
        500,
        format!(r#"{{"error":{{"message":"Fehler mit {TEST_KEY} im Text","code":500}}}}"#),
    )]);
    let client = router(&stub.base_url(), Duration::from_secs(1));

    let error = client.fetch_snapshot().unwrap_err();
    let rendered = error.to_string();
    assert!(rendered.contains("[redacted]"));
    assert!(!rendered.contains(TEST_KEY));
}

#[test]
fn non_json_error_body_reduces_to_status_code() {
    let stub = StubServer::start(vec![StubResponse {
        status: 404,
        content_type: "text/html".to_owned(),
        body: "<html>geheime-seite</html>".to_owned(),
        delay: Duration::ZERO,
        headers: std::collections::BTreeMap::new(),
    }]);
    let client = router(&stub.base_url(), Duration::from_secs(1));

    let error = client.fetch_snapshot().unwrap_err();
    assert_eq!(
        error,
        BackendError::Http {
            status: 404,
            message: None
        }
    );
    assert!(!error.to_string().contains("geheime-seite"));
}

#[test]
fn malformed_models_responses_are_protocol_errors() {
    let cases = [
        ("{", "ungültiges JSON"),
        ("{}", "ungültiges JSON"),
        (r#"{"data":[{"id":"a","status":{}}]}"#, "ungültiges JSON"),
        (
            r#"{"data":[{"id":"a","status":{"value":"unloaded"}},{"id":"a","status":{"value":"loaded"}}]}"#,
            "mehrfach",
        ),
        (
            r#"{"data":[{"id":" ","status":{"value":"unloaded"}}]}"#,
            "leere Modell-ID",
        ),
    ];

    for (body, expected) in cases {
        let stub = StubServer::start(vec![StubResponse::json(200, body)]);
        let client = router(&stub.base_url(), Duration::from_secs(1));
        let error = client.fetch_snapshot().unwrap_err();
        assert!(
            matches!(error, BackendError::Protocol(_)),
            "Fall {body:?}: {error:?}"
        );
        assert!(
            error.to_string().contains(expected),
            "Fall {body:?}: {}",
            error
        );
        assert!(!error.to_string().contains(TEST_KEY));
    }
}

#[test]
fn post_requires_success_true_and_valid_json() {
    let cases = [
        (r#"{"success":false}"#, "keinen Erfolg"),
        ("{}", "keinen Erfolg"),
        ("kein json", "ungültiges JSON"),
    ];

    for (body, expected) in cases {
        let stub = StubServer::start(vec![StubResponse::json(200, body)]);
        let client = router(&stub.base_url(), Duration::from_secs(1));
        let error = client.load_model("a").unwrap_err();
        assert!(matches!(error, BackendError::Protocol(_)));
        assert!(
            error.to_string().contains(expected),
            "Fall {body:?}: {error}"
        );
    }
}

#[test]
fn request_timeout_maps_to_timeout_error() {
    let stub = StubServer::start(vec![
        StubResponse::json(200, r#"{"success":true}"#).delayed(Duration::from_millis(200)),
    ]);
    let client = router(&stub.base_url(), Duration::from_millis(40));

    let error = client.unload_model("a").unwrap_err();
    assert!(matches!(error, BackendError::Timeout(_)), "{error:?}");
    assert!(!error.to_string().contains(TEST_KEY));
}

#[test]
fn connection_refused_maps_to_transport_error() {
    // Port 1 ist privilegiert und unbelegt. Ein frei gegebener Zufallsport
    // könnte sofort von einem parallel laufenden Stub-Server belegt werden.
    let client = router("http://127.0.0.1:1", Duration::from_secs(1));

    let error = client.fetch_snapshot().unwrap_err();
    assert!(matches!(error, BackendError::Transport(_)), "{error:?}");
    assert!(!error.to_string().contains(TEST_KEY));
}

#[test]
fn invalid_configuration_is_rejected_without_echoing_secrets() {
    let valid_timeout = Duration::from_secs(1);
    let invalid_urls = [
        "not a url",
        "ftp://127.0.0.1:8080",
        "http://user:synthetic-secret-key@127.0.0.1:8080",
        "http://127.0.0.1:8080/?x=1",
        "http://127.0.0.1:8080/#fragment",
    ];
    for url in invalid_urls {
        let error = HttpRouter::new(url, TEST_KEY.to_owned(), valid_timeout, valid_timeout)
            .err()
            .unwrap_or_else(|| panic!("URL {url:?} hätte abgelehnt werden müssen"));
        assert!(!error.to_string().contains("synthetic-secret-key"));
    }

    for key in [
        "".to_owned(),
        "mit leerzeichen".to_owned(),
        "mit\nnewline".to_owned(),
    ] {
        let error = HttpRouter::new("http://127.0.0.1:8080", key, valid_timeout, valid_timeout)
            .err()
            .expect("ungültiger Key hätte abgelehnt werden müssen");
        assert!(!error.to_string().contains("leerzeichen"));
        assert!(!error.to_string().contains("newline"));
    }

    assert!(
        HttpRouter::new(
            "http://127.0.0.1:8080",
            TEST_KEY.to_owned(),
            Duration::ZERO,
            valid_timeout
        )
        .is_err()
    );
    assert!(
        HttpRouter::new(
            "http://127.0.0.1:8080",
            TEST_KEY.to_owned(),
            valid_timeout,
            Duration::ZERO
        )
        .is_err()
    );
}

#[test]
fn telemetry_endpoints_encode_model_query_and_parse_metrics_slots() {
    let metrics_body = "\
# TYPE llamacpp:prompt_tokens_seconds gauge\n\
llamacpp:prompt_tokens_seconds 120.5\n\
llamacpp:predicted_tokens_seconds 44.25\n\
llamacpp:requests_processing 1\n\
llamacpp:requests_deferred 0\n\
llamacpp:n_busy_slots_per_decode 0.5\n\
llamacpp:prompt_tokens_total 1000\n\
llamacpp:prompt_tokens_cached_total 200\n\
llamacpp:tokens_predicted_total 500\n\
llamacpp:prompt_seconds_total 8\n\
llamacpp:tokens_predicted_seconds_total 10\n\
llamacpp:n_decode_total 42\n\
llamacpp:n_tokens_max 4096\n";
    let slots_body = r#"[
        {"id":0,"n_ctx":32768,"is_processing":true,"n_prompt_tokens":1200,
         "n_prompt_tokens_processed":1000,"n_prompt_tokens_cache":200,
         "next_token":[{"n_decoded":55}],
         "prompt":"darf nicht ausgewertet werden","generated":"ebenso wenig"}
    ]"#;
    let stub = StubServer::start(vec![
        StubResponse::text(200, metrics_body).header("Process-Start-Time-Unix", "1700000000123456"),
        StubResponse::json(200, slots_body),
    ]);
    let client = router(&stub.base_url(), Duration::from_secs(1));

    let metrics = client
        .fetch_router_metrics("qwen/test")
        .expect("Metriken sollten lesbar sein");
    assert_eq!(metrics.prompt_tokens_per_second, Some(120.5));
    assert_eq!(metrics.prompt_seconds_total, Some(8.0));
    assert_eq!(metrics.predicted_seconds_total, Some(10.0));
    assert_eq!(metrics.cumulative_prompt_tokens_per_second(), Some(125.0));
    assert_eq!(metrics.cumulative_predicted_tokens_per_second(), Some(50.0));
    assert_eq!(metrics.requests_processing, Some(1));
    assert_eq!(metrics.max_sequence_tokens, Some(4096));
    // Der Header heißt `Process-Start-Time-Unix`, enthält aber monotone
    // Mikrosekunden (`ggml_time_us()`); DeepThought gibt den Rohwert durch.
    assert_eq!(
        metrics.process_start_monotonic_us,
        Some(1_700_000_000_123_456)
    );

    let slots = client.fetch_slots("qwen/test").expect("Slots lesbar");
    assert_eq!(slots.len(), 1);
    assert_eq!(slots[0].id, 0);
    assert!(slots[0].is_processing);
    assert_eq!(slots[0].n_decoded, Some(55));

    let requests = stub.requests();
    assert_eq!(requests.len(), 2);
    assert_eq!(requests[0].method, "GET");
    assert_eq!(
        requests[0].path,
        "/metrics?model=qwen%2Ftest&autoload=false"
    );
    assert_eq!(
        requests[0].header("authorization"),
        Some("Bearer synthetic-secret-key")
    );
    assert_eq!(requests[1].method, "GET");
    assert_eq!(requests[1].path, "/slots?model=qwen%2Ftest&autoload=false");
    assert_eq!(
        requests[1].header("authorization"),
        Some("Bearer synthetic-secret-key")
    );
}

#[test]
fn telemetry_endpoint_errors_are_mapped_and_redact_key() {
    let stub = StubServer::start(vec![StubResponse::json(
        501,
        r#"{"error":{"message":"nicht unterstützt synthetic-secret-key","code":501}}"#,
    )]);
    let client = router(&stub.base_url(), Duration::from_secs(1));

    let error = client
        .fetch_router_metrics("alpha")
        .expect_err("501 muss ein Fehler sein");
    let rendered = error.to_string();
    assert!(rendered.contains("HTTP 501"));
    assert!(rendered.contains("[redacted]"));
    assert!(!rendered.contains(TEST_KEY));
    assert_eq!(
        stub.requests()[0].path,
        "/metrics?model=alpha&autoload=false"
    );
}

#[test]
fn benchmark_request_streams_without_autoload_and_prompt_cache() {
    let stream = concat!(
        "data: {\"choices\":[{\"finish_reason\":null,\"delta\":{\"content\":\"Hallo\"}}]}\n\n",
        "data: {\"choices\":[{\"finish_reason\":\"length\",\"delta\":{}}],\"system_fingerprint\":\"b1\",",
        "\"timings\":{\"prompt_n\":5,\"prompt_per_second\":50.0,\"predicted_n\":8,\"predicted_per_second\":25.5}}\n\n",
        "data: [DONE]\n\n"
    );
    let stub = StubServer::start(vec![
        StubResponse::text(200, stream),
        StubResponse::json(
            400,
            format!(r#"{{"error":{{"message":"zu lang {TEST_KEY}"}}}}"#),
        ),
        StubResponse::text(200, stream).delayed(Duration::from_secs(2)),
    ]);
    // Die Antwort darf länger dauern als die übrigen Anfragen.
    let client = router(&stub.base_url(), Duration::from_millis(500));
    let request = GenerateRequest {
        model: "m",
        prompt: "Hi",
        max_tokens: 8,
        seed: 43,
    };
    let sample = client.generate(&request, &mut |_| true).unwrap().unwrap();
    assert_eq!(sample.predicted_per_second, Some(25.5));
    let sent = &stub.requests()[0];
    assert_eq!(sent.method, "POST");
    assert_eq!(sent.path, "/v1/chat/completions?autoload=false");
    let body = sent.json_body();
    assert_eq!(body["cache_prompt"], false);
    assert_eq!(body["max_tokens"], 8);
    assert_eq!(body["seed"], 43);
    assert_eq!(body["messages"][0]["content"], "Hi");

    let error = client.generate(&request, &mut |_| true).unwrap_err();
    assert!(error.to_string().contains("zu lang"));
    assert!(!error.to_string().contains(TEST_KEY));

    // Ein Abbruch wartet nicht auf den Server.
    let started = std::time::Instant::now();
    let cancelled = client.generate(&request, &mut |_| false).unwrap();
    assert_eq!(cancelled, None);
    assert!(started.elapsed() < Duration::from_secs(1));
}

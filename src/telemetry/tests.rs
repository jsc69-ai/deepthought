use super::*;
use crate::app::{ModelEntry, Snapshot};
use std::cell::RefCell;

fn entry(id: &str, state: ModelState) -> ModelEntry {
    ModelEntry {
        id: id.to_owned(),
        aliases: Vec::new(),
        state,
        failed: false,
        exit_code: None,
    }
}

fn metrics_text() -> &'static str {
    "# HELP llamacpp:prompt_tokens_seconds Average prompt throughput\n\
     # TYPE llamacpp:prompt_tokens_seconds gauge\n\
     llamacpp:prompt_tokens_seconds 123.5\n\
     llamacpp:predicted_tokens_seconds 45.25\n\
     llamacpp:requests_processing 1\n\
     llamacpp:requests_deferred 2\n\
     llamacpp:n_busy_slots_per_decode 0.75\n\
     llamacpp:prompt_tokens_total 1000\n\
     llamacpp:prompt_tokens_cached_total 200\n\
     llamacpp:tokens_predicted_total 500\n\
     llamacpp:prompt_seconds_total 8.0\n\
     llamacpp:tokens_predicted_seconds_total 10.0\n\
     llamacpp:n_decode_total 42\n\
     llamacpp:n_tokens_max 4096\n\
     llamacpp:spec_decode_num_accepted_tokens_per_pos_total{position=\"0\"} 10\n"
}

#[test]
fn prometheus_parser_reads_verified_metric_names_and_ignores_labeled_series() {
    let metrics = parse_prometheus_metrics(metrics_text(), Some(1_700_000_000_123_456))
        .expect("Metriken sollten lesbar sein");
    assert_eq!(metrics.prompt_tokens_per_second, Some(123.5));
    assert_eq!(metrics.predicted_tokens_per_second, Some(45.25));
    assert_eq!(metrics.requests_processing, Some(1));
    assert_eq!(metrics.requests_deferred, Some(2));
    assert_eq!(metrics.busy_slots_per_decode, Some(0.75));
    assert_eq!(metrics.prompt_tokens_total, Some(1000));
    assert_eq!(metrics.prompt_tokens_cached_total, Some(200));
    assert_eq!(metrics.predicted_tokens_total, Some(500));
    assert_eq!(metrics.prompt_seconds_total, Some(8.0));
    assert_eq!(metrics.predicted_seconds_total, Some(10.0));
    assert_eq!(metrics.cumulative_prompt_tokens_per_second(), Some(125.0));
    assert_eq!(metrics.cumulative_predicted_tokens_per_second(), Some(50.0));
    assert_eq!(metrics.decode_total, Some(42));
    assert_eq!(metrics.max_sequence_tokens, Some(4096));
    assert_eq!(
        metrics.process_start_monotonic_us,
        Some(1_700_000_000_123_456)
    );
}

#[test]
fn cumulative_throughput_falls_back_to_gauges_without_seconds_and_hides_zero_window() {
    let fallback = RouterMetrics {
        prompt_tokens_per_second: Some(123.5),
        predicted_tokens_per_second: Some(45.25),
        ..RouterMetrics::default()
    };
    assert_eq!(fallback.cumulative_prompt_tokens_per_second(), Some(123.5));
    assert_eq!(
        fallback.cumulative_predicted_tokens_per_second(),
        Some(45.25)
    );

    let zero_window = RouterMetrics {
        prompt_tokens_per_second: Some(123.5),
        predicted_tokens_per_second: Some(45.25),
        prompt_tokens_total: Some(0),
        predicted_tokens_total: Some(0),
        prompt_seconds_total: Some(0.0),
        predicted_seconds_total: Some(0.0),
        ..RouterMetrics::default()
    };
    assert_eq!(zero_window.cumulative_prompt_tokens_per_second(), None);
    assert_eq!(zero_window.cumulative_predicted_tokens_per_second(), None);
}

#[test]
fn prometheus_parser_rejects_empty_or_unknown_body() {
    assert!(parse_prometheus_metrics("", None).is_err());
    assert!(parse_prometheus_metrics("# nur Kommentar\nother_metric 1\n", None).is_err());
}

#[test]
fn slots_parser_keeps_only_numeric_fields_and_ignores_prompt_text() {
    let body = r#"[
        {
            "id": 0,
            "n_ctx": 32768,
            "is_processing": true,
            "n_prompt_tokens": 1200,
            "n_prompt_tokens_processed": 1000,
            "n_prompt_tokens_cache": 200,
            "next_token": [{"n_decoded": 55, "has_next_token": true}],
            "prompt": "geheimer Prompt",
            "generated": "geheime Antwort"
        },
        {
            "id": 1,
            "n_ctx": 32768,
            "is_processing": false
        }
    ]"#;
    let slots = parse_slots_json(body).expect("Slots sollten lesbar sein");
    assert_eq!(slots.len(), 2);
    assert_eq!(
        slots[0],
        SlotTelemetry {
            id: 0,
            n_ctx: Some(32768),
            is_processing: true,
            n_prompt_tokens: Some(1200),
            n_prompt_tokens_processed: Some(1000),
            n_prompt_tokens_cache: Some(200),
            n_decoded: Some(55),
        }
    );
    assert_eq!(slots[1].id, 1);
    assert!(!slots[1].is_processing);
    assert_eq!(slots[1].n_decoded, None);
}

#[test]
fn slots_parser_rejects_invalid_json() {
    assert!(parse_slots_json("{}").is_err());
    assert!(parse_slots_json("nicht json").is_err());
}

#[test]
fn meminfo_and_loadavg_parsers_handle_standard_proc_fixtures() {
    // Gebraucht ist Gesamt minus freier Speicher; MemAvailable wird
    // bewusst ignoriert.
    let meminfo = "MemTotal:       32768000 kB\n\
                   MemFree:        1000000 kB\n\
                   MemAvailable:   16384000 kB\n\
                   SwapTotal:       8388608 kB\n\
                   SwapFree:        4194304 kB\n";
    let (memory, swap) = parse_meminfo(meminfo).expect("meminfo");
    assert_eq!(memory.total_bytes, 32768000 * 1024);
    assert_eq!(memory.used_bytes, (32768000 - 1000000) * 1024);
    let swap = swap.expect("Swap");
    assert_eq!(swap.total_bytes, 8388608 * 1024);
    assert_eq!(swap.used_bytes, 4194304 * 1024);

    // Ohne MemAvailable zählen Puffer/Cache mit: used = total - free.
    let without_available = "MemTotal: 1000 kB\nMemFree: 100 kB\nBuffers: 50 kB\nCached: 150 kB\n";
    let (memory, swap) = parse_meminfo(without_available).expect("ohne MemAvailable");
    assert_eq!(memory.used_bytes, 900 * 1024);
    assert!(swap.is_none());

    let load = parse_loadavg("0.10 0.20 0.30 1/123 456\n").expect("loadavg");
    assert_eq!(
        load,
        LoadTelemetry {
            one: 0.10,
            five: 0.20,
            fifteen: 0.30,
        }
    );
}

#[test]
fn cpu_parser_reads_aggregate_and_every_thread() {
    let stat = "cpu0 1 2 3 4\ncpu1 5 0 0 5\ncpu  100 0 50 800 50 0 0 0 0 0\n";
    assert_eq!(
        parse_cpu_stat(stat),
        Some(CpuStat {
            aggregate: CpuTimes {
                total: 1000,
                idle: 850,
            },
            threads: vec![
                CpuTimes { total: 10, idle: 4 },
                CpuTimes { total: 10, idle: 5 },
            ],
        })
    );
}

#[test]
fn cpu_usage_delta_computes_percent_and_zero_window() {
    let first = CpuTimes {
        total: 100,
        idle: 40,
    };
    let second = CpuTimes {
        total: 200,
        idle: 80,
    };
    assert_eq!(cpu_usage_percent(first, second), 60.0);
    assert_eq!(cpu_usage_percent(second, second), 0.0);
}

#[test]
fn gpu_parser_handles_numeric_and_unavailable_fields() {
    let gpu =
        parse_gpu_line("NVIDIA GeForce GTX 1080 Ti, 12, 10465, 11264, 37, 20.39, 260.00, 139")
            .expect("GPU-Zeile");
    assert_eq!(gpu.name, "NVIDIA GeForce GTX 1080 Ti");
    assert_eq!(gpu.utilization_percent, Some(12.0));
    assert_eq!(gpu.memory_used_bytes, Some(10465 * 1024 * 1024));
    assert_eq!(gpu.temperature_c, Some(37.0));
    assert_eq!(gpu.graphics_clock_mhz, Some(139.0));

    let partial = parse_gpu_line("GPU, [N/A], 1, 2, [Not Supported], [N/A], 100, 50")
        .expect("GPU-Zeile mit N/A");
    assert_eq!(partial.utilization_percent, None);
    assert_eq!(partial.temperature_c, None);
    assert_eq!(partial.power_draw_w, None);
    assert_eq!(partial.power_limit_w, Some(100.0));
}

#[test]
fn cpu_name_is_read_from_model_name_or_platform_fallback() {
    let x86 = "processor\t: 0\nmodel name\t: Test-CPU 16-Core\nHardware\t: Board\n";
    assert_eq!(parse_cpu_name(x86).as_deref(), Some("Test-CPU 16-Core"));
    let arm = "processor\t: 0\nProcessor\t: ARMv8 Processor\nHardware\t: Testboard\n";
    assert_eq!(parse_cpu_name(arm).as_deref(), Some("ARMv8 Processor"));
    assert_eq!(parse_cpu_name("processor\t: 0\n"), None);
}

#[test]
fn unit_is_read_from_the_cgroup_of_the_process() {
    assert_eq!(
        unit_from_cgroup("0::/system.slice/llama-router.service\n"),
        Some(("llama-router.service".to_owned(), false))
    );
    assert_eq!(
        unit_from_cgroup("0::/user.slice/user-1000.slice/user@1000.service/app.slice/l.service\n"),
        Some(("l.service".to_owned(), true))
    );
    // Aus einem Terminal gestartet.
    assert_eq!(
        unit_from_cgroup("0::/user.slice/user-1000.slice/session-3.scope\n"),
        None
    );
}

#[test]
fn log_file_is_read_from_the_unit_definition() {
    let unit = "# /etc/systemd/system/l.service\n[Service]\nType=simple\n";
    let file = |lines: &str| log_file(&format!("{unit}{lines}"));
    let path = |name: &str| Ok(Some(name.to_owned()));

    assert_eq!(file(""), Ok(None));
    assert_eq!(file("StandardOutput=journal\n"), Ok(None));
    assert_eq!(
        file("StandardOutput=append:/l/a.log\nStandardError=append:/l/a.log\n"),
        path("/l/a.log")
    );
    assert_eq!(
        file("StandardOutput = file:/l/a.log\nStandardError=inherit\n"),
        path("/l/a.log")
    );
    // Drop-in ersetzt die Angabe der Dienstdatei.
    assert_eq!(
        file(
            "StandardOutput=append:/l/a.log\n#StandardOutput=append:/l/x.log\nStandardOutput=truncate:/l/b.log\n"
        ),
        path("/l/b.log")
    );
    assert!(file("StandardOutput=append:/l/a.log\nStandardError=journal\n").is_err());
    assert!(file("StandardError=append:/l/a.log\n").is_err());
}

#[test]
fn only_the_end_of_a_log_file_is_read() {
    let directory = tempfile::tempdir().expect("Temporärverzeichnis");
    let path = directory.path().join("server.log");
    std::fs::write(&path, "alt\nneu\n").expect("Protokoll");
    assert_eq!(read_log_end(&path, 4).expect("Ende"), "neu\n");
    assert_eq!(read_log_end(&path, 100).expect("ganz"), "alt\nneu\n");
    assert!(read_log_end(directory.path(), 4).is_err());
    assert!(read_log_end(&directory.path().join("fehlt"), 4).is_err());
}

#[test]
fn log_gives_the_reason_of_the_last_start_only() {
    let log = "\
0.01.000.000 I srv          load: spawning server instance with name=alpha on port 40001
[40001] 0.00.100.000 E srv    load_model: alter Fehler
0.02.000.000 I srv           run: instance name=alpha exited with status 1
0.03.000.000 I srv          load: spawning server instance with name=alpha on port 40002
0.03.000.001 I srv          load:   --api-key-error geheim
[40002] 0.00.100.000 I srv    load_model: loading model
[40002] \x1b[34m0.00.200.000\x1b[0m \x1b[31mE llama_model_load: error loading model: unable to allocate CUDA0 buffer
[40002] 0.00.200.001 E llama_model_load: error loading model: unable to allocate CUDA0 buffer
[40002] 0.00.210.000 E srv  operator(): got exception: geheimer Prompt
[40002] terminate called after throwing an instance of 'std::runtime_error'
[40002] eine Zeile ohne Belang
0.04.000.000 I srv           run: instance name=alpha exited with status 134
0.05.000.000 I srv          load: spawning server instance with name=beta on port  4003
[ 4003] 0.00.300.000 I load_tensors: offloaded 20/33 layers to GPU
";
    let attempts = start_attempts(log);
    assert_eq!(attempts.len(), 2);
    assert_eq!(attempts[0].exit_status, Some(134));
    assert_eq!(
        attempts[0].lines,
        [
            "E llama_model_load: error loading model: unable to allocate CUDA0 buffer",
            "terminate called after throwing an instance of 'std::runtime_error'",
        ]
    );
    assert_eq!(attempts[1].exit_status, None);
    assert_eq!(
        attempts[1].lines,
        ["I load_tensors: offloaded 20/33 layers to GPU"]
    );
}

#[test]
fn report_leaves_out_starts_of_removed_models() {
    let log = "\
spawning server instance with name=alt on port 40001
[40001] 0.00.100.000 E Fehler alt
instance name=alt exited with status 1
spawning server instance with name=neu on port 40002
[40002] 0.00.100.000 E Fehler neu
instance name=neu exited with status 1
";
    assert_eq!(
        starts_json(log, |id| id == "neu"),
        serde_json::json!([{"id": "neu", "exit_status": 1, "log": ["E Fehler neu"]}])
    );
}

#[test]
fn long_logs_keep_the_first_and_last_messages() {
    let mut log = "spawning server instance with name=alpha on port 40001\n".to_owned();
    for index in 0..40 {
        log.push_str(&format!("[40001] 0.00.100.000 W Warnung {index}\n"));
    }
    let lines = &start_attempts(&log)[0].lines;
    assert_eq!(lines.len(), 16);
    assert_eq!(lines[0], "W Warnung 0");
    assert_eq!(lines[7], "… 25 weitere Meldungen");
    assert_eq!(lines[15], "W Warnung 39");
}

#[derive(Default)]
struct FakeHost {
    value: HostTelemetry,
}

impl HostProbe for FakeHost {
    fn sample(&mut self) -> HostTelemetry {
        self.value.clone()
    }
}

struct FakeBackend {
    snapshot: Snapshot,
    metrics: Result<RouterMetrics, BackendError>,
    slots: Result<Vec<SlotTelemetry>, BackendError>,
    calls: RefCell<Vec<String>>,
}

impl FakeBackend {
    fn new(snapshot: Snapshot) -> Self {
        Self {
            snapshot,
            metrics: Ok(RouterMetrics::default()),
            slots: Ok(Vec::new()),
            calls: RefCell::new(Vec::new()),
        }
    }
}

impl RouterBackend for FakeBackend {
    fn fetch_snapshot(&self) -> Result<Snapshot, BackendError> {
        self.calls.borrow_mut().push("models".to_owned());
        Ok(self.snapshot.clone())
    }

    fn reload_models(&self) -> Result<Snapshot, BackendError> {
        panic!("Telemetrie darf nicht neu einlesen")
    }

    fn load_model(&self, _model_id: &str) -> Result<(), BackendError> {
        panic!("Telemetrie darf nicht laden")
    }

    fn unload_model(&self, _model_id: &str) -> Result<(), BackendError> {
        panic!("Telemetrie darf nicht entladen")
    }
}

impl TelemetryBackend for FakeBackend {
    fn fetch_router_metrics(&self, model_id: &str) -> Result<RouterMetrics, BackendError> {
        self.calls.borrow_mut().push(format!("metrics:{model_id}"));
        self.metrics.clone()
    }

    fn fetch_slots(&self, model_id: &str) -> Result<Vec<SlotTelemetry>, BackendError> {
        self.calls.borrow_mut().push(format!("slots:{model_id}"));
        self.slots.clone()
    }
}

#[test]
fn collector_skips_router_metrics_when_no_or_multiple_models_are_active() {
    let backend = FakeBackend::new(Snapshot::new(vec![entry("alpha", ModelState::Unloaded)]));
    let mut host = FakeHost::default();
    let mut collector = TelemetryCollector::new(&backend, &mut host);
    let snapshot = collector.collect_at(100).expect("Momentaufnahme");
    assert_eq!(snapshot.model, ModelTelemetry::NoModel);
    assert_eq!(backend.calls.borrow().as_slice(), ["models"]);

    let backend = FakeBackend::new(Snapshot::new(vec![
        entry("alpha", ModelState::Loaded),
        entry("beta", ModelState::Sleeping),
    ]));
    let mut host = FakeHost::default();
    let mut collector = TelemetryCollector::new(&backend, &mut host);
    let snapshot = collector.collect_at(100).expect("Momentaufnahme");
    assert_eq!(
        snapshot.model,
        ModelTelemetry::MultipleModels(vec!["alpha".to_owned(), "beta".to_owned()])
    );
    assert_eq!(backend.calls.borrow().as_slice(), ["models"]);
}

#[test]
fn collector_queries_single_active_model_and_computes_runtime() {
    let mut backend = FakeBackend::new(Snapshot::new(vec![
        entry("alpha", ModelState::Loaded),
        entry("beta", ModelState::Unloaded),
    ]));
    backend.metrics = Ok(RouterMetrics {
        process_start_monotonic_us: Some(40_000_000),
        ..RouterMetrics::default()
    });
    backend.slots = Err(BackendError::Http {
        status: 501,
        message: Some("Slots nicht aktiviert".to_owned()),
    });
    let mut host = FakeHost {
        value: HostTelemetry {
            cpu_percent: Some(1.0),
            uptime_seconds: Some(100.0),
            ..HostTelemetry::default()
        },
    };
    let mut collector = TelemetryCollector::new(&backend, &mut host);
    let snapshot = collector.collect_at(100).expect("Momentaufnahme");
    match snapshot.model {
        ModelTelemetry::Model {
            id,
            runtime_seconds,
            metrics,
            slots,
            ..
        } => {
            assert_eq!(id, "alpha");
            assert_eq!(runtime_seconds, Some(60));
            assert!(metrics.is_ok());
            assert!(slots.unwrap_err().contains("HTTP 501"));
        }
        other => panic!("unerwartetes Modell: {other:?}"),
    }
    assert_eq!(
        backend.calls.borrow().as_slice(),
        ["models", "metrics:alpha", "slots:alpha"]
    );
}

#[test]
fn runtime_from_monotonic_header_uses_host_uptime_and_rejects_implausible_values() {
    // Normalfall: 40 s nach dem Booten gestartet, Uptime 100 s.
    assert_eq!(
        runtime_seconds_from_monotonic(Some(40_000_000), Some(100.0)),
        Some(60)
    );
    // Wert 0 bedeutet „unbekannt“.
    assert_eq!(runtime_seconds_from_monotonic(Some(0), Some(100.0)), None);
    // Fehlender Header oder fehlende Uptime.
    assert_eq!(runtime_seconds_from_monotonic(None, Some(100.0)), None);
    assert_eq!(runtime_seconds_from_monotonic(Some(1), None), None);
    // Start vor dem Booten (Header größer als Uptime) ist unplausibel.
    assert_eq!(
        runtime_seconds_from_monotonic(Some(200_000_000), Some(100.0)),
        None
    );
    // Ein Unix-Mikrosekunden-Zeitstempel wäre riesig und wird verworfen.
    assert_eq!(
        runtime_seconds_from_monotonic(Some(1_700_000_000_123_456), Some(100.0)),
        None
    );
    // Unendliche oder negative Uptime.
    assert_eq!(
        runtime_seconds_from_monotonic(Some(1), Some(f64::NAN)),
        None
    );
    assert_eq!(runtime_seconds_from_monotonic(Some(1), Some(-5.0)), None);
}

#[test]
fn parse_uptime_seconds_reads_first_value_of_proc_uptime() {
    assert_eq!(parse_uptime_seconds("12345.67 8901.23\n"), Some(12345.67));
    assert_eq!(parse_uptime_seconds("0.00 0.00\n"), Some(0.0));
    assert_eq!(parse_uptime_seconds(""), None);
    assert_eq!(parse_uptime_seconds("kaputt rest"), None);
    assert_eq!(parse_uptime_seconds("-1.0 2.0"), None);
}

#[test]
fn available_memory_is_read_separately_from_the_telemetry_value() {
    let meminfo = "MemTotal: 100 kB\nMemFree: 10 kB\nMemAvailable:   80 kB\n";
    assert_eq!(parse_available_memory(meminfo), Some(80 * 1024));
    assert_eq!(parse_available_memory("MemTotal: 100 kB\n"), None);
}

#[test]
fn collector_reads_slots_only_while_requests_are_running() {
    for (state, processing, expected) in [
        (ModelState::Loaded, Some(0), false),
        (ModelState::Loaded, None, false),
        (ModelState::Loaded, Some(1), true),
        // Der alte Zwischenstand eines schlafenden Modells zählt nicht.
        (ModelState::Sleeping, Some(1), false),
    ] {
        let mut backend = FakeBackend::new(Snapshot::new(vec![entry("alpha", state.clone())]));
        backend.metrics = Ok(RouterMetrics {
            requests_processing: processing,
            ..RouterMetrics::default()
        });
        let mut host = FakeHost::default();
        TelemetryCollector::new(&backend, &mut host)
            .slots_only_while_busy()
            .collect_at(100)
            .expect("Momentaufnahme");
        let asked = backend.calls.borrow().contains(&"slots:alpha".to_owned());
        assert_eq!(asked, expected, "{state:?} {processing:?}");
    }
}

#[test]
fn host_only_snapshot_never_asks_the_router() {
    struct Untouchable;
    impl RouterBackend for Untouchable {
        fn fetch_snapshot(&self) -> Result<Snapshot, BackendError> {
            panic!("Router gefragt")
        }
        fn reload_models(&self) -> Result<Snapshot, BackendError> {
            panic!("Router gefragt")
        }
        fn load_model(&self, _: &str) -> Result<(), BackendError> {
            panic!("Router gefragt")
        }
        fn unload_model(&self, _: &str) -> Result<(), BackendError> {
            panic!("Router gefragt")
        }
    }
    impl TelemetryBackend for Untouchable {
        fn fetch_router_metrics(&self, _: &str) -> Result<RouterMetrics, BackendError> {
            panic!("Router gefragt")
        }
        fn fetch_slots(&self, _: &str) -> Result<Vec<SlotTelemetry>, BackendError> {
            panic!("Router gefragt")
        }
    }
    let mut host = FakeHost::default();
    let snapshot = TelemetryCollector::new(&Untouchable, &mut host).collect_host();
    assert_eq!(snapshot.model, ModelTelemetry::Paused);
}

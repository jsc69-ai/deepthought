use super::*;
use crate::telemetry::{
    HostTelemetry, MemoryTelemetry, ModelTelemetry, RouterMetrics, SlotTelemetry,
};
use crate::tui::tests::*;
use std::sync::mpsc;

pub(in crate::tui) fn telemetry_sample() -> TelemetrySnapshot {
    TelemetrySnapshot {
        observed_at_unix: 100,
        model: ModelTelemetry::Model {
            id: "alpha".to_owned(),
            state: ModelState::Loaded,
            runtime_seconds: Some(65),
            metrics: Ok(Box::new(RouterMetrics {
                prompt_tokens_per_second: Some(123.5),
                predicted_tokens_per_second: Some(45.25),
                prompt_tokens_total: Some(1000),
                predicted_tokens_total: Some(500),
                prompt_seconds_total: Some(8.0),
                predicted_seconds_total: Some(10.0),
                requests_processing: Some(1),
                requests_deferred: Some(0),
                ..RouterMetrics::default()
            })),
            slots: Ok(vec![SlotTelemetry {
                id: 0,
                n_ctx: Some(32768),
                is_processing: true,
                n_prompt_tokens: Some(1200),
                n_prompt_tokens_processed: Some(1000),
                n_prompt_tokens_cache: Some(200),
                n_decoded: Some(55),
            }]),
        },
        host: HostTelemetry {
            cpu_name: Some("Test-CPU".to_owned()),
            cpu_percent: Some(12.5),
            cpu_threads: (0..44)
                .map(|index| Some((index as f64 * 7.0) % 100.0))
                .collect(),
            memory: Some(MemoryTelemetry {
                used_bytes: 8 * 1024 * 1024 * 1024,
                total_bytes: 16 * 1024 * 1024 * 1024,
            }),
            gpu: Some(crate::telemetry::GpuTelemetry {
                name: "Test-GPU".to_owned(),
                utilization_percent: Some(25.0),
                memory_used_bytes: Some(4 * 1024 * 1024 * 1024),
                memory_total_bytes: Some(8 * 1024 * 1024 * 1024),
                temperature_c: Some(45.0),
                power_draw_w: Some(50.0),
                power_limit_w: Some(250.0),
                graphics_clock_mhz: Some(1500.0),
            }),
            ..HostTelemetry::default()
        },
    }
}

struct FakeHostProbe {
    value: HostTelemetry,
}

impl HostProbe for FakeHostProbe {
    fn sample(&mut self) -> HostTelemetry {
        self.value.clone()
    }
}

#[test]
fn telemetry_dashboard_renders_at_minimum_size() {
    let mut state = state_with(snapshot_ab());
    state.open_telemetry();
    let seq = state
        .begin_telemetry_refresh()
        .expect("Telemetrie startbar");
    state.handle_worker_event(WorkerEvent::Telemetry {
        seq,
        result: Ok(Box::new(telemetry_sample())),
    });

    let text = render(&mut state, 60, 34);
    assert!(text.contains("Modell / Router"));
    assert!(text.contains("alpha [loaded]"));
    assert!(text.contains("Test-CPU"));
    assert!(!text.contains("Host"));
    assert!(text.contains("CPU"));
    assert!(text.contains("CPU-Threads · 44"));
    assert!(text.contains("T00"));
    assert!(text.contains("T43"));
    let thread_line = text
        .lines()
        .find(|line| line.contains("T43"))
        .expect("Thread-Zeile");
    assert!(thread_line.contains('%'), "Thread-Zeile zeigt Prozentwert");
    assert!(text.contains("GPU"));
    assert!(text.contains("Slots"));
    assert!(text.contains("1-s-Aktualisierung"));
    assert!(text.contains("1-4"));
    assert!(text.contains("q"));
}

#[test]
fn telemetry_wide_layout_uses_equal_columns_and_requested_order() {
    let mut state = state_with(snapshot_ab());
    state.open_telemetry();
    let seq = state
        .begin_telemetry_refresh()
        .expect("Telemetrie startbar");
    state.handle_worker_event(WorkerEvent::Telemetry {
        seq,
        result: Ok(Box::new(telemetry_sample())),
    });

    let text = render(&mut state, 120, 40);
    let lines: Vec<&str> = text.lines().collect();
    let position = |needle: &str| {
        let row = lines
            .iter()
            .position(|line| line.contains(needle))
            .unwrap_or_else(|| panic!("{needle} fehlt"));
        let byte = lines[row].find(needle).expect("Spalte");
        (lines[row][..byte].chars().count(), row)
    };
    let router = position("Modell / Router");
    let gpu = position("GPU");
    let slots = position("Slots");
    let cpu = position("CPU ");
    let cpu_name = position("Test-CPU");
    let threads = position("CPU-Threads");

    assert!(router.0 < 10);
    assert_eq!(
        cpu.0 - router.0,
        60,
        "rechte Spalte beginnt bei der halben Breite"
    );
    assert_eq!(router.1, cpu.1, "obere Panels beginnen in derselben Zeile");
    assert_eq!(cpu_name.1, cpu.1 + 1, "CPU-Name ist die erste Zeile");
    assert!(cpu_name.0 >= 60, "CPU-Name steht im rechten Panel");
    assert!(gpu.1 > router.1, "GPU steht unter Modell/Router");
    assert!(
        slots.0 < 10 && slots.1 > gpu.1,
        "Slots stehen links unter GPU"
    );
    assert!(threads.1 > cpu.1, "CPU-Threads stehen unter CPU");
    assert!(text.contains("Prompt tok/s"), "Prompt-Sparkline benannt");
    assert!(
        text.contains("Generierung tok/s"),
        "Generierungs-Sparkline benannt"
    );
}

#[test]
fn gpu_metrics_fit_one_line_with_full_labels_when_space_allows() {
    let mut state = state_with(snapshot_ab());
    state.open_telemetry();
    let seq = state
        .begin_telemetry_refresh()
        .expect("Telemetrie startbar");
    state.handle_worker_event(WorkerEvent::Telemetry {
        seq,
        result: Ok(Box::new(telemetry_sample())),
    });

    let wide = render(&mut state, 140, 40);
    let wide_line = wide
        .lines()
        .find(|line| line.contains("Temperatur"))
        .expect("ausgeschriebene Temperatur");
    assert!(wide_line.contains("Temperatur"));
    assert!(wide_line.contains("Leistung"));
    assert!(wide_line.contains("Takt"));
    assert!(wide_line.contains("45.0 °C"));
    assert!(wide_line.contains("50.0 / 250.0 W"));
    assert!(wide_line.contains("1500 MHz"));

    let narrow = render(&mut state, 100, 40);
    assert!(!narrow.contains("Temperatur"));
    let narrow_line = narrow
        .lines()
        .find(|line| line.contains("Temp."))
        .expect("abgekürzte Temperatur");
    assert!(narrow_line.contains("Leist."));
    assert!(narrow_line.contains("Takt"));
    assert!(narrow_line.contains("45.0 °C"));
}

#[test]
fn slot_line_fits_half_width_column_without_separator_dot() {
    let mut state = state_with(snapshot_ab());
    state.open_telemetry();
    let seq = state
        .begin_telemetry_refresh()
        .expect("Telemetrie startbar");
    state.handle_worker_event(WorkerEvent::Telemetry {
        seq,
        result: Ok(Box::new(telemetry_sample())),
    });

    let text = render(&mut state, 100, 40);
    let line = text
        .lines()
        .find(|line| line.contains("Slot 0"))
        .expect("Slot-Zeile");
    let left: String = line.chars().take(50).collect();
    assert!(left.contains("Slot 0"));
    assert!(left.contains("1200/32768"));
    assert!(left.contains("Gen. 55"));
    assert!(!left.contains('·'), "kein Trennpunkt vor Gen.: {left:?}");
}

#[test]
fn telemetry_host_panel_grows_with_terminal_height() {
    let mut state = state_with(snapshot_ab());
    state.open_telemetry();
    let seq = state
        .begin_telemetry_refresh()
        .expect("Telemetrie startbar");
    state.handle_worker_event(WorkerEvent::Telemetry {
        seq,
        result: Ok(Box::new(telemetry_sample())),
    });
    let threads_row = |state: &mut TuiState, height: u16| {
        render(state, 120, height)
            .lines()
            .position(|line| line.contains("CPU-Threads"))
            .expect("CPU-Threads sichtbar")
    };
    let small = threads_row(&mut state, 40);
    let large = threads_row(&mut state, 56);
    assert!(
        large > small + 4,
        "CPU-Panel wächst mit der Terminalhöhe: {small} -> {large}"
    );
}

#[test]
fn telemetry_minimum_size_uses_compact_panels_without_sparklines() {
    let mut state = state_with(snapshot_ab());
    state.open_telemetry();
    let seq = state
        .begin_telemetry_refresh()
        .expect("Telemetrie startbar");
    state.handle_worker_event(WorkerEvent::Telemetry {
        seq,
        result: Ok(Box::new(telemetry_sample())),
    });

    let text = render(&mut state, 60, 34);
    assert!(text.contains("CPU-Threads · 44"));
    assert!(text.contains("T43"));
    assert!(!text.contains("Prompt tok/s"));
    assert!(!text.contains("Generierung tok/s"));
}

#[test]
fn telemetry_narrow_layout_shows_sparklines_when_height_allows() {
    let mut state = state_with(snapshot_ab());
    state.open_telemetry();
    let seq = state
        .begin_telemetry_refresh()
        .expect("Telemetrie startbar");
    state.handle_worker_event(WorkerEvent::Telemetry {
        seq,
        result: Ok(Box::new(telemetry_sample())),
    });

    let text = render(&mut state, 60, 48);
    assert!(text.contains("CPU-Threads · 44"));
    assert!(text.contains("T43"));
    assert!(text.contains("Prompt tok/s"));
    assert!(text.contains("Generierung tok/s"));
}

#[test]
fn gpu_sparkline_fills_available_height() {
    assert_eq!(gpu_sparkline_height(24), 20);
    assert_eq!(gpu_sparkline_height(20), 16);
    assert_eq!(gpu_sparkline_height(12), 8);
    assert_eq!(gpu_sparkline_height(6), 2);
    assert_eq!(gpu_sparkline_height(5), 1);
    assert_eq!(gpu_sparkline_height(4), 0);
}

#[test]
fn cpu_sparkline_fills_available_height() {
    assert_eq!(host_sparkline_height(24, false), 19);
    assert_eq!(host_sparkline_height(24, true), 18);
    assert_eq!(host_sparkline_height(8, false), 3);
    assert_eq!(host_sparkline_height(8, true), 2);
    assert_eq!(host_sparkline_height(6, false), 1);
    assert_eq!(host_sparkline_height(5, false), 0);
    assert_eq!(host_sparkline_height(6, true), 0);
}

#[test]
fn narrow_panel_heights_prefer_full_then_compact_then_shrink_router() {
    let sample = telemetry_sample();
    assert_eq!(host_full_height(&sample), 8);
    assert_eq!(narrow_panel_heights(31, &sample), (9, 14, 8));
    assert_eq!(narrow_panel_heights(30, &sample), (7, 6, 7));
    assert_eq!(narrow_panel_heights(29, &sample), (7, 6, 7));
    assert_eq!(narrow_panel_heights(28, &sample), (7, 6, 7));
    assert_eq!(narrow_panel_heights(20, &sample), (7, 6, 7));
    assert_eq!(narrow_panel_heights(19, &sample), (6, 6, 7));
    assert_eq!(narrow_panel_heights(18, &sample), (5, 6, 7));
    assert_eq!(narrow_panel_heights(17, &sample), (5, 6, 6));
}

#[test]
fn sparkline_ceiling_scales_to_visible_values_with_floor() {
    assert_eq!(sparkline_ceiling(&[Some(2), Some(7), None], 1), 7);
    assert_eq!(sparkline_ceiling(&[Some(0), None], 1), 1);
    assert_eq!(sparkline_ceiling(&[], 5), 5);
    assert_eq!(sparkline_ceiling(&[Some(3)], 10), 10);
    assert_eq!(
        sparkline_ceiling(&[Some(87)], PERCENT_SPARKLINE_MAX),
        100,
        "Prozent-Sparklines bleiben auf 0–100 skaliert"
    );
}

#[test]
fn thread_grid_uses_wider_bars_when_height_allows() {
    let layout = cpu_thread_grid_layout(58, 15, 44);
    assert_eq!(layout.rows, 15);
    assert_eq!(layout.columns, 3);
    assert!(layout.bar_width >= 8, "Balken werden breiter: {layout:?}");
    assert_eq!(min_thread_panel_height(58, 44), 11);
}

#[test]
fn wide_threads_panel_leaves_remaining_height_for_cpu_sparklines() {
    assert_eq!(wide_threads_panel_height(58, 44, 35, 8), 17);
    assert_eq!(wide_threads_panel_height(58, 44, 55, 8), 17);
    assert_eq!(wide_threads_panel_height(98, 44, 35, 8), 11);
    assert_eq!(wide_threads_panel_height(48, 44, 27, 8), 19);
}

#[test]
fn telemetry_view_asks_for_larger_terminal_below_minimum_height() {
    let mut state = state_with(snapshot_ab());
    state.open_telemetry();
    let text = render(&mut state, 60, 22);
    assert!(text.contains("Terminal zu klein für Telemetrie"));
    assert!(text.contains("60x34"));
}

#[test]
fn telemetry_history_tracks_rounded_values_and_survives_view_changes() {
    let mut state = TuiState::new();
    state.open_telemetry();
    let mut sample = telemetry_sample();
    sample.host.gpu = Some(crate::telemetry::GpuTelemetry {
        name: "Test-GPU".to_owned(),
        utilization_percent: Some(76.0),
        memory_used_bytes: Some(9 * 1024 * 1024 * 1024),
        memory_total_bytes: Some(11 * 1024 * 1024 * 1024),
        temperature_c: None,
        power_draw_w: None,
        power_limit_w: None,
        graphics_clock_mhz: None,
    });
    let seq = state
        .begin_telemetry_refresh()
        .expect("Telemetrie startbar");
    state.handle_worker_event(WorkerEvent::Telemetry {
        seq,
        result: Ok(Box::new(sample.clone())),
    });
    assert_eq!(state.telemetry_cpu_history, vec![Some(13)]);
    assert_eq!(state.telemetry_gpu_history, vec![Some(76)]);
    assert_eq!(state.telemetry_prompt_history, vec![None]);
    assert_eq!(state.telemetry_gen_history, vec![None]);

    let mut advanced = sample.clone();
    if let ModelTelemetry::Model {
        metrics: Ok(metrics),
        ..
    } = &mut advanced.model
    {
        metrics.prompt_tokens_total = Some(1080);
        metrics.prompt_seconds_total = Some(8.5);
        metrics.predicted_tokens_total = Some(530);
        metrics.predicted_seconds_total = Some(10.4);
    }
    let seq = state
        .begin_telemetry_refresh()
        .expect("Telemetrie startbar");
    state.handle_worker_event(WorkerEvent::Telemetry {
        seq,
        result: Ok(Box::new(advanced.clone())),
    });
    assert_eq!(state.telemetry_prompt_history, vec![None, Some(160)]);
    assert_eq!(state.telemetry_gen_history, vec![None, Some(75)]);

    for _ in 0..TELEMETRY_HISTORY_LEN + 10 {
        let seq = state
            .begin_telemetry_refresh()
            .expect("Telemetrie startbar");
        state.handle_worker_event(WorkerEvent::Telemetry {
            seq,
            result: Ok(Box::new(advanced.clone())),
        });
    }
    assert_eq!(state.telemetry_cpu_history.len(), TELEMETRY_HISTORY_LEN);
    assert_eq!(state.telemetry_gen_history.len(), TELEMETRY_HISTORY_LEN);

    state.show_main();
    state.open_telemetry();
    assert_eq!(state.telemetry_cpu_history.len(), TELEMETRY_HISTORY_LEN);
    assert!(state.telemetry.is_none(), "ohne Slots nicht anzeigen");
}

#[test]
fn interval_throughput_uses_counter_deltas_and_ignores_resets() {
    assert_eq!(
        interval_tokens_per_second(Some(100), Some(2.0), Some(160), Some(2.5)),
        Some(120.0)
    );
    assert_eq!(
        interval_tokens_per_second(Some(100), Some(2.0), Some(100), Some(2.0)),
        None
    );
    assert_eq!(
        interval_tokens_per_second(Some(100), Some(2.0), Some(90), Some(2.5)),
        None
    );
    assert_eq!(
        interval_tokens_per_second(Some(100), Some(2.0), Some(120), Some(1.9)),
        None
    );
}

#[test]
fn telemetry_view_toggles_with_t_and_escape_and_renders_without_countdown() {
    let mut state = state_with(snapshot_ab());
    assert_eq!(
        state.handle_key(key(KeyCode::Char('t'))),
        UiAction::TelemetryRefresh
    );
    assert!(state.telemetry_open());
    let seq = state
        .begin_telemetry_refresh()
        .expect("Telemetrie startbar");
    assert!(
        state.begin_telemetry_refresh().is_none(),
        "laufende Abfrage darf nicht überlappen"
    );
    state.handle_worker_event(WorkerEvent::Telemetry {
        seq,
        result: Ok(Box::new(telemetry_sample())),
    });
    assert!(!state.telemetry_refreshing);

    let text = render(&mut state, 120, 34);
    assert!(text.contains("Telemetrie"));
    assert!(text.contains("Modell / Router"));
    assert!(text.contains("alpha [loaded]"));
    assert!(text.contains("Laufzeit: 1m 05s"));
    assert!(text.contains("CPU  12.5 %"));
    assert!(text.contains("Test-CPU"));
    assert!(!text.contains("Host"));
    assert!(text.contains("CPU-Threads · 44"));
    assert!(text.contains("T43"));
    let thread_line = text
        .lines()
        .find(|line| line.contains("T43"))
        .expect("Thread-Zeile");
    assert!(thread_line.contains('%'));
    assert!(text.contains("Temp."));
    assert!(text.contains("Leist."));
    assert!(text.contains("GPU"));
    assert!(text.contains("Slots"));
    assert!(text.contains("1-s-Aktualisierung"));
    assert!(!text.contains("vor "));
    assert!(!text.contains("Countdown"));

    assert_eq!(
        state.handle_key(key(KeyCode::Char('r'))),
        UiAction::TelemetryRefresh
    );
    assert_eq!(state.handle_key(key(KeyCode::Esc)), UiAction::None);
    assert!(!state.telemetry_open());
    assert_eq!(state.handle_key(key(KeyCode::Char('q'))), UiAction::Quit);
}

#[test]
fn telemetry_ignores_closed_and_stale_results_and_keeps_last_on_error() {
    let mut state = state_with(snapshot_ab());
    state.open_telemetry();
    let stale = state
        .begin_telemetry_refresh()
        .expect("Telemetrie startbar");
    state.show_main();
    state.handle_worker_event(WorkerEvent::Telemetry {
        seq: stale,
        result: Ok(Box::new(telemetry_sample())),
    });
    assert!(state.telemetry.is_none());

    state.open_telemetry();
    let seq = state
        .begin_telemetry_refresh()
        .expect("Telemetrie startbar");
    state.handle_worker_event(WorkerEvent::Telemetry {
        seq,
        result: Ok(Box::new(telemetry_sample())),
    });
    let seq = state
        .begin_telemetry_refresh()
        .expect("Telemetrie startbar");
    state.handle_worker_event(WorkerEvent::Telemetry {
        seq,
        result: Err(BackendError::Transport("Router weg".to_owned())),
    });
    assert!(state.telemetry.is_some());
    assert_eq!(
        state.telemetry_error.as_deref(),
        Some("Verbindungsfehler: Router weg")
    );
    let text = render(&mut state, 120, 34);
    assert!(text.contains("Aktualisierung fehlgeschlagen"));
    assert!(text.contains("letzter Stand"));
    assert!(text.contains("alpha [loaded]"));

    let seq = state
        .begin_telemetry_refresh()
        .expect("Telemetrie startbar");
    state.handle_worker_event(WorkerEvent::Telemetry {
        seq,
        result: Ok(Box::new(telemetry_sample())),
    });
    assert!(state.telemetry_error.is_none());
}

#[test]
fn telemetry_worker_uses_fake_host_and_backend() {
    let backend = Arc::new(ScriptedBackend::new(vec![snapshot_ab()]));
    let (sender, receiver) = mpsc::channel();
    let host = FakeHostProbe {
        value: HostTelemetry {
            cpu_percent: Some(12.5),
            ..HostTelemetry::default()
        },
    };
    spawn_telemetry_with_probe(backend, sender, 9, TelemetryScope::SlotsWhileBusy, host)
        .expect("Telemetrie-Worker");

    let event = receiver
        .recv_timeout(Duration::from_secs(5))
        .expect("Telemetrie-Ereignis");
    match event {
        WorkerEvent::Telemetry { seq, result } => {
            assert_eq!(seq, 9);
            let snapshot = result.expect("Momentaufnahme");
            assert_eq!(snapshot.host.cpu_percent, Some(12.5));
            // `/slots` würde ein schlafendes Modell wecken.
            assert!(matches!(
                snapshot.model,
                ModelTelemetry::Model { ref id, slots: Err(_), .. } if id == "alpha"
            ));
        }
        _ => panic!("unerwartetes Ereignis"),
    }
}

#[test]
fn throughput_is_live_while_the_router_counters_stand_still() {
    let start = Instant::now();
    let mut state = TuiState::new();
    // Sekunde, laufende Anfragen, Slots als (gelesen, erzeugt)
    let mut step = |second: u64, slots: &[(u64, u64)]| {
        let mut sample = telemetry_sample();
        let ModelTelemetry::Model {
            metrics: Ok(metrics),
            slots: target,
            ..
        } = &mut sample.model
        else {
            panic!("Modell erwartet");
        };
        metrics.requests_processing = Some(slots.len() as u64);
        *target = if slots.is_empty() {
            Err("nicht abgefragt".to_owned())
        } else {
            Ok(slots
                .iter()
                .zip(0..)
                .map(|(&(read, generated), id)| SlotTelemetry {
                    id,
                    n_ctx: None,
                    is_processing: true,
                    n_prompt_tokens: None,
                    n_prompt_tokens_processed: Some(read),
                    n_prompt_tokens_cache: None,
                    n_decoded: Some(generated),
                })
                .collect())
        };
        state.record_telemetry_history(&sample, start + Duration::from_secs(second));
        (
            state.telemetry_prompt_history.last().copied().flatten(),
            state.telemetry_gen_history.last().copied().flatten(),
        )
    };
    assert_eq!(step(0, &[]), (None, None));
    assert_eq!(step(1, &[(400, 0)]), (Some(400), None), "Prompt");
    assert_eq!(step(2, &[(400, 30)]), (None, Some(30)));
    assert_eq!(step(4, &[(400, 90)]), (None, Some(30)), "zwei Sekunden");
    assert_eq!(
        step(5, &[(400, 110), (0, 15)]),
        (None, Some(35)),
        "zwei Slots"
    );
    assert_eq!(
        step(6, &[(400, 12), (0, 15)]),
        (None, Some(12)),
        "neue Anfrage"
    );
    assert_eq!(step(7, &[]), (None, None));
}

#[test]
fn thread_bars_use_the_full_width() {
    for width in 20..=250_u16 {
        for (height, count) in [(1, 4), (2, 4), (4, 4), (6, 44), (15, 44), (1, 1)] {
            let layout = cpu_thread_grid_layout(width, height, count);
            let used = layout.columns * (9 + layout.bar_width)
                + layout.wider_columns
                + (layout.columns - 1) * layout.gap;
            assert_eq!(used, usize::from(width), "{width}×{height}: {layout:?}");
        }
    }
    // Vier Threads in zwei Zeilen: zwei Spalten statt schmaler Balken.
    assert_eq!(cpu_thread_grid_layout(98, 2, 4).columns, 2);
}

#[test]
fn telemetry_bars_and_charts_reach_the_right_border() {
    let mut state = state_with(snapshot_ab());
    state.open_telemetry();
    let mut sample = telemetry_sample();
    let ModelTelemetry::Model {
        slots: Ok(slots), ..
    } = &mut sample.model
    else {
        panic!("Slots erwartet");
    };
    let mut full = slots[0].clone();
    full.id = 1;
    full.n_prompt_tokens = Some(32768);
    full.n_decoded = Some(12345);
    slots.push(full);
    for _ in 0..200 {
        let seq = state.begin_telemetry_refresh().expect("abrufbar");
        state.handle_worker_event(WorkerEvent::Telemetry {
            seq,
            result: Ok(Box::new(sample.clone())),
        });
    }
    state.telemetry_gen_history.fill(Some(50));

    let text = render(&mut state, 240, 45);
    let left = |label: &str| -> String {
        let line = text.lines().find(|line| line.contains(label));
        line.expect(label).chars().take(120).collect()
    };
    // 118 Spalten Innenbreite abzüglich 18 Zeichen Beschriftung.
    assert_eq!(left("Generierung tok/s").matches('█').count(), 100);
    let end = |label: &str| left(label).chars().position(|c| c == ']');
    assert_eq!(end("Slot 0"), end("Slot 1"), "gleich lange Balken");
    for slot in ["Slot 0", "Slot 1"] {
        let line = left(slot);
        assert!(line.trim_end_matches('│').ends_with(['5']), "{line}");
        assert!(line.matches(['█', '░']).count() > 60, "{line}");
    }
    // Der Verlauf der CPU füllt die ganze Zeile.
    let full_rows = text
        .lines()
        .filter(|line| {
            line.chars()
                .skip(121)
                .take(118)
                .all(|c| "▁▂▃▄▅▆▇█".contains(c))
        })
        .count();
    assert!(full_rows > 0, "{text}");
}

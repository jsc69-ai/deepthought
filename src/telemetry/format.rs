//! Textformatierung der Momentaufnahme (Balken, optionale ANSI-Farbe).

use super::*;

/// Formatiert eine Momentaufnahme als deutsche Textausgabe mit Balkenanzeigen.
pub fn format_telemetry(snapshot: &TelemetrySnapshot) -> String {
    format_telemetry_impl(snapshot, false)
}

/// Wie [`format_telemetry`], aber mit ANSI-Farben für ein interaktives Terminal.
pub fn format_telemetry_colored(snapshot: &TelemetrySnapshot) -> String {
    format_telemetry_impl(snapshot, true)
}

pub(super) fn format_telemetry_impl(snapshot: &TelemetrySnapshot, color: bool) -> String {
    let mut out = String::new();
    push_heading(&mut out, "Modell", color);

    match &snapshot.model {
        ModelTelemetry::Paused => out.push_str("  Router nicht abgefragt.\n"),
        ModelTelemetry::NoModel => {
            out.push_str("  Kein Modell geladen.\n");
        }
        ModelTelemetry::MultipleModels(ids) => {
            let _ = writeln!(
                out,
                "  Mehrere Modelle aktiv: {}; Router-Metriken werden nicht abgefragt.",
                ids.join(", ")
            );
        }
        ModelTelemetry::Model {
            id,
            state,
            runtime_seconds,
            metrics,
            slots,
        } => {
            let runtime = runtime_seconds
                .map(format_duration)
                .unwrap_or_else(|| "unbekannt".to_owned());
            let _ = writeln!(out, "  {id} [{}] · Laufzeit: {runtime}", state.as_str());

            match metrics {
                Ok(metrics) => {
                    let _ = writeln!(
                        out,
                        "  Anfragen: {} aktiv, {} wartend · Busy Slots/Decode: {}",
                        format_opt_u64(metrics.requests_processing),
                        format_opt_u64(metrics.requests_deferred),
                        format_opt_f64(metrics.busy_slots_per_decode, 2, "")
                    );
                    let _ = writeln!(
                        out,
                        "  Durchsatz kumuliert: Prompt {} · Generierung {}",
                        format_opt_f64(metrics.cumulative_prompt_tokens_per_second(), 1, "tok/s"),
                        format_opt_f64(
                            metrics.cumulative_predicted_tokens_per_second(),
                            1,
                            "tok/s"
                        )
                    );
                    let _ = writeln!(
                        out,
                        "  Tokens: Prompt {} (Cache {}) · Generiert {} · Max. Sequenz {}",
                        format_opt_u64(metrics.prompt_tokens_total),
                        format_opt_u64(metrics.prompt_tokens_cached_total),
                        format_opt_u64(metrics.predicted_tokens_total),
                        format_opt_u64(metrics.max_sequence_tokens)
                    );
                }
                Err(error) => {
                    let _ = writeln!(out, "  Router-Metriken: nicht verfügbar: {error}");
                }
            }

            match slots {
                Ok(slots) => {
                    let active = slots.iter().filter(|slot| slot.is_processing).count();
                    let _ = writeln!(out, "  Slots: {active}/{} aktiv", slots.len());
                    for slot in slots {
                        let status = if slot.is_processing { "aktiv" } else { "frei" };
                        let context = format_context_ratio(slot.n_prompt_tokens, slot.n_ctx);
                        let _ = writeln!(
                            out,
                            "    Slot {}: {status} · Kontext {} · Generiert {}",
                            slot.id,
                            context,
                            format_opt_u64(slot.n_decoded)
                        );
                    }
                }
                Err(error) => {
                    let _ = writeln!(out, "  Slots: nicht verfügbar: {error}");
                }
            }
        }
    }

    push_heading(&mut out, "Host", color);
    let host = &snapshot.host;

    let cpu_percent = host.cpu_percent.map(clamp_percent);
    let _ = writeln!(
        out,
        "  CPU   {} {} · Load: {}",
        format_meter(cpu_percent, color),
        format_opt_f64(host.cpu_percent, 1, "%"),
        format_load(host.load.as_ref())
    );
    format_cpu_threads(&mut out, &host.cpu_threads, color);

    let ram_percent = host.memory.as_ref().and_then(MemoryTelemetry::percent);
    let _ = writeln!(
        out,
        "  RAM   {} {}",
        format_meter(ram_percent.map(clamp_percent), color),
        format_memory(host.memory.as_ref())
    );

    let swap_percent = host.swap.as_ref().and_then(MemoryTelemetry::percent);
    let _ = writeln!(
        out,
        "  Swap  {} {}",
        format_meter(swap_percent.map(clamp_percent), color),
        format_memory(host.swap.as_ref())
    );

    match &host.gpu {
        Some(gpu) => {
            let _ = writeln!(out, "  GPU   {}", gpu.name);
            let utilization = gpu.utilization_percent.map(clamp_percent);
            let _ = writeln!(
                out,
                "        Auslastung {} {}",
                format_meter(utilization, color),
                format_opt_f64(gpu.utilization_percent, 1, "%")
            );
            let vram_percent = match (gpu.memory_used_bytes, gpu.memory_total_bytes) {
                (Some(used), Some(total)) if total > 0 => {
                    Some(clamp_percent(100.0 * used as f64 / total as f64))
                }
                (Some(_), Some(_)) => Some(0.0),
                _ => None,
            };
            let vram = match (gpu.memory_used_bytes, gpu.memory_total_bytes) {
                (Some(used), Some(total)) => format_memory(Some(&MemoryTelemetry {
                    used_bytes: used,
                    total_bytes: total,
                })),
                _ => "–".to_owned(),
            };
            let _ = writeln!(
                out,
                "        VRAM       {} {}",
                format_meter(vram_percent, color),
                vram
            );
            let _ = writeln!(
                out,
                "        Temperatur {} · Leistung {} · Takt {}",
                format_opt_f64(gpu.temperature_c, 1, "°C"),
                format_power(gpu.power_draw_w, gpu.power_limit_w),
                format_opt_f64(gpu.graphics_clock_mhz, 0, "MHz")
            );
        }
        None => out.push_str("  GPU   nicht verfügbar\n"),
    }
    for note in &host.notes {
        let _ = writeln!(out, "  Hinweis: {note}");
    }

    out
}

pub(super) fn push_heading(out: &mut String, title: &str, color: bool) {
    if color {
        let _ = writeln!(out, "\x1b[1;36m{title}\x1b[0m");
    } else {
        out.push_str(title);
        out.push('\n');
    }
}

pub(super) fn clamp_percent(value: f64) -> f64 {
    if value.is_finite() {
        value.clamp(0.0, 100.0)
    } else {
        0.0
    }
}

pub(super) fn format_meter(percent: Option<f64>, color: bool) -> String {
    const WIDTH: usize = 20;
    let filled = percent
        .map(|value| (clamp_percent(value) / 100.0 * WIDTH as f64).round() as usize)
        .unwrap_or(0)
        .min(WIDTH);
    let plain = format!("[{}{}]", "█".repeat(filled), "░".repeat(WIDTH - filled));
    if !color {
        return plain;
    }
    let code = meter_ansi_code(percent);
    format!("\x1b[{code}m{plain}\x1b[0m")
}

pub(super) fn meter_ansi_code(percent: Option<f64>) -> &'static str {
    match percent {
        None => "90",
        Some(value) if value >= 85.0 => "1;31",
        Some(value) if value >= 60.0 => "1;33",
        Some(_) => "1;32",
    }
}

pub(super) fn format_cpu_threads(out: &mut String, threads: &[Option<f64>], color: bool) {
    if threads.is_empty() {
        return;
    }
    const COLUMNS: usize = 3;
    const BAR_WIDTH: usize = 10;
    for (row, chunk) in threads.chunks(COLUMNS).enumerate() {
        out.push_str("        ");
        for (offset, percent) in chunk.iter().enumerate() {
            if offset > 0 {
                out.push_str("  ");
            }
            let index = row * COLUMNS + offset;
            let filled = percent
                .map(|value| (clamp_percent(value) / 100.0 * BAR_WIDTH as f64).round() as usize)
                .unwrap_or(0)
                .min(BAR_WIDTH);
            let bar = format!("[{}{}]", "█".repeat(filled), "░".repeat(BAR_WIDTH - filled));
            let bar = if color {
                let code = meter_ansi_code(*percent);
                format!("\x1b[{code}m{bar}\x1b[0m")
            } else {
                bar
            };
            let percent_text = match percent {
                Some(value) => format!("{:.1}%", clamp_percent(*value)),
                None => "–".to_owned(),
            };
            let _ = write!(out, "T{index:02} {bar} {percent_text:>6}");
        }
        out.push('\n');
    }
}

pub(super) fn format_context_ratio(used: Option<u64>, total: Option<u64>) -> String {
    format!("{}/{}", format_opt_u64(used), format_opt_u64(total))
}

pub(crate) fn format_opt_u64(value: Option<u64>) -> String {
    value
        .map(|value| value.to_string())
        .unwrap_or_else(|| "–".to_owned())
}

pub(crate) fn format_opt_f64(value: Option<f64>, decimals: usize, unit: &str) -> String {
    match value {
        Some(value) if unit.is_empty() => format!("{value:.decimals$}"),
        Some(value) => format!("{value:.decimals$} {unit}"),
        None => "–".to_owned(),
    }
}

pub(crate) fn format_duration(seconds: u64) -> String {
    let hours = seconds / 3600;
    let minutes = (seconds % 3600) / 60;
    let seconds = seconds % 60;
    if hours > 0 {
        format!("{hours}h {minutes:02}m {seconds:02}s")
    } else if minutes > 0 {
        format!("{minutes}m {seconds:02}s")
    } else {
        format!("{seconds}s")
    }
}

pub(crate) fn format_load(load: Option<&LoadTelemetry>) -> String {
    match load {
        Some(load) => format!("{:.2} / {:.2} / {:.2}", load.one, load.five, load.fifteen),
        None => "–".to_owned(),
    }
}

pub(crate) fn format_memory(memory: Option<&MemoryTelemetry>) -> String {
    let Some(memory) = memory else {
        return "–".to_owned();
    };
    let used = bytes_to_gib(memory.used_bytes);
    let total = bytes_to_gib(memory.total_bytes);
    let percent = memory.percent().unwrap_or(0.0);
    format!("{used:.2} / {total:.2} GiB ({percent:.1} %)")
}

pub(crate) fn format_power(draw: Option<f64>, limit: Option<f64>) -> String {
    match (draw, limit) {
        (Some(draw), Some(limit)) => format!("{draw:.1} / {limit:.1} W"),
        (Some(draw), None) => format!("{draw:.1} W"),
        _ => "–".to_owned(),
    }
}

pub(crate) fn bytes_to_gib(bytes: u64) -> f64 {
    bytes as f64 / (1024.0 * 1024.0 * 1024.0)
}

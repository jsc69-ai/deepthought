//! Textbausteine für Messwerte in der TUI.

use super::*;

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

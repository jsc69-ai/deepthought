//! Lokale Host-Werte aus `/proc` und `nvidia-smi` inklusive injizierbarer Probe.

use super::*;

/// Quittung für lokale Systemwerte; für Tests injizierbar.
pub trait HostProbe: Send {
    fn sample(&mut self) -> HostTelemetry;
}

/// Echte lokale Abfrage über `/proc` und `nvidia-smi`.
#[derive(Debug, Default)]
pub struct SystemHostProbe;

impl HostProbe for SystemHostProbe {
    fn sample(&mut self) -> HostTelemetry {
        let mut host = HostTelemetry {
            cpu_name: read_cpu_name(),
            ..HostTelemetry::default()
        };

        match sample_cpu() {
            Ok((cpu_percent, cpu_threads)) => {
                host.cpu_percent = Some(cpu_percent);
                host.cpu_threads = cpu_threads;
            }
            Err(message) => host.notes.push(message),
        }

        match read_meminfo() {
            Ok((memory, swap)) => {
                host.memory = Some(memory);
                host.swap = swap;
            }
            Err(message) => host.notes.push(message),
        }

        match read_loadavg() {
            Ok(load) => host.load = Some(load),
            Err(message) => host.notes.push(message),
        }

        host.uptime_seconds = read_uptime_seconds();

        match sample_gpu() {
            Ok(gpu) => host.gpu = Some(gpu),
            Err(message) => host.notes.push(message),
        }

        host
    }
}

pub(super) fn read_cpu_name() -> Option<String> {
    let content = fs::read_to_string("/proc/cpuinfo").ok()?;
    parse_cpu_name(&content)
}

pub(super) fn parse_cpu_name(content: &str) -> Option<String> {
    let mut fallback = None;
    for line in content.lines() {
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        let value = value.trim();
        if value.is_empty() {
            continue;
        }
        match key.trim() {
            "model name" => return Some(value.to_owned()),
            "Hardware" | "Processor" if fallback.is_none() => fallback = Some(value.to_owned()),
            _ => {}
        }
    }
    fallback
}

pub(super) fn sample_cpu() -> Result<(f64, Vec<Option<f64>>), String> {
    let first = read_cpu_stat()?;
    thread::sleep(CPU_SAMPLE_WINDOW);
    let second = read_cpu_stat()?;
    let aggregate = cpu_usage_percent(first.aggregate, second.aggregate);
    let threads = second
        .threads
        .iter()
        .enumerate()
        .map(|(index, second_thread)| {
            first
                .threads
                .get(index)
                .map(|first_thread| cpu_usage_percent(*first_thread, *second_thread))
        })
        .collect();
    Ok((aggregate, threads))
}

pub(super) fn cpu_usage_percent(first: CpuTimes, second: CpuTimes) -> f64 {
    let total_delta = second.total.saturating_sub(first.total);
    if total_delta == 0 {
        return 0.0;
    }
    let idle_delta = second.idle.saturating_sub(first.idle);
    let busy_delta = total_delta.saturating_sub(idle_delta);
    (100.0 * busy_delta as f64 / total_delta as f64).clamp(0.0, 100.0)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct CpuTimes {
    pub(super) total: u64,
    pub(super) idle: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct CpuStat {
    pub(super) aggregate: CpuTimes,
    pub(super) threads: Vec<CpuTimes>,
}

pub(super) fn read_cpu_stat() -> Result<CpuStat, String> {
    let content = fs::read_to_string("/proc/stat")
        .map_err(|_| "CPU-Auslastung nicht verfügbar (/proc/stat)".to_owned())?;
    parse_cpu_stat(&content).ok_or_else(|| "CPU-Auslastung nicht verfügbar (/proc/stat)".to_owned())
}

pub(super) fn parse_cpu_stat(content: &str) -> Option<CpuStat> {
    let mut aggregate = None;
    let mut indexed_threads: Vec<(usize, CpuTimes)> = Vec::new();
    for line in content.lines() {
        let mut parts = line.split_whitespace();
        let Some(name) = parts.next() else {
            continue;
        };
        if name == "cpu" {
            aggregate = Some(parse_cpu_line(parts)?);
        } else if let Some(index) = name
            .strip_prefix("cpu")
            .filter(|rest| !rest.is_empty() && rest.chars().all(|c| c.is_ascii_digit()))
            .and_then(|rest| rest.parse::<usize>().ok())
        {
            indexed_threads.push((index, parse_cpu_line(parts)?));
        }
    }
    indexed_threads.sort_by_key(|(index, _)| *index);
    Some(CpuStat {
        aggregate: aggregate?,
        threads: indexed_threads
            .into_iter()
            .map(|(_, times)| times)
            .collect(),
    })
}

pub(super) fn parse_cpu_line<'a>(parts: impl Iterator<Item = &'a str>) -> Option<CpuTimes> {
    let values: Vec<u64> = parts
        .take(8)
        .filter_map(|part| part.parse::<u64>().ok())
        .collect();
    if values.len() < 4 {
        return None;
    }
    let total = values.iter().sum();
    let idle = values[3] + values.get(4).copied().unwrap_or(0);
    Some(CpuTimes { total, idle })
}

/// Liest nur die Speicherwerte; kann durch `nvidia-smi` kurz blockieren.
pub fn sample_host_memory() -> HostMemory {
    HostMemory {
        vram_total: sample_gpu().ok().and_then(|gpu| gpu.memory_total_bytes),
        ram_available: available_ram(),
    }
}

/// Ohne Auslagern nutzbarer RAM (`MemAvailable`).
pub(super) fn available_ram() -> Option<u64> {
    parse_available_memory(&fs::read_to_string("/proc/meminfo").ok()?)
}

pub(super) fn parse_available_memory(content: &str) -> Option<u64> {
    let line = content
        .lines()
        .find_map(|line| line.strip_prefix("MemAvailable:"))?;
    let kib: u64 = line.split_whitespace().next()?.parse().ok()?;
    kib.checked_mul(1024)
}

pub(super) fn read_meminfo() -> Result<(MemoryTelemetry, Option<MemoryTelemetry>), String> {
    let content = fs::read_to_string("/proc/meminfo")
        .map_err(|_| "Speicherwerte nicht verfügbar (/proc/meminfo)".to_owned())?;
    parse_meminfo(&content)
        .ok_or_else(|| "Speicherwerte nicht verfügbar (/proc/meminfo)".to_owned())
}

pub(super) fn parse_meminfo(content: &str) -> Option<(MemoryTelemetry, Option<MemoryTelemetry>)> {
    let mut values = HashMap::new();
    for line in content.lines() {
        let Some((key, rest)) = line.split_once(':') else {
            continue;
        };
        let Some(value) = rest.split_whitespace().next() else {
            continue;
        };
        let Ok(value) = value.parse::<u64>() else {
            continue;
        };
        values.insert(key.trim(), value);
    }

    // „Gebraucht“ ist Gesamt minus freier Speicher und umfasst damit bewusst
    // auch Puffer/Cache und gemeinsam genutzten Speicher; MemAvailable wird
    // nicht herangezogen.
    let total_kb = *values.get("MemTotal")?;
    let free_kb = *values.get("MemFree")?;
    let used_kb = total_kb.saturating_sub(free_kb);
    let memory = MemoryTelemetry {
        used_bytes: used_kb.saturating_mul(1024),
        total_bytes: total_kb.saturating_mul(1024),
    };

    let swap = match (values.get("SwapTotal"), values.get("SwapFree")) {
        (Some(total), Some(free)) => Some(MemoryTelemetry {
            used_bytes: total.saturating_sub(*free).saturating_mul(1024),
            total_bytes: total.saturating_mul(1024),
        }),
        _ => None,
    };

    Some((memory, swap))
}

pub(super) fn read_loadavg() -> Result<LoadTelemetry, String> {
    let content = fs::read_to_string("/proc/loadavg")
        .map_err(|_| "Load Average nicht verfügbar (/proc/loadavg)".to_owned())?;
    parse_loadavg(&content).ok_or_else(|| "Load Average nicht verfügbar (/proc/loadavg)".to_owned())
}

pub(super) fn parse_loadavg(content: &str) -> Option<LoadTelemetry> {
    let mut parts = content.split_whitespace();
    let one = parts.next()?.parse::<f64>().ok()?;
    let five = parts.next()?.parse::<f64>().ok()?;
    let fifteen = parts.next()?.parse::<f64>().ok()?;
    Some(LoadTelemetry { one, five, fifteen })
}

/// Liest die Host-Uptime in Sekunden aus `/proc/uptime`.
///
/// Der erste Wert ist die seit dem Booten vergangene Zeit auf derselben
/// monotonen Zeitbasis wie `ggml_time_us()` des Routers. Fehlt die Datei oder
/// ist der Wert unplausibel, wird `None` geliefert; das erscheint dann als
/// „unbekannt“ statt als Fehler.
pub(super) fn read_uptime_seconds() -> Option<f64> {
    let content = fs::read_to_string("/proc/uptime").ok()?;
    parse_uptime_seconds(&content)
}

pub(super) fn parse_uptime_seconds(content: &str) -> Option<f64> {
    let first = content.split_whitespace().next()?;
    let seconds = first.parse::<f64>().ok()?;
    if seconds.is_finite() && seconds >= 0.0 {
        Some(seconds)
    } else {
        None
    }
}

pub(super) fn sample_gpu() -> Result<GpuTelemetry, String> {
    let mut child = Command::new("nvidia-smi")
        .args([
            "--query-gpu=name,utilization.gpu,memory.used,memory.total,temperature.gpu,power.draw,power.limit,clocks.current.graphics",
            "--format=csv,noheader,nounits",
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| "nvidia-smi nicht verfügbar".to_owned())?;
    let mut stdout = child
        .stdout
        .take()
        .ok_or_else(|| "GPU-Ausgabe nicht verfügbar".to_owned())?;

    let deadline = Instant::now() + GPU_COMMAND_TIMEOUT;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < deadline => {
                thread::sleep(Duration::from_millis(10));
            }
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("GPU-Abfrage hat das Zeitlimit überschritten".to_owned());
            }
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("GPU-Abfrage fehlgeschlagen".to_owned());
            }
        }
    };

    let mut output = String::new();
    stdout
        .read_to_string(&mut output)
        .map_err(|_| "GPU-Ausgabe nicht lesbar".to_owned())?;
    if !status.success() {
        return Err("GPU-Werte nicht verfügbar (nvidia-smi)".to_owned());
    }
    parse_gpu_output(&output)
}

pub(super) fn parse_gpu_output(output: &str) -> Result<GpuTelemetry, String> {
    let line = output
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .ok_or_else(|| "GPU-Werte nicht verfügbar (nvidia-smi)".to_owned())?;
    parse_gpu_line(line).ok_or_else(|| "GPU-Werte nicht verfügbar (nvidia-smi)".to_owned())
}

pub(super) fn parse_gpu_line(line: &str) -> Option<GpuTelemetry> {
    let fields: Vec<&str> = line.split(',').map(str::trim).collect();
    if fields.len() != 8 || fields[0].is_empty() {
        return None;
    }
    let memory_used_bytes =
        parse_optional_f64(fields[2]).map(|mib| (mib.max(0.0) * 1024.0 * 1024.0).round() as u64);
    let memory_total_bytes =
        parse_optional_f64(fields[3]).map(|mib| (mib.max(0.0) * 1024.0 * 1024.0).round() as u64);
    Some(GpuTelemetry {
        name: fields[0].to_owned(),
        utilization_percent: parse_optional_f64(fields[1]),
        memory_used_bytes,
        memory_total_bytes,
        temperature_c: parse_optional_f64(fields[4]),
        power_draw_w: parse_optional_f64(fields[5]),
        power_limit_w: parse_optional_f64(fields[6]),
        graphics_clock_mhz: parse_optional_f64(fields[7]),
    })
}

pub(super) fn parse_optional_f64(raw: &str) -> Option<f64> {
    let raw = raw.trim();
    if raw.is_empty() || raw.starts_with('[') || raw.eq_ignore_ascii_case("n/a") {
        return None;
    }
    raw.parse::<f64>().ok().filter(|value| value.is_finite())
}

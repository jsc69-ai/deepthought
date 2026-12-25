//! Messwerte im Hauptfenster: Durchsatz, GPU, CPU und VRAM.

use super::*;

/// Drei Bereiche nebeneinander mit aktuellem Wert und Verlauf.
pub(super) fn draw_live_strip(frame: &mut Frame, area: Rect, state: &TuiState) {
    if area.height < 3 {
        return;
    }
    let areas: [Rect; 3] = Layout::horizontal([Constraint::Ratio(1, 3); 3]).areas(area);
    let (value, detail) = throughput_text(state);
    let throughput = LivePanel {
        title: "Durchsatz",
        color: Color::Cyan,
        value,
        detail,
        history: &state.telemetry_gen_history,
        min_max: 10,
    };
    draw_live_panel(frame, areas[0], state, throughput);

    let host = state.telemetry.as_ref().map(|telemetry| &telemetry.host);
    let gpu = host.and_then(|host| host.gpu.as_ref());
    let gpu_panel = LivePanel {
        title: "GPU",
        color: Color::Magenta,
        value: percent_text(state, gpu.and_then(|gpu| gpu.utilization_percent)),
        detail: gpu.map_or_else(String::new, |gpu| {
            format!(
                "{} · {}",
                format_opt_f64(gpu.temperature_c, 0, "°C"),
                format_opt_f64(gpu.power_draw_w, 0, "W")
            )
        }),
        history: &state.telemetry_gpu_history,
        min_max: PERCENT_SPARKLINE_MAX,
    };
    draw_live_panel(frame, areas[1], state, gpu_panel);

    let cpu_panel = LivePanel {
        title: "CPU",
        color: theme::CPU,
        value: percent_text(state, host.and_then(|host| host.cpu_percent)),
        detail: host
            .and_then(|host| host.memory.as_ref())
            .map_or_else(String::new, |memory| format!("RAM {}", gib_pair(memory))),
        history: &state.telemetry_cpu_history,
        min_max: PERCENT_SPARKLINE_MAX,
    };
    draw_live_panel(frame, areas[2], state, cpu_panel);
}

struct LivePanel<'a> {
    title: &'static str,
    color: Color,
    value: String,
    /// Entfällt, wenn der Platz nicht reicht.
    detail: String,
    history: &'a [Option<u64>],
    min_max: u64,
}

fn draw_live_panel(frame: &mut Frame, area: Rect, state: &TuiState, panel: LivePanel) {
    let inner = draw_live_frame(frame, area, state, panel.title, panel.color);
    let mut rows = RowStack::new(inner);
    let Some(row) = rows.take(1) else { return };
    let width = usize::from(row.width);
    let (value, detail) = (panel.value, panel.detail);
    if value.chars().count() + 2 + detail.chars().count() <= width {
        frame.render_widget(
            Paragraph::new(styled_line(detail, theme::muted())).alignment(Alignment::Right),
            row,
        );
    }
    let value_area = Rect {
        width: row.width.min(value.chars().count() as u16),
        ..row
    };
    frame.render_widget(styled_line(value, theme::text_bold()), value_area);
    if let Some(chart) = rows.rest() {
        draw_area_chart(
            frame,
            chart,
            panel.history,
            panel.min_max,
            panel.color,
            state.colors,
        );
    }
}

/// Rahmen mit Titel; liefert die Innenfläche mit seitlichem Abstand.
fn draw_live_frame(
    frame: &mut Frame,
    area: Rect,
    state: &TuiState,
    title: &str,
    color: Color,
) -> Rect {
    // Nach einem Fehler bleiben die letzten Werte stehen, aber nicht unbemerkt.
    let stale = state.telemetry_error.is_some() && state.telemetry.is_some();
    let title = format!(" {title}{} ", if stale { " (veraltet)" } else { "" });
    let block = panel_block()
        .title(styled_line(title, theme::bold().fg(color)))
        .border_style(theme::border(false))
        .padding(Padding::horizontal(1));
    let inner = block.inner(area);
    frame.render_widget(block, area);
    inner
}

/// Ersatztext, solange es keine Messwerte gibt.
fn missing_text(state: &TuiState) -> String {
    match (&state.telemetry, &state.telemetry_error) {
        (None, None) => "…".to_owned(),
        _ => "nicht verfügbar".to_owned(),
    }
}

fn percent_text(state: &TuiState, percent: Option<f64>) -> String {
    match percent {
        Some(_) => format_opt_f64(percent, 0, "%"),
        None => missing_text(state),
    }
}

fn throughput_text(state: &TuiState) -> (String, String) {
    let Some(telemetry) = &state.telemetry else {
        return (missing_text(state), String::new());
    };
    let (metrics, slots) = match &telemetry.model {
        ModelTelemetry::Paused => return ("pausiert".to_owned(), "Messung läuft".to_owned()),
        ModelTelemetry::NoModel => return ("kein Modell".to_owned(), String::new()),
        ModelTelemetry::MultipleModels(_) => return ("mehrere Modelle".to_owned(), String::new()),
        ModelTelemetry::Model { metrics, slots, .. } => (metrics, slots),
    };
    let Ok(metrics) = metrics else {
        return ("nicht verfügbar".to_owned(), String::new());
    };
    let latest = |history: &[Option<u64>]| history.last().copied().flatten();
    let reads_prompt = slots.as_ref().is_ok_and(|slots| {
        let mut busy = slots.iter().filter(|slot| slot.is_processing).peekable();
        busy.peek().is_some() && busy.all(|slot| slot.n_decoded.unwrap_or(0) == 0)
    });
    let value = match latest(&state.telemetry_gen_history) {
        Some(rate) => format!("{rate} tok/s"),
        None if reads_prompt => "liest Prompt".to_owned(),
        None if metrics.requests_processing > Some(0) => "arbeitet".to_owned(),
        None => "ruht".to_owned(),
    };
    let detail = match latest(&state.telemetry_prompt_history) {
        Some(rate) if rate > 0 => format!("Prompt {rate} tok/s"),
        _ => match metrics.cumulative_predicted_tokens_per_second() {
            Some(average) => format!("Ø {average:.0} tok/s"),
            None => String::new(),
        },
    };
    (value, detail)
}

fn gib_pair(memory: &MemoryTelemetry) -> String {
    const GIB: f64 = 1024.0 * 1024.0 * 1024.0;
    format!(
        "{:.1} / {:.1} GiB",
        memory.used_bytes as f64 / GIB,
        memory.total_bytes as f64 / GIB
    )
}

/// Belegter VRAM unter der Modellliste.
pub(super) fn draw_vram_panel(frame: &mut Frame, area: Rect, state: &TuiState) {
    if area.height < 3 {
        return;
    }
    let inner = draw_live_frame(frame, area, state, "VRAM belegt", Color::Magenta);
    let memory = state
        .telemetry
        .as_ref()
        .and_then(|telemetry| telemetry.host.gpu.as_ref())
        .and_then(|gpu| {
            Some(MemoryTelemetry {
                used_bytes: gpu.memory_used_bytes?,
                total_bytes: gpu.memory_total_bytes?,
            })
        });
    let Some(memory) = memory else {
        frame.render_widget(styled_line(missing_text(state), theme::muted()), inner);
        return;
    };
    let text = gib_pair(&memory);
    let [bar, label] = Layout::horizontal([
        Constraint::Fill(1),
        Constraint::Length(text.chars().count() as u16),
    ])
    .spacing(1)
    .areas(inner);
    let ratio = memory.percent().unwrap_or(0.0) / 100.0;
    let from = theme::shade(Color::Magenta, 0.5, state.colors);
    draw_meter(frame, bar, ratio, (from, Color::Magenta), state.colors);
    frame.render_widget(styled_line(text, theme::text()), label);
}

/// Geschätzter Bedarf eines Modells im Verhältnis zum gesamten VRAM.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct VramShare {
    pub(super) need: hf::VramNeed,
    pub(super) total: u64,
}

impl VramShare {
    pub(super) fn ratio(self) -> f64 {
        self.need.required_bytes as f64 / self.total as f64
    }

    pub(super) fn color(self) -> Color {
        match self.ratio() {
            ratio if ratio > 1.0 => Color::Red,
            ratio if ratio > 0.9 => Color::Yellow,
            _ => Color::Green,
        }
    }

    /// `≥` steht für eine Untergrenze ohne Kontext.
    pub(super) fn percent_label(self) -> String {
        let bound = if self.need.with_context { "" } else { "≥" };
        format!("{bound}{:.0} %", self.ratio() * 100.0)
    }

    pub(super) fn describe(self) -> String {
        const GIB: f64 = 1024.0 * 1024.0 * 1024.0;
        let verdict = match (self.ratio() > 1.0, self.need.with_context) {
            (true, _) => "passt nicht ganz in die GPU",
            (false, true) => "passt in die GPU",
            (false, false) => "zuzüglich Kontext",
        };
        format!(
            "{verdict} · etwa {:.1} von {:.1} GiB",
            self.need.required_bytes as f64 / GIB,
            self.total as f64 / GIB
        )
    }
}

impl TuiState {
    pub(super) fn vram_share(&self, model_id: &str) -> Option<VramShare> {
        let gpu = self.telemetry.as_ref()?.host.gpu.as_ref()?;
        Some(VramShare {
            need: *self.config.needs.get(model_id)?,
            total: gpu.memory_total_bytes.filter(|total| *total > 0)?,
        })
    }

    /// Laufzeit des geladenen Modells für die Statuszeile.
    pub(super) fn runtime_text(&self) -> Option<String> {
        match &self.telemetry.as_ref()?.model {
            ModelTelemetry::Model {
                id,
                runtime_seconds: Some(seconds),
                ..
            } if self.snapshot.as_ref()?.model(id)?.state.is_loaded() => {
                Some(format!("läuft seit {}", format_duration(*seconds)))
            }
            _ => None,
        }
    }
}

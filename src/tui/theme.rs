//! Benannte Stile der TUI. Farben mit fester Bedeutung stehen nur hier;
//! Farben, die einen Bereich unterscheiden (CPU, GPU, Slots), bleiben dort.

use super::*;
use ratatui::buffer::Buffer;

fn fg(color: Color) -> Style {
    Style::new().fg(color)
}

pub(in crate::tui) fn bold() -> Style {
    Style::new().add_modifier(Modifier::BOLD)
}

/// Normaler Text auf Flächen mit eigener Farbe.
pub(in crate::tui) fn text() -> Style {
    fg(Color::White)
}

pub(in crate::tui) fn text_bold() -> Style {
    text().add_modifier(Modifier::BOLD)
}

/// Nebensächliches: Hinweise, Beschriftungen, leere Bereiche.
pub(in crate::tui) fn muted() -> Style {
    fg(Color::Gray)
}

/// Fehlende Werte in Diagrammen und Rastern.
pub(in crate::tui) fn faint() -> Style {
    fg(Color::DarkGray)
}

/// Überschriften, Eingaben und Fokus.
pub(in crate::tui) fn accent() -> Style {
    fg(Color::Cyan)
}

pub(in crate::tui) fn accent_bold() -> Style {
    accent().add_modifier(Modifier::BOLD)
}

pub(in crate::tui) fn warning() -> Style {
    fg(Color::Yellow)
}

pub(in crate::tui) fn warning_bold() -> Style {
    warning().add_modifier(Modifier::BOLD)
}

pub(in crate::tui) fn error() -> Style {
    fg(Color::Red)
}

pub(in crate::tui) fn error_bold() -> Style {
    error().add_modifier(Modifier::BOLD)
}

pub(in crate::tui) fn success() -> Style {
    fg(Color::Green)
}

pub(in crate::tui) fn success_bold() -> Style {
    success().add_modifier(Modifier::BOLD)
}

/// Ausgewählte Zeile und Programmname in Kopfzeilen.
pub(in crate::tui) fn highlight() -> Style {
    highlight_plain().add_modifier(Modifier::BOLD)
}

pub(in crate::tui) fn highlight_plain() -> Style {
    fg(Color::Black).bg(Color::Cyan)
}

/// Schaltflächen und das fokussierte Formularfeld.
pub(in crate::tui) fn button() -> Style {
    fg(Color::Black)
        .bg(Color::Yellow)
        .add_modifier(Modifier::BOLD)
}

/// Rahmen von Bereichen ohne Fokus.
pub(in crate::tui) fn border(focused: bool) -> Style {
    if focused { accent() } else { faint() }
}

/// Schaltfläche ohne Fokus.
pub(in crate::tui) fn chip() -> Style {
    text().bg(Color::DarkGray)
}

/// Kennfarbe der CPU.
pub(in crate::tui) const CPU: Color = Color::LightYellow;

/// Wie viele Farben das Terminal darstellen kann.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::tui) enum ColorDepth {
    /// 16 Farben; ihr Aussehen bestimmt das Terminal.
    Basic,
    /// 256 Farben.
    Indexed,
    /// 24 Bit.
    True,
}

impl ColorDepth {
    pub(in crate::tui) fn detect() -> Self {
        let value = |name| std::env::var(name).unwrap_or_default();
        Self::from_values(&value("COLORTERM"), &value("TERM"))
    }

    /// SSH reicht `COLORTERM` meist nicht weiter, `TERM` dagegen immer.
    fn from_values(colorterm: &str, term: &str) -> Self {
        if matches!(colorterm, "truecolor" | "24bit") || term.ends_with("-direct") {
            Self::True
        } else if term.contains("256color") {
            Self::Indexed
        } else {
            Self::Basic
        }
    }
}

type Rgb = (u8, u8, u8);

const BACKGROUND: Rgb = (13, 17, 23);
const TEXT: Rgb = (230, 237, 243);

/// Die Farbtöne hinter den Farbnamen. Die Ansichten nennen nur Namen, damit
/// sie auch mit 16 Farben funktionieren.
fn foreground(color: Color) -> Option<Rgb> {
    Some(match color {
        Color::Reset => TEXT,
        Color::White => (255, 255, 255),
        Color::Gray => (143, 150, 163),
        Color::DarkGray => (61, 73, 92),
        Color::Black => BACKGROUND,
        Color::Cyan => (76, 201, 240),
        Color::Magenta => (180, 142, 247),
        Color::Green => (87, 217, 163),
        Color::Yellow => (232, 192, 106),
        Color::LightYellow => (255, 158, 100),
        Color::Red => (247, 118, 142),
        Color::Blue => (110, 168, 254),
        Color::Rgb(r, g, b) => (r, g, b),
        _ => return None,
    })
}

fn background(color: Color) -> Option<Rgb> {
    match color {
        Color::Reset => Some(BACKGROUND),
        // Auswahl und Markierungen: ruhige Fläche statt greller Farbe.
        Color::Cyan => Some((29, 58, 74)),
        Color::DarkGray => Some((36, 45, 59)),
        other => foreground(other),
    }
}

fn blend(from: Rgb, to: Rgb, share: f64) -> Rgb {
    let mix = |from: u8, to: u8| {
        (f64::from(from) + (f64::from(to) - f64::from(from)) * share.clamp(0.0, 1.0)) as u8
    };
    (mix(from.0, to.0), mix(from.1, to.1), mix(from.2, to.2))
}

/// Zwischenton von `from` nach `to`. Ohne 24 Bit immer `to`: Die groben Stufen
/// der 256-Farben-Tabelle machen Verläufe fleckig.
pub(in crate::tui) fn gradient(from: Color, to: Color, share: f64, depth: ColorDepth) -> Color {
    match (foreground(from), foreground(to)) {
        (Some(from), Some(to)) if depth == ColorDepth::True => {
            let (r, g, b) = blend(from, to, share);
            Color::Rgb(r, g, b)
        }
        _ => to,
    }
}

/// `color` zum Hintergrund hin abgedunkelt; `strength` 1 ist die volle Farbe.
pub(in crate::tui) fn shade(color: Color, strength: f64, depth: ColorDepth) -> Color {
    gradient(Color::Black, color, strength, depth)
}

/// Nächster Eintrag der 256-Farben-Tabelle (Farbwürfel oder Graustufe).
fn indexed((r, g, b): Rgb) -> Color {
    const LEVELS: [u8; 6] = [0, 95, 135, 175, 215, 255];
    let distance = |(x, y, z): Rgb| {
        let part = |a: u8, b: u8| (i32::from(a) - i32::from(b)).pow(2);
        part(r, x) + part(g, y) + part(b, z)
    };
    let level = |value: u8| {
        (0..6)
            .min_by_key(|i| LEVELS[*i].abs_diff(value))
            .unwrap_or(0)
    };
    let (x, y, z) = (level(r), level(g), level(b));
    let cube = (LEVELS[x], LEVELS[y], LEVELS[z]);
    let average = (u32::from(r) + u32::from(g) + u32::from(b)) / 3;
    let step = (average.saturating_sub(3) / 10).min(23) as u8;
    let gray = 8 + 10 * step;
    if distance((gray, gray, gray)) < distance(cube) {
        Color::Indexed(232 + step)
    } else {
        Color::Indexed((16 + 36 * x + 6 * y + z) as u8)
    }
}

/// Ersetzt am Ende des Zeichnens die Farbnamen durch die Farbtöne der
/// Oberfläche. Mit 16 Farben bleibt alles, wie es ist.
pub(in crate::tui) fn apply(buffer: &mut Buffer, depth: ColorDepth) {
    let convert = |(r, g, b): Rgb| match depth {
        ColorDepth::Indexed => indexed((r, g, b)),
        _ => Color::Rgb(r, g, b),
    };
    if depth == ColorDepth::Basic {
        return;
    }
    for cell in &mut buffer.content {
        // Schwarz auf Cyan hieße hier dunkel auf dunkel.
        if cell.bg == Color::Cyan && cell.fg == Color::Black {
            cell.fg = Color::White;
        }
        if let Some(rgb) = foreground(cell.fg) {
            cell.fg = convert(rgb);
        }
        if let Some(rgb) = background(cell.bg) {
            cell.bg = convert(rgb);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn color_depth_follows_the_environment() {
        let depth = ColorDepth::from_values;
        assert_eq!(depth("truecolor", "xterm"), ColorDepth::True);
        assert_eq!(depth("", "xterm-256color"), ColorDepth::Indexed);
        assert_eq!(depth("", "linux"), ColorDepth::Basic);
    }

    #[test]
    fn names_become_shades_only_with_enough_colors() {
        let draw = |depth| {
            let mut buffer = Buffer::empty(Rect::new(0, 0, 2, 1));
            buffer[(0, 0)].set_style(highlight());
            apply(&mut buffer, depth);
            (buffer[(0, 0)].fg, buffer[(0, 0)].bg, buffer[(1, 0)].bg)
        };
        assert_eq!(
            draw(ColorDepth::Basic),
            (Color::Black, Color::Cyan, Color::Reset)
        );
        assert_eq!(
            draw(ColorDepth::True),
            (
                Color::Rgb(255, 255, 255),
                Color::Rgb(29, 58, 74),
                Color::Rgb(13, 17, 23)
            )
        );
        let (fg, bg, empty) = draw(ColorDepth::Indexed);
        assert_eq!(fg, Color::Indexed(231));
        assert_ne!(bg, empty, "Auswahl bleibt erkennbar");
        assert_eq!(
            gradient(Color::Green, Color::Red, 0.5, ColorDepth::Indexed),
            Color::Red
        );
    }
}

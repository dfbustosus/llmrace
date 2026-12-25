//! Studio dark-mode and 16-color ANSI palette plus buffer drawing primitives
//! for the live terminal UI.

use ratatui::{
    buffer::Buffer,
    layout::{Margin, Rect},
    style::{Color, Style, Stylize},
    text::{Line, Span},
    widgets::{Block, BorderType, Widget},
};

/// Studio colors (`web/src/styles/app.css`), or the terminal's own 16 colors
/// where truecolor is not advertised.
#[derive(Clone)]
pub(super) struct Palette {
    pub(super) bg: Color,
    pub(super) surface: Color,
    pub(super) track: Color,
    pub(super) border: Color,
    pub(super) ink: Color,
    pub(super) ink_2: Color,
    pub(super) muted: Color,
    pub(super) emerald: Color,
    pub(super) emerald_deep: Color,
    pub(super) amber: Color,
    pub(super) sky: Color,
    pub(super) blue: Color,
    pub(super) violet: Color,
    pub(super) rose: Color,
}

impl Palette {
    pub(super) const STUDIO: Self = Palette {
        bg: Color::Rgb(0x08, 0x09, 0x0d),
        surface: Color::Rgb(0x0f, 0x12, 0x19),
        track: Color::Rgb(0x1e, 0x24, 0x33),
        border: Color::Rgb(0x2a, 0x30, 0x3f),
        ink: Color::Rgb(0xf8, 0xfa, 0xfc),
        ink_2: Color::Rgb(0x94, 0xa3, 0xb8),
        muted: Color::Rgb(0x64, 0x74, 0x8b),
        emerald: Color::Rgb(0x34, 0xd3, 0x99),
        emerald_deep: Color::Rgb(0x05, 0x96, 0x69),
        amber: Color::Rgb(0xfb, 0xbf, 0x24),
        sky: Color::Rgb(0x38, 0xbd, 0xf8),
        blue: Color::Rgb(0x60, 0xa5, 0xfa),
        violet: Color::Rgb(0xa7, 0x8b, 0xfa),
        rose: Color::Rgb(0xfb, 0x71, 0x85),
    };

    pub(super) const ANSI: Self = Palette {
        bg: Color::Reset,
        surface: Color::Reset,
        track: Color::DarkGray,
        border: Color::DarkGray,
        ink: Color::Reset,
        ink_2: Color::Reset,
        muted: Color::DarkGray,
        emerald: Color::Green,
        emerald_deep: Color::Green,
        amber: Color::Yellow,
        sky: Color::Cyan,
        blue: Color::Blue,
        violet: Color::Magenta,
        rose: Color::Red,
    };

    pub(super) fn detect() -> Self {
        let truecolor = std::env::var_os("COLORTERM")
            .is_some_and(|v| v == "truecolor" || v == "24bit")
            || std::env::var_os("WT_SESSION").is_some();
        if truecolor {
            Self::STUDIO
        } else {
            Self::ANSI
        }
    }

    pub(super) fn chip(&self, text: &str, color: Color) -> Span<'static> {
        format!(" {text} ")
            .fg(color)
            .bg(mix(color, self.surface, 0.17))
    }

    /// Draws a titled surface and returns its padded content area.
    pub(super) fn panel(&self, area: Rect, title: &str, color: Color, buf: &mut Buffer) -> Rect {
        Block::bordered()
            .border_type(BorderType::Rounded)
            .border_style(Style::new().fg(self.border))
            .style(Style::new().bg(self.surface))
            .render(area, buf);
        let title = Line::from(vec![
            " ◆ ".fg(color),
            format!("{title} ").fg(self.ink).bold(),
        ]);
        put(area, 1, 0, title, buf);
        area.inner(Margin::new(2, 1))
    }
}

/// Blends two RGB colors; other colors cannot blend, so the stronger one wins.
pub(super) fn mix(top: Color, under: Color, alpha: f64) -> Color {
    match (top, under) {
        (Color::Rgb(r, g, b), Color::Rgb(x, y, z)) => {
            let ch = |a: u8, b: u8| (f64::from(a) * alpha + f64::from(b) * (1.0 - alpha)) as u8;
            Color::Rgb(ch(r, x), ch(g, y), ch(b, z))
        }
        _ if alpha >= 0.5 => top,
        _ => under,
    }
}

/// Formats a finite non-negative millisecond value, returning `"—"` for
/// non-finite or negative numbers so `NaN`/`inf` never reach the terminal.
pub(super) fn fmt_ms(ms: f64) -> String {
    if ms.is_finite() && ms >= 0.0 {
        format!("{ms:.0} ms")
    } else {
        "\u{2014}".to_string()
    }
}

pub(super) fn set(buf: &mut Buffer, x: u16, y: u16, symbol: &str, color: Color) {
    if let Some(cell) = buf.cell_mut((x, y)) {
        cell.set_symbol(symbol).set_fg(color);
    }
}

pub(super) fn put(area: Rect, x: u16, y: u16, line: Line, buf: &mut Buffer) {
    if x < area.width && y < area.height {
        buf.set_line(area.x + x, area.y + y, &line, area.width - x);
    }
}

pub(super) fn put_right(area: Rect, right: u16, y: u16, line: Line, buf: &mut Buffer) {
    let width = u16::try_from(line.width()).unwrap_or(u16::MAX);
    let x = area.width.saturating_sub(width.saturating_add(right));
    put(area, x, y, line, buf);
}

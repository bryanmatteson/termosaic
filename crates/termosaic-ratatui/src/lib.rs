//! Ratatui rendering for Termosaic styled documents.
//!
//! Termosaic lays out semantic documents; this crate converts the resulting
//! [`StyledLine`] values into `ratatui-core` text so any ratatui consumer — a
//! raw [`Buffer`](ratatui_core::buffer::Buffer), a `Paragraph`, or a hosting
//! shell such as a TurtleTap surface — can paint them without ANSI escapes.
//!
//! ```
//! use std::num::NonZeroU16;
//!
//! use ratatui_core::buffer::Buffer;
//! use ratatui_core::layout::Rect;
//! use ratatui_core::widgets::Widget;
//! use termosaic::{AnsiColor, Color, Doc, HumanLayoutOptions, Theme, TokenStyle, tokens};
//!
//! let theme = Theme::builder("demo")
//!     .rule(
//!         tokens::STATUS_SUCCESS,
//!         TokenStyle::bold(Color::Ansi(AnsiColor::Green)),
//!     )?
//!     .build()?;
//! let doc = Doc::token_text(tokens::STATUS_SUCCESS, "ready");
//! let lines = doc.render_styled(
//!     NonZeroU16::new(20).expect("non-zero"),
//!     &theme,
//!     HumanLayoutOptions::fast(),
//! )?;
//!
//! let area = Rect::new(0, 0, 20, 1);
//! let mut buffer = Buffer::empty(area);
//! termosaic_ratatui::to_text(&lines).render(area, &mut buffer);
//! assert_eq!(buffer.cell((0, 0)).expect("cell in area").symbol(), "r");
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
//!
//! Layout runs at a chosen column width in Termosaic; conversion here is
//! width-independent. Re-render the document when the target area's width
//! changes.

use ratatui_core::style::{Modifier, Style};
use ratatui_core::text::{Line, Span, Text};
use termosaic::{AnsiColor, Color, StyledLine, TokenStyle};

/// Converts a resolved Termosaic token style into a ratatui style.
///
/// RGB colors convert to [`ratatui_core::style::Color::Rgb`]; the ANSI
/// fallback carried by [`termosaic::Color::Rgb`] is not consulted because
/// color-depth policy belongs to the ratatui backend.
#[must_use]
pub fn to_style(style: TokenStyle) -> Style {
    let mut converted = Style::new();
    if let Some(foreground) = style.foreground {
        converted = converted.fg(to_color(foreground));
    }
    if style.bold {
        converted = converted.add_modifier(Modifier::BOLD);
    }
    if style.dim {
        converted = converted.add_modifier(Modifier::DIM);
    }
    if style.underline {
        converted = converted.add_modifier(Modifier::UNDERLINED);
    }
    converted
}

/// Converts a Termosaic terminal color into a ratatui color.
///
/// The 16 ANSI values map onto ratatui's names for the same escape codes:
/// normal white (SGR 37) is ratatui `Gray`, bright black is `DarkGray`, and
/// bright white is ratatui `White`.
#[must_use]
pub fn to_color(color: Color) -> ratatui_core::style::Color {
    use ratatui_core::style::Color as Ratatui;
    match color {
        Color::Ansi(color) => match color {
            AnsiColor::Black => Ratatui::Black,
            AnsiColor::Red => Ratatui::Red,
            AnsiColor::Green => Ratatui::Green,
            AnsiColor::Yellow => Ratatui::Yellow,
            AnsiColor::Blue => Ratatui::Blue,
            AnsiColor::Magenta => Ratatui::Magenta,
            AnsiColor::Cyan => Ratatui::Cyan,
            AnsiColor::White => Ratatui::Gray,
            AnsiColor::BrightBlack => Ratatui::DarkGray,
            AnsiColor::BrightRed => Ratatui::LightRed,
            AnsiColor::BrightGreen => Ratatui::LightGreen,
            AnsiColor::BrightYellow => Ratatui::LightYellow,
            AnsiColor::BrightBlue => Ratatui::LightBlue,
            AnsiColor::BrightMagenta => Ratatui::LightMagenta,
            AnsiColor::BrightCyan => Ratatui::LightCyan,
            AnsiColor::BrightWhite => Ratatui::White,
        },
        Color::Rgb {
            red, green, blue, ..
        } => Ratatui::Rgb(red, green, blue),
    }
}

/// Converts one styled line into a ratatui line, borrowing its text.
#[must_use]
pub fn to_line(line: &StyledLine) -> Line<'_> {
    Line::from(
        line.runs()
            .iter()
            .map(|run| Span::styled(run.text(), to_style(run.style())))
            .collect::<Vec<_>>(),
    )
}

/// Converts styled lines into ratatui text, borrowing their text.
#[must_use]
pub fn to_text(lines: &[StyledLine]) -> Text<'_> {
    Text::from(lines.iter().map(to_line).collect::<Vec<_>>())
}

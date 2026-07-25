//! Ratatui rendering for Termosaic styled documents.
//!
//! Termosaic lays out semantic documents; this crate converts the resulting
//! [`StyledLine`] values into `ratatui-core` text. A raw [`Buffer`], a
//! `Paragraph`, or another compatible host paints them without ANSI escapes.
//!
//! ```
//! use ratatui_core::buffer::Buffer;
//! use ratatui_core::layout::Rect;
//! use termosaic::{AnsiColor, Color, Doc, HumanLayoutOptions, Theme, TokenStyle, tokens};
//!
//! let theme = Theme::builder("demo")
//!     .rule(
//!         tokens::STATUS_SUCCESS,
//!         TokenStyle::bold(Color::Ansi(AnsiColor::Green)),
//!     )?
//!     .build()?;
//! let doc = Doc::token_text(tokens::STATUS_SUCCESS, "ready");
//!
//! let area = Rect::new(0, 0, 20, 1);
//! let mut buffer = Buffer::empty(area);
//! termosaic_ratatui::render_doc(
//!     &doc,
//!     &theme,
//!     HumanLayoutOptions::fast(),
//!     area,
//!     &mut buffer,
//! )?;
//! assert_eq!(buffer.cell((0, 0)).expect("cell in area").symbol(), "r");
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
//!
//! Layout runs at a chosen column width in Termosaic; conversion here is
//! width-independent. Re-render the document when the target area's width
//! changes. [`render_doc`] handles that common path directly; prepare the
//! document once and retain a [`RatatuiRenderer`] when painting it repeatedly.

use std::num::NonZeroU16;

use ratatui_core::buffer::Buffer;
use ratatui_core::layout::Rect;
use ratatui_core::style::{Modifier, Style};
use ratatui_core::text::{Line, Span, Text};
use ratatui_core::widgets::Widget;
use termosaic::{
    AnsiColor, AttrSet, Color, ColorDepth, Doc, HumanLayoutError, HumanLayoutOptions, PreparedDoc,
    ResolvedColor, StyledLine, StyledRenderWorkspace, Theme, TokenStyle,
};

pub use ratatui_core;

/// Converts Termosaic color and style policy for a Ratatui host.
///
/// Implement this trait when a host needs color quantization, palette
/// substitution, or another backend-owned policy. [`NativeStyleConverter`]
/// preserves Termosaic RGB values and maps ANSI colors by escape-code meaning.
pub trait StyleConverter {
    /// Converts one Termosaic color.
    fn color(&self, color: Color) -> ratatui_core::style::Color;

    /// Applies backend-owned attributes to a style under construction.
    ///
    /// Termosaic carries [`AttrSet`] without interpreting
    /// it. Override this to give a host's own attribute vocabulary — extra
    /// modifiers, reversed video, anything ratatui expresses that Termosaic's
    /// four core fields do not — an effect on the converted style. The default
    /// ignores every attribute, matching Termosaic's own writers.
    fn attrs(&self, _attrs: AttrSet, style: Style) -> Style {
        style
    }

    /// Converts one resolved token style.
    fn style(&self, style: TokenStyle) -> Style {
        let mut converted = Style::new();
        if let Some(foreground) = style.foreground {
            converted = converted.fg(self.color(foreground));
        }
        if let Some(background) = style.background {
            converted = converted.bg(self.color(background));
        }
        converted = self.attrs(style.attrs, converted);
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
}

/// Default one-to-one Termosaic-to-Ratatui style conversion.
#[derive(Clone, Copy, Debug, Default)]
pub struct NativeStyleConverter;

impl StyleConverter for NativeStyleConverter {
    fn color(&self, color: Color) -> ratatui_core::style::Color {
        native_color(color)
    }
}

/// Converts a resolved Termosaic token style into a ratatui style.
///
/// RGB colors convert to [`ratatui_core::style::Color::Rgb`]; the ANSI
/// fallback carried by [`termosaic::Color::Rgb`] is not consulted because
/// color-depth policy belongs to the ratatui backend. Backend-owned attributes
/// are ignored; use [`to_style_with`] with a converter that implements
/// [`StyleConverter::attrs`] to act on them.
#[must_use]
pub fn to_style(style: TokenStyle) -> Style {
    to_style_with(style, &NativeStyleConverter)
}

/// Converts a resolved token style through a host-supplied policy.
#[must_use]
pub fn to_style_with(style: TokenStyle, converter: &impl StyleConverter) -> Style {
    converter.style(style)
}

/// Converts a Termosaic terminal color into a ratatui color.
///
/// The 16 ANSI values map onto ratatui's names for the same escape codes:
/// normal white (SGR 37) is ratatui `Gray`, bright black is `DarkGray`, and
/// bright white is ratatui `White`.
#[must_use]
pub fn to_color(color: Color) -> ratatui_core::style::Color {
    NativeStyleConverter.color(color)
}

/// Converts a Termosaic color for a specific terminal color depth.
///
/// Truecolor preserves RGB values, 256-color terminals receive the nearest
/// xterm palette index, and 16-color terminals receive the portable fallback
/// carried by [`Color::Rgb`]. Direct ANSI colors retain their escape-code
/// meaning at every depth.
#[must_use]
pub fn to_color_at_depth(color: Color, depth: ColorDepth) -> ratatui_core::style::Color {
    use ratatui_core::style::Color as Ratatui;
    match color.resolve(depth) {
        ResolvedColor::Ansi(color) => native_color(Color::Ansi(color)),
        ResolvedColor::Indexed(index) => Ratatui::Indexed(index),
        ResolvedColor::Rgb { red, green, blue } => Ratatui::Rgb(red, green, blue),
    }
}

fn native_color(color: Color) -> ratatui_core::style::Color {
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
    to_line_with(line, &NativeStyleConverter)
}

/// Converts one styled line through a host-supplied style policy.
#[must_use]
pub fn to_line_with<'line>(
    line: &'line StyledLine,
    converter: &impl StyleConverter,
) -> Line<'line> {
    Line::from(
        line.runs()
            .iter()
            .map(|run| Span::styled(run.text(), converter.style(run.style())))
            .collect::<Vec<_>>(),
    )
}

/// Converts styled lines into ratatui text, borrowing their text.
#[must_use]
pub fn to_text(lines: &[StyledLine]) -> Text<'_> {
    to_text_with(lines, &NativeStyleConverter)
}

/// Converts styled lines through a host-supplied style policy.
#[must_use]
pub fn to_text_with<'lines>(
    lines: &'lines [StyledLine],
    converter: &impl StyleConverter,
) -> Text<'lines> {
    Text::from(
        lines
            .iter()
            .map(|line| to_line_with(line, converter))
            .collect::<Vec<_>>(),
    )
}

/// Retained Termosaic-to-Ratatui renderer for frame-driven hosts.
///
/// This renderer reuses Termosaic layout and styled-output storage and paints
/// spans directly into the buffer without constructing intermediate Ratatui
/// `Line` or `Text` vectors.
pub struct RatatuiRenderer<C = NativeStyleConverter> {
    styled: StyledRenderWorkspace,
    converter: C,
}

impl Default for RatatuiRenderer<NativeStyleConverter> {
    fn default() -> Self {
        Self::new()
    }
}

impl RatatuiRenderer<NativeStyleConverter> {
    /// Creates a renderer with native color conversion.
    pub fn new() -> Self {
        Self::with_converter(NativeStyleConverter)
    }
}

impl<C: StyleConverter> RatatuiRenderer<C> {
    /// Creates a renderer with host-supplied color and style policy.
    pub fn with_converter(converter: C) -> Self {
        Self {
            styled: StyledRenderWorkspace::new(),
            converter,
        }
    }

    /// Lays out and paints a prepared document at the target area's width.
    pub fn render_prepared_doc(
        &mut self,
        doc: &PreparedDoc,
        theme: &Theme,
        options: HumanLayoutOptions,
        area: Rect,
        buffer: &mut Buffer,
    ) -> Result<(), HumanLayoutError> {
        if area.is_empty() {
            return Ok(());
        }
        let width = NonZeroU16::new(area.width).expect("non-empty area width is non-zero");
        let lines = doc.render_styled_into(width, theme, options, &mut self.styled)?;
        paint_lines(lines, &self.converter, area, buffer);
        Ok(())
    }

    /// Releases all retained Termosaic rendering capacity.
    pub fn release_capacity(&mut self) {
        self.styled.release_capacity();
    }
}

/// Lays out and paints a document using the target area's current width.
///
/// Empty areas are a no-op. For documents rendered on multiple frames, call
/// [`Doc::prepare`] once and retain a [`RatatuiRenderer`] instead.
pub fn render_doc(
    doc: &Doc,
    theme: &Theme,
    options: HumanLayoutOptions,
    area: Rect,
    buffer: &mut Buffer,
) -> Result<(), HumanLayoutError> {
    let prepared = doc.prepare()?;
    render_prepared_doc(&prepared, theme, options, area, buffer)
}

/// Paints a prepared document using the target area's current width.
///
/// Creates a one-shot renderer. Resizable and frame-driven widgets retain a
/// [`RatatuiRenderer`] and call its
/// [`RatatuiRenderer::render_prepared_doc`] method instead. Empty areas are a
/// no-op.
pub fn render_prepared_doc(
    doc: &PreparedDoc,
    theme: &Theme,
    options: HumanLayoutOptions,
    area: Rect,
    buffer: &mut Buffer,
) -> Result<(), HumanLayoutError> {
    RatatuiRenderer::new().render_prepared_doc(doc, theme, options, area, buffer)
}

fn paint_lines(
    lines: &[StyledLine],
    converter: &impl StyleConverter,
    area: Rect,
    buffer: &mut Buffer,
) {
    for (row, line) in lines.iter().take(usize::from(area.height)).enumerate() {
        let y = area
            .y
            .saturating_add(u16::try_from(row).unwrap_or(u16::MAX));
        let mut x = area.x;
        for run in line.runs() {
            if x >= area.right() {
                break;
            }
            let span = Span::styled(run.text(), converter.style(run.style()));
            let span_width = u16::try_from(span.width()).unwrap_or(u16::MAX);
            span.render(Rect::new(x, y, area.right().saturating_sub(x), 1), buffer);
            x = x.saturating_add(span_width);
        }
    }
}

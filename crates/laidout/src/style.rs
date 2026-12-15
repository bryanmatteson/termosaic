//! Paint values for semantic annotations and borrowed text.
//!
//! Styles stay separate from geometry. A renderer can use a small palette ID,
//! its own copyable style, or the optional types here. Colors are opaque to
//! the kernel. Changes to font metrics require new advances from the host.

use std::ops::Range;

/// Fully resolved paint for a run. The application defines what a color means,
/// for example a palette index or a packed RGBA value.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct TextStyle<C = u32> {
    /// Ink color, or the destination's default.
    pub foreground: Option<C>,
    /// Fill color, or the destination's default.
    pub background: Option<C>,
    /// Request bold glyphs.
    pub bold: bool,
    /// Request italic glyphs.
    pub italic: bool,
    /// Draw an underline.
    pub underline: bool,
    /// Draw a line through the text.
    pub strikethrough: bool,
    /// Request reduced intensity.
    pub dim: bool,
}

impl<C> Default for TextStyle<C> {
    fn default() -> Self {
        Self {
            foreground: None,
            background: None,
            bold: false,
            italic: false,
            underline: false,
            strikethrough: false,
            dim: false,
        }
    }
}

/// How a nested style updates an optional property of its parent.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub enum StyleValue<T> {
    /// Keep the parent's value.
    #[default]
    Inherit,
    /// Supply an explicit value.
    Set(T),
    /// Restore the destination's default.
    Clear,
}

impl<T> StyleValue<T> {
    fn apply(self, inherited: Option<T>) -> Option<T> {
        match self {
            Self::Inherit => inherited,
            Self::Set(value) => Some(value),
            Self::Clear => None,
        }
    }
}

/// A partial update to a [`TextStyle`]. An absent flag inherits its parent.
/// Explicit `Some(false)` disables an inherited flag.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct StylePatch<C = u32> {
    /// Ink color override.
    pub foreground: StyleValue<C>,
    /// Fill color override.
    pub background: StyleValue<C>,
    /// Bold override.
    pub bold: Option<bool>,
    /// Italic override.
    pub italic: Option<bool>,
    /// Underline override.
    pub underline: Option<bool>,
    /// Strikethrough override.
    pub strikethrough: Option<bool>,
    /// Intensity override.
    pub dim: Option<bool>,
}

impl<C> Default for StylePatch<C> {
    fn default() -> Self {
        Self {
            foreground: StyleValue::Inherit,
            background: StyleValue::Inherit,
            bold: None,
            italic: None,
            underline: None,
            strikethrough: None,
            dim: None,
        }
    }
}

impl<C> StylePatch<C> {
    /// Apply this update to a resolved parent style.
    pub fn apply(self, parent: TextStyle<C>) -> TextStyle<C> {
        TextStyle {
            foreground: self.foreground.apply(parent.foreground),
            background: self.background.apply(parent.background),
            bold: self.bold.unwrap_or(parent.bold),
            italic: self.italic.unwrap_or(parent.italic),
            underline: self.underline.unwrap_or(parent.underline),
            strikethrough: self.strikethrough.unwrap_or(parent.strikethrough),
            dim: self.dim.unwrap_or(parent.dim),
        }
    }
}

/// One nonempty range of original UTF-8 bytes in a [paragraph](crate::Paragraph).
/// Use sorted, disjoint ranges at grapheme boundaries. Uncovered text uses the
/// base style. A span may cross any number of visual or physical lines.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct StyleSpan<S> {
    /// Half-open range in the unmodified input.
    pub range: Range<usize>,
    /// Fully resolved paint value or palette key.
    pub style: S,
}

impl<S> StyleSpan<S> {
    /// Associate a source range with a style.
    pub const fn new(range: Range<usize>, style: S) -> Self {
        Self { range, style }
    }
}

/// Reusable source and style buffer. Append styled fragments while building
/// content, or materialize a structured frame for shaping as contiguous text.
/// Adjacent equal styles coalesce. Keep fragment boundaries with different
/// styles on extended grapheme boundaries.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct StyledText<S> {
    text: String,
    spans: Vec<StyleSpan<S>>,
}

impl<S> Default for StyledText<S> {
    fn default() -> Self {
        Self::with_capacity(0, 0)
    }
}

impl<S> StyledText<S> {
    /// Reserve bytes and style changes outside the frame loop.
    pub fn with_capacity(bytes: usize, spans: usize) -> Self {
        Self {
            text: String::with_capacity(bytes),
            spans: Vec::with_capacity(spans),
        }
    }

    /// Concatenated UTF-8, including any generated line breaks and spaces.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// Resolved byte ranges, in source order.
    pub fn spans(&self) -> &[StyleSpan<S>] {
        &self.spans
    }

    /// Discard previous contents while retaining both allocations.
    pub fn clear(&mut self) {
        self.text.clear();
        self.spans.clear();
    }
}

impl<S: PartialEq> StyledText<S> {
    fn finish_span(&mut self, start: usize, style: S) {
        if self.text.len() == start {
            return;
        }
        if let Some(last) = self.spans.last_mut().filter(|span| span.style == style) {
            last.range.end = self.text.len();
        } else {
            self.spans
                .push(StyleSpan::new(start..self.text.len(), style));
        }
    }

    /// Append a fragment. This grows storage only when capacity is exceeded.
    pub fn push(&mut self, text: &str, style: S) {
        let start = self.text.len();
        self.text.push_str(text);
        self.finish_span(start, style);
    }

    /// Replace the contents with a styled frame, including each selected
    /// break's style. Byte offsets agree with the frame's rendered UTF-8.
    /// Use `WrapMode::NoWrap` to retain the formatter's line choices.
    pub fn set_frame<A>(&mut self, frame: &crate::StyledFrame<'_, A, S>)
    where
        S: Copy,
    {
        self.clear();
        self.text.reserve(frame.frame().byte_len());
        for line in frame.lines(0..frame.frame().line_count()) {
            let start = self.text.len();
            if line.index() > 0 {
                self.text.push('\n');
            }
            self.text
                .extend(std::iter::repeat_n(' ', line.indent() as usize));
            self.finish_span(start, line.break_style());
            for run in line.runs() {
                self.push(run.text(), run.style());
            }
        }
    }
}

pub(crate) fn validate_spans<S>(
    len: usize,
    spans: &[StyleSpan<S>],
    boundary: impl Fn(usize) -> bool,
) -> Result<(), crate::TextError> {
    let mut previous = 0;
    for (index, span) in spans.iter().enumerate() {
        let Range { start, end } = span.range;
        if start < previous
            || start >= end
            || end > len
            || (start != previous && !boundary(start))
            || !boundary(end)
        {
            return Err(crate::TextError::InvalidStyleSpan { index, start, end });
        }
        previous = end;
    }
    Ok(())
}

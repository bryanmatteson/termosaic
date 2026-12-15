//! Allocation-free layout for borrowed, changing text.
//!
//! Use one pair of slices per independently editable block. Measuring a
//! paragraph fills the cluster slice once. Reflow writes only line records.
//! Neither operation allocates, even on first use and failure.
//!
//! ```
//! use laidout::{ClusterSlot, IngestOptions, LineSlot, Paragraph, WrapMode};
//!
//! let mut clusters = [ClusterSlot::default(); 64];
//! let mut lines = [LineSlot::default(); 16];
//! let paragraph = Paragraph::new("Hi 👩🏽‍💻 team", IngestOptions::default(),
//!                                WrapMode::Unicode, &mut clusters)?;
//! let layout = paragraph.layout(5u32.try_into()?, &mut lines)?;
//! assert_eq!(layout.line(0).unwrap().text(), "Hi 👩🏽‍💻");
//! assert_eq!(layout.line(1).unwrap().text(), "team");
//! assert_eq!(layout.line(0).unwrap().hit_test(3).byte, 3);
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```

use std::num::NonZeroU32;
use std::ops::Range;

use crate::doc::measured_columns;
use crate::text::{hard_break, segments};
use crate::{IngestOptions, StyleSpan, TextBuffer, TextError, WrapMode};

/// Caller-provided storage for one extended grapheme, including a physical
/// line terminator. An input of N bytes needs at most N slots.
#[derive(Clone, Copy, Debug, Default)]
pub struct ClusterSlot {
    end: usize,
    // Cumulative source advance. A physical terminator resets this to zero.
    column: u32,
    space: bool,
    hard: bool,
    opportunity: bool,
    safe: bool,
}

/// Cached advance and wrapping constraint from a host shaper. For a
/// multi-grapheme ligature, distribute the total advance using the shaper's
/// caret positions and suppress breaks inside the ligature.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ClusterMetrics {
    /// Distance between consecutive logical caret stops in host units.
    pub advance: u32,
    /// Whether the wrapping policy may break after this grapheme.
    /// Physical line terminators remain mandatory.
    pub can_break_after: bool,
}

/// Caller-provided storage for one visual line, including an empty last line.
/// [`Paragraph::line_capacity`] gives a width-independent upper bound.
#[derive(Clone, Copy, Debug, Default)]
pub struct LineSlot {
    start: usize,
    end: usize,
    indent: u32,
    columns: u32,
}

#[cfg(feature = "typography")]
impl LineSlot {
    pub(crate) fn is_first(&self) -> bool {
        self.start == 0
    }
}

/// Borrowed text with cached grapheme boundaries, advances and break opportunities.
/// Coordinates are logical, in display columns or the host's integer advance units.
#[derive(Clone, Copy, Debug)]
pub struct Paragraph<'a, Styles = ()> {
    styles: Styles,
    source: &'a str,
    clusters: &'a [ClusterSlot],
    // Width change when the cluster is terminal, e.g. removing pair kerning.
    terminal: &'a [i32],
    line_capacity: usize,
    emergency: bool,
}

impl<'a> Paragraph<'a> {
    /// Measure a string directly into caller storage using Unicode widths.
    /// A failure may leave scratch entries written, but exposes no partial layout.
    pub fn new(
        source: &'a str,
        options: IngestOptions,
        wrap: WrapMode,
        storage: &'a mut [ClusterSlot],
    ) -> Result<Self, TextError> {
        Self::prepare(
            source,
            options.tab_width.into(),
            wrap,
            storage,
            |offset, text| {
                let advance = if text.len() == 1 {
                    1
                } else {
                    measured_columns(text, options.width_mode, offset)?
                };
                Ok(ClusterMetrics {
                    advance,
                    can_break_after: true,
                })
            },
        )
    }

    /// Use authoritative advances from a host shaper. The callback receives
    /// the source byte offset and complete grapheme once, excluding tabs and
    /// physical terminators. Supply tab stops in the same units as advances.
    /// For context-sensitive shaping, return advances from a shaped paragraph.
    pub fn with_measure(
        source: &'a str,
        options: IngestOptions,
        wrap: WrapMode,
        storage: &'a mut [ClusterSlot],
        mut measure: impl FnMut(usize, &str) -> u32,
    ) -> Result<Self, TextError> {
        Self::with_shaping(source, options, wrap, storage, |offset, text| {
            ClusterMetrics {
                advance: measure(offset, text),
                can_break_after: true,
            }
        })
    }

    /// Look up metrics from a contextually shaped paragraph. Shape across
    /// paint-only boundaries first. Then pass cached advances and safe break
    /// positions here and attach colors with [`Self::styled`]. Like
    /// [`Self::with_measure`], this calls the host once per ordinary grapheme.
    pub fn with_shaping(
        source: &'a str,
        options: IngestOptions,
        wrap: WrapMode,
        storage: &'a mut [ClusterSlot],
        metrics: impl FnMut(usize, &str) -> ClusterMetrics,
    ) -> Result<Self, TextError> {
        Self::with_tab_stops(source, options.tab_width.into(), wrap, storage, metrics)
    }

    /// Like [`Self::with_shaping`], with a full-width tab interval for
    /// fixed-point device units. Stops are relative to the physical line.
    pub fn with_tab_stops(
        source: &'a str,
        tab_width: NonZeroU32,
        wrap: WrapMode,
        storage: &'a mut [ClusterSlot],
        mut metrics: impl FnMut(usize, &str) -> ClusterMetrics,
    ) -> Result<Self, TextError> {
        Self::prepare(source, tab_width, wrap, storage, |offset, text| {
            Ok(metrics(offset, text))
        })
    }

    fn prepare(
        source: &'a str,
        tab_width: NonZeroU32,
        wrap: WrapMode,
        storage: &'a mut [ClusterSlot],
        mut measure: impl FnMut(usize, &str) -> Result<ClusterMetrics, TextError>,
    ) -> Result<Self, TextError> {
        let mut count = 0;
        let mut line_capacity = 1;
        let mut column = 0u32;
        let tab = tab_width.get();
        for (offset, text, mut opportunity) in segments(source, wrap) {
            let hard = hard_break(text);
            let mut safe = true;
            if count == storage.len() {
                return Err(full(TextBuffer::Clusters, count));
            }
            if hard {
                column = 0;
            } else {
                let advance = if text == "\t" {
                    tab - column % tab
                } else {
                    let character = text.chars().next().expect("nonempty grapheme");
                    if character.is_control() {
                        return Err(TextError::ControlCharacter {
                            character,
                            byte_offset: offset,
                        });
                    }
                    let metrics = measure(offset, text)?;
                    safe = metrics.can_break_after;
                    opportunity &= metrics.can_break_after;
                    metrics.advance
                };
                column = column
                    .checked_add(advance)
                    .ok_or(TextError::DisplayWidthOverflow {
                        byte_offset: offset,
                    })?;
            }
            storage[count] = ClusterSlot {
                end: offset + text.len(),
                column,
                space: matches!(text, " " | "\t"),
                hard,
                opportunity,
                safe,
            };
            count += 1;
            line_capacity += usize::from(hard || opportunity);
        }
        Ok(Self::measured(source, &storage[..count], line_capacity))
    }

    // Reborrow a retained measurement without storing a self-referential slice.
    pub(crate) fn measured(
        source: &'a str,
        clusters: &'a [ClusterSlot],
        line_capacity: usize,
    ) -> Self {
        Self {
            styles: (),
            source,
            clusters,
            terminal: &[],
            line_capacity,
            emergency: false,
        }
    }

    #[cfg(feature = "typography")]
    pub(crate) fn with_terminals(mut self, terminal: &'a [i32]) -> Self {
        debug_assert!(terminal.is_empty() || terminal.len() == self.clusters.len());
        self.terminal = terminal;
        self
    }

    /// Measure using a style-aware host callback. A single forward cursor
    /// supplies each grapheme's style, even across tabs and physical breaks.
    /// As with [`Self::with_measure`], a failure may follow some callbacks.
    pub fn with_styled_measure<S: Copy>(
        source: &'a str,
        options: IngestOptions,
        wrap: WrapMode,
        storage: &'a mut [ClusterSlot],
        base: S,
        spans: &'a [StyleSpan<S>],
        mut measure: impl FnMut(usize, &str, S) -> u32,
    ) -> Result<Paragraph<'a, TextStyles<'a, S>>, TextError> {
        let mut next = 0;
        let paragraph = Self::with_measure(source, options, wrap, storage, |offset, text| {
            while spans.get(next).is_some_and(|span| span.range.end <= offset) {
                next += 1;
            }
            let style = spans
                .get(next)
                .filter(|span| span.range.start <= offset)
                .map_or(base, |span| span.style);
            measure(offset, text, style)
        })?;
        paragraph.styled(base, spans)
    }
}

/// A validated, borrowed style map associated with one paragraph.
#[derive(Clone, Copy, Debug)]
pub struct TextStyles<'a, S> {
    base: S,
    spans: &'a [StyleSpan<S>],
}

impl<'a, Styles: Copy> Paragraph<'a, Styles> {
    /// Attach paint spans without measuring the text again. The original
    /// advances, break opportunities, and grapheme boundaries stay intact.
    /// Use [`Paragraph::with_styled_measure`] if a change affects advances.
    pub fn styled<'s, S: Copy>(
        &self,
        base: S,
        spans: &'s [StyleSpan<S>],
    ) -> Result<Paragraph<'a, TextStyles<'s, S>>, TextError> {
        let boundary = |byte| {
            // One cluster per byte implies all possible endpoints are valid.
            self.clusters.len() == self.source.len()
                || byte == 0
                || self
                    .clusters
                    .binary_search_by_key(&byte, |cluster| cluster.end)
                    .is_ok()
        };
        crate::style::validate_spans(self.source.len(), spans, boundary)?;
        Ok(Paragraph {
            styles: TextStyles { base, spans },
            source: self.source,
            clusters: self.clusters,
            terminal: self.terminal,
            line_capacity: self.line_capacity,
            emergency: self.emergency,
        })
    }

    /// Number of entries occupied in the supplied cluster buffer.
    pub fn cluster_count(&self) -> usize {
        self.clusters.len()
    }

    /// Sufficient line slots for every width, at most one plus the cluster count.
    pub fn line_capacity(&self) -> usize {
        if self.emergency {
            self.clusters.len() + 1
        } else {
            self.line_capacity
        }
    }

    /// Prefer the original wrapping policy. If a segment by itself cannot
    /// fit, break it at a safe grapheme instead. Even in this mode a shaper's
    /// prohibited boundaries and whole extended graphemes stay indivisible.
    /// Enabling this explicitly also permits overflow breaks with `NoWrap`.
    pub fn with_emergency_breaks(mut self, enabled: bool) -> Self {
        self.emergency = enabled;
        self
    }

    fn byte(&self, boundary: usize) -> usize {
        if boundary == 0 {
            0
        } else {
            self.clusters[boundary - 1].end
        }
    }

    fn column(&self, boundary: usize) -> u32 {
        if boundary == 0 {
            0
        } else {
            self.clusters[boundary - 1].column
        }
    }

    fn row_width(&self, start: usize, end: usize, indent: u32) -> u32 {
        let width = self.column(end) - self.column(start) + indent;
        if start < end && !self.terminal.is_empty() {
            width.saturating_add_signed(self.terminal[end - 1])
        } else {
            width
        }
    }

    // TextDocument shapes each physical line without its terminator. If
    // even the largest possible positive kerning correction fits, no wrap
    // candidate can overflow. Preserve the actual terminal width.
    #[cfg(feature = "typography")]
    pub(crate) fn single_line(&self, width: NonZeroU32, extra: u32) -> Option<LineSlot> {
        let end = self.clusters.len();
        (self.column(end).saturating_add(extra) <= width.get()).then(|| LineSlot {
            start: 0,
            end,
            indent: 0,
            columns: self.row_width(0, end, 0),
        })
    }

    #[cfg(feature = "typography")]
    pub(crate) fn indexed(
        &self,
        rows: &'a [LineSlot],
        anchor: usize,
        count: usize,
    ) -> Option<TextLayout<'a, Styles>> {
        if count == 0 {
            return None;
        }
        let start = if anchor == 0 {
            0
        } else {
            rows.binary_search_by_key(&anchor, |row| self.byte(row.start))
                .ok()?
        };
        let lines = &rows[start..rows.len().min(start.saturating_add(count))];
        Some(TextLayout {
            paragraph: *self,
            lines,
            max_columns: lines.iter().map(|l| l.columns).max().unwrap_or(0),
        })
    }

    /// Pack the longest fitting prefix at each line. A too-wide indivisible
    /// segment overflows intact. Leading source indentation is repeated on
    /// continuations. No segmentation or width callback runs during reflow.
    pub fn layout<'b>(
        &self,
        width: NonZeroU32,
        storage: &'b mut [LineSlot],
    ) -> Result<TextLayout<'b, Styles>, TextError>
    where
        'a: 'b,
    {
        let mut count = 0;
        let mut max_columns = 0;
        for line in self.wrap_slots(width, 0) {
            if count == storage.len() {
                return Err(full(TextBuffer::Lines, count));
            }
            storage[count] = line;
            count += 1;
            max_columns = max_columns.max(line.columns);
        }
        Ok(TextLayout {
            paragraph: *self,
            lines: &storage[..count],
            max_columns,
        })
    }

    /// All valid [`Self::lines_from`] anchors in source order, starting at
    /// zero. Build an index once if the host does not already maintain one.
    pub fn line_starts(&self) -> impl Iterator<Item = usize> + '_ {
        std::iter::once(0).chain(self.clusters.iter().filter(|c| c.hard).map(|c| c.end))
    }

    /// Index at most `storage.len()` rows starting at a physical line anchor.
    /// This bounds reflow to a viewport, keeping the rows available for
    /// repeated painting and interaction. Byte offsets remain absolute.
    /// Returns `None` for an invalid anchor or empty storage.
    pub fn layout_window<'b>(
        &self,
        width: NonZeroU32,
        byte: usize,
        storage: &'b mut [LineSlot],
    ) -> Option<TextLayout<'b, Styles>>
    where
        'a: 'b,
    {
        if storage.is_empty() {
            return None;
        }
        let mut max_columns = 0;
        let mut count = 0;
        for (dst, row) in storage.iter_mut().zip(self.lines_from(width, byte)?) {
            *dst = row.line;
            count += 1;
            max_columns = max_columns.max(row.columns());
        }
        Some(TextLayout {
            paragraph: *self,
            lines: &storage[..count],
            max_columns,
        })
    }

    /// Reflow only the visible portion of a document. Supply zero or the
    /// original byte immediately after a physical line terminator. Invalid
    /// anchors, including the middle of CRLF, return `None`. A trailing
    /// terminator exposes an empty final line.
    ///
    /// Keep source line starts in the editor's line index. Seeking is at most
    /// logarithmic. Use `.take(height)` to stop after the viewport, with at
    /// most one extra unbreakable segment of lookahead. No line buffer or
    /// earlier line traversal is required. Line and caret indices are relative
    /// to the anchor. Byte offsets remain absolute in the original text.
    pub fn lines_from(
        &self,
        width: NonZeroU32,
        byte: usize,
    ) -> Option<impl Iterator<Item = TextLine<'a, Styles>> + '_> {
        let start = if byte == 0 {
            0
        } else {
            let index = if self.clusters.len() == self.source.len() {
                byte - 1
            } else {
                self.clusters.binary_search_by_key(&byte, |c| c.end).ok()?
            };
            if !self.clusters.get(index)?.hard {
                return None;
            }
            index + 1
        };
        Some(
            self.wrap_slots(width, start)
                .enumerate()
                .map(|(index, line)| TextLine {
                    paragraph: *self,
                    index,
                    line,
                }),
        )
    }

    fn wrap_slots(
        &self,
        width: NonZeroU32,
        mut start: usize,
    ) -> impl Iterator<Item = LineSlot> + '_ {
        let mut scan = start..=self.clusters.len();
        let mut pending = None;
        let mut indent = 0;
        let mut hanging = None;
        let mut content_end = 0;
        let mut previous: Option<(LineSlot, usize)> = None;
        let mut fallback = None;
        // Test each candidate end once. The preceding opportunity already
        // records the end before discarded spaces and where to resume.
        std::iter::from_fn(move || {
            if let Some(line) = pending.take() {
                return Some(line);
            }
            for i in scan.by_ref() {
                let cluster = self.clusters.get(i);
                let hard = cluster.is_none_or(|c| c.hard);
                if let Some(c) = cluster {
                    if !c.space && !hard {
                        hanging.get_or_insert_with(|| self.column(i));
                        content_end = i + 1;
                    }
                    let emergency = self.emergency
                        && c.safe
                        && !c.space
                        && self
                            .clusters
                            .get(i + 1)
                            .is_some_and(|next| !next.hard && !next.space);
                    if !hard && ((!c.opportunity && !emergency) || hanging.is_none()) {
                        continue;
                    }
                }
                let end = if hard { i } else { content_end };
                let mut columns = self.row_width(start, end, indent);
                let mut wrapped = None;
                if columns > width.get() {
                    if let Some((line, resume)) = previous.take().or_else(|| fallback.take()) {
                        wrapped = Some(line);
                        start = resume;
                        indent = hanging.unwrap_or(0);
                        columns = self.row_width(start, end, indent);
                    }
                }
                let line = LineSlot {
                    start,
                    end,
                    indent,
                    columns,
                };
                if hard {
                    start = i + 1;
                    indent = 0;
                    hanging = None;
                    previous = None;
                    fallback = None;
                    // One physical terminator can finish two visual lines.
                    if let Some(soft) = wrapped {
                        pending = Some(line);
                        return Some(soft);
                    }
                    return Some(line);
                }
                if cluster.is_some_and(|c| c.opportunity) {
                    previous = Some((line, i + 1));
                    fallback = None;
                } else {
                    fallback = Some((line, i + 1));
                }
                if wrapped.is_some() {
                    return wrapped;
                }
            }
            None
        })
    }
}

fn full(buffer: TextBuffer, capacity: usize) -> TextError {
    TextError::BufferTooSmall {
        buffer,
        capacity,
        required: capacity + 1,
    }
}

/// Visual line index borrowing both input and caller storage.
#[derive(Clone, Copy, Debug)]
pub struct TextLayout<'a, Styles = ()> {
    paragraph: Paragraph<'a, Styles>,
    lines: &'a [LineSlot],
    max_columns: u32,
}

impl<'a, Styles: Copy> TextLayout<'a, Styles> {
    /// Recolor the same visual lines without rewrapping or remeasuring.
    pub fn styled<'s, S: Copy>(
        &self,
        base: S,
        spans: &'s [StyleSpan<S>],
    ) -> Result<TextLayout<'a, TextStyles<'s, S>>, TextError> {
        Ok(TextLayout {
            paragraph: self.paragraph.styled(base, spans)?,
            lines: self.lines,
            max_columns: self.max_columns,
        })
    }

    /// Number of visual lines, always at least one.
    pub fn line_count(&self) -> usize {
        self.lines.len()
    }

    /// Widest resulting line in the paragraph's advance units.
    pub fn max_columns(&self) -> u32 {
        self.max_columns
    }

    /// Look up one visual line in constant time.
    pub fn line(&self, index: usize) -> Option<TextLine<'a, Styles>> {
        Some(TextLine {
            paragraph: self.paragraph,
            index,
            line: *self.lines.get(index)?,
        })
    }

    /// Select a viewport without scanning preceding lines.
    pub fn lines(
        &self,
        range: Range<usize>,
    ) -> impl ExactSizeIterator<Item = TextLine<'a, Styles>> + DoubleEndedIterator + '_ {
        (range.start..range.end.min(self.lines.len())).map(|index| self.line(index).unwrap())
    }

    /// Locate an original byte in logarithmic time. Inside a grapheme the
    /// result snaps to its leading edge. Hidden spaces and hard terminators
    /// map to the preceding line end. Shared soft boundaries prefer the next line.
    /// A window accepts only bytes from the first row's start to the last
    /// row's visible end, inclusive.
    pub fn caret(&self, byte: usize) -> Option<Caret> {
        if byte > self.paragraph.byte(self.lines.last()?.end) {
            return None;
        }
        let index = self
            .lines
            .partition_point(|line| self.paragraph.byte(line.start) <= byte)
            .checked_sub(1)?;
        let line = self.line(index)?;
        let offset = line.slots().partition_point(|cluster| cluster.end <= byte);
        Some(line.position(line.line.start + offset))
    }
}

/// Logical caret location at a cluster boundary in the original source.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Caret {
    /// Source UTF-8 byte offset.
    pub byte: usize,
    /// Zero-based visual line.
    pub line: usize,
    /// Advance from the start of this visual line.
    pub column: u32,
}

/// One borrowed visual line of a [`TextLayout`].
#[derive(Clone, Copy, Debug)]
pub struct TextLine<'a, Styles = ()> {
    paragraph: Paragraph<'a, Styles>,
    index: usize,
    line: LineSlot,
}

impl<'a, Styles: Copy> TextLine<'a, Styles> {
    pub(crate) fn source(&self) -> &'a str {
        self.paragraph.source
    }
    /// Zero-based visual line number.
    pub fn index(&self) -> usize {
        self.index
    }

    #[cfg(feature = "typography")]
    pub(crate) fn slot(&self) -> LineSlot {
        self.line
    }

    /// Width including generated continuation indentation.
    pub fn columns(&self) -> u32 {
        self.line.columns
    }

    /// Generated indentation. The first line's explicit indentation is source text.
    pub fn indent(&self) -> u32 {
        self.line.indent
    }

    /// Original byte range excluding hidden break spaces and line terminators.
    pub fn byte_range(&self) -> Range<usize> {
        self.paragraph.byte(self.line.start)..self.paragraph.byte(self.line.end)
    }

    /// Original, unmodified source slice. Tabs retain their source byte.
    pub fn text(&self) -> &'a str {
        &self.paragraph.source[self.byte_range()]
    }

    fn slots(&self) -> &'a [ClusterSlot] {
        &self.paragraph.clusters[self.line.start..self.line.end]
    }

    fn position(&self, boundary: usize) -> Caret {
        Caret {
            byte: self.paragraph.byte(boundary),
            line: self.index,
            column: if boundary == self.line.end {
                self.line.columns
            } else {
                self.paragraph.column(boundary) - self.paragraph.column(self.line.start)
                    + self.line.indent
            },
        }
    }

    #[cfg(feature = "typography")]
    pub(crate) fn shared_end(&self) -> bool {
        self.paragraph
            .clusters
            .get(self.line.end)
            .is_some_and(|c| !c.hard && !c.space)
    }

    #[cfg(feature = "typography")]
    pub(crate) fn boundary(&self, index: usize) -> Caret {
        self.position(self.line.start + index)
    }

    #[cfg(feature = "typography")]
    pub(crate) fn intersecting(&self, range: Range<u32>) -> Range<usize> {
        let len = self.line.end - self.line.start;
        // Search boundaries directly. The last one may have a different
        // advance than the same cluster in the middle of a line.
        let lower = |column: u32, inclusive: bool| {
            let (mut lo, mut hi) = (0, len);
            while lo < hi {
                let mid = lo + (hi - lo) / 2;
                let pos = self.boundary(mid + usize::from(inclusive)).column;
                if pos < column {
                    lo = mid + 1;
                } else {
                    hi = mid;
                }
            }
            lo
        };
        lower(range.start, true)..lower(range.end, false)
    }

    /// Nearest caret in logarithmic time. Ties go to the trailing edge.
    /// Clicks in the margin clamp to this line's first or last caret.
    pub fn hit_test(&self, column: u32) -> Caret {
        if column <= self.line.indent {
            return self.position(self.line.start);
        }
        if column >= self.line.columns {
            return self.position(self.line.end);
        }
        let offset = column - self.line.indent;
        let base = self.paragraph.column(self.line.start);
        let i = self.line.start
            + self.slots()[..self.slots().len() - 1]
                .partition_point(|cluster| cluster.column - base <= offset);
        let before = self.position(i);
        let after = self.position(i + 1);
        if column - before.column >= after.column - column {
            after
        } else {
            before
        }
    }

    /// Iterate cached positions without remeasuring the source. A tab is a
    /// single cluster with its expanded advance.
    pub fn clusters(
        &self,
    ) -> impl ExactSizeIterator<Item = PositionedCluster<'a>> + DoubleEndedIterator + '_ {
        (self.line.start..self.line.end).map(|i| {
            let start = self.position(i);
            let end = self.position(i + 1);
            PositionedCluster {
                text: &self.paragraph.source[start.byte..end.byte],
                byte: start.byte,
                column: start.column,
                advance: end.column - start.column,
            }
        })
    }
}

/// One original extended grapheme with its position on a visual line.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PositionedCluster<'a> {
    /// The entire grapheme, borrowed directly from the source.
    pub text: &'a str,
    /// Original UTF-8 byte offset.
    pub byte: usize,
    /// Starting column on the visual line.
    pub column: u32,
    /// Cached advance in the paragraph's units.
    pub advance: u32,
}

/// A style interval clipped to a visual line. Original tabs are preserved.
/// The cached advance covers the entire interval, including expanded tabs.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct StyledTextRun<'a, S> {
    /// Borrowed input, excluding hidden spaces and line terminators.
    pub text: &'a str,
    /// Original byte offset of the first grapheme.
    pub byte: usize,
    /// Horizontal position on the visual line.
    pub column: u32,
    /// Measured width in the same units as [`TextLine::columns`].
    pub advance: u32,
    /// Paint value or palette key for the entire interval.
    pub style: S,
}

impl<'a, S: Copy> TextLine<'a, TextStyles<'_, S>> {
    /// Iterate styled source slices and intervening base-style gaps. Seeks
    /// directly to the first visible span. No per-grapheme scan is needed.
    /// Generated continuation indentation is geometry, outside the input.
    pub fn runs(&self) -> impl Iterator<Item = StyledTextRun<'a, S>> + '_ {
        let TextStyles { base, spans } = self.paragraph.styles;
        let mut cursor = self.line.start;
        let mut start = self.position(cursor);
        let limit = self.paragraph.byte(self.line.end);
        let mut next = spans.partition_point(|span| span.range.end <= start.byte);
        std::iter::from_fn(move || {
            if start.byte == limit {
                return None;
            }
            let (style, end) = match spans.get(next) {
                Some(span) if span.range.start <= start.byte => {
                    next += 1;
                    (span.style, span.range.end.min(limit))
                }
                Some(span) => (base, span.range.start.min(limit)),
                None => (base, limit),
            };
            // Validated endpoints let us skip the interior of long spans.
            cursor = if end == limit {
                self.line.end
            } else if self.paragraph.source.len() == self.paragraph.clusters.len() {
                end
            } else {
                cursor
                    + self.paragraph.clusters[cursor..self.line.end]
                        .partition_point(|cluster| cluster.end <= end)
            };
            let finish = self.position(cursor);
            let run = StyledTextRun {
                text: &self.paragraph.source[start.byte..end],
                byte: start.byte,
                column: start.column,
                advance: finish.column - start.column,
                style,
            };
            start = finish;
            Some(run)
        })
    }
}

//! Retained, line-indexed layouts for interactive renderers.
//!
//! Build a frame with [`Renderer::frame`](crate::Renderer::frame), then call
//! [`Renderer::update_frame`](crate::Renderer::update_frame) on resize or edit.
//! A frame owns its prepared handle and indexes. It never borrows the solver,
//! copies strings, or requires an annotation to implement `Clone`.

use std::ops::Range;

use crate::kernel::{walk_plan, PlanEvent, RenderWorkspace};
use crate::{
    AnnotationId, AnnotationSpan, PreparedDoc, RenderError, RenderOptions, RenderSummary,
    ReserveError, SpanId, TextBuffer, TextError, TextId, WorkspaceMode, WorkspaceResource,
};

/// A selected layout that can be shared with a paint thread independently of
/// the renderer. All byte offsets refer to the corresponding rendered UTF-8.
pub struct LayoutFrame<A = u32> {
    prepared: PreparedDoc<A>,
    options: RenderOptions,
    summary: RenderSummary,
    pub(crate) storage: FrameStorage,
}

impl<A> LayoutFrame<A> {
    /// True for the same immutable preparation (including clones) and all
    /// the same options. Comparing document identity takes constant time.
    pub fn matches(&self, prepared: &PreparedDoc<A>, options: RenderOptions) -> bool {
        self.options == options && self.prepared.same_document(prepared)
    }

    /// Prepared document whose text and annotation IDs are used in this frame.
    pub fn prepared(&self) -> &PreparedDoc<A> {
        &self.prepared
    }

    /// Options used to select this layout.
    pub fn options(&self) -> RenderOptions {
        self.options
    }

    /// Cost and solver counters of the solve that produced this frame.
    pub fn summary(&self) -> RenderSummary {
        self.summary
    }

    /// Total rendered byte length, including newlines and generated indentation.
    pub fn byte_len(&self) -> usize {
        self.storage.bytes
    }

    /// Number of lines, including a final empty line after a trailing newline.
    pub fn line_count(&self) -> usize {
        self.storage.lines.len()
    }

    /// Width of the widest line, including indentation.
    pub fn max_columns(&self) -> u32 {
        self.storage.max_columns
    }

    /// All structural annotation spans in opening order, including empty spans.
    pub fn spans(&self) -> &[AnnotationSpan] {
        &self.storage.spans
    }

    /// Iterate over structural spans paired with their application values.
    pub fn resolved_spans(&self) -> impl ExactSizeIterator<Item = (&AnnotationSpan, &A)> {
        self.spans().iter().map(|span| {
            (
                span,
                self.prepared.0.annotations[span.annotation.0 as usize].as_ref(),
            )
        })
    }

    /// Resolve nested semantic annotations into a caller-owned style table.
    ///
    /// The callback receives the resolved parent style and the current token
    /// exactly once per selected span, including empty spans. Sharing a token
    /// under different parents preserves each occurrence's inherited style.
    /// Unannotated runs use `base`. The returned view borrows this frame and the
    /// table together, preventing stale style lookups across layout updates.
    ///
    /// Supply `self.spans().len()` slots, or reserve
    /// [`PreparedBounds::spans_upper`](crate::PreparedBounds::spans_upper)
    /// slots once for all widths. An undersized slice is left untouched.
    pub fn styled<'a, S: Copy>(
        &'a self,
        base: S,
        storage: &'a mut [S],
        mut resolve: impl FnMut(S, &'a A) -> S,
    ) -> Result<StyledFrame<'a, A, S>, TextError> {
        let required = self.spans().len();
        let capacity = storage.len();
        let slots = storage
            .get_mut(..required)
            .ok_or(TextError::BufferTooSmall {
                buffer: TextBuffer::Styles,
                capacity,
                required,
            })?;
        for (i, (span, token)) in self.resolved_spans().enumerate() {
            // Spans are stored in opening order. Every parent precedes its children.
            let parent = span.parent.map_or(base, |id| slots[id.index()]);
            slots[i] = resolve(parent, token);
        }
        Ok(StyledFrame {
            frame: self,
            styles: SpanStyles { base, slots },
        })
    }

    /// Look up one zero-based line in constant time.
    pub fn line(&self, index: usize) -> Option<FrameLine<'_, A>> {
        self.storage.lines.get(index)?;
        Some(FrameLine {
            frame: self,
            index,
            styles: (),
        })
    }

    /// Iterate a half-open viewport without visiting earlier lines. Out-of-range
    /// ends are clipped. An empty or reversed range yields no lines.
    pub fn lines(
        &self,
        visible: Range<usize>,
    ) -> impl ExactSizeIterator<Item = FrameLine<'_, A>> + DoubleEndedIterator {
        (visible.start..visible.end.min(self.line_count())).map(|index| FrameLine {
            frame: self,
            index,
            styles: (),
        })
    }

    /// Find the line containing a byte offset in logarithmic time. A newline
    /// belongs to the preceding line. EOF belongs to the last line.
    pub fn line_at_byte(&self, offset: usize) -> Option<FrameLine<'_, A>> {
        if offset > self.byte_len() {
            return None;
        }
        let end = self
            .storage
            .lines
            .partition_point(|line| line.start <= offset);
        self.line(end - 1)
    }

    fn annotations(&self, mut current: Option<SpanId>) -> impl Iterator<Item = (AnnotationId, &A)> {
        std::iter::from_fn(move || {
            let span = &self.storage.spans[current?.index()];
            current = span.parent;
            Some((
                span.annotation,
                self.prepared.0.annotations[span.annotation.0 as usize].as_ref(),
            ))
        })
    }
}

/// Resolved paint values for a single frame. Access them through
/// [`StyledFrame`], [`FrameLine::break_style`] and [`PositionedRun::style`].
#[derive(Clone, Copy)]
pub struct SpanStyles<'a, S> {
    base: S,
    slots: &'a [S],
}

impl<S: Copy> SpanStyles<'_, S> {
    fn get(&self, span: Option<SpanId>) -> S {
        span.map_or(self.base, |id| self.slots[id.index()])
    }
}

/// Paint-ready view of a frame. Retain this view when scrolling to reuse
/// resolved styles. A theme change only requires another [`LayoutFrame::styled`].
pub struct StyledFrame<'a, A, S> {
    frame: &'a LayoutFrame<A>,
    styles: SpanStyles<'a, S>,
}

impl<'a, A, S: Copy> StyledFrame<'a, A, S> {
    /// The immutable geometry underlying this view.
    pub fn frame(&self) -> &'a LayoutFrame<A> {
        self.frame
    }

    /// Look up a styled visual line in constant time.
    pub fn line(&self, index: usize) -> Option<FrameLine<'a, A, SpanStyles<'a, S>>> {
        self.frame.storage.lines.get(index)?;
        Some(FrameLine {
            frame: self.frame,
            index,
            styles: self.styles,
        })
    }

    /// Visit only the requested rows, with constant-time style lookup per run.
    pub fn lines(
        &self,
        visible: Range<usize>,
    ) -> impl ExactSizeIterator<Item = FrameLine<'a, A, SpanStyles<'a, S>>> + DoubleEndedIterator
    {
        let frame = self.frame;
        let styles = self.styles;
        (visible.start..visible.end.min(frame.line_count())).map(move |index| FrameLine {
            frame,
            index,
            styles,
        })
    }
}

/// Borrowed geometry and draw runs for one selected line.
pub struct FrameLine<'a, A, Styles = ()> {
    frame: &'a LayoutFrame<A>,
    index: usize,
    styles: Styles,
}

impl<A, S: Copy> FrameLine<'_, A, SpanStyles<'_, S>> {
    /// Paint for the preceding newline and any generated indentation.
    pub fn break_style(&self) -> S {
        self.styles.get(self.record().break_span)
    }
}

impl<'a, A, Styles: Copy> FrameLine<'a, A, Styles> {
    fn record(&self) -> &'a LineRecord {
        &self.frame.storage.lines[self.index]
    }

    /// Zero-based line number in the entire frame.
    pub fn index(&self) -> usize {
        self.index
    }

    /// Width including generated indentation, in the document's column units.
    pub fn columns(&self) -> u32 {
        self.record().columns
    }

    /// Generated leading spaces. Explicit whitespace is a normal text run.
    pub fn indent(&self) -> u32 {
        self.record().indent
    }

    /// Innermost structural span of the preceding break and generated
    /// indentation. Index this in a host's resolved style table, just as
    /// for [positioned text](PositionedRun::span).
    pub fn break_span(&self) -> Option<SpanId> {
        self.record().break_span
    }

    /// Annotations on the preceding newline and generated indentation,
    /// innermost first. The first line has none.
    pub fn break_annotations(&self) -> impl Iterator<Item = (AnnotationId, &'a A)> {
        self.frame.annotations(self.record().break_span)
    }

    /// Rendered byte range including indentation and excluding the newline.
    pub fn byte_range(&self) -> Range<usize> {
        let end = self
            .frame
            .storage
            .lines
            .get(self.index + 1)
            .map_or(self.frame.byte_len(), |next| next.start - 1);
        self.record().start..end
    }

    fn records(&self) -> &'a [RunRecord] {
        let storage = &self.frame.storage;
        let end = storage
            .lines
            .get(self.index + 1)
            .map_or(storage.runs.len(), |next| next.first_run);
        &storage.runs[self.record().first_run..end]
    }

    /// Iterate text in logical order. Generated indentation is represented
    /// by the first run's column and [`Self::indent`], without a string of spaces.
    pub fn runs(
        &self,
    ) -> impl ExactSizeIterator<Item = PositionedRun<'a, A, Styles>> + DoubleEndedIterator {
        let frame = self.frame;
        let styles = self.styles;
        self.records().iter().map(move |record| PositionedRun {
            frame,
            record,
            styles,
        })
    }

    /// Cull a horizontal viewport in logarithmic time, returning whole runs
    /// that intersect it. Zero-width text is included at its starting column.
    pub fn runs_in(
        &self,
        visible: Range<u32>,
    ) -> impl ExactSizeIterator<Item = PositionedRun<'a, A, Styles>> + DoubleEndedIterator {
        let frame = self.frame;
        let styles = self.styles;
        let records = self.records();
        let end = records.partition_point(|run| run.column < visible.end);
        let mut start = records[..end].partition_point(|run| run.column < visible.start);
        if start > 0 && !visible.is_empty() {
            let left = &records[start - 1];
            if left.column + frame.prepared.0.texts[left.text.index()].display_width > visible.start
            {
                start -= 1;
            }
        }
        records[start..end].iter().map(move |record| PositionedRun {
            frame,
            record,
            styles,
        })
    }

    /// Look up a text run by absolute rendered byte offset. Generated spaces
    /// and newline bytes have no run. The offset may be inside a UTF-8 scalar.
    pub fn run_at_byte(&self, offset: usize) -> Option<PositionedRun<'a, A, Styles>> {
        let range = self.byte_range();
        if offset < range.start + self.indent() as usize || offset >= range.end {
            return None;
        }
        let records = self.records();
        let end = records.partition_point(|run| run.start <= offset);
        Some(PositionedRun {
            frame: self.frame,
            record: &records[end - 1],
            styles: self.styles,
        })
    }

    /// Find the run covering a display column by binary search. Returns `None`
    /// in generated indentation or past the line. Zero-width runs occupy no
    /// columns. A host shaper can use the local offset for glyph-level picking.
    pub fn hit_test(&self, column: u32) -> Option<PositionedRun<'a, A, Styles>> {
        if column < self.indent() || column >= self.columns() {
            return None;
        }
        let records = self.records();
        let end = records.partition_point(|run| run.column <= column);
        Some(PositionedRun {
            frame: self.frame,
            record: &records[end - 1],
            styles: self.styles,
        })
    }
}

/// A text occurrence with authoritative horizontal placement. Text IDs are
/// dense within a preparation and can index a host's shaped-run cache.
pub struct PositionedRun<'a, A, Styles = ()> {
    frame: &'a LayoutFrame<A>,
    record: &'a RunRecord,
    styles: Styles,
}

impl<A, S: Copy> PositionedRun<'_, A, SpanStyles<'_, S>> {
    /// Return the fully resolved style in O(1), independent of nesting depth.
    pub fn style(&self) -> S {
        self.styles.get(self.record.span)
    }
}

impl<'a, A, Styles> PositionedRun<'a, A, Styles> {
    /// The innermost semantic token, if this run is annotated.
    pub fn token(&self) -> Option<&'a A> {
        let span = &self.frame.storage.spans[self.record.span?.index()];
        Some(self.frame.prepared.0.annotations[span.annotation.0 as usize].as_ref())
    }

    /// ID of the interned text and advance in [`PreparedDoc::texts`].
    pub fn text_id(&self) -> TextId {
        self.record.text
    }

    /// Borrow the original prepared string without copying.
    pub fn text(&self) -> &'a str {
        &self.frame.prepared.0.texts[self.record.text.index()].value
    }

    /// Column at the left edge of this logical run.
    pub fn column(&self) -> u32 {
        self.record.column
    }

    /// Stored advance, including any host measurement override.
    pub fn columns(&self) -> u32 {
        self.frame.prepared.0.texts[self.record.text.index()].display_width
    }

    /// Range in rendered UTF-8, independent of display width.
    pub fn byte_range(&self) -> Range<usize> {
        self.record.start..self.record.start + self.text().len()
    }

    /// Index of the innermost structural span, if present.
    pub fn span(&self) -> Option<SpanId> {
        self.record.span
    }

    /// Resolve active annotations from innermost to outermost in O(depth).
    pub fn annotations(&self) -> impl Iterator<Item = (AnnotationId, &'a A)> {
        self.frame.annotations(self.span())
    }
}

struct RunRecord {
    start: usize,
    column: u32,
    text: TextId,
    span: Option<SpanId>,
}

#[derive(Default)]
struct LineRecord {
    first_run: usize,
    start: usize,
    columns: u32,
    indent: u32,
    break_span: Option<SpanId>,
}

#[derive(Default)]
pub(crate) struct FrameStorage {
    lines: Vec<LineRecord>,
    runs: Vec<RunRecord>,
    spans: Vec<AnnotationSpan>,
    bytes: usize,
    max_columns: u32,
}

impl FrameStorage {
    pub(crate) fn reserve(&mut self, bounds: crate::PreparedBounds) -> Result<(), ReserveError> {
        fn reserve<T>(
            storage: &mut Vec<T>,
            requested: usize,
            resource: WorkspaceResource,
        ) -> Result<(), ReserveError> {
            storage
                .try_reserve_exact(requested.saturating_sub(storage.len()))
                .map_err(|source| ReserveError::Allocation {
                    resource,
                    requested,
                    source,
                })
        }
        reserve(
            &mut self.lines,
            bounds.line_count_upper(),
            WorkspaceResource::FrameLines,
        )?;
        // Each pair of text leaves needs a concat in the selected plan.
        reserve(
            &mut self.runs,
            bounds.single_plan_nodes_upper().div_ceil(2),
            WorkspaceResource::FrameRuns,
        )?;
        reserve(
            &mut self.spans,
            bounds.spans_upper(),
            WorkspaceResource::FrameSpans,
        )
    }

    pub(crate) fn build<A>(
        &mut self,
        prepared: &PreparedDoc<A>,
        options: RenderOptions,
        workspace: &mut RenderWorkspace,
    ) -> Result<LayoutFrame<A>, RenderError> {
        let mode = workspace.mode();
        let layout = crate::solve_into(prepared, options, workspace)?;
        let summary = RenderSummary {
            cost: layout.cost(),
            stats: layout.stats(),
        };
        let mut span = None;
        self.lines.clear();
        self.runs.clear();
        self.spans.clear();
        self.bytes = 0;
        self.max_columns = 0;
        let mut line = LineRecord::default();
        let buffers = FrameBuffers {
            mode,
            stats: summary.stats,
        };
        walk_plan(layout, |event| {
            match event {
                PlanEvent::Enter(annotation) => {
                    let id = SpanId::from_index(self.spans.len(), summary.stats)?;
                    buffers.push(
                        &mut self.spans,
                        WorkspaceResource::FrameSpans,
                        AnnotationSpan {
                            annotation,
                            range: self.bytes..self.bytes,
                            parent: span,
                        },
                    )?;
                    span = Some(id);
                }
                PlanEvent::Exit(_) => {
                    let open = &mut self.spans[span.expect("balanced annotation events").index()];
                    open.range.end = self.bytes;
                    span = open.parent;
                }
                PlanEvent::Text(text) => {
                    let run = &prepared.0.texts[text.index()];
                    if run.byte_len != 0 || run.display_width != 0 {
                        buffers.push(
                            &mut self.runs,
                            WorkspaceResource::FrameRuns,
                            RunRecord {
                                start: self.bytes,
                                column: line.columns,
                                text,
                                span,
                            },
                        )?;
                    }
                    self.bytes += run.byte_len;
                    line.columns = line
                        .columns
                        .checked_add(run.display_width)
                        .ok_or(RenderError::CostDomainViolation)?;
                }
                PlanEvent::Newline(indent) => {
                    self.max_columns = self.max_columns.max(line.columns);
                    buffers.push(
                        &mut self.lines,
                        WorkspaceResource::FrameLines,
                        std::mem::take(&mut line),
                    )?;
                    line = LineRecord {
                        start: self.bytes + 1,
                        first_run: self.runs.len(),
                        indent,
                        columns: indent,
                        break_span: span,
                    };
                    self.bytes = line.start + indent as usize;
                }
                PlanEvent::Penalty(_) => {}
            }
            Ok(())
        })?;
        self.max_columns = self.max_columns.max(line.columns);
        buffers.push(&mut self.lines, WorkspaceResource::FrameLines, line)?;
        Ok(LayoutFrame {
            prepared: prepared.clone(),
            options,
            summary,
            storage: std::mem::take(self),
        })
    }
}

struct FrameBuffers {
    mode: WorkspaceMode,
    stats: crate::SolveStats,
}

impl FrameBuffers {
    fn push<T>(
        &self,
        vec: &mut Vec<T>,
        resource: WorkspaceResource,
        value: T,
    ) -> Result<(), RenderError> {
        if vec.len() == vec.capacity() {
            let capacity = vec.capacity();
            let required = capacity + 1;
            if self.mode == WorkspaceMode::Fixed {
                return Err(RenderError::WorkspaceExhausted {
                    resource,
                    capacity,
                    required,
                    stats: self.stats,
                });
            }
            vec.try_reserve(1)
                .map_err(|source| RenderError::WorkspaceGrowthFailed {
                    resource,
                    capacity,
                    required,
                    stats: self.stats,
                    source,
                })?;
        }
        vec.push(value);
        Ok(())
    }
}

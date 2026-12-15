//! Paragraph-local edits and allocation-free views over them.
use super::*;
use crate::StyledText;

#[derive(Clone)]
struct Section {
    start: usize,
    text: Arc<ShapedText<'static>>,
    ending: &'static str,
    ending_style: Style,
}

impl Section {
    fn end(&self) -> usize {
        self.start + self.text.text().len() + self.ending.len()
    }

    fn append(&self, dst: &mut StyledText<Style>, bytes: Range<usize>) -> Result<(), TypesetError> {
        let text = self.text.text();
        let local = bytes.start - self.start..bytes.end - self.start;
        let start = local.start.min(text.len());
        let end = local.end.min(text.len());
        let part = text
            .get(start..end)
            .ok_or_else(|| TypesetError::InvalidEdit(bytes.clone()))?;
        for (i, ch) in part.char_indices() {
            let cell = self.text.map[start + i] as usize;
            dst.push(&part[i..i + ch.len_utf8()], self.text.cells[cell].style);
        }
        let tail = local.start.saturating_sub(text.len())..local.end.saturating_sub(text.len());
        dst.push(
            self.ending
                .get(tail)
                .ok_or(TypesetError::InvalidEdit(bytes))?,
            self.ending_style,
        );
        Ok(())
    }
}

/// An owned editable document. Each physical line is an independent shaping
/// block. Edits prepare only the affected blocks on a worker. Old blocks and
/// their shared glyphs survive edits elsewhere, including insertions above them.
/// Keep using the same font stack throughout the lifetime of a document.
///
/// Cloning a document takes one reference to the immutable line index. Send
/// that snapshot to a worker for [editing](Self::prepare_edit) while the
/// current version stays readable on the render thread.
#[derive(Clone)]
pub struct TextDocument<'o> {
    sections: Arc<Vec<Section>>,
    options: TypesetOptions<'o>,
    base: Style,
}

/// Worker-prepared replacement tied to one exact document revision.
/// Load the changed blocks into the glyph atlas before publication.
pub struct PreparedEdit {
    base: Arc<Vec<Section>>,
    next: Arc<Vec<Section>>,
    changed: Range<usize>,
}

impl PreparedEdit {
    /// Physical line range in the proposed revision.
    pub fn changed_lines(&self) -> Range<usize> {
        self.changed.clone()
    }

    /// Only the newly shaped blocks. All other glyphs retain their keys.
    pub fn changed_blocks(&self) -> impl ExactSizeIterator<Item = &ShapedText<'static>> {
        self.next[self.changed.clone()]
            .iter()
            .map(|s| s.text.as_ref())
    }
}

impl<'o> TextDocument<'o> {
    /// Copy source into independent blocks. Styles use absolute source bytes.
    pub fn new(
        fonts: &mut FontSystem<'_>,
        text: &str,
        options: TypesetOptions<'o>,
        base: Style,
        spans: &[StyleSpan<Style>],
    ) -> Result<Self, TypesetError> {
        let doc = Self {
            sections: Arc::default(),
            options,
            base,
        };
        let mut next = 0;
        // Validate both endpoints against the original grapheme stream,
        // including CRLF and style ranges spanning several paragraphs.
        let mut boundaries = segments(text, WrapMode::NoWrap)
            .map(|(i, _, _)| i)
            .chain(std::iter::once(text.len()))
            .peekable();
        for (index, span) in spans.iter().enumerate() {
            let Range { start, end } = span.range;
            let mut valid = start >= next && start < end && end <= text.len();
            for at in [start, end] {
                while boundaries.next_if(|&i| i < at).is_some() {}
                valid &= boundaries.peek().copied() == Some(at);
            }
            if !valid {
                return Err(TextError::InvalidStyleSpan { index, start, end }.into());
            }
            next = end;
        }
        let sections = doc.prepare(fonts, text, spans, true)?;
        Ok(Self {
            sections: Arc::new(sections),
            ..doc
        })
    }

    fn prepare(
        &self,
        fonts: &mut FontSystem<'_>,
        text: &str,
        mut spans: &[StyleSpan<Style>],
        final_block: bool,
    ) -> Result<Vec<Section>, TypesetError> {
        let mut sections = Vec::new();
        let mut start = 0;
        let mut line = StyledText::default();
        let mut push =
            |line: &StyledText<Style>, start, ending, ending_style| -> Result<(), TypesetError> {
                let text = fonts.shape_owned(
                    line.text().to_owned(),
                    self.options,
                    self.base,
                    line.spans(),
                )?;
                sections.push(Section {
                    start,
                    text: Arc::new(text),
                    ending,
                    ending_style,
                });
                Ok(())
            };
        for (byte, g, _) in segments(text, WrapMode::NoWrap) {
            let style = style_at(byte, self.base, &mut spans);
            // Re-segmentation after an edit may join old and new characters.
            // The first scalar owns the paint of the combined grapheme.
            let ending = match g {
                "\n" => "\n",
                "\r" => "\r",
                "\r\n" => "\r\n",
                "\u{85}" => "\u{85}",
                "\u{2028}" => "\u{2028}",
                "\u{2029}" => "\u{2029}",
                _ => {
                    line.push(g, style);
                    continue;
                }
            };
            push(&line, start, ending, style)?;
            line.clear();
            start = byte + g.len();
        }
        if final_block || start < text.len() {
            push(&line, start, "", self.base)?;
        }
        Ok(sections)
    }

    /// Byte length of all text, including the original terminators.
    pub fn byte_len(&self) -> usize {
        self.sections.last().map_or(0, Section::end)
    }

    /// Number of physical lines, including the empty row after a final newline.
    pub fn line_count(&self) -> usize {
        self.sections.len()
    }

    /// Index of the physical line containing a byte. A terminator belongs to
    /// the preceding line. End of input belongs to the last line.
    pub fn line_at_byte(&self, byte: usize) -> Option<usize> {
        if byte > self.byte_len() {
            return None;
        }
        self.sections
            .partition_point(|line| line.start <= byte)
            .checked_sub(1)
    }

    /// Source byte offset of a physical line.
    pub fn line_start(&self, index: usize) -> Option<usize> {
        self.sections.get(index).map(|line| line.start)
    }

    /// A prepared line without its terminator. Its internal offsets are local.
    pub fn block(&self, index: usize) -> Option<&ShapedText<'static>> {
        self.sections.get(index).map(|line| line.text.as_ref())
    }

    /// Reconstruct the original UTF-8, including mixed line endings.
    pub fn write_to(&self, output: &mut impl std::fmt::Write) -> std::fmt::Result {
        for section in self.sections.iter() {
            output.write_str(section.text.text())?;
            output.write_str(section.ending)?;
        }
        Ok(())
    }

    /// Prepare a replacement without blocking readers. The worker allocates
    /// a new line index, reusing the shaped text of every unchanged line.
    /// For a series of synchronous changes, [replace](Self::replace) can
    /// instead reuse a uniquely owned index.
    pub fn prepare_edit(
        &self,
        fonts: &mut FontSystem<'_>,
        bytes: Range<usize>,
        inserted: &str,
        style: Style,
    ) -> Result<PreparedEdit, TypesetError> {
        let mut next = self.clone();
        let changed = next.replace(fonts, bytes, inserted, style)?;
        Ok(PreparedEdit {
            base: self.sections.clone(),
            next: next.sections,
            changed,
        })
    }

    /// Publish a ready revision in constant time without allocating or
    /// releasing storage. A stale or foreign edit is returned unchanged.
    /// Retain the result on both paths and drop it off the frame thread.
    pub fn publish(&mut self, edit: PreparedEdit) -> Result<Self, PreparedEdit> {
        if !Arc::ptr_eq(&self.sections, &edit.base) {
            return Err(edit);
        }
        Ok(Self {
            sections: std::mem::replace(&mut self.sections, edit.next),
            options: self.options,
            base: self.base,
        })
    }

    /// Replace logical UTF-8 bytes with one styled fragment. Returns the range
    /// of newly shaped physical lines. Invalid edits leave the document intact.
    /// Context is recomputed for both sides of a join, including bidi levels,
    /// ligatures, grapheme boundaries and CRLF. This worker operation allocates.
    pub fn replace(
        &mut self,
        fonts: &mut FontSystem<'_>,
        bytes: Range<usize>,
        inserted: &str,
        style: Style,
    ) -> Result<Range<usize>, TypesetError> {
        if bytes.start > bytes.end || bytes.end > self.byte_len() {
            return Err(TypesetError::InvalidEdit(bytes));
        }
        let mut first = self.line_at_byte(bytes.start).unwrap();
        let last = self.line_at_byte(bytes.end).unwrap();
        if first > 0
            && bytes.start == self.sections[first].start
            && self.sections[first - 1].ending == "\r"
        {
            first -= 1;
        }
        let start = self.sections[first].start;
        let end = self.sections[last].end();
        let mut buffer = StyledText::default();
        for section in &self.sections[first..=last] {
            if section.start < bytes.start {
                section.append(&mut buffer, section.start..section.end().min(bytes.start))?;
            } else {
                break;
            }
        }
        buffer.push(inserted, style);
        self.sections[last].append(&mut buffer, bytes.end..end)?;
        let mut updated = self.prepare(
            fonts,
            buffer.text(),
            buffer.spans(),
            last + 1 == self.sections.len(),
        )?;
        for block in &mut updated {
            block.start += start;
        }
        let next = first + updated.len();
        // A snapshot may still be on screen. Build its successor in a
        // single allocation and never clone lines the edit will discard.
        let sections = if let Some(index) = Arc::get_mut(&mut self.sections) {
            index.splice(first..=last, updated);
            index
        } else {
            let suffix = &self.sections[last + 1..];
            let mut index = Vec::with_capacity(next + suffix.len());
            index.extend_from_slice(&self.sections[..first]);
            index.extend(updated);
            index.extend_from_slice(suffix);
            self.sections = Arc::new(index);
            Arc::get_mut(&mut self.sections).unwrap()
        };
        if buffer.text().len() != end - start {
            for block in &mut sections[next..] {
                block.start = block.start - (end - start) + buffer.text().len();
            }
        }
        Ok(first..next)
    }

    /// Index at most one visual row per supplied slot, beginning at a physical
    /// line. All source positions returned by the window are document-relative.
    pub fn layout_window<'a>(
        &'a self,
        width: NonZeroU32,
        first: usize,
        rows: &'a mut [LineSlot],
    ) -> Option<DocumentWindow<'a>> {
        if first >= self.sections.len() || rows.is_empty() {
            return None;
        }
        let sections = &self.sections[first..];
        let units = width.saturating_mul(NonZeroU32::new(64).unwrap());
        let mut count = 0;
        for section in sections {
            let block = &section.text;
            let paragraph = block.paragraph();
            if let Some(slot) = block
                .physical
                .first()
                .copied()
                .or_else(|| paragraph.single_line(units, block.max_terminal_extra))
            {
                rows[count] = slot;
                count += 1;
            } else {
                for (dst, line) in rows[count..]
                    .iter_mut()
                    .zip(paragraph.lines_from(units, 0)?)
                {
                    *dst = line.slot();
                    count += 1;
                }
            }
            if count == rows.len() {
                break;
            }
        }
        Some(DocumentWindow {
            sections,
            width,
            rows: &rows[..count],
        })
    }
}

/// A viewport of an editable document. Row indices and pixels start at the
/// window origin. Selections, carets and draw commands use absolute bytes.
pub struct DocumentWindow<'a> {
    sections: &'a [Section],
    width: NonZeroU32,
    rows: &'a [LineSlot],
}

struct OffsetTarget<'a, T>(&'a mut T, usize);
impl<T: PaintTarget> PaintTarget for OffsetTarget<'_, T> {
    fn fill(&mut self, rect: Rect, color: Color) {
        self.0.fill(rect, color);
    }
    fn glyph(&mut self, mut glyph: GlyphDraw<'_>) {
        glyph.bytes.start += self.1;
        glyph.bytes.end += self.1;
        self.0.glyph(glyph);
    }
}

impl<'a> DocumentWindow<'a> {
    fn layouts(&self) -> impl Iterator<Item = (usize, usize, i32, PixelLayout<'a>)> + '_ {
        let mut remaining = self.rows;
        let mut y = 0i32;
        let mut index = 0;
        self.sections.iter().map_while(move |section| {
            if remaining.is_empty() {
                return None;
            }
            let n = remaining[1..]
                .iter()
                .position(LineSlot::is_first)
                .map_or(remaining.len(), |i| i + 1);
            let (rows, rest) = remaining.split_at(n);
            remaining = rest;
            let block = section.text.as_ref();
            let layout = PixelLayout {
                block,
                layout: block.paragraph().indexed(rows, 0, n).unwrap(),
                width: self.width.get().saturating_mul(64),
                align: Align::Start,
            };
            let item = (section.start, index, y, layout);
            index += n;
            y = row_y(n, block.metrics.height, y);
            Some(item)
        })
    }

    /// Number of visual rows indexed by this window.
    pub fn line_count(&self) -> usize {
        self.rows.len()
    }

    /// Sufficient visual storage for all rows in this window.
    pub fn visual_capacity(&self) -> usize {
        self.layouts()
            .map(|(_, _, _, layout)| layout.visual_capacity())
            .max()
            .unwrap_or(0)
    }

    /// Map viewport-local pixels to an absolute document caret.
    pub fn hit_test(&self, point: [i32; 2], scratch: &mut [VisualSlot]) -> Result<Hit, TextError> {
        let mut layouts = self.layouts().peekable();
        while let Some((start, row, y, view)) = layouts.next() {
            let local = point[1].saturating_sub(y);
            if local < 0 || (local as u64) < view.height() || layouts.peek().is_none() {
                let mut hit = view.hit_test([point[0], local], scratch)?;
                hit.byte += start;
                hit.line += row;
                hit.position[1] = hit.position[1].saturating_add(y);
                return Ok(hit);
            }
        }
        unreachable!("a window contains at least one row")
    }

    /// Paint using absolute document byte offsets. Only visible rows need
    /// scratch. An insufficient buffer leaves the destination untouched.
    /// All backgrounds and selections precede the ink of every block. This
    /// preserves marks and descenders across tightly spaced physical lines.
    pub fn paint(
        &self,
        target: &mut impl PaintTarget,
        options: &PaintOptions,
        scratch: &mut [VisualSlot],
    ) -> Result<(), TextError> {
        if options.clip.is_empty() {
            return Ok(());
        }
        let mut local = options.clone();
        let mut backgrounds = false;
        let mut required = 0;
        for (_, _, y, view) in self.layouts() {
            local.origin[1] = options.origin[1].saturating_add(y);
            let rows = view.visible(&local);
            if !rows.is_empty() {
                backgrounds |= view.block.backgrounds;
                required = required.max(view.required(rows));
            }
        }
        check_scratch(required, scratch)?;

        let mut cursor = None;
        for underlay in [true, false] {
            if underlay && !backgrounds && options.selection.is_none() {
                continue;
            }
            for ((start, _, y, view), section) in self.layouts().zip(self.sections) {
                let end = start + view.block.text().len();
                if underlay
                    && !view.block.backgrounds
                    && options
                        .selection
                        .as_ref()
                        .is_none_or(|sel| sel.bytes.start >= end || sel.bytes.end <= start)
                {
                    continue;
                }
                local.origin[1] = options.origin[1].saturating_add(y);
                let rows = view.visible(&local);
                if rows.is_empty() {
                    continue;
                }
                if underlay {
                    if let (Some(sel), Some(original)) = (&mut local.selection, &options.selection)
                    {
                        sel.bytes = original.bytes.start.saturating_sub(start)
                            ..original.bytes.end.saturating_sub(start);
                    }
                } else if let Some(c) = options
                    .cursor
                    .filter(|c| c.byte >= start && (c.byte == end || c.byte < section.end()))
                {
                    // A byte inside CRLF or a multibyte terminator denotes
                    // the preceding line end, just as in a single block.
                    local.cursor = Some(paint::Cursor {
                        byte: c.byte.min(end) - start,
                        ..c
                    });
                    cursor = view.cursor(&rows, &local, scratch)?;
                }
                view.paint_layer(
                    &mut OffsetTarget(target, start),
                    &local,
                    scratch,
                    rows,
                    underlay,
                )?;
            }
        }
        if let Some((rect, color)) = cursor {
            fill(target, options.clip, rect, color);
        }
        Ok(())
    }
}

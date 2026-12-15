//! Width-independent line indexes. Only long lines with directional runs
//! need a separate permutation. Ordinary long lines use the prefix advances.

use super::*;

pub(super) struct OrderedRow {
    start: usize,
    slots: Box<[VisualSlot]>,
    // Logical grapheme ordinal -> visual ordinal, for O(1) caret lookup.
    inverse: Box<[u32]>,
}

impl OrderedRow {
    pub(super) fn caret(
        &self,
        block: &ShapedText<'_>,
        line: &TextLine<'_>,
        byte: usize,
        affinity: Affinity,
    ) -> crate::Caret {
        let bytes = line.byte_range();
        let trailing = byte == bytes.end
            || (affinity == Affinity::Upstream
                && byte > bytes.start
                && block.map[byte] != block.map[byte - 1]);
        let logical = block.map[byte - usize::from(trailing)] - block.map[self.start];
        self.slots[self.inverse[logical as usize] as usize].edge(line.index(), trailing)
    }
}

impl ShapedText<'_> {
    pub(super) fn index_rows(&mut self, wrap: WrapMode) -> Result<(), TextError> {
        self.linear = self.bidi.simple(0..self.text().len());
        if wrap != WrapMode::NoWrap {
            return Ok(());
        }
        let mut rows = vec![LineSlot::default(); self.line_capacity];
        let layout = self.paragraph().layout(NonZeroU32::MAX, &mut rows)?;
        let mut ordered = Vec::new();
        if !self.linear {
            for row in layout.lines(0..layout.line_count()) {
                let bytes = row.byte_range();
                let n = row.clusters().len();
                if n <= self.batch || self.bidi.simple(bytes.clone()) {
                    continue;
                }
                let mut slots = vec![VisualSlot::default(); n].into_boxed_slice();
                row.visual(&self.bidi, &mut slots)?;
                let mut inverse = vec![0; n].into_boxed_slice();
                for (i, slot) in slots.iter().enumerate() {
                    let ordinal = self.map[slot.byte_range().start] - self.map[bytes.start];
                    inverse[ordinal as usize] = i as u32;
                }
                ordered.push(OrderedRow {
                    start: bytes.start,
                    slots,
                    inverse,
                });
            }
        }
        self.physical = rows;
        self.reordered = ordered;
        Ok(())
    }

    pub(super) fn ordered(&self, line: &TextLine<'_>) -> Option<&OrderedRow> {
        if self.reordered.is_empty() || line.clusters().len() <= self.batch {
            return None;
        }
        let i = self
            .reordered
            .binary_search_by_key(&line.byte_range().start, |r| r.start)
            .ok()?;
        Some(&self.reordered[i])
    }

    pub(super) fn direct(&self, line: &TextLine<'_>) -> bool {
        line.clusters().len() > self.batch && (self.linear || !self.physical.is_empty())
    }

    pub(super) fn required(&self, line: &TextLine<'_>) -> usize {
        if self.ordered(line).is_some() {
            0
        } else if self.direct(line) {
            self.batch
        } else {
            line.clusters().len()
        }
    }

    pub(super) fn indexed_hit(
        &self,
        line: &TextLine<'_>,
        column: u32,
    ) -> Option<(crate::Caret, Affinity)> {
        if let Some(row) = self.ordered(line) {
            return Some(
                line.cached_visual(&row.slots)
                    .hit_test_with_affinity(column),
            );
        }
        if !self.linear && !self.direct(line) {
            return None;
        }
        let hit = line.hit_test(column);
        let bytes = line.byte_range();
        // A click in generated hanging indentation belongs to the leading
        // edge of this line, even at a byte shared with the previous row.
        let affinity = if hit.byte != bytes.start && (column < hit.column || hit.byte == bytes.end)
        {
            Affinity::Upstream
        } else {
            Affinity::Downstream
        };
        Some((hit, affinity))
    }

    fn group_cells(&self, byte: usize) -> Range<usize> {
        let ordinal = self.map[byte] as usize;
        if let Some(id) = self.cells[ordinal].group {
            let bytes = &self.groups[id as usize].bytes;
            self.map[bytes.start] as usize..self.map[bytes.end - 1] as usize + 1
        } else {
            ordinal..ordinal + 1
        }
    }
}

impl<T: PaintTarget> Row<'_, T> {
    fn horizontal_clip(&self) -> Range<u32> {
        let [left, right] = self.block.overhang;
        let unit = |x: i64| (x * 64 - self.x).clamp(0, i64::from(u32::MAX)) as u32;
        unit(i64::from(self.options.clip.left) - i64::from(right))
            ..unit(i64::from(self.options.clip.right) + i64::from(left))
    }

    fn draw(&mut self, visual: &VisualLine<'_, '_>, underlay: bool) {
        if underlay {
            self.background(visual);
        } else {
            self.foreground(visual);
        }
    }

    pub(super) fn draw_line(
        &mut self,
        line: &TextLine<'_>,
        underlay: bool,
        scratch: &mut [VisualSlot],
    ) -> Result<(), TextError> {
        let block = self.block;
        if !block.direct(line) {
            if block.linear {
                self.draw(
                    &line.linear_visual(0..line.clusters().len(), scratch),
                    underlay,
                );
            } else {
                self.draw(&line.visual(&block.bidi, scratch)?, underlay);
            }
            return Ok(());
        }
        let clip = self.horizontal_clip();
        if clip.is_empty() {
            return Ok(());
        }
        if let Some(row) = block.ordered(line) {
            let slots = &row.slots;
            let mut start = slots.partition_point(|s| s.columns().end < clip.start);
            let mut end = slots.partition_point(|s| s.columns().start < clip.end);
            if start >= end {
                return Ok(());
            }
            // Never start or stop in the middle of a colored ligature.
            let same = |i: usize| {
                let a = block.cell(&slots[i - 1]).group;
                a.is_some() && a == block.cell(&slots[i]).group
            };
            while start > 0 && same(start) {
                start -= 1;
            }
            while end < slots.len() && same(end) {
                end += 1;
            }
            self.draw(&line.cached_visual(&slots[start..end]), underlay);
        } else {
            let range = line.intersecting(clip);
            if range.is_empty() {
                return Ok(());
            }
            let first = block.map[line.byte_range().start] as usize;
            let bounds = |index: usize| block.group_cells(line.boundary(index).byte);
            let mut start = bounds(range.start).start - first;
            let limit = bounds(range.end - 1).end - first;
            while start < limit {
                let mut end = limit.min(start + block.batch);
                if end < limit {
                    end = bounds(end).start - first;
                }
                // The batch size covers the largest group in the block.
                debug_assert!(start < end);
                self.draw(&line.linear_visual(start..end, scratch), underlay);
                start = end;
            }
        }
        Ok(())
    }
}

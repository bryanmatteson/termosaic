//! Bidirectional placement, visual caret movement and selection.
//!
//! The `bidi` feature resolves paragraph levels once, outside painting. A host with its
//! own bidi engine can skip that step and use [`TextLine::visual_with_levels`].
//! Both paths reuse the same per-line storage, in display columns or measured
//! integer advances. Reordering moves whole graphemes, never individual bytes.

use std::ops::Range;

#[cfg(feature = "bidi")]
use unicode_bidi::{BidiClass, BidiInfo, Level, ParagraphInfo};

use crate::{Caret, TextBuffer, TextError, TextLine};

/// Direction of a shaping run or an explicit paragraph base.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Direction {
    /// Logical advances proceed to the right.
    LeftToRight,
    /// Logical advances proceed to the left.
    RightToLeft,
}

/// Which adjacent grapheme owns a caret at a directional boundary.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Affinity {
    /// Trailing edge of the preceding logical grapheme.
    Upstream,
    /// Leading edge of the following logical grapheme.
    Downstream,
}

/// Width-independent Unicode bidi analysis of an immutable source string.
/// Construction allocates. Retain the analysis across paints and resizes.
#[cfg(feature = "bidi")]
pub struct Bidi<'a> {
    text: std::borrow::Cow<'a, str>,
    original_classes: Vec<BidiClass>,
    levels: Vec<Level>,
    paragraphs: Vec<ParagraphInfo>,
}

#[cfg(feature = "bidi")]
impl<'a> Bidi<'a> {
    /// Resolve levels for the entire input. `None` infers the base separately
    /// for each paragraph. Supply the same source slice used for layout.
    pub fn new(source: &'a str, base: Option<Direction>) -> Self {
        Self::from_text(source.into(), base)
    }

    pub(crate) fn from_text(text: std::borrow::Cow<'a, str>, base: Option<Direction>) -> Self {
        let level = base.map(|d| match d {
            Direction::LeftToRight => Level::ltr(),
            Direction::RightToLeft => Level::rtl(),
        });
        let BidiInfo {
            original_classes,
            levels,
            paragraphs,
            ..
        } = BidiInfo::new(&text, level);
        Self {
            text,
            original_classes,
            levels,
            paragraphs,
        }
    }

    /// The original UTF-8 that owns these levels.
    pub fn text(&self) -> &str {
        &self.text
    }

    #[cfg(feature = "typography")]
    pub(crate) fn simple(&self, bytes: Range<usize>) -> bool {
        self.levels[bytes.clone()].iter().all(Level::is_ltr)
            && self.base_direction(bytes.start) != Some(Direction::RightToLeft)
    }

    /// Resolved embedding level at a source byte before line breaking.
    pub fn level(&self, byte: usize) -> Option<u8> {
        self.levels.get(byte).map(Level::number)
    }

    /// Base direction of the Unicode paragraph containing this source byte.
    pub fn base_direction(&self, byte: usize) -> Option<Direction> {
        let index = self.paragraphs.partition_point(|p| p.range.end <= byte);
        let para = self.paragraphs.get(index)?;
        Some(if para.level.is_rtl() {
            Direction::RightToLeft
        } else {
            Direction::LeftToRight
        })
    }

    // UAX #9 L1 is specific to the wrapped line. Do not clone the paragraph's
    // levels or re-run bidi analysis when the width changes.
    fn reset_line(&self, slots: &mut [VisualSlot]) {
        use BidiClass::*;
        let Some(first) = slots.first() else { return };
        let para = self
            .paragraphs
            .partition_point(|p| p.range.end <= first.byte);
        let base = self.paragraphs[para].level.number();
        let mut previous = base;
        let mut trailing = 0;
        for i in 0..slots.len() {
            match self.original_classes[slots[i].byte] {
                B | S => {
                    for slot in &mut slots[trailing..=i] {
                        slot.level = base;
                    }
                    trailing = i + 1;
                }
                WS | FSI | LRI | RLI | PDI => {}
                RLE | LRE | RLO | LRO | PDF | BN => slots[i].level = previous,
                _ => trailing = i + 1,
            }
            previous = slots[i].level;
        }
        for slot in &mut slots[trailing..] {
            slot.level = base;
        }
    }
}

/// Caller-provided storage for one positioned grapheme on a visual line.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct VisualSlot {
    byte: usize,
    end: usize,
    column: u32,
    advance: u32,
    level: u8,
}

impl VisualSlot {
    /// Range in original logical UTF-8.
    pub fn byte_range(&self) -> Range<usize> {
        self.byte..self.end
    }

    /// Physical horizontal interval from left to right.
    pub fn columns(&self) -> Range<u32> {
        self.column..self.column + self.advance
    }

    /// Line-adjusted Unicode embedding level used for visual reordering.
    pub fn level(&self) -> u8 {
        self.level
    }

    /// Writing direction, independent of paint.
    pub fn direction(&self) -> Direction {
        if self.level & 1 == 0 {
            Direction::LeftToRight
        } else {
            Direction::RightToLeft
        }
    }

    pub(crate) fn edge(&self, line: usize, trailing: bool) -> Caret {
        let right = trailing != (self.level & 1 != 0);
        Caret {
            line,
            byte: if trailing { self.end } else { self.byte },
            column: if right {
                self.column + self.advance
            } else {
                self.column
            },
        }
    }
}

impl<'a, Styles: Copy> TextLine<'a, Styles> {
    #[cfg(feature = "typography")]
    pub(crate) fn cached_visual<'s>(&self, slots: &'s [VisualSlot]) -> VisualLine<'a, 's> {
        VisualLine {
            slots,
            source: self.source(),
            index: self.index(),
            origin: self.hit_test(self.indent()),
        }
    }

    #[cfg(feature = "typography")]
    pub(crate) fn linear_visual<'s>(
        &self,
        range: Range<usize>,
        storage: &'s mut [VisualSlot],
    ) -> VisualLine<'a, 's> {
        let count = range.len();
        for (slot, index) in storage.iter_mut().zip(range) {
            let start = self.boundary(index);
            let end = self.boundary(index + 1);
            *slot = VisualSlot {
                byte: start.byte,
                end: end.byte,
                column: start.column,
                advance: end.column - start.column,
                level: 0,
            };
        }
        self.cached_visual(&storage[..count])
    }

    #[cfg(feature = "bidi")]
    /// Apply Unicode line rules to the prepared analysis. Only this line's
    /// graphemes are visited. One slot per [`Self::clusters`] entry suffices.
    pub fn visual<'s>(
        &self,
        bidi: &Bidi<'_>,
        storage: &'s mut [VisualSlot],
    ) -> Result<VisualLine<'a, 's>, TextError> {
        if !std::ptr::eq(bidi.text(), self.source()) {
            return Err(TextError::BidiSourceMismatch);
        }
        self.place(
            storage,
            |byte| bidi.levels[byte].number(),
            |slots| bidi.reset_line(slots),
        )
    }

    /// Use a host's resolved embedding level at each grapheme's first source
    /// byte. Supply line-adjusted levels (after UAX #9 L1, before L2).
    /// Even levels are left-to-right, odd levels right-to-left. This path
    /// needs no allocated bidi analysis, even on first use.
    pub fn visual_with_levels<'s>(
        &self,
        storage: &'s mut [VisualSlot],
        level: impl FnMut(usize) -> u8,
    ) -> Result<VisualLine<'a, 's>, TextError> {
        self.place(storage, level, |_| {})
    }

    fn place<'s>(
        &self,
        storage: &'s mut [VisualSlot],
        mut level: impl FnMut(usize) -> u8,
        adjust: impl FnOnce(&mut [VisualSlot]),
    ) -> Result<VisualLine<'a, 's>, TextError> {
        let clusters = self.clusters();
        let required = clusters.len();
        let capacity = storage.len();
        let slots = storage
            .get_mut(..required)
            .ok_or(TextError::BufferTooSmall {
                buffer: TextBuffer::Visual,
                capacity,
                required,
            })?;
        for (slot, c) in slots.iter_mut().zip(clusters) {
            *slot = VisualSlot {
                byte: c.byte,
                end: c.byte + c.text.len(),
                column: c.column,
                advance: c.advance,
                level: level(c.byte),
            };
        }
        adjust(slots);
        // UAX #9 L2. Keep graphemes intact, including combining sequences.
        if let Some(low) = slots.iter().map(|s| s.level).filter(|l| l & 1 == 1).min() {
            let high = slots.iter().map(|s| s.level).max().unwrap();
            for threshold in (low..=high).rev() {
                for group in slots.split_mut(|s| s.level < threshold) {
                    group.reverse();
                }
            }
            let mut column = self.indent();
            for slot in &mut *slots {
                slot.column = column;
                column += slot.advance;
            }
        }
        Ok(VisualLine {
            slots,
            source: self.source(),
            index: self.index(),
            origin: self.hit_test(self.indent()),
        })
    }
}

/// One contiguous directional slice in left-to-right display order. The text
/// itself is in logical order for the host shaper, even for RTL scripts.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DirectionalRun<'a> {
    /// Original logical text, unsplit by paint-only style changes.
    pub text: &'a str,
    /// Absolute start in the source.
    pub byte: usize,
    /// Physical left edge.
    pub column: u32,
    /// Total measured advance.
    pub advance: u32,
    /// Direction for shaping.
    pub direction: Direction,
}

/// Per-line visual geometry borrowing the source and caller's visual slots.
#[derive(Debug)]
pub struct VisualLine<'a, 's> {
    slots: &'s [VisualSlot],
    source: &'a str,
    index: usize,
    origin: Caret,
}

impl<'a, 's> VisualLine<'a, 's> {
    /// Graphemes ordered by physical position, leftmost first.
    pub fn clusters(&self) -> &'s [VisualSlot] {
        self.slots
    }

    /// Directional slices, independent of paint and syntax boundaries.
    /// The host can subdivide by script, font, and shaping features.
    pub fn runs(&self) -> impl Iterator<Item = DirectionalRun<'a>> + '_ {
        let mut remaining = self.slots;
        std::iter::from_fn(move || {
            let first = remaining.first()?;
            let mut last = first;
            remaining = &remaining[1..];
            while let Some(next) = remaining.first() {
                if first.level != next.level || (next.byte != last.end && next.end != last.byte) {
                    break;
                }
                last = next;
                remaining = &remaining[1..];
            }
            let byte = first.byte.min(last.byte);
            let end = first.end.max(last.end);
            Some(DirectionalRun {
                text: &self.source[byte..end],
                byte,
                column: first.column,
                advance: last.column + last.advance - first.column,
                direction: first.direction(),
            })
        })
    }

    /// Map a logical byte to its physical insertion point on this line.
    /// Inside a grapheme, snap to its logical leading edge. At a bidi boundary
    /// the same byte can have two distinct physical carets.
    pub fn caret(&self, byte: usize, affinity: Affinity) -> Option<Caret> {
        let mut other = None;
        for slot in self.slots {
            if slot.byte < byte && byte < slot.end {
                return Some(slot.edge(self.index, false));
            }
            if byte == slot.byte || byte == slot.end {
                let trailing = byte == slot.end;
                let caret = slot.edge(self.index, trailing);
                if trailing == (affinity == Affinity::Upstream) {
                    return Some(caret);
                }
                other = Some(caret);
            }
        }
        other.or_else(|| (self.slots.is_empty() && byte == self.origin.byte).then_some(self.origin))
    }

    /// Nearest physical caret in logarithmic time. Ties choose the right edge.
    pub fn hit_test(&self, column: u32) -> Caret {
        self.hit_test_with_affinity(column).0
    }

    /// Nearest caret and the edge that produced it. Retain the affinity to
    /// restore the same physical position across directional boundaries.
    pub fn hit_test_with_affinity(&self, column: u32) -> (Caret, Affinity) {
        let Some(first) = self.slots.first() else {
            return (self.origin, Affinity::Downstream);
        };
        let (slot, right) = if column <= first.column {
            (first, false)
        } else {
            let end = self.slots.partition_point(|s| s.column <= column);
            let slot = &self.slots[end - 1];
            (slot, column - slot.column >= slot.advance.div_ceil(2))
        };
        let trailing = right != (slot.level & 1 != 0);
        let affinity = if trailing {
            Affinity::Upstream
        } else {
            Affinity::Downstream
        };
        (slot.edge(self.index, trailing), affinity)
    }

    /// Convert a logical selection or paint interval to disjoint left-to-right
    /// column ranges. Intersected graphemes are selected whole. Empty ranges
    /// and zero-advance glyphs produce no rectangles.
    pub fn selection(&self, bytes: Range<usize>) -> impl Iterator<Item = Range<u32>> + '_ {
        let mut selected = self
            .slots
            .iter()
            .filter(move |s| {
                !bytes.is_empty() && s.advance > 0 && s.byte < bytes.end && bytes.start < s.end
            })
            .map(VisualSlot::columns)
            .peekable();
        std::iter::from_fn(move || {
            let mut rect = selected.next()?;
            while let Some(next) = selected.next_if(|next| next.start == rect.end) {
                rect.end = next.end;
            }
            Some(rect)
        })
    }
}

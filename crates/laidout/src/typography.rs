//! OpenType text preparation and reusable pixel layouts.
//!
//! Register trusted font data on a [`FontSystem`] and [shape](FontSystem::shape)
//! each changed block off the frame thread. A [`ShapedText`] borrows only its
//! source. Glyph images stay valid even after the font system is dropped.
//! Reflow, recoloring, hit testing and drawing on [`PixelLayout`] reuse caller
//! storage and never need a cache miss, font access or serialization.
//!
//! Layout uses 1/64-pixel advances and four horizontal outline positions.
//! Source coordinates are always byte offsets in the original UTF-8.

mod index;
use index::OrderedRow;
mod document;
pub use document::{DocumentWindow, PreparedEdit, TextDocument};
use std::borrow::Cow;
use std::collections::HashMap;
use std::num::{NonZeroU32, NonZeroU8};
use std::ops::Range;
use std::sync::Arc;

use read_fonts::{
    tables::gdef::{CaretValue, Gdef},
    types::GlyphId,
    FontData, FontRead,
};
use swash::scale::{
    image::{Content, Image},
    Render, ScaleContext, Source, StrikeWith,
};
use swash::shape::{
    partition::{self, SelectedFont, Selector, SimpleShapeOptions},
    ShapeContext,
};
use swash::text::{
    cluster::{CharCluster, Status, Token},
    Codepoint, Language, Script,
};
use swash::{Charmap, FontRef, Setting, TableProvider};

use crate::paint::{self, Color, GlyphDraw, GlyphKey, PaintOptions, PaintTarget, Rect};
use crate::text::{hard_break, segments};
use crate::{
    Affinity, Bidi, ClusterMetrics, ClusterSlot, Direction, LineSlot, Paragraph, StyleSpan,
    TextError, TextLayout, TextLine, TextStyle, VisualLine, VisualSlot, WrapMode,
};

/// Resolved style for the built-in painter.
pub type Style = TextStyle<Color>;

/// Variant a face supplies. Register fallback faces in priority order.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Variant {
    /// Upright, normal weight.
    #[default]
    Regular,
    /// Bold weight.
    Bold,
    /// Italic or oblique.
    Italic,
    /// Bold italic.
    BoldItalic,
}

impl From<Style> for Variant {
    fn from(style: Style) -> Self {
        match (style.bold, style.italic) {
            (false, false) => Self::Regular,
            (true, false) => Self::Bold,
            (false, true) => Self::Italic,
            (true, true) => Self::BoldItalic,
        }
    }
}

/// Width-independent settings for a block. A block uses a single em size
/// and line spacing, with any number of face, language-script and paint runs.
#[derive(Clone, Copy, Debug)]
pub struct TypesetOptions<'a> {
    /// Em size in device pixels, quantized to 1/64 pixel.
    pub size: f32,
    /// Exact baseline spacing, or derive it from the faces used.
    pub line_height: Option<NonZeroU32>,
    /// Number of primary space advances per tab stop.
    pub tab_spaces: NonZeroU8,
    /// Force a paragraph base or infer it from the text.
    pub direction: Option<Direction>,
    /// Preferred line breaks.
    pub wrap: WrapMode,
    /// Permit safe grapheme breaks when a word cannot fit. Ignored for `NoWrap`.
    pub break_long_words: bool,
    /// Language tag for localized forms, for example `"tr"`.
    pub language: Option<&'a str>,
    /// OpenType feature overrides, for example `&[(*b"liga", 0)]`.
    pub features: &'a [([u8; 4], u16)],
}

impl Default for TypesetOptions<'_> {
    fn default() -> Self {
        Self {
            size: 16.0,
            line_height: None,
            tab_spaces: NonZeroU8::new(4).unwrap(),
            direction: None,
            wrap: WrapMode::Unicode,
            break_long_words: true,
            language: None,
            features: &[],
        }
    }
}

/// Preparation or style-update error. No text or style strings are formatted
/// in order to report one.
#[derive(Debug, thiserror::Error)]
pub enum TypesetError {
    /// A font or collection index could not be read.
    #[error("invalid font face")]
    InvalidFont,
    /// Register at least one face before shaping.
    #[error("no font faces registered")]
    NoFonts,
    /// Invalid device em size.
    #[error("font size must be between 1/64 and 1024 pixels")]
    InvalidSize,
    /// A shaping run cannot be indexed by the shaper.
    #[error("source exceeds 32-bit shaping offsets")]
    SourceTooLong,
    /// Changing the requested font variant requires preparing the block again.
    #[error("font variant changes at byte {0} require shaping")]
    FontChanged(usize),
    /// The supplied range is out of order, outside the document or splits a UTF-8 scalar.
    #[error("invalid edit range {0:?}")]
    InvalidEdit(Range<usize>),
    /// A text, advance or style range error.
    #[error(transparent)]
    Text(#[from] TextError),
}

#[derive(Clone, Copy)]
struct Face<'a> {
    font: FontRef<'a>,
    map: Charmap<'a>,
    variant: Variant,
}

impl PartialEq for Face<'_> {
    fn eq(&self, other: &Self) -> bool {
        self.font.key == other.font.key
    }
}

impl SelectedFont for Face<'_> {
    fn font(&self) -> FontRef<'_> {
        self.font
    }
}

struct Fallback<'a, 'font> {
    faces: &'a [Face<'font>],
}

impl<'font> Selector for Fallback<'_, 'font> {
    type SelectedFont = Face<'font>;

    fn select_font(&mut self, cluster: &mut CharCluster) -> Option<Self::SelectedFont> {
        let wanted = cluster.user_data();
        let mut best = None;
        // Prefer complete coverage of the whole cluster, even if that means
        // falling back to a different weight. Preserve .notdef on total miss.
        for pass in 0..3 {
            for face in self.faces {
                let priority = if face.variant as u32 == wanted {
                    0
                } else if face.variant == Variant::Regular {
                    1
                } else {
                    2
                };
                if pass != priority {
                    continue;
                }
                match cluster.map(|ch| face.map.map(ch)) {
                    Status::Complete => return Some(*face),
                    Status::Keep => best = Some(*face),
                    Status::Discard => {}
                }
            }
        }
        best.or_else(|| self.faces.first().copied())
    }
}

struct Strike {
    key: GlyphKey,
    images: Vec<Image>,
    carets: Box<[u32]>,
}

// OpenType GDEF coordinates are physical and ordered from left to right.
// Ignore incomplete lists and point-index records that require an outline.
fn ligature_carets(font: FontRef<'_>, key: GlyphKey) -> Option<Box<[u32]>> {
    let data = font.table_by_tag(swash::tag_from_bytes(b"GDEF"))?;
    let gdef = Gdef::read(FontData::new(data)).ok()?;
    let list = gdef.lig_caret_list()?.ok()?;
    let index = list
        .coverage()
        .ok()?
        .get(GlyphId::new(u32::from(key.glyph)))?;
    let glyph = list.lig_glyphs().get(usize::from(index)).ok()?;
    let units = u64::from(font.metrics(&[]).units_per_em);
    let values = glyph.caret_values();
    let mut positions = Vec::with_capacity(usize::from(glyph.caret_count()));
    for i in 0..usize::from(glyph.caret_count()) {
        let coord = match values.get(i).ok()? {
            CaretValue::Format1(value) => value.coordinate(),
            CaretValue::Format3(value) => value.coordinate(),
            CaretValue::Format2(_) => return None,
        };
        let pos = (u64::try_from(coord).ok()? * u64::from(key.size) + units / 2) / units;
        let pos = u32::try_from(pos).ok()?;
        if pos <= positions.last().copied().unwrap_or(0) {
            return None;
        }
        positions.push(pos);
    }
    Some(positions.into_boxed_slice())
}

#[derive(Default)]
struct RasterCache {
    scale: ScaleContext,
    entries: HashMap<GlyphKey, Arc<Strike>>,
}

impl RasterCache {
    fn get(&mut self, font: FontRef<'_>, size: u32, glyph: u16) -> Arc<Strike> {
        let key = GlyphKey {
            font: font.key.value(),
            size,
            glyph,
            phase: 0,
        };
        self.entries
            .entry(key)
            .or_insert_with(|| {
                let mut scaler = self.scale.builder(font).size(size as f32 / 64.).build();
                let mut images = Vec::new();
                let sources = [
                    Source::ColorOutline(0),
                    Source::ColorBitmap(StrikeWith::BestFit),
                    Source::Outline,
                ];
                let mut render = Render::new(&sources);
                render.format(swash::zeno::Format::Alpha);
                for phase in 0..4 {
                    render.offset(swash::zeno::Vector::new(phase as f32 * 0.25, 0.));
                    let mut image = render.render(&mut scaler, glyph).unwrap_or_default();
                    paint::normalize(&mut image);
                    let single = image.content == Content::Color || image.data.is_empty();
                    images.push(image);
                    if single {
                        break;
                    }
                }
                Arc::new(Strike {
                    key,
                    images,
                    carets: ligature_carets(font, key).unwrap_or_default(),
                })
            })
            .clone()
    }
}

/// Reusable, worker-side shaper and glyph cache. No implicit system font
/// lookup, file I/O or global registry. Supply trusted OpenType font files.
#[derive(Default)]
pub struct FontSystem<'font> {
    faces: Vec<Face<'font>>,
    shape: ShapeContext,
    cache: RasterCache,
}

impl<'font> FontSystem<'font> {
    /// Create an empty font stack.
    pub fn new() -> Self {
        Self::default()
    }

    /// Register an OpenType font or one face from a collection. Returns
    /// its process-local [`GlyphKey::font`] identifier. Use index 0 for TTF.
    pub fn add(
        &mut self,
        bytes: &'font [u8],
        index: usize,
        variant: Variant,
    ) -> Result<u64, TypesetError> {
        let font = FontRef::from_index(bytes, index).ok_or(TypesetError::InvalidFont)?;
        let metrics = font.metrics(&[]);
        if metrics.units_per_em == 0 || metrics.glyph_count == 0 {
            return Err(TypesetError::InvalidFont);
        }
        self.faces.push(Face {
            font,
            map: font.charmap(),
            variant,
        });
        Ok(font.key.value())
    }

    /// Number of distinct cached face, size and glyph combinations.
    pub fn cached_glyphs(&self) -> usize {
        self.cache.entries.len()
    }

    /// Release the cache's references to glyphs no longer used by any
    /// prepared block. Call off the frame thread.
    pub fn prune(&mut self) {
        self.cache
            .entries
            .retain(|_, strike| Arc::strong_count(strike) > 1);
    }

    /// Measure, shape, resolve bidi levels and populate all glyph positions.
    /// This setup step allocates. The returned object owns its geometry and
    /// shares immutable images with other blocks. Paint changes alone never
    /// split a shaping run, even within a ligature.
    pub fn shape<'s>(
        &mut self,
        source: &'s str,
        options: TypesetOptions<'_>,
        base: Style,
        spans: &[StyleSpan<Style>],
    ) -> Result<ShapedText<'s>, TypesetError> {
        self.shape_source(Cow::Borrowed(source), options, base, spans)
    }

    /// Prepare a block that can outlive the input editor buffer.
    pub fn shape_owned(
        &mut self,
        source: String,
        options: TypesetOptions<'_>,
        base: Style,
        spans: &[StyleSpan<Style>],
    ) -> Result<ShapedText<'static>, TypesetError> {
        self.shape_source(Cow::Owned(source), options, base, spans)
    }

    fn shape_source<'s>(
        &mut self,
        source: Cow<'s, str>,
        options: TypesetOptions<'_>,
        base: Style,
        spans: &[StyleSpan<Style>],
    ) -> Result<ShapedText<'s>, TypesetError> {
        if !(1.0 / 64.0..=1024.).contains(&options.size) {
            return Err(TypesetError::InvalidSize);
        }
        if source.len() > u32::MAX as usize {
            return Err(TypesetError::SourceTooLong);
        }
        let primary = self.faces.first().ok_or(TypesetError::NoFonts)?;
        let size = (options.size * 64.).round() as u32;
        let ppem = size as f32 / 64.;
        let metrics = primary.font.metrics(&[]).scale(ppem);
        let space = primary
            .font
            .glyph_metrics(&[])
            .scale(ppem)
            .advance_width(primary.map.map(' '));
        let tab = (space * 64. * f32::from(options.tab_spaces.get())).round() as u32;
        let mut block = ShapedText::new(source, options.direction, base, spans)?;
        let source = block.bidi.text();
        let mut ascent = metrics.ascent;
        let mut descent = metrics.descent;
        let mut leading = metrics.leading;
        let features: Vec<Setting<u16>> = options.features.iter().map(Into::into).collect();
        let language = options.language.and_then(Language::parse);
        let mut fallback = Fallback { faces: &self.faces };
        for (range, script, level) in script_runs(source, &block.bidi) {
            let settings = SimpleShapeOptions {
                script,
                size: ppem,
                language,
                features: &features,
                direction: if level & 1 == 1 {
                    swash::shape::Direction::RightToLeft
                } else {
                    swash::shape::Direction::LeftToRight
                },
                ..Default::default()
            };
            let cells = &block.cells;
            let map = &block.map;
            let tokens = source[range.clone()].char_indices().map(|(delta, ch)| {
                let offset = range.start + delta;
                let style = cells[map[offset] as usize].style;
                Token {
                    ch,
                    offset: offset as u32,
                    len: ch.len_utf8() as u8,
                    info: ch.properties().into(),
                    data: Variant::from(style) as u32,
                }
            });
            let mut output = ShapeOutput {
                source,
                size,
                cache: &mut self.cache,
                map,
                groups: &mut block.groups,
                glyphs: &mut block.glyphs,
            };
            partition::shape(
                &mut self.shape,
                &mut fallback,
                &settings,
                tokens,
                |face, shaper| {
                    let m = face.font.metrics(&[]).scale(ppem);
                    ascent = ascent.max(m.ascent);
                    descent = descent.max(m.descent);
                    leading = leading.max(m.leading);
                    let widths = face.font.glyph_metrics(&[]).scale(ppem);
                    shaper.shape_with(|cluster| output.push(face.font, &widths, cluster));
                    // The last glyph of a run already has the correct terminal metrics.
                    if let Some(last) = output.groups.last_mut() {
                        last.terminal = last.advance;
                    }
                },
            );
        }
        let height = options.line_height.map_or_else(
            || (ascent + descent + leading).ceil().max(1.) as u32,
            NonZeroU32::get,
        );
        let baseline = ((height as f32 + ascent - descent) / 2.).round() as i32;
        block.metrics = LineMetrics {
            height,
            baseline,
            underline: baseline.saturating_sub(metrics.underline_offset.round().min(-1.) as i32),
            strike: baseline.saturating_sub(metrics.strikeout_offset.round() as i32),
            thickness: (metrics.stroke_size.round() as i32).max(1),
        };
        block.measure(options, NonZeroU32::new(tab.max(1)).unwrap())?;
        Ok(block)
    }
}

// Resolve weak script characters to adjacent text without creating separate
// runs at punctuation, combining marks or paint changes. Keep tabs and hard
// breaks out of the font shaper so layout owns their advances.
fn script_runs<'a>(
    source: &'a str,
    bidi: &'a Bidi<'_>,
) -> impl Iterator<Item = (Range<usize>, Script, u8)> + 'a {
    let mut iter = segments(source, WrapMode::NoWrap).peekable();
    std::iter::from_fn(move || loop {
        let &(start, text, _) = iter.peek()?;
        if hard_break(text) || text == "\t" {
            iter.next();
            continue;
        }
        let level = bidi.level(start).unwrap();
        let mut script = None;
        let mut end = start;
        while let Some(&(offset, text, _)) = iter.peek() {
            if hard_break(text) || text == "\t" || bidi.level(offset) != Some(level) {
                break;
            }
            let strong = text
                .chars()
                .map(|c| c.script())
                .find(|s| !matches!(s, Script::Common | Script::Inherited | Script::Unknown));
            if let Some(strong) = strong {
                if script.is_some_and(|s| s != strong) {
                    break;
                }
                script = Some(strong);
            }
            end = offset + text.len();
            iter.next();
        }
        return Some((start..end, script.unwrap_or(Script::Latin), level));
    })
}

struct ShapeOutput<'a> {
    source: &'a str,
    size: u32,
    cache: &'a mut RasterCache,
    map: &'a [u32],
    groups: &'a mut Vec<Group>,
    glyphs: &'a mut Vec<Glyph>,
}

impl ShapeOutput<'_> {
    fn push(
        &mut self,
        font: FontRef<'_>,
        widths: &swash::GlyphMetrics<'_>,
        cluster: &swash::shape::cluster::GlyphCluster<'_>,
    ) {
        let start = cluster.source.start as usize;
        let end = cluster.source.end as usize;
        if start >= end {
            return;
        }
        // Some extended graphemes contain several shaping clusters. Make
        // the union indivisible, even for sequences longer than the parser's
        // internal cluster storage.
        if self
            .groups
            .last()
            .is_none_or(|g| self.map[g.bytes.end - 1] != self.map[start])
        {
            self.groups.push(Group {
                bytes: start..end,
                glyphs: self.glyphs.len()..self.glyphs.len(),
                advance: 0.,
                terminal: 0.,
            });
        }
        let group = self.groups.last_mut().unwrap();
        group.bytes.end = end;
        for g in cluster.glyphs {
            let strike = self.cache.get(font, self.size, g.id);
            self.glyphs.push(Glyph {
                strike,
                x: ((group.advance + g.x) * 64.).round() as i32,
                y: (-g.y).round() as i32,
            });
            group.advance += g.advance;
            // GPOS pair adjustments are already in the shaped advance. At a
            // line end, the following glyph no longer supplies that context.
            group.terminal += if g.info.is_mark() || g.advance == 0.0 {
                g.advance
            } else {
                widths.advance_width(g.id)
            };
        }
        group.glyphs.end = self.glyphs.len();
        debug_assert!(end <= self.source.len());
    }
}

struct Cell {
    byte: u32,
    style: Style,
    group: Option<u32>,
}

struct Group {
    bytes: Range<usize>,
    glyphs: Range<usize>,
    advance: f32,
    terminal: f32,
}

impl Group {
    // Distribute the measured advance without accumulating rounding error.
    // Use equal intervals only when the font has no applicable positions.
    fn component(&self, glyphs: &[Glyph], count: u32, offset: u32, rtl: bool) -> u32 {
        let total = (self.advance * 64.).round() as u32;
        if count == 1 {
            return total;
        }
        let stops = match &glyphs[self.glyphs.clone()] {
            [glyph] => glyph.strike.carets.as_ref(),
            _ => &[],
        };
        let i = if rtl { count - 1 - offset } else { offset };
        if stops.len() == (count - 1) as usize && stops.last().is_some_and(|&x| x < total) {
            let left = if i == 0 { 0 } else { stops[i as usize - 1] };
            return stops.get(i as usize).copied().unwrap_or(total) - left;
        }
        let edge = |n: u32| (u64::from(total) * u64::from(n) / u64::from(count)) as u32;
        edge(i + 1) - edge(i)
    }
}

struct Glyph {
    strike: Arc<Strike>,
    x: i32,
    y: i32,
}

/// Shared line geometry in device pixels.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct LineMetrics {
    /// Baseline spacing.
    pub height: u32,
    /// Baseline offset from row top.
    pub baseline: i32,
    /// Underline offset from row top.
    pub underline: i32,
    /// Strikeout offset from row top.
    pub strike: i32,
    /// Decoration thickness.
    pub thickness: i32,
}

/// Immutable prepared geometry and cached images. All references into the
/// original text use byte offsets. Share this block between render threads
/// with independent line and visual buffers.
pub struct ShapedText<'s> {
    bidi: Bidi<'s>,
    direction: Option<Direction>,
    map: Vec<u32>,
    cells: Vec<Cell>,
    groups: Vec<Group>,
    glyphs: Vec<Glyph>,
    slots: Vec<ClusterSlot>,
    line_capacity: usize,
    emergency: bool,
    metrics: LineMetrics,
    vertical_bounds: [i32; 2],
    overhang: [i32; 2],
    terminal: Vec<i32>,
    max_terminal_extra: u32,
    physical: Vec<LineSlot>,
    reordered: Vec<OrderedRow>,
    linear: bool,
    batch: usize,
    backgrounds: bool,
}

fn style_at(byte: usize, base: Style, spans: &mut &[StyleSpan<Style>]) -> Style {
    while spans.first().is_some_and(|s| s.range.end <= byte) {
        *spans = &spans[1..];
    }
    spans
        .first()
        .filter(|s| s.range.start <= byte)
        .map_or(base, |s| s.style)
}

impl<'s> ShapedText<'s> {
    fn new(
        source: Cow<'s, str>,
        direction: Option<Direction>,
        base: Style,
        mut spans: &[StyleSpan<Style>],
    ) -> Result<Self, TextError> {
        let mut map = Vec::with_capacity(source.len());
        let mut cells = Vec::new();
        let original = spans;
        for (byte, text, _) in segments(&source, WrapMode::NoWrap) {
            let character = text.chars().next().unwrap();
            if character.is_control() && !hard_break(text) && text != "\t" {
                return Err(TextError::ControlCharacter {
                    character,
                    byte_offset: byte,
                });
            }
            map.resize(byte + text.len(), cells.len() as u32);
            cells.push(Cell {
                byte: byte as u32,
                style: style_at(byte, base, &mut spans),
                group: None,
            });
        }
        crate::style::validate_spans(source.len(), original, |byte| {
            byte == 0 || byte == source.len() || map[byte - 1] != map[byte]
        })?;
        let backgrounds = cells.iter().any(|cell| cell.style.background.is_some());
        Ok(Self {
            bidi: Bidi::from_text(source, direction),
            direction,
            map,
            cells,
            groups: Vec::new(),
            glyphs: Vec::new(),
            slots: Vec::new(),
            line_capacity: 0,
            emergency: false,
            metrics: Default::default(),
            vertical_bounds: [0; 2],
            overhang: [1; 2],
            terminal: Vec::new(),
            max_terminal_extra: 0,
            physical: Vec::new(),
            reordered: Vec::new(),
            linear: false,
            batch: 128,
            backgrounds,
        })
    }

    fn measure(&mut self, options: TypesetOptions<'_>, tab: NonZeroU32) -> Result<(), TextError> {
        for (index, group) in self.groups.iter_mut().enumerate() {
            let start = self.map[group.bytes.start] as usize;
            let end = self.map[group.bytes.end - 1] as usize + 1;
            group.bytes.start = self.cells[start].byte as usize;
            group.bytes.end = self
                .cells
                .get(end)
                .map_or(self.bidi.text().len(), |c| c.byte as usize);
            self.batch = self.batch.max(end - start);
            if options.wrap != WrapMode::NoWrap && group.terminal != group.advance {
                let delta =
                    (group.terminal * 64.).round() as i32 - (group.advance * 64.).round() as i32;
                if delta != 0 {
                    self.max_terminal_extra = self.max_terminal_extra.max(delta.max(0) as u32);
                    self.terminal.resize(self.cells.len(), 0);
                    let count = (end - start) as u32;
                    let rtl = count > 1 && self.bidi.level(group.bytes.start).unwrap() & 1 != 0;
                    let last = group.component(&self.glyphs, count, count - 1, rtl);
                    self.terminal[end - 1] = delta.max(-(last.min(i32::MAX as u32) as i32));
                }
            }
            for cell in &mut self.cells[start..end] {
                cell.group = Some(index as u32);
            }
        }
        let mut top = 0.min(self.metrics.strike).min(self.metrics.underline);
        let mut bottom = i32::try_from(self.metrics.height)
            .unwrap_or(i32::MAX)
            .max(
                self.metrics
                    .underline
                    .saturating_add(self.metrics.thickness),
            )
            .max(self.metrics.strike.saturating_add(self.metrics.thickness));
        for glyph in &self.glyphs {
            for image in &glyph.strike.images {
                let y = self
                    .metrics
                    .baseline
                    .saturating_add(glyph.y)
                    .saturating_sub(image.placement.top);
                // Conservatively include bearings, marks and quarter-pixel rounding.
                let offset = (glyph.x >> 6).saturating_add(image.placement.left);
                self.overhang[0] = self.overhang[0].max(offset.saturating_neg().saturating_add(2));
                self.overhang[1] = self.overhang[1].max(
                    offset
                        .saturating_add_unsigned(image.placement.width)
                        .saturating_add(2),
                );
                top = top.min(y);
                bottom = bottom.max(y.saturating_add_unsigned(image.placement.height));
            }
        }
        self.vertical_bounds = [top, bottom];
        self.slots.resize(self.cells.len(), ClusterSlot::default());
        let measured = Paragraph::with_tab_stops(
            self.bidi.text(),
            tab,
            options.wrap,
            &mut self.slots,
            |byte, text| {
                let i = self.map[byte] as usize;
                let Some(group) = self.cells[i]
                    .group
                    .map(|index| &self.groups[index as usize])
                else {
                    return ClusterMetrics {
                        advance: 0,
                        can_break_after: true,
                    };
                };
                let first = self.map[group.bytes.start];
                let count = self.map[group.bytes.end - 1] + 1 - first;
                let offset = i as u32 - first;
                let rtl = count > 1 && self.bidi.level(group.bytes.start).unwrap() & 1 == 1;
                let advance = group.component(&self.glyphs, count, offset, rtl);
                let mut safe = offset + 1 == count;
                // Width-only reflow cannot rejoin cursive glyphs. Keep joining
                // sequences intact even on an emergency break.
                if safe && !text.is_ascii() {
                    let first = text.chars().next().unwrap();
                    if first.script().is_joined() && first.is_alphabetic() {
                        safe = !self.bidi.text()[byte + text.len()..]
                            .chars()
                            .next()
                            .is_some_and(|ch| ch.script() == first.script() && ch.is_alphabetic());
                    }
                }
                ClusterMetrics {
                    advance,
                    can_break_after: safe,
                }
            },
        )?;
        self.line_capacity = measured.line_capacity();
        self.emergency = options.break_long_words
            && matches!(options.wrap, WrapMode::Unicode | WrapMode::Whitespace);
        self.index_rows(options.wrap)?;
        Ok(())
    }

    /// Original logical UTF-8.
    pub fn text(&self) -> &str {
        self.bidi.text()
    }

    /// Rows share these metrics to keep scrolling and direct row lookup cheap.
    pub fn metrics(&self) -> LineMetrics {
        self.metrics
    }

    /// Borrow the cached layout inputs in 1/64-pixel units. This also permits
    /// streaming [`Paragraph::lines_from`] from an editor's physical line index.
    pub fn paragraph(&self) -> Paragraph<'_> {
        Paragraph::measured(self.bidi.text(), &self.slots, self.line_capacity)
            .with_terminals(&self.terminal)
            .with_emergency_breaks(self.emergency)
    }

    /// Borrow the analysis used by both shaping and visual placement.
    pub fn bidi(&self) -> &Bidi<'s> {
        &self.bidi
    }

    /// Number of shaped glyphs, including spaces and missing glyphs.
    pub fn glyph_count(&self) -> usize {
        self.glyphs.len()
    }

    pub(crate) fn visit_images<E>(
        &self,
        mut visit: impl FnMut(GlyphKey, [u32; 2], paint::BitmapFormat, &[u8]) -> Result<(), E>,
    ) -> Result<(), E> {
        for glyph in &self.glyphs {
            let strike = &glyph.strike;
            for (phase, image) in strike.images.iter().enumerate() {
                let size = [image.placement.width, image.placement.height];
                if size.contains(&0) {
                    continue;
                }
                let format = if image.content == Content::Color {
                    paint::BitmapFormat::Color
                } else {
                    paint::BitmapFormat::Alpha
                };
                visit(
                    GlyphKey {
                        phase: phase as u8,
                        ..strike.key
                    },
                    size,
                    format,
                    &image.data,
                )?;
            }
        }
        Ok(())
    }

    /// Number of .notdef glyphs. Add fallback faces and prepare again if nonzero.
    pub fn missing_glyphs(&self) -> usize {
        self.glyphs
            .iter()
            .filter(|g| g.strike.key.glyph == 0)
            .count()
    }

    /// Replace paint, preserving all measurements and images. Invalid spans or
    /// changes to bold or italic return an error before any paint is changed.
    pub fn restyle(&mut self, base: Style, spans: &[StyleSpan<Style>]) -> Result<(), TypesetError> {
        self.paragraph().styled(base, spans)?;
        let mut cursor = spans;
        for cell in &self.cells {
            let new = style_at(cell.byte as usize, base, &mut cursor);
            if Variant::from(new) != Variant::from(cell.style) {
                return Err(TypesetError::FontChanged(cell.byte as usize));
            }
        }
        let mut cursor = spans;
        self.backgrounds = false;
        for cell in &mut self.cells {
            cell.style = style_at(cell.byte as usize, base, &mut cursor);
            self.backgrounds |= cell.style.background.is_some();
        }
        Ok(())
    }

    /// Reflow to a device pixel width. Supply [`Paragraph::line_capacity`]
    /// slots to cover all widths, or just enough for this layout.
    pub fn layout<'a>(
        &'a self,
        width: NonZeroU32,
        lines: &'a mut [LineSlot],
    ) -> Result<PixelLayout<'a>, TextError> {
        let units = width.saturating_mul(NonZeroU32::new(64).unwrap());
        Ok(PixelLayout {
            block: self,
            layout: if self.physical.is_empty() {
                self.paragraph().layout(units, lines)?
            } else {
                self.paragraph()
                    .indexed(&self.physical, 0, usize::MAX)
                    .unwrap()
            },
            width: units.get(),
            align: Align::Start,
        })
    }

    /// Reflow just the rows in a viewport. Supply a physical line start from
    /// [`Paragraph::line_starts`], a pixel width, and one slot per desired row.
    /// Painting and hit tests use local row positions and absolute source bytes.
    /// Returns `None` for empty storage or an invalid anchor.
    pub fn layout_window<'a>(
        &'a self,
        width: NonZeroU32,
        byte: usize,
        rows: &'a mut [LineSlot],
    ) -> Option<PixelLayout<'a>> {
        let units = width.saturating_mul(NonZeroU32::new(64).unwrap());
        Some(PixelLayout {
            block: self,
            layout: if self.physical.is_empty() {
                self.paragraph().layout_window(units, byte, rows)?
            } else {
                self.paragraph().indexed(&self.physical, byte, rows.len())?
            },
            width: units.get(),
            align: Align::Start,
        })
    }

    fn cell(&self, slot: &VisualSlot) -> &Cell {
        &self.cells[self.map[slot.byte_range().start] as usize]
    }
}

/// Horizontal alignment, resolved per Unicode paragraph.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Align {
    /// Follow the paragraph's leading edge.
    #[default]
    Start,
    /// Follow the paragraph's trailing edge.
    End,
    /// Always align left.
    Left,
    /// Always align right.
    Right,
    /// Center within the width passed to [`ShapedText::layout`].
    Center,
}

/// A physical caret and its logical identity. Pixel positions are relative
/// to the layout origin, before scrolling or clipping.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Hit {
    /// Source byte.
    pub byte: usize,
    /// Visual row.
    pub line: usize,
    /// Edge to restore with [`PixelLayout::caret`].
    pub affinity: Affinity,
    /// Device pixel insertion point at the top of the row.
    pub position: [i32; 2],
}

/// Indexed, immutable rows at one width. Geometry, selection and glyphs use
/// the same fixed-point coordinates. No heap work is done by these methods.
#[derive(Clone, Copy)]
pub struct PixelLayout<'a> {
    block: &'a ShapedText<'a>,
    layout: TextLayout<'a>,
    width: u32,
    align: Align,
}

fn px(value: i64) -> i32 {
    ((value + 32) >> 6).clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32
}

fn row_y(row: usize, height: u32, origin: i32) -> i32 {
    i64::from(origin)
        .saturating_add((row as i64).saturating_mul(i64::from(height)))
        .clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32
}

impl<'a> PixelLayout<'a> {
    /// Set alignment without reflow.
    pub fn align(mut self, align: Align) -> Self {
        self.align = align;
        self
    }

    /// Underlying indexed layout in 1/64-pixel units.
    pub fn lines(&self) -> TextLayout<'a> {
        self.layout
    }

    /// Total height in pixels, including the final row.
    pub fn height(&self) -> u64 {
        (self.layout.line_count() as u64).saturating_mul(u64::from(self.block.metrics.height))
    }

    /// Smallest visual buffer that works for every row of this layout.
    pub fn visual_capacity(&self) -> usize {
        self.required(0..self.layout.line_count())
    }

    fn required(&self, rows: Range<usize>) -> usize {
        self.layout
            .lines(rows)
            .map(|line| self.block.required(&line))
            .max()
            .unwrap_or(0)
    }

    fn x(&self, line: &TextLine<'_>) -> i64 {
        let slack = i64::from(self.width) - i64::from(line.columns());
        match self.align {
            Align::Center => slack / 2,
            Align::Left => 0,
            Align::Right => slack,
            Align::Start | Align::End => {
                let direction = self
                    .block
                    .bidi
                    .base_direction(line.byte_range().start)
                    .or(self.block.direction);
                if (direction == Some(Direction::RightToLeft)) == (self.align == Align::Start) {
                    slack
                } else {
                    0
                }
            }
        }
    }

    fn hit(&self, line: &TextLine<'_>, caret: crate::Caret, affinity: Affinity) -> Hit {
        Hit {
            byte: caret.byte,
            line: line.index(),
            affinity,
            position: [
                px(self.x(line) + i64::from(caret.column)),
                row_y(line.index(), self.block.metrics.height, 0),
            ],
        }
    }

    /// Pick the nearest insertion point in layout-local device pixels,
    /// clamping out-of-bounds clicks to the nearest row and visual edge.
    pub fn hit_test(&self, [x, y]: [i32; 2], scratch: &mut [VisualSlot]) -> Result<Hit, TextError> {
        let index = ((y.max(0) as u32 / self.block.metrics.height) as usize)
            .min(self.layout.line_count() - 1);
        let line = self.layout.line(index).unwrap();
        let column = (i64::from(x) * 64 - self.x(&line)).clamp(0, i64::from(u32::MAX)) as u32;
        let (caret, affinity) = match self.block.indexed_hit(&line, column) {
            Some(hit) => hit,
            None => line
                .visual(&self.block.bidi, scratch)?
                .hit_test_with_affinity(column),
        };
        Ok(self.hit(&line, caret, affinity))
    }

    fn caret_line(&self, byte: usize, affinity: Affinity) -> Option<TextLine<'a>> {
        let logical = self.layout.caret(byte)?;
        let line = self.layout.line(logical.line)?;
        if affinity == Affinity::Downstream && byte == line.byte_range().end && line.shared_end() {
            // The following row owns this position even if the viewport ends here.
            return None;
        }
        if affinity == Affinity::Upstream && logical.line > 0 && byte == line.byte_range().start {
            let prev = self.layout.line(logical.line - 1)?;
            if prev.byte_range().end == byte {
                return Some(prev);
            }
        }
        Some(line)
    }

    /// Resolve a byte position, including soft-wrap and bidi affinity.
    /// Hidden break spaces map to the preceding visual line's logical end.
    pub fn caret(
        &self,
        byte: usize,
        affinity: Affinity,
        scratch: &mut [VisualSlot],
    ) -> Result<Option<Hit>, TextError> {
        let Some(line) = self.caret_line(byte, affinity) else {
            return Ok(None);
        };
        self.line_caret(&line, byte, affinity, scratch)
    }

    fn line_caret(
        &self,
        line: &TextLine<'a>,
        byte: usize,
        affinity: Affinity,
        scratch: &mut [VisualSlot],
    ) -> Result<Option<Hit>, TextError> {
        let byte = byte.min(line.byte_range().end);
        let caret = if let Some(row) = self.block.ordered(line) {
            Some(row.caret(self.block, line, byte, affinity))
        } else if self.block.linear || self.block.direct(line) {
            if byte == line.byte_range().end {
                Some(line.boundary(line.clusters().len()))
            } else {
                self.layout.caret(byte)
            }
        } else {
            line.visual(&self.block.bidi, scratch)?
                .caret(byte, affinity)
        };
        Ok(caret.map(|caret| self.hit(line, caret, affinity)))
    }

    fn visible(&self, options: &PaintOptions) -> Range<usize> {
        let [top, bottom] = self.block.vertical_bounds;
        let y = i64::from(options.origin[1]);
        let height = i64::from(self.block.metrics.height);
        let start = (i64::from(options.clip.top) - y - i64::from(bottom)).div_euclid(height) + 1;
        let end =
            (i64::from(options.clip.bottom) - y - i64::from(top) + height - 1).div_euclid(height);
        let count = self.layout.line_count() as i64;
        start.clamp(0, count) as usize..end.clamp(0, count) as usize
    }

    /// Paint visible rows in layer order. Scratch only needs to fit the
    /// largest visited row. A capacity error emits no partial commands.
    pub fn paint(
        &self,
        target: &mut impl PaintTarget,
        options: &PaintOptions,
        scratch: &mut [VisualSlot],
    ) -> Result<(), TextError> {
        if options.clip.is_empty() {
            return Ok(());
        }
        let rows = self.visible(options);
        check_scratch(self.required(rows.clone()), scratch)?;
        let cursor = self.cursor(&rows, options, scratch)?;
        if self.block.backgrounds || options.selection.is_some() {
            self.paint_layer(target, options, scratch, rows.clone(), true)?;
        }
        self.paint_layer(target, options, scratch, rows, false)?;
        if let Some((rect, color)) = cursor {
            fill(target, options.clip, rect, color);
        }
        Ok(())
    }

    fn cursor(
        &self,
        rows: &Range<usize>,
        options: &PaintOptions,
        scratch: &mut [VisualSlot],
    ) -> Result<Option<(Rect, Color)>, TextError> {
        let Some(c) = options.cursor else {
            return Ok(None);
        };
        let Some(line) = self.caret_line(c.byte, c.affinity) else {
            return Ok(None);
        };
        if !rows.contains(&line.index()) {
            return Ok(None);
        }
        let Some(hit) = self.line_caret(&line, c.byte, c.affinity, scratch)? else {
            return Ok(None);
        };
        let left = options.origin[0].saturating_add(hit.position[0]);
        let y = row_y(hit.line, self.block.metrics.height, options.origin[1]);
        Ok(Some((
            Rect::new(
                left,
                y,
                left.saturating_add(1),
                y.saturating_add_unsigned(self.block.metrics.height),
            ),
            c.color,
        )))
    }

    fn paint_layer(
        &self,
        target: &mut impl PaintTarget,
        options: &PaintOptions,
        scratch: &mut [VisualSlot],
        rows: Range<usize>,
        underlay: bool,
    ) -> Result<(), TextError> {
        for line in self.layout.lines(rows) {
            if underlay && !self.block.backgrounds {
                let range = line.byte_range();
                if options
                    .selection
                    .as_ref()
                    .is_none_or(|sel| sel.bytes.start >= range.end || sel.bytes.end <= range.start)
                {
                    continue;
                }
            }
            let x = self.x(&line) + i64::from(options.origin[0]) * 64;
            let y = row_y(line.index(), self.block.metrics.height, options.origin[1]);
            Row {
                target,
                block: self.block,
                options,
                x,
                y,
            }
            .draw_line(&line, underlay, scratch)?;
        }
        Ok(())
    }
}

fn check_scratch(required: usize, scratch: &[VisualSlot]) -> Result<(), TextError> {
    if required > scratch.len() {
        return Err(TextError::BufferTooSmall {
            buffer: crate::TextBuffer::Visual,
            capacity: scratch.len(),
            required,
        });
    }
    Ok(())
}

fn fill(target: &mut impl PaintTarget, clip: Rect, rect: Rect, color: Color) {
    let visible = rect.intersect(clip);
    if color[3] > 0 && !visible.is_empty() {
        target.fill(visible, color);
    }
}

struct Row<'a, T> {
    target: &'a mut T,
    block: &'a ShapedText<'a>,
    options: &'a PaintOptions,
    x: i64,
    y: i32,
}

impl<T: PaintTarget> Row<'_, T> {
    fn edge(&self, units: u32) -> i32 {
        px(self.x + i64::from(units))
    }

    fn rect(&mut self, range: Range<u32>, y: i32, height: u32, color: Color) {
        let rect = Rect::new(
            self.edge(range.start),
            y,
            self.edge(range.end),
            y.saturating_add_unsigned(height),
        );
        fill(self.target, self.options.clip, rect, color);
    }

    fn background(&mut self, line: &VisualLine<'_, '_>) {
        let height = self.block.metrics.height;
        if self.block.backgrounds {
            for span in line.clusters().chunk_by(|a, b| {
                self.block.cell(a).style.background == self.block.cell(b).style.background
            }) {
                if let Some(bg) = self.block.cell(&span[0]).style.background {
                    self.rect(columns(span), self.y, height, bg);
                }
            }
        }
        if let Some(selection) = &self.options.selection {
            for range in line.selection(selection.bytes.clone()) {
                self.rect(range, self.y, height, selection.color);
            }
        }
    }

    fn foreground(&mut self, line: &VisualLine<'_, '_>) {
        let block = self.block;
        let default_ink = self.options.ink;
        let resolved_ink = |slot: &VisualSlot| {
            let style = block.cell(slot).style;
            let mut color = style.foreground.unwrap_or(default_ink);
            if style.dim {
                color[3] /= 2;
            }
            color
        };
        let slots = line.clusters();
        let metrics = self.block.metrics;
        let mut decorations = false;
        let mut remaining = slots;
        while let Some((first, rest)) = remaining.split_first() {
            let current = remaining;
            remaining = rest;
            let cell = block.cell(first);
            decorations |= cell.style.underline || cell.style.strikethrough;
            let Some(id) = cell.group else {
                continue;
            };
            let group = &block.groups[id as usize];
            let x = self.x + i64::from(first.columns().start);
            // Ordinary graphemes need no scan for adjacent colors or glyph
            // ownership. Only a multi-grapheme shaping group can split ink.
            if group.bytes == first.byte_range() {
                self.draw_group(group, x, resolved_ink(first), self.options.clip);
                continue;
            }
            let n = rest
                .iter()
                .take_while(|slot| block.cell(slot).group == Some(id))
                .count();
            let cluster = &current[..=n];
            decorations |= rest[..n].iter().any(|s| {
                let style = block.cell(s).style;
                style.underline || style.strikethrough
            });
            remaining = &rest[n..];
            // Exterior bearings may extend past the advance box. Clip only
            // at a foreground transition inside the shaping group.
            for span in cluster.chunk_by(|a, b| resolved_ink(a) == resolved_ink(b)) {
                let mut clip = self.options.clip;
                if !std::ptr::eq(&span[0], first) {
                    clip.left = clip.left.max(self.edge(columns(span).start));
                }
                if !std::ptr::eq(span.last().unwrap(), cluster.last().unwrap()) {
                    clip.right = clip.right.min(self.edge(columns(span).end));
                }
                self.draw_group(group, x, resolved_ink(&span[0]), clip);
            }
        }
        if decorations {
            for span in slots.chunk_by(|a, b| self.block.cell(a).style == self.block.cell(b).style)
            {
                let style = self.block.cell(&span[0]).style;
                let ink = resolved_ink(&span[0]);
                for (draw, offset) in [
                    (style.underline, metrics.underline),
                    (style.strikethrough, metrics.strike),
                ] {
                    if draw {
                        self.rect(
                            columns(span),
                            self.y.saturating_add(offset),
                            metrics.thickness as u32,
                            ink,
                        );
                    }
                }
            }
        }
    }

    #[inline]
    fn draw_group(&mut self, group: &Group, x: i64, ink: Color, clip: Rect) {
        if ink[3] == 0 || clip.is_empty() {
            return;
        }
        let y = self.y.saturating_add(self.block.metrics.baseline);
        for glyph in &self.block.glyphs[group.glyphs.clone()] {
            let strike = &glyph.strike;
            let position = x + i64::from(glyph.x);
            let (left, phase) = if strike.images.len() == 1 {
                (px(position), 0)
            } else {
                let quarters = (position + 8) >> 4;
                (
                    (quarters >> 2).clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32,
                    (quarters & 3) as u8,
                )
            };
            let image = &strike.images[phase as usize];
            let place = image.placement;
            let left = left.saturating_add(place.left);
            let top = y.saturating_add(glyph.y).saturating_sub(place.top);
            let bounds = Rect::new(
                left,
                top,
                left.saturating_add_unsigned(place.width),
                top.saturating_add_unsigned(place.height),
            );
            let visible = clip.intersect(bounds);
            if !visible.is_empty() {
                self.target.glyph(GlyphDraw {
                    key: GlyphKey {
                        phase,
                        ..strike.key
                    },
                    bytes: group.bytes.clone(),
                    origin: [left, top],
                    clip: visible,
                    ink,
                    image,
                });
            }
        }
    }
}

fn columns(span: &[VisualSlot]) -> Range<u32> {
    span[0].columns().start..span.last().unwrap().columns().end
}

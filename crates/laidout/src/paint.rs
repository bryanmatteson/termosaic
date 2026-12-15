//! Clipped drawing commands and a safe CPU compositor.
//!
//! A host can implement [`PaintTarget`] to upload each unique [`GlyphKey`]
//! to an atlas once. [`Canvas`] executes the same commands into borrowed
//! premultiplied RGBA pixels. Coordinates are signed device pixels, y down.
//! Input colors are straight RGBA. Blending is in the supplied color space.

use std::ops::Range;

use swash::scale::{
    image::{Content, Image},
    Source,
};

use crate::Affinity;

/// Straight red, green, blue and alpha channels.
pub type Color = [u8; 4];

/// A half-open pixel rectangle. An inverted or zero-size rectangle is empty.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Rect {
    /// Inclusive left edge.
    pub left: i32,
    /// Inclusive top edge.
    pub top: i32,
    /// Exclusive right edge.
    pub right: i32,
    /// Exclusive bottom edge.
    pub bottom: i32,
}

impl Rect {
    /// Construct from edge coordinates.
    pub const fn new(left: i32, top: i32, right: i32, bottom: i32) -> Self {
        Self {
            left,
            top,
            right,
            bottom,
        }
    }

    /// The pixels covered by both rectangles.
    pub fn intersect(self, other: Self) -> Self {
        Self::new(
            self.left.max(other.left),
            self.top.max(other.top),
            self.right.min(other.right),
            self.bottom.min(other.bottom),
        )
    }

    /// Whether this rectangle contains no pixels.
    pub fn is_empty(self) -> bool {
        self.left >= self.right || self.top >= self.bottom
    }
}

/// A source selection, drawn over backgrounds and under glyphs.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Selection {
    /// Logical UTF-8 byte interval. Partial graphemes are selected whole.
    pub bytes: Range<usize>,
    /// Highlight fill.
    pub color: Color,
}

/// A one-device-pixel insertion caret, drawn last.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Cursor {
    /// Logical UTF-8 position.
    pub byte: usize,
    /// Preferred edge at a soft wrap or direction change.
    pub affinity: Affinity,
    /// Caret color.
    pub color: Color,
}

/// Per-paint state. Scrolling changes the origin, independently of layout.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PaintOptions {
    /// Top left of the entire layout in target pixels.
    pub origin: [i32; 2],
    /// Scissor in target pixels. Limits the rows visited during painting.
    pub clip: Rect,
    /// Ink for spans without an explicit foreground.
    pub ink: Color,
    /// Optional highlight.
    pub selection: Option<Selection>,
    /// Optional insertion marker.
    pub cursor: Option<Cursor>,
}

impl PaintOptions {
    /// Black ink, no overlays, origin at zero.
    pub fn new(clip: Rect) -> Self {
        Self {
            origin: [0, 0],
            clip,
            ink: [0, 0, 0, 255],
            selection: None,
            cursor: None,
        }
    }
}

/// Process-local atlas identity. Independent of foreground, clip and source.
/// Use the entire value as the key, including the subpixel position.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub struct GlyphKey {
    /// Unique registered face.
    pub font: u64,
    /// Glyph index in the face.
    pub glyph: u16,
    /// Device em size in 1/64 pixels.
    pub size: u32,
    /// Horizontal origin in quarters of a pixel, from zero to three.
    pub phase: u8,
}

/// Format of a tightly packed glyph bitmap.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BitmapFormat {
    /// One coverage byte per pixel. Modulate by ink.
    Alpha,
    /// Four premultiplied RGBA bytes per pixel. Modulate by ink alpha only.
    Color,
}

/// One clipped draw of a cached glyph. A multicolored ligature can produce
/// several draws sharing a key and origin with nonoverlapping clips.
#[derive(Clone)]
pub struct GlyphDraw<'a> {
    /// Identity for host texture caching.
    pub key: GlyphKey,
    /// Entire logical source cluster.
    pub bytes: Range<usize>,
    /// Top left of the *unclipped* bitmap.
    pub origin: [i32; 2],
    /// Intersection of the bitmap and the requested paint region.
    pub clip: Rect,
    /// Resolved foreground, including dimming.
    pub ink: Color,
    pub(crate) image: &'a Image,
}

impl GlyphDraw<'_> {
    /// Width and height of the unclipped bitmap.
    pub fn size(&self) -> [u32; 2] {
        [self.image.placement.width, self.image.placement.height]
    }

    /// Row-major bytes. Retain the key or copy into an atlas during the call.
    pub fn data(&self) -> &[u8] {
        &self.image.data
    }

    /// Interpretation of [`Self::data`].
    pub fn format(&self) -> BitmapFormat {
        if self.image.content == Content::Color {
            BitmapFormat::Color
        } else {
            BitmapFormat::Alpha
        }
    }
}

// Swash composites COLR layers into premultiplied pixels. Embedded PNGs
// decode to straight RGBA. Normalize once, before sharing an image.
pub(crate) fn normalize(image: &mut Image) {
    if image.content == Content::Color && matches!(image.source, Source::ColorBitmap(_)) {
        for p in image.data.chunks_exact_mut(4) {
            let a = p[3];
            for channel in &mut p[..3] {
                *channel = mul(*channel, a);
            }
        }
    }
}

/// Immediate-mode back end. Execute calls in order using source-over.
/// Implementations control their own storage and can batch adjacent draws.
pub trait PaintTarget {
    /// Fill a clipped rectangle.
    fn fill(&mut self, rect: Rect, color: Color);
    /// Composite a glyph, respecting its clip even on an atlas cache hit.
    fn glyph(&mut self, glyph: GlyphDraw<'_>);
}

/// A borrowed, optionally padded premultiplied RGBA8 surface.
pub struct Canvas<'a> {
    pixels: &'a mut [[u8; 4]],
    bounds: Rect,
    stride: usize,
}

impl<'a> Canvas<'a> {
    /// Borrow tightly packed pixels. Reject unrepresentable dimensions or
    /// insufficient storage without touching the destination.
    pub fn new(pixels: &'a mut [[u8; 4]], width: usize, height: usize) -> Option<Self> {
        Self::with_stride(pixels, width, height, width)
    }

    /// Borrow a surface with a row stride in pixels. Padding is never written.
    pub fn with_stride(
        pixels: &'a mut [[u8; 4]],
        width: usize,
        height: usize,
        stride: usize,
    ) -> Option<Self> {
        let bounds = Rect::new(0, 0, width.try_into().ok()?, height.try_into().ok()?);
        if stride < width || width == 0 || height == 0 {
            return None;
        }
        let required = stride.checked_mul(height - 1)?.checked_add(width)?;
        Some(Self {
            pixels: pixels.get_mut(..required)?,
            bounds,
            stride,
        })
    }

    /// The surface clip rectangle.
    pub fn bounds(&self) -> Rect {
        self.bounds
    }

    /// Replace the entire surface, including alpha.
    pub fn clear(&mut self, color: Color) {
        let color = premultiply(color);
        if self.stride == self.bounds.right as usize {
            self.pixels.fill(color);
        } else {
            for row in self.pixels.chunks_mut(self.stride) {
                row[..self.bounds.right as usize].fill(color);
            }
        }
    }

    /// Read the premultiplied pixels, including any inter-row padding.
    pub fn pixels(&self) -> &[[u8; 4]] {
        self.pixels
    }
}

#[inline]
fn mul(a: u8, b: u8) -> u8 {
    ((u16::from(a) * u16::from(b) + 127) / 255) as u8
}

#[inline]
pub(crate) fn premultiply([r, g, b, a]: Color) -> Color {
    [mul(r, a), mul(g, a), mul(b, a), a]
}

#[inline]
fn over(dst: &mut Color, src: Color) {
    let inv = 255 - src[3];
    for i in 0..4 {
        dst[i] = src[i].saturating_add(mul(dst[i], inv));
    }
}

impl PaintTarget for Canvas<'_> {
    fn fill(&mut self, rect: Rect, color: Color) {
        let area = rect.intersect(self.bounds);
        if area.is_empty() || color[3] == 0 {
            return;
        }
        let color = premultiply(color);
        for y in area.top..area.bottom {
            let base = y as usize * self.stride;
            let row = &mut self.pixels[base + area.left as usize..base + area.right as usize];
            if color[3] == 255 {
                row.fill(color);
            } else {
                for dst in row {
                    over(dst, color);
                }
            }
        }
    }

    fn glyph(&mut self, glyph: GlyphDraw<'_>) {
        let [width, height] = glyph.size();
        let [x, y] = glyph.origin;
        let area = glyph.clip.intersect(self.bounds).intersect(Rect::new(
            x,
            y,
            x.saturating_add_unsigned(width),
            y.saturating_add_unsigned(height),
        ));
        let [r, g, b, a] = glyph.ink;
        if area.is_empty() || a == 0 {
            return;
        }
        let count = (area.right - area.left) as usize;
        let offset = area.left.abs_diff(x) as usize;
        let data = glyph.data();
        let format = glyph.format();
        for dy in area.top..area.bottom {
            let src = dy.abs_diff(y) as usize * width as usize + offset;
            let dst = dy as usize * self.stride + area.left as usize;
            let row = &mut self.pixels[dst..dst + count];
            match format {
                BitmapFormat::Alpha => {
                    for (dst, &coverage) in row.iter_mut().zip(&data[src..src + count]) {
                        if coverage != 0 {
                            let alpha = mul(a, coverage);
                            if alpha == 255 {
                                *dst = glyph.ink;
                            } else {
                                over(dst, premultiply([r, g, b, alpha]));
                            }
                        }
                    }
                }
                BitmapFormat::Color => {
                    for (dst, p) in row
                        .iter_mut()
                        .zip(data[src * 4..(src + count) * 4].chunks_exact(4))
                    {
                        over(
                            dst,
                            [mul(p[0], a), mul(p[1], a), mul(p[2], a), mul(p[3], a)],
                        );
                    }
                }
            }
        }
    }
}

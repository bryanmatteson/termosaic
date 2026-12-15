//! GPU-ready RGBA atlas and per-frame instance stream.
//!
//! Allocate and [populate](GlyphAtlas::prepare) a texture on a worker.
//! Upload [`GlyphAtlas::pixels`] once. Each frame, use [`QuadBatch`] as the
//! [`PaintTarget`] and draw six vertices per [`Quad`], in order. Sample the
//! atlas with integer coordinates. Multiply premultiplied texels by `tint`
//! and use source-over blending (one, one minus source alpha).
//!
//! The atlas is append-only. A preparation error leaves previous entries
//! and offsets valid. Swap in a newly prepared atlas for compaction or eviction.

use crate::paint::{BitmapFormat, Color, GlyphDraw, GlyphKey, PaintTarget, Rect};
use crate::typography::ShapedText;

/// A failed atlas upload or batch. No automatic resizing occurs.
#[derive(Clone, Copy, Debug, Eq, PartialEq, thiserror::Error)]
pub enum AtlasError {
    /// Texture is too small or its dimensions cannot be represented.
    #[error("glyph atlas has insufficient space")]
    Full,
    /// The block contains an image not uploaded to the active atlas.
    #[error("glyph not present in atlas")]
    Missing(GlyphKey),
    /// The instance buffer filled up. The count includes all requested quads.
    #[error("need {0} quad slots")]
    Capacity(usize),
}

// A face and em size share a sparse table over the font's 16-bit glyph
// space. A page costs 1 KiB only when populated. All four subpixel phases
// of a glyph live together. No coordinate of a nonempty sprite can be MAX.
const VACANT: [u32; 2] = [u32::MAX; 2];

struct FaceOffsets {
    key: (u64, u32),
    pages: Vec<Option<Box<[u32; 256]>>>,
    sprites: Vec<[[u32; 2]; 4]>,
}

impl FaceOffsets {
    #[inline]
    fn get(&self, key: GlyphKey) -> Option<[u32; 2]> {
        let [page, slot] = key.glyph.to_be_bytes();
        let id = self.pages.get(page as usize)?.as_ref()?[slot as usize];
        let xy = *self.sprites.get(id as usize)?.get(key.phase as usize)?;
        (xy != VACANT).then_some(xy)
    }

    fn insert(&mut self, key: GlyphKey, xy: [u32; 2]) {
        let [page, slot] = key.glyph.to_be_bytes();
        if self.pages.len() <= page as usize {
            self.pages.resize_with(page as usize + 1, || None);
        }
        let ids = self.pages[page as usize].get_or_insert_with(|| Box::new([u32::MAX; 256]));
        let id = &mut ids[slot as usize];
        if *id == u32::MAX {
            // At most 65,536 entries per face and size.
            *id = self.sprites.len() as u32;
            self.sprites.push([VACANT; 4]);
        }
        self.sprites[*id as usize][key.phase as usize] = xy;
    }
}

/// One texture page of immutable premultiplied glyph sprites.
pub struct GlyphAtlas {
    size: [u32; 2],
    pixels: Vec<Color>,
    faces: Vec<FaceOffsets>,
    images: usize,
    pen: [u32; 2],
    next_y: u32,
    dirty_from: u32,
}

impl GlyphAtlas {
    /// Reserve a CPU-side texture, up to the caller's device limits.
    pub fn new(width: u32, height: u32) -> Result<Self, AtlasError> {
        let count = (width as usize)
            .checked_mul(height as usize)
            .filter(|&n| n > 0)
            .ok_or(AtlasError::Full)?;
        let mut pixels = Vec::new();
        pixels
            .try_reserve_exact(count)
            .map_err(|_| AtlasError::Full)?;
        pixels.resize(count, [0; 4]);
        Ok(Self {
            size: [width, height],
            pixels,
            faces: Vec::new(),
            images: 0,
            pen: [0; 2],
            next_y: 0,
            dirty_from: height,
        })
    }

    /// Texture width and height in pixels.
    pub fn size(&self) -> [u32; 2] {
        self.size
    }

    /// Tightly packed rows of RGBA8 texels.
    pub fn pixels(&self) -> &[Color] {
        &self.pixels
    }

    /// Number of resident images including subpixel variants.
    pub fn image_count(&self) -> usize {
        self.images
    }

    /// Consume the pending upload as a first row and tightly packed RGBA8
    /// texels. Upload whole rows with a byte stride of `size()[0] * 4`.
    /// The current shelf may extend an earlier upload. A cache hit produces
    /// no change. A full texture upload can always use [pixels](Self::pixels).
    pub fn take_dirty_rows(&mut self) -> Option<(u32, &[Color])> {
        let start = self.dirty_from;
        if start >= self.next_y {
            return None;
        }
        let width = self.size[0] as usize;
        self.dirty_from = self.size[1];
        Some((
            start,
            &self.pixels[start as usize * width..self.next_y as usize * width],
        ))
    }

    /// Pack every glyph and horizontal phase in a block. Returns the number
    /// of new images. A subsequent draw only reads the atlas.
    pub fn prepare(&mut self, block: &ShapedText<'_>) -> Result<usize, AtlasError> {
        let before = self.image_count();
        block.visit_images(|key, size, format, data| {
            let face = (key.font, key.size);
            let index = self.faces.binary_search_by_key(&face, |f| f.key);
            if index.is_ok_and(|i| self.faces[i].get(key).is_some()) {
                return Ok(());
            }
            let [w, h] = size;
            let [width, height] = self.size;
            if w > width || h > height {
                return Err(AtlasError::Full);
            }
            let [mut x, mut y] = self.pen;
            if x > width - w {
                x = 0;
                y = self.next_y;
            }
            if y > height - h {
                return Err(AtlasError::Full);
            }
            let bytes = if format == BitmapFormat::Alpha { 1 } else { 4 };
            for (row, src) in data.chunks_exact(w as usize * bytes).enumerate() {
                let start = (y as usize + row) * width as usize + x as usize;
                let dst = &mut self.pixels[start..start + w as usize];
                if bytes == 1 {
                    for (p, &a) in dst.iter_mut().zip(src) {
                        *p = [a; 4];
                    }
                } else {
                    dst.as_flattened_mut().copy_from_slice(src);
                }
            }
            self.dirty_from = self.dirty_from.min(y);
            self.next_y = self.next_y.max(y + h);
            self.pen = [x + w, y];
            let index = index.unwrap_or_else(|i| {
                self.faces.insert(
                    i,
                    FaceOffsets {
                        key: face,
                        pages: Vec::new(),
                        sprites: Vec::new(),
                    },
                );
                i
            });
            self.faces[index].insert(key, [x, y]);
            self.images += 1;
            Ok(())
        })?;
        Ok(self.image_count() - before)
    }

    /// Begin writing caller-owned instances. No per-frame cache growth.
    pub fn batch<'a>(&'a self, output: &'a mut [Quad]) -> QuadBatch<'a> {
        QuadBatch {
            faces: &self.faces,
            current: self.faces.first(),
            output,
            count: 0,
            missing: None,
        }
    }
}

/// A 32-byte GPU instance. Pixel bounds are already clipped. For a textured
/// quad add the integer displacement from the clipped top left to `uv`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Quad {
    /// Inclusive left and top, exclusive right and bottom.
    pub bounds: [i32; 4],
    /// Texture location of the top left pixel.
    pub uv: [u32; 2],
    /// Premultiplied RGBA color. Color images only receive opacity.
    pub tint: Color,
    /// One for a textured quad. Zero for a solid rectangle.
    pub textured: u32,
}

/// A fixed-capacity writer. Always call [`Self::finish`] before submission.
/// An incomplete batch never returns a drawable prefix.
pub struct QuadBatch<'a> {
    faces: &'a [FaceOffsets],
    current: Option<&'a FaceOffsets>,
    output: &'a mut [Quad],
    count: usize,
    missing: Option<GlyphKey>,
}

impl<'a> QuadBatch<'a> {
    fn push(&mut self, rect: Rect, uv: [u32; 2], tint: Color, textured: u32) {
        if let Some(quad) = self.output.get_mut(self.count) {
            *quad = Quad {
                bounds: [rect.left, rect.top, rect.right, rect.bottom],
                uv,
                tint,
                textured,
            };
        }
        self.count += 1;
    }

    /// Return only the complete ordered stream, or a typed capacity/cache error.
    pub fn finish(self) -> Result<&'a [Quad], AtlasError> {
        if let Some(key) = self.missing {
            return Err(AtlasError::Missing(key));
        }
        self.output
            .get(..self.count)
            .ok_or(AtlasError::Capacity(self.count))
    }
}

impl PaintTarget for QuadBatch<'_> {
    fn fill(&mut self, rect: Rect, color: Color) {
        if !rect.is_empty() && color[3] != 0 {
            self.push(rect, [0; 2], crate::paint::premultiply(color), 0);
        }
    }

    fn glyph(&mut self, glyph: GlyphDraw<'_>) {
        let key = (glyph.key.font, glyph.key.size);
        if self.current.is_none_or(|face| face.key != key) {
            self.current = self
                .faces
                .binary_search_by_key(&key, |f| f.key)
                .ok()
                .map(|i| &self.faces[i]);
        }
        let Some([x, y]) = self.current.and_then(|face| face.get(glyph.key)) else {
            self.missing.get_or_insert(glyph.key);
            return;
        };
        let tint = match glyph.format() {
            BitmapFormat::Alpha => crate::paint::premultiply(glyph.ink),
            BitmapFormat::Color => [glyph.ink[3]; 4],
        };
        let uv = [
            x + glyph.clip.left.abs_diff(glyph.origin[0]),
            y + glyph.clip.top.abs_diff(glyph.origin[1]),
        ];
        self.push(glyph.clip, uv, tint, 1);
    }
}

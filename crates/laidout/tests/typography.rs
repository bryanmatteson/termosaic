#![cfg(feature = "typography")]

use std::num::NonZeroU32;
use std::ops::Range;

use laidout::paint::{
    Canvas, Color, Cursor, GlyphDraw, GlyphKey, PaintOptions, PaintTarget, Rect, Selection,
};
use laidout::typography::{
    Align, FontSystem, ShapedText, Style, TypesetError, TypesetOptions, Variant,
};
use laidout::{
    Affinity, Doc, LineSlot, RenderOptions, Renderer, StyleSpan, StyledText, TextBuffer, TextError,
    VisualSlot, WrapMode,
};

const LATIN: &[u8] = include_bytes!("fixtures/fonts/NotoSans-Regular.ttf");
const ARABIC: &[u8] = include_bytes!("fixtures/fonts/NotoSansArabic.ttf");
const HEBREW: &[u8] = include_bytes!("fixtures/fonts/NotoSansHebrew.ttf");
const RED: Color = [255, 0, 0, 255];
const BLACK: Color = [0, 0, 0, 255];
const BLUE: Color = [0, 0, 255, 255];

fn fonts() -> FontSystem<'static> {
    let mut fonts = FontSystem::new();
    for bytes in [LATIN, ARABIC, HEBREW] {
        fonts.add(bytes, 0, Variant::Regular).unwrap();
    }
    fonts
}

fn options() -> TypesetOptions<'static> {
    TypesetOptions {
        size: 40.,
        ..Default::default()
    }
}

fn ink(color: Color) -> Style {
    Style {
        foreground: Some(color),
        ..Style::default()
    }
}

fn w(n: u32) -> NonZeroU32 {
    n.try_into().unwrap()
}

type Draw = (GlyphKey, Range<usize>, [i32; 2], Rect, Color);

#[derive(Default, Debug, PartialEq)]
struct Commands {
    fills: Vec<(Rect, Color)>,
    glyphs: Vec<Draw>,
}

impl PaintTarget for Commands {
    fn fill(&mut self, rect: Rect, color: Color) {
        self.fills.push((rect, color));
    }
    fn glyph(&mut self, glyph: GlyphDraw<'_>) {
        assert!(!glyph.data().is_empty());
        assert!(!glyph.clip.is_empty());
        self.glyphs
            .push((glyph.key, glyph.bytes, glyph.origin, glyph.clip, glyph.ink));
    }
}

fn draw(block: &ShapedText<'_>, paint: &PaintOptions) -> Commands {
    let mut target = Commands::default();
    block
        .layout(w(560), &mut [LineSlot::default(); 80])
        .unwrap()
        .align(Align::Left)
        .paint(&mut target, paint, &mut [VisualSlot::default(); 120])
        .unwrap();
    target
}

fn paint() -> PaintOptions {
    PaintOptions::new(Rect::new(0, 0, 560, 400))
}

#[test]
fn ligature_keeps_one_glyph_and_two_exterior_bearings_across_paint_boundaries() {
    let mut fonts = fonts();
    let mut block = fonts.shape("office", options(), ink(BLACK), &[]).unwrap();
    // Independently measured with hb-shape on the fixture. The four advances
    // are 605, 946, 480 and 564 font units at 1000 units per em.
    assert_eq!(block.glyph_count(), 4);
    let line = block
        .layout(w(560), &mut [LineSlot::default()])
        .unwrap()
        .lines()
        .max_columns();
    assert!(line.abs_diff(6643) <= 2, "width {line}");
    let plain = draw(&block, &paint());
    assert_eq!(plain.glyphs[1].1, 1..4);
    block
        .restyle(ink(BLACK), &[StyleSpan::new(2..3, ink(RED))])
        .unwrap();
    let split = draw(&block, &paint());
    assert_eq!(split.glyphs.len(), 6);
    let (key, _, origin, bounds, _) = plain.glyphs[1];
    let mut left = bounds.left;
    for ((k, bytes, pos, clip, color), expected) in
        split.glyphs[1..4].iter().zip([BLACK, RED, BLACK])
    {
        assert_eq!((*k, bytes, *pos, *color), (key, &(1..4), origin, expected));
        assert_eq!(clip.left, left);
        left = clip.right;
    }
    assert_eq!(left, bounds.right);
    let initial = fonts
        .shape(
            "office",
            options(),
            ink(BLACK),
            &[StyleSpan::new(2..3, ink(RED))],
        )
        .unwrap();
    assert_eq!(draw(&initial, &paint()), split);
    let separate = fonts
        .shape(
            "office",
            TypesetOptions {
                features: &[(*b"liga", 0)],
                ..options()
            },
            ink(BLACK),
            &[],
        )
        .unwrap();
    assert_eq!(separate.glyph_count(), 6);
    let mut lines = [LineSlot::default(); 6];
    let view = block.layout(w(12), &mut lines).unwrap();
    assert_eq!(view.lines().line(1).unwrap().text(), "ffi");
    let mut scratch = [VisualSlot::default(); 6];
    let up = view
        .caret(1, Affinity::Upstream, &mut scratch)
        .unwrap()
        .unwrap();
    let down = view
        .caret(1, Affinity::Downstream, &mut scratch)
        .unwrap()
        .unwrap();
    assert_eq!((up.line, down.line), (0, 1));
}

#[test]
fn arabic_forms_survive_colors_and_fallback_and_reuse_cached_images() {
    let mut fonts = fonts();
    let block = fonts
        .shape(
            "سلام",
            options(),
            ink(BLACK),
            &[StyleSpan::new(2..4, ink(RED))],
        )
        .unwrap();
    assert_eq!(block.missing_glyphs(), 0);
    assert_eq!(block.glyph_count(), 3);
    assert_eq!(fonts.cached_glyphs(), 3);
    let mut commands = draw(&block, &paint());
    commands.glyphs.dedup_by_key(|g| g.0);
    // hb-shape on this exact subset returns meem, lam-alef, initial seen.
    assert_eq!(
        commands
            .glyphs
            .iter()
            .map(|g| g.0.glyph)
            .collect::<Vec<_>>(),
        [37, 36, 45]
    );
    assert_eq!(commands.glyphs[1].1, 2..6);
    let other = fonts.shape("سلام", options(), ink(BLUE), &[]).unwrap();
    assert_eq!(fonts.cached_glyphs(), 3);
    let mut rows = [LineSlot::default(); 6];
    assert_eq!(
        other.layout(w(10), &mut rows).unwrap().lines().line_count(),
        1
    );
    drop(other);
    fonts.prune();
    assert_eq!(fonts.cached_glyphs(), 3);
    drop(block);
    fonts.prune();
    assert_eq!(fonts.cached_glyphs(), 0);
}

#[test]
fn actual_mixed_direction_pixels_and_affinity_share_selection_geometry() {
    let block = fonts()
        .shape("ab אבג cd", options(), ink(BLACK), &[])
        .unwrap();
    assert_eq!(block.missing_glyphs(), 0);
    let mut scratch = [VisualSlot::default(); 12];
    let mut lines = [LineSlot::default(); 2];
    let layout = block.layout(w(560), &mut lines).unwrap();
    let mut options = paint();
    options.selection = Some(Selection {
        bytes: 1..5,
        color: BLUE,
    });
    options.cursor = Some(Cursor {
        byte: 3,
        affinity: Affinity::Downstream,
        color: RED,
    });
    let cmds = draw(&block, &options);
    assert_eq!(cmds.fills.len(), 3);
    let a = cmds.fills[0].0;
    let b = cmds.fills[1].0;
    assert!(a.right < b.left);
    assert_eq!(cmds.fills[2].1, RED);
    assert_eq!(cmds.fills[2].0.left, b.right);
    for (x, expected) in [
        (a.right - 1, Affinity::Upstream),
        (b.right - 1, Affinity::Downstream),
    ] {
        let hit = layout.hit_test([x, 10], &mut scratch).unwrap();
        assert_eq!((hit.byte, hit.affinity), (3, expected));
        let resolved = layout
            .caret(hit.byte, hit.affinity, &mut scratch)
            .unwrap()
            .unwrap();
        assert_eq!(resolved, hit);
    }
    let mut pixels = vec![[0; 4]; 560 * 100];
    let mut canvas = Canvas::new(&mut pixels, 560, 100).unwrap();
    layout.paint(&mut canvas, &options, &mut scratch).unwrap();
    for x in 0..560 {
        let expected = if x == b.right {
            RED
        } else if (a.left..a.right).contains(&x) || (b.left..b.right).contains(&x) {
            BLUE
        } else {
            [0; 4]
        };
        assert_eq!(canvas.pixels()[x as usize], expected);
    }
    assert!(canvas.pixels().iter().any(|p| p[3] != 0 && p[3] < 255));
}

#[test]
fn structured_styles_reach_real_faces_and_render_consistently_through_scissors() {
    let mut fonts = fonts();
    let bold = fonts.add(LATIN, 0, Variant::Bold).unwrap();
    let source = Doc::concat([
        Doc::text("of"),
        Doc::annotate(0, Doc::text("fi")),
        Doc::text("ce"),
        Doc::nest(
            2,
            Doc::concat([Doc::hard_line(), Doc::annotate(1, Doc::text("Bold"))]),
        ),
    ]);
    let prepared = source.prepare().unwrap();
    let frame = Renderer::new()
        .frame(&prepared, RenderOptions::fast(w(40)))
        .unwrap();
    let mut slots = [Style::default(); 2];
    let styled = frame
        .styled(ink(BLACK), &mut slots, |style, token| match token {
            0 => Style {
                foreground: Some(RED),
                background: Some([18, 30, 55, 120]),
                ..style
            },
            _ => Style {
                bold: true,
                underline: true,
                strikethrough: true,
                dim: true,
                ..style
            },
        })
        .unwrap();
    let mut text = StyledText::default();
    text.set_frame(&styled);
    assert_eq!(text.text(), "office\n  Bold");
    let block = fonts
        .shape(
            text.text(),
            TypesetOptions {
                wrap: WrapMode::NoWrap,
                ..options()
            },
            Style::default(),
            text.spans(),
        )
        .unwrap();
    let cmds = draw(&block, &paint());
    assert_eq!(cmds.glyphs.last().unwrap().0.font, bold);
    assert_eq!(cmds.glyphs.last().unwrap().4[3], 127);
    assert_eq!(cmds.fills.len(), 3);
    assert!(cmds.glyphs.iter().any(|g| g.1 == (1..4)));
    let mut rows = [LineSlot::default(); 2];
    let layout = block
        .layout(w(256), &mut rows)
        .unwrap()
        .align(Align::Center);
    let mut visuals = [VisualSlot::default(); 12];
    let draw_tiles = |tiles: &[Rect]| {
        let mut pixels = vec![[0; 4]; 256 * 128];
        let mut canvas = Canvas::new(&mut pixels, 256, 128).unwrap();
        let mut visuals = [VisualSlot::default(); 12];
        for tile in tiles {
            let mut opts = PaintOptions::new(*tile);
            opts.origin = [-11, -7];
            layout.paint(&mut canvas, &opts, &mut visuals).unwrap();
        }
        pixels
    };
    let full = draw_tiles(&[Rect::new(0, 0, 256, 128)]);
    assert_eq!(
        full,
        draw_tiles(&[
            Rect::new(0, 0, 119, 58),
            Rect::new(119, 0, 256, 58),
            Rect::new(0, 58, 256, 128)
        ])
    );
    assert!(full.iter().any(|p| p[0] > 100));
    let first = layout
        .caret(0, Affinity::Downstream, &mut visuals)
        .unwrap()
        .unwrap();
    assert!(first.position[0] > 45);
}

#[test]
fn clipped_rows_need_only_visible_capacity_and_errors_are_atomic() {
    let block = fonts()
        .shape("a\nvery_long_identifier\n", options(), ink(RED), &[])
        .unwrap();
    let mut rows = [LineSlot::default(); 4];
    let layout = block.layout(w(560), &mut rows).unwrap();
    assert_eq!(layout.lines().line_count(), 3);
    assert_eq!(layout.visual_capacity(), 20);
    let mut out = Commands::default();
    let mut visual = [VisualSlot::default(); 1];
    let error = layout.paint(&mut out, &paint(), &mut visual).unwrap_err();
    assert!(matches!(
        error,
        TextError::BufferTooSmall {
            buffer: TextBuffer::Visual,
            required: 20,
            ..
        }
    ));
    assert_eq!(out, Commands::default());
    layout
        .paint(
            &mut out,
            &PaintOptions::new(Rect::new(0, 0, 560, 30)),
            &mut visual,
        )
        .unwrap();
    assert_eq!(out.glyphs.len(), 1);
    let end = layout.hit_test([i32::MAX, i32::MAX], &mut []).unwrap();
    assert_eq!((end.byte, end.line), (block.text().len(), 2));
    let mut extreme = paint();
    extreme.origin = [i32::MIN, i32::MAX];
    assert_eq!(draw(&block, &extreme), Commands::default());
}

#[test]
fn invalid_fonts_and_paint_edits_fail_without_mutation() {
    let mut fonts = FontSystem::new();
    assert!(matches!(
        fonts.add(b"bad", 0, Variant::Regular),
        Err(TypesetError::InvalidFont)
    ));
    assert!(matches!(
        fonts.shape("x", options(), Style::default(), &[]),
        Err(TypesetError::NoFonts)
    ));
    fonts.add(LATIN, 0, Variant::Regular).unwrap();
    let bad = [StyleSpan::new(0..1, ink(BLUE))];
    assert!(matches!(
        fonts.shape("e\u{301}", options(), ink(RED), &bad),
        Err(TypesetError::Text(TextError::InvalidStyleSpan { .. }))
    ));
    let mut block = fonts.shape("e\u{301}z", options(), ink(RED), &[]).unwrap();
    let before = draw(&block, &paint());
    assert!(block.restyle(ink(BLUE), &bad).is_err());
    assert!(matches!(
        block.restyle(
            ink(BLUE),
            &[StyleSpan::new(
                3..4,
                Style {
                    italic: true,
                    ..ink(BLUE)
                }
            )]
        ),
        Err(TypesetError::FontChanged(3))
    ));
    assert_eq!(draw(&block, &paint()), before);
    assert!(fonts
        .shape(
            "x",
            TypesetOptions {
                size: f32::NAN,
                ..options()
            },
            ink(RED),
            &[]
        )
        .is_err());
    let missing = fonts
        .shape("東京", options(), Style::default(), &[])
        .unwrap();
    assert_eq!(missing.missing_glyphs(), 2);
}

#[test]
fn premultiplied_source_over_preserves_padding_and_clips_negative_origins() {
    let mut pixels = [[13; 4]; 11];
    assert!(Canvas::new(&mut pixels, 4, 3).is_none());
    assert!(Canvas::with_stride(&mut pixels, 4, 1, 3).is_none());
    assert!(Canvas::with_stride(&mut pixels, 1, 3, usize::MAX).is_none());
    let mut canvas = Canvas::with_stride(&mut pixels, 3, 3, 4).unwrap();
    canvas.clear([255, 0, 0, 128]);
    canvas.fill(Rect::new(-30, -40, 2, 1), [0, 0, 255, 128]);
    canvas.fill(Rect::new(2, 1, i32::MAX, i32::MAX), BLACK);
    assert_eq!(pixels[0], [64, 0, 128, 192]);
    assert_eq!(pixels[2], [128, 0, 0, 128]);
    assert_eq!(pixels[3], [13; 4]);
    assert_eq!(pixels[7], [13; 4]);
    assert_eq!(pixels[10], BLACK);
}

#[test]
fn font_caret_coordinates_drive_hit_testing_and_ink_clips() {
    // The subset's GDEF places the caret at 301, not half of 688 units.
    let block = fonts()
        .shape(
            "ff",
            options(),
            ink(BLACK),
            &[StyleSpan::new(1..2, ink(RED))],
        )
        .unwrap();
    assert_eq!(block.glyph_count(), 1);
    let mut lines = [LineSlot::default(); 1];
    let view = block.layout(w(100), &mut lines).unwrap();
    let mut visual = [VisualSlot::default(); 2];
    let hit = view
        .caret(1, Affinity::Downstream, &mut visual)
        .unwrap()
        .unwrap();
    assert_eq!(hit.position, [12, 0]);
    let line = view.lines().line(0).unwrap();
    assert_eq!(line.clusters().next().unwrap().advance, 771);
    assert_eq!(line.columns(), 1761);
    let output = draw(&block, &paint());
    assert_eq!(output.glyphs[0].3.right, hit.position[0]);
    assert_eq!(output.glyphs[1].3.left, hit.position[0]);
    assert_eq!(view.hit_test(hit.position, &mut visual).unwrap().byte, 1);
}

#[test]
fn indexed_viewport_keeps_absolute_bytes_and_skips_offscreen_cursor() {
    let text = "skipped\r\nשלום\nquite_a_long_name\nmore";
    let block = fonts().shape(text, options(), ink(BLACK), &[]).unwrap();
    let mut rows = [LineSlot::default(); 2];
    let anchor = text.find('ש').unwrap();
    let next = text.find("quite").unwrap();
    let width = w(150);
    assert!(block.layout_window(width, anchor - 1, &mut rows).is_none());
    assert!(block.layout_window(width, anchor, &mut []).is_none());
    let view = block.layout_window(width, anchor, &mut rows).unwrap();
    let mut visual = [VisualSlot::default(); 32];
    assert_eq!(view.lines().line(0).unwrap().text(), "שלום");
    assert_eq!(view.lines().line(1).unwrap().byte_range().start, next);
    assert_eq!(view.height(), u64::from(block.metrics().height) * 2);
    assert_eq!(view.hit_test([150, 0], &mut visual).unwrap().byte, anchor);
    assert_eq!(
        view.caret(anchor, Affinity::Downstream, &mut visual)
            .unwrap()
            .unwrap()
            .position,
        [150, 0]
    );
    assert!(view
        .caret(anchor - 1, Affinity::Upstream, &mut [])
        .unwrap()
        .is_none());
    assert!(view
        .caret(text.len(), Affinity::Upstream, &mut [])
        .unwrap()
        .is_none());
    let mut opts = paint();
    opts.cursor = Some(Cursor {
        byte: 0,
        affinity: Affinity::Downstream,
        color: RED,
    });
    opts.selection = Some(Selection {
        bytes: anchor..next,
        color: BLUE,
    });
    let mut out = Commands::default();
    view.paint(&mut out, &opts, &mut visual).unwrap();
    assert_eq!(out.fills.len(), 1);
    assert_eq!(out.fills[0].0.right, 150);
    assert!(out.glyphs.iter().all(|g| g.1.start >= anchor));
    let mut full_rows = [LineSlot::default(); 32];
    let full = block.layout(width, &mut full_rows).unwrap();
    let first = full.lines().caret(anchor).unwrap().line;
    opts.origin[1] = -(first as i32 * block.metrics().height as i32);
    opts.clip = Rect::new(0, 0, 150, view.height() as i32);
    let mut crop = Commands::default();
    full.paint(&mut crop, &opts, &mut visual).unwrap();
    assert_eq!(crop, out);
}

#[test]
fn wrap_removes_cross_line_kerning_and_clipped_cursor_belongs_to_one_row() {
    let mut fonts = fonts();
    let whole = fonts.shape("AV", options(), ink(BLACK), &[]).unwrap();
    let alone = fonts.shape("A", options(), ink(BLACK), &[]).unwrap();
    let width = alone
        .layout(w(30), &mut [LineSlot::default()])
        .unwrap()
        .lines()
        .max_columns();
    let mut rows = [LineSlot::default(); 2];
    let mut first = [LineSlot::default()];
    let mut positions = [VisualSlot::default(); 2];
    let full = whole.layout(w(30), &mut rows).unwrap();
    let window = whole.layout_window(w(30), 0, &mut first).unwrap();
    let row = full.lines().line(0).unwrap();
    assert_eq!(row.text(), "A");
    assert_eq!(row.columns(), width);
    assert_eq!(width, 1636);
    assert_eq!(row.hit_test(width - 1).column, width);
    for affinity in [Affinity::Upstream, Affinity::Downstream] {
        let mut opts = PaintOptions::new(Rect::new(0, 0, 48, whole.metrics().height as i32));
        opts.cursor = Some(Cursor {
            byte: 1,
            affinity,
            color: RED,
        });
        let mut a = Commands::default();
        let mut b = Commands::default();
        full.paint(&mut a, &opts, &mut positions).unwrap();
        window.paint(&mut b, &opts, &mut positions).unwrap();
        assert_eq!(a.fills, b.fills);
        let upstream = affinity == Affinity::Upstream;
        assert_eq!(b.fills.len(), usize::from(upstream));
        assert_eq!(
            window.caret(1, affinity, &mut positions).unwrap().is_some(),
            upstream
        );
        assert_eq!(
            full.caret(1, affinity, &mut positions)
                .unwrap()
                .unwrap()
                .line,
            usize::from(!upstream)
        );
    }
    let wide = whole.layout(w(80), &mut first).unwrap();
    assert!(wide.lines().caret(1).unwrap().column < width);
}

#[test]
fn clipped_long_lines_agree_with_full_visual_order_and_ligature_ink() {
    let mut fonts = fonts();
    for pattern in ["office AV ", "office אבג AV ", "אבג AV office "] {
        let text = pattern.repeat(128);
        let spans = [StyleSpan::new(2..3, ink(RED))];
        let spans = if pattern.starts_with("office") {
            &spans[..]
        } else {
            &[]
        };
        let block = fonts
            .shape(
                &text,
                TypesetOptions {
                    wrap: WrapMode::NoWrap,
                    ..options()
                },
                ink(BLUE),
                spans,
            )
            .unwrap();
        let mut row = [LineSlot::default()];
        let view = block
            .layout_window(w(512), 0, &mut row)
            .unwrap()
            .align(Align::Left);
        let line = view.lines().line(0).unwrap();
        let mut storage = vec![VisualSlot::default(); text.len()];
        let reference = line.visual(block.bidi(), &mut storage).unwrap();
        let mut scratch = [VisualSlot::default(); 128];
        assert!(view.visual_capacity() <= scratch.len());
        let width = (line.columns() / 64) as i32;
        for x in (0..width).step_by(23) {
            let hit = view.hit_test([x, 1], &mut scratch).unwrap();
            let expected = reference.hit_test_with_affinity(x as u32 * 64);
            assert_eq!((hit.byte, hit.affinity), (expected.0.byte, expected.1));
            let caret = view
                .caret(hit.byte, hit.affinity, &mut scratch)
                .unwrap()
                .unwrap();
            assert_eq!(caret.position, hit.position);
        }
        let mut full = vec![[0; 4]; width as usize * 80];
        let mut canvas = Canvas::new(&mut full, width as usize, 80).unwrap();
        let mut opts = PaintOptions::new(canvas.bounds());
        opts.selection = Some(Selection {
            bytes: 2..text.len() - 5,
            color: [0, 50, 100, 80],
        });
        view.paint(&mut canvas, &opts, &mut scratch).unwrap();
        assert!(full.iter().any(|p| p[3] > 100));
        for left in [0, 33, 2605, width / 2, width - 301] {
            let mut tile = vec![[0; 4]; 301 * 80];
            let mut canvas = Canvas::new(&mut tile, 301, 80).unwrap();
            opts.origin = [-left, 0];
            opts.clip = canvas.bounds();
            view.paint(&mut canvas, &opts, &mut scratch).unwrap();
            for (row, tile) in full
                .chunks_exact(width as usize)
                .zip(tile.chunks_exact(301))
            {
                assert_eq!(&row[left as usize..][..301], tile);
            }
        }
    }
}

#[test]
fn local_edits_match_fresh_shaping_including_arabic_joins_and_crlf() {
    use laidout::typography::TextDocument;
    let mut fonts = fonts();
    let mut text = "prefix\r\nofice سلام\nאבג\rtrailer".to_owned();
    let mut doc = TextDocument::new(&mut fonts, &text, options(), ink(BLACK), &[]).unwrap();
    let prefix = std::ptr::from_ref(doc.block(0).unwrap());
    let tail = std::ptr::from_ref(doc.block(3).unwrap());
    let invalid = text.find('س').unwrap() + 1;
    assert!(matches!(
        doc.replace(&mut fonts, invalid..invalid, "!", ink(RED)),
        Err(TypesetError::InvalidEdit(_))
    ));
    assert_eq!(
        doc.replace(&mut fonts, 10..10, "f", ink(BLACK)).unwrap(),
        1..2
    );
    text.insert(10, 'f');
    assert_eq!(prefix, std::ptr::from_ref(doc.block(0).unwrap()));
    assert_eq!(tail, std::ptr::from_ref(doc.block(3).unwrap()));
    let mut seed = 71usize;
    for step in 0..110 {
        let edges: Vec<_> = text
            .char_indices()
            .map(|(i, _)| i)
            .chain([text.len()])
            .collect();
        seed = seed.wrapping_mul(48271).wrapping_add(1);
        let i = seed % edges.len();
        let j = (i + step % 3).min(edges.len() - 1);
        let bytes = edges[i]..edges[j];
        let inserted = [
            "e", "\u{301}", "\r", "\n", "\r\n", "fi", "ل", "ام", "אב", "\u{2028}", "", "AV ",
        ][step % 12];
        doc.replace(&mut fonts, bytes.clone(), inserted, ink(BLACK))
            .unwrap();
        text.replace_range(bytes, inserted);
        let mut out = String::new();
        doc.write_to(&mut out).unwrap();
        assert_eq!(out, text);
        let fresh = TextDocument::new(&mut fonts, &text, options(), ink(BLACK), &[]).unwrap();
        assert_eq!(doc.byte_len(), text.len());
        assert_eq!(doc.line_count(), fresh.line_count());
        for n in 0..doc.line_count() {
            let offset = doc.line_start(n).unwrap();
            assert_eq!(Some(offset), fresh.line_start(n));
            assert_eq!(doc.line_at_byte(offset), Some(n));
            assert_eq!(doc.block(n).unwrap().text(), fresh.block(n).unwrap().text());
        }
        let render = |doc: &TextDocument<'_>| {
            let mut rows = [LineSlot::default(); 64];
            let mut slots = [VisualSlot::default(); 128];
            let view = doc.layout_window(w(106), 0, &mut rows).unwrap();
            let mut commands = Commands::default();
            let hit = view.hit_test([32, 100], &mut slots).unwrap();
            let mut opts = paint();
            opts.selection = Some(Selection {
                bytes: 0..hit.byte,
                color: RED,
            });
            view.paint(&mut commands, &opts, &mut slots).unwrap();
            (commands, hit)
        };
        assert_eq!(render(&doc), render(&fresh));
    }
}

#[test]
fn atlas_instances_are_complete_clipped_and_reusable() {
    use laidout::atlas::{AtlasError, GlyphAtlas, Quad};
    let block = fonts()
        .shape("office שלום", options(), ink(RED), &[])
        .unwrap();
    let mut small = GlyphAtlas::new(1, 1).unwrap();
    assert_eq!(small.prepare(&block), Err(AtlasError::Full));
    let mut atlas = GlyphAtlas::new(512, 512).unwrap();
    let mut out = [Quad::default(); 64];
    let mut rows = [LineSlot::default(); 16];
    let mut slots = [VisualSlot::default(); 32];
    let view = block.layout(w(512), &mut rows).unwrap();
    let mut opts = PaintOptions::new(Rect::new(8, 7, 175, 61));
    opts.origin = [-7, 1];
    opts.selection = Some(Selection {
        bytes: 1..10,
        color: [0, 0, 255, 90],
    });
    let mut batch = atlas.batch(&mut out);
    view.paint(&mut batch, &opts, &mut slots).unwrap();
    assert!(matches!(batch.finish(), Err(AtlasError::Missing(_))));
    assert!(atlas.prepare(&block).unwrap() > 0);
    assert_eq!(atlas.prepare(&block), Ok(0));
    let mut batch = atlas.batch(&mut out);
    view.paint(&mut batch, &opts, &mut slots).unwrap();
    let quads = batch.finish().unwrap();
    let count = quads.len();
    assert!(count > 2);
    assert_eq!(std::mem::size_of::<Quad>(), 32);
    let mut expected = vec![[0u8; 4]; 200 * 80];
    let mut canvas = Canvas::new(&mut expected, 200, 80).unwrap();
    view.paint(&mut canvas, &opts, &mut slots).unwrap();
    let mut actual = vec![[0u8; 4]; 200 * 80];
    let mul = |a: u8, b: u8| ((u32::from(a) * u32::from(b) + 127) / 255) as u8;
    for q in quads {
        let [l, t, r, b] = q.bounds;
        for y in t..b {
            for x in l..r {
                let mut src = q.tint;
                if q.textured != 0 {
                    let [u, v] = q.uv;
                    let texel =
                        atlas.pixels()[((v + (y - t) as u32) * 512 + u + (x - l) as u32) as usize];
                    for c in 0..4 {
                        src[c] = mul(src[c], texel[c]);
                    }
                }
                let dst = &mut actual[(y * 200 + x) as usize];
                for c in 0..4 {
                    dst[c] = src[c] + mul(dst[c], 255 - src[3]);
                }
            }
        }
    }
    assert!(actual == expected);
    let mut batch = atlas.batch(&mut out[..1]);
    view.paint(&mut batch, &opts, &mut slots).unwrap();
    assert_eq!(batch.finish(), Err(AtlasError::Capacity(count)));
}

#[test]
fn worker_edits_share_unchanged_lines_reject_conflicts_and_update_atlas_rows() {
    use laidout::atlas::GlyphAtlas;
    use laidout::typography::TextDocument;

    let mut fonts = fonts();
    let mut doc =
        TextDocument::new(&mut fonts, "ab\r\nabc\nxyz", options(), ink(BLACK), &[]).unwrap();
    let mut mirror = vec![[0u8; 4]; 128 * 512];
    let mut atlas = GlyphAtlas::new(128, 512).unwrap();
    assert!(atlas.take_dirty_rows().is_none());
    for i in 0..doc.line_count() {
        atlas.prepare(doc.block(i).unwrap()).unwrap();
    }
    let (first, data) = atlas.take_dirty_rows().unwrap();
    assert_eq!(first, 0);
    mirror[..data.len()].copy_from_slice(data);
    assert_eq!(mirror, atlas.pixels());
    assert_eq!(atlas.prepare(doc.block(1).unwrap()).unwrap(), 0);
    assert!(atlas.take_dirty_rows().is_none());

    let worker = doc.clone();
    let change = std::thread::scope(|scope| {
        let task = scope.spawn(move || {
            worker
                .prepare_edit(&mut fonts, 4..7, "office\nשלום", ink(RED))
                .unwrap()
        });
        assert_eq!(doc.block(1).unwrap().text(), "abc");
        task.join().unwrap()
    });
    assert_eq!(change.changed_lines(), 1..3);
    for block in change.changed_blocks() {
        atlas.prepare(block).unwrap();
    }
    let (first, data) = atlas.take_dirty_rows().unwrap();
    assert!(first > 0);
    let start = first as usize * 128;
    mirror[start..start + data.len()].copy_from_slice(data);
    assert_eq!(mirror, atlas.pixels());

    let mut other_fonts = crate::fonts();
    let mut foreign = TextDocument::new(
        &mut other_fonts,
        "ab\r\nabc\nxyz",
        options(),
        ink(BLACK),
        &[],
    )
    .unwrap();
    let change = foreign.publish(change).err().unwrap();
    let mut other = doc.clone();
    other
        .replace(&mut other_fonts, 4..7, "new", ink(BLUE))
        .unwrap();
    let change = other.publish(change).err().unwrap();
    assert_eq!(other.block(1).unwrap().text(), "new");
    let retired = doc.publish(change).ok().unwrap();
    assert_eq!(retired.block(1).unwrap().text(), "abc");
    assert!(std::ptr::eq(
        retired.block(0).unwrap(),
        doc.block(0).unwrap()
    ));
    assert!(std::ptr::eq(
        retired.block(2).unwrap(),
        doc.block(3).unwrap()
    ));
    let mut out = String::new();
    doc.write_to(&mut out).unwrap();
    assert_eq!(out, "ab\r\noffice\nשלום\nxyz");
}

#[test]
fn document_preserves_layer_order_across_overlapping_lines_and_partial_redraws() {
    use laidout::typography::TextDocument;
    let mut fonts = fonts();
    let text = "gyff\nAffix\nVg";
    let opts = TypesetOptions {
        line_height: Some(w(14)),
        ..options()
    };
    let style = Style {
        background: Some([245, 249, 255, 255]),
        ..ink(BLACK)
    };
    let spans = [StyleSpan::new(
        6..7,
        Style {
            underline: true,
            ..ink(RED)
        },
    )];
    let doc = TextDocument::new(&mut fonts, text, opts, style, &spans).unwrap();
    let whole = fonts.shape(text, opts, style, &spans).unwrap();
    let mut slots = [LineSlot::default(); 8];
    let view = doc.layout_window(w(256), 0, &mut slots).unwrap();
    let mut rows = [LineSlot::default(); 8];
    let reference = whole.layout(w(256), &mut rows).unwrap();
    let clip = Rect::new(0, 0, 256, 96);
    let mut paint = PaintOptions::new(clip);
    paint.origin = [12, 20];
    paint.selection = Some(Selection {
        bytes: 3..12,
        color: [30, 70, 200, 90],
    });
    paint.cursor = Some(Cursor {
        byte: 0,
        affinity: Affinity::Downstream,
        color: BLUE,
    });
    let mut visual = [VisualSlot::default(); 16];
    let mut expected = vec![[0; 4]; 256 * 96];
    reference
        .paint(
            &mut Canvas::new(&mut expected, 256, 96).unwrap(),
            &paint,
            &mut visual,
        )
        .unwrap();
    // A capital on the second row and descenders on the first row
    // cross the same boundary. Backgrounds must never cover either.
    assert!(expected
        .chunks_exact(256)
        .skip(34)
        .take(10)
        .flatten()
        .any(|p| p[3] > 0 && p[0] < 80));
    let mut actual = vec![[0; 4]; 256 * 96];
    for tiles in [
        &[clip][..],
        &[
            Rect::new(0, 0, 256, 34),
            Rect::new(0, 34, 256, 48),
            Rect::new(0, 48, 256, 96),
        ][..],
    ] {
        actual.fill([0; 4]);
        for tile in tiles {
            paint.clip = *tile;
            view.paint(
                &mut Canvas::new(&mut actual, 256, 96).unwrap(),
                &paint,
                &mut visual,
            )
            .unwrap();
        }
        assert_eq!(actual.iter().zip(&expected).position(|(a, b)| a != b), None);
        for y in 20..34 {
            assert_eq!(actual[y * 256 + 12], BLUE);
        }
    }
}

#[test]
fn document_preflights_only_visible_lines_without_partial_output() {
    use laidout::typography::TextDocument;
    let mut fonts = fonts();
    let opts = TypesetOptions {
        line_height: Some(w(90)),
        ..options()
    };
    let doc = TextDocument::new(
        &mut fonts,
        "a\nvery_long_identifier\nז",
        opts,
        ink(BLACK),
        &[],
    )
    .unwrap();
    let mut rows = [LineSlot::default(); 4];
    let view = doc.layout_window(w(720), 0, &mut rows).unwrap();
    assert_eq!(view.visual_capacity(), 20);
    let mut out = Commands::default();
    let mut opts = PaintOptions::new(Rect::new(0, 0, 720, 270));
    opts.selection = Some(Selection {
        bytes: 0..doc.byte_len(),
        color: RED,
    });
    opts.cursor = Some(Cursor {
        byte: 4,
        affinity: Affinity::Downstream,
        color: BLUE,
    });
    let mut visual = [VisualSlot::default(); 1];
    let err = view.paint(&mut out, &opts, &mut visual).unwrap_err();
    assert!(matches!(
        err,
        TextError::BufferTooSmall {
            required: 20,
            buffer: TextBuffer::Visual,
            ..
        }
    ));
    assert_eq!(out, Commands::default());
    opts.clip = Rect::new(0, 10, 720, 75);
    view.paint(&mut out, &opts, &mut visual).unwrap();
    assert_eq!(out.glyphs.len(), 1);
    assert_eq!(out.glyphs[0].1, 0..1);
    assert_eq!(out.fills.len(), 1);
    opts.clip = Rect::new(0, 0, 0, 300);
    view.paint(&mut out, &opts, &mut []).unwrap();
    assert_eq!(out.glyphs.len(), 1);
}

#[test]
fn fitting_and_wrapped_document_rows_match_full_reflow_and_visual_picking() {
    use laidout::typography::TextDocument;
    let mut fonts = fonts();
    let identifier = "compile_office_identifier_".repeat(16);
    for text in [
        "",
        "  AVATAR\tTo office",
        "A\u{301}VA ",
        "office אבג 123 مرحبا",
        &identifier,
    ] {
        let doc = TextDocument::new(&mut fonts, text, options(), ink(BLACK), &[]).unwrap();
        let block = doc.block(0).unwrap();
        let mut full = vec![LineSlot::default(); block.paragraph().line_capacity()];
        let mut window = full.clone();
        let mut scratch = vec![VisualSlot::default(); text.len() + 1];
        let mut reference = scratch.clone();
        let wide = block
            .layout(w(32000), &mut full)
            .unwrap()
            .lines()
            .max_columns()
            .div_ceil(64)
            .max(2);
        for width in [1, 59, 143, wide - 1, wide, wide + 1] {
            let view = doc.layout_window(w(width), 0, &mut window).unwrap();
            let layout = block.layout(w(width), &mut full).unwrap();
            assert_eq!(view.line_count(), layout.lines().line_count());
            let mut opts = PaintOptions::new(Rect::new(0, 0, width as i32, 256));
            opts.selection = Some(Selection {
                bytes: 0..text.len(),
                color: RED,
            });
            let mut a = Commands::default();
            let mut b = Commands::default();
            view.paint(&mut a, &opts, &mut scratch).unwrap();
            layout.paint(&mut b, &opts, &mut scratch).unwrap();
            assert_eq!(a, b);
            for line in layout.lines().lines(0..layout.lines().line_count()) {
                let visual = line.visual(block.bidi(), &mut reference).unwrap();
                let y = (line.index() as u32 * block.metrics().height) as i32;
                for x in (0..width + 12).step_by(7) {
                    let hit = view.hit_test([x as i32, y], &mut scratch).unwrap();
                    assert_eq!(line.index(), hit.line);
                    let (caret, affinity) = visual.hit_test_with_affinity(x * 64);
                    assert_eq!(
                        (hit.byte, hit.affinity),
                        (caret.byte, affinity),
                        "{text} {width} {x}"
                    );
                    let cursor = layout
                        .caret(hit.byte, hit.affinity, &mut scratch)
                        .unwrap()
                        .unwrap();
                    assert_eq!(cursor.position, hit.position);
                }
            }
        }
    }
}

#[test]
fn document_cursor_inside_line_breaks_matches_one_shaped_block() {
    use laidout::typography::TextDocument;
    let mut fonts = fonts();
    let text = "AV\r\n\r\na\u{2028}z\u{85}b";
    let doc = TextDocument::new(&mut fonts, text, options(), ink(BLACK), &[]).unwrap();
    let block = fonts.shape(text, options(), ink(BLACK), &[]).unwrap();
    let mut rows = [LineSlot::default(); 16];
    let mut full = rows;
    let view = doc.layout_window(w(500), 0, &mut rows).unwrap();
    let reference = block.layout(w(500), &mut full).unwrap();
    let mut scratch = [VisualSlot::default(); 32];
    for byte in 0..=text.len() {
        let mut opts = PaintOptions::new(Rect::new(0, 0, 500, 512));
        opts.cursor = Some(Cursor {
            byte,
            affinity: Affinity::Downstream,
            color: BLUE,
        });
        let mut a = Commands::default();
        let mut b = Commands::default();
        view.paint(&mut a, &opts, &mut scratch).unwrap();
        reference.paint(&mut b, &opts, &mut scratch).unwrap();
        assert_eq!(a.fills, b.fills, "byte {byte}");
        assert_eq!(a.fills.len(), 1, "byte {byte}");
    }
}

#[test]
fn atlas_lookup_preserves_face_size_phase_and_failed_insertions() {
    use laidout::atlas::{AtlasError, GlyphAtlas, Quad};
    let mut a = fonts();
    let mut b = fonts();
    let source = "AVATAR ff";
    let small = a
        .shape(
            source,
            TypesetOptions {
                size: 14.,
                ..options()
            },
            ink(BLACK),
            &[],
        )
        .unwrap();
    let large = a.shape(source, options(), ink(BLACK), &[]).unwrap();
    let other = b.shape(source, options(), ink(BLACK), &[]).unwrap();
    let mut atlas = GlyphAtlas::new(512, 512).unwrap();
    let mut out = [Quad::default(); 64];
    let render = |block: &ShapedText<'_>, atlas: &GlyphAtlas, out: &mut [Quad]| {
        let mut batch = atlas.batch(out);
        block
            .layout(w(500), &mut [LineSlot::default()])
            .unwrap()
            .paint(
                &mut batch,
                &PaintOptions::new(Rect::new(0, 0, 500, 120)),
                &mut [VisualSlot::default(); 16],
            )
            .unwrap();
        batch.finish().map(|quads| quads.to_vec())
    };
    let count = atlas.prepare(&other).unwrap();
    let saved = render(&other, &atlas, &mut out).unwrap();
    assert!(matches!(
        render(&large, &atlas, &mut out),
        Err(AtlasError::Missing(_))
    ));
    assert_eq!(atlas.prepare(&large), Ok(count));
    let second = render(&large, &atlas, &mut out).unwrap();
    assert_ne!(saved[0].uv, second[0].uv);
    assert!(matches!(
        render(&small, &atlas, &mut out),
        Err(AtlasError::Missing(_))
    ));
    assert!(atlas.prepare(&small).unwrap() > 0);
    assert_eq!(render(&other, &atlas, &mut out).unwrap(), saved);
    assert_eq!(render(&large, &atlas, &mut out).unwrap(), second);
    assert_ne!(
        render(&small, &atlas, &mut out).unwrap()[0].uv,
        second[0].uv
    );

    let mut tiny = GlyphAtlas::new(40, 40).unwrap();
    assert_eq!(tiny.prepare(&large), Err(AtlasError::Full));
    let partial = tiny.image_count();
    assert!(partial > 0 && partial < count);
    assert!(matches!(
        render(&large, &tiny, &mut out),
        Err(AtlasError::Missing(_))
    ));
    assert_eq!(tiny.prepare(&large), Err(AtlasError::Full));
    assert_eq!(tiny.image_count(), partial);
}

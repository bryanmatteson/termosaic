//! Render a type specimen from local fonts. Supply a Latin face with an ffi
//! ligature plus Hebrew and Arabic coverage for the full specimen.
//!
//! `typeset page.png regular.ttf [bold=bold.ttf] [title=serif.ttf]`
//! `[italic=serif-italic.ttf] [fallback.ttf ...] [--bench]`

use std::error::Error;
use std::hint::black_box;
use std::io::BufWriter;
use std::num::NonZeroU32;
use std::time::{Duration, Instant};

use laidout::paint::{Canvas, Color, Cursor, PaintOptions, PaintTarget, Rect, Selection};
use laidout::typography::{Align, FontSystem, Style, TypesetOptions, Variant};
use laidout::{
    Affinity, Doc, LineSlot, RenderOptions, Renderer, StyleSpan, StyledText, VisualSlot,
};

type Result<T> = std::result::Result<T, Box<dyn Error>>;
const WIDTH: usize = 1440;
const HEIGHT: usize = 888;
const PAPER: Color = [250, 249, 244, 255];
const INK: Color = [24, 43, 49, 255];
const MUTED: Color = [70, 89, 94, 255];
const TEAL: Color = [0, 111, 101, 255];
const RUBY: Color = [185, 65, 43, 255];
const RULE: Color = [186, 198, 191, 255];

fn ink(color: Color) -> Style {
    Style {
        foreground: Some(color),
        ..Default::default()
    }
}
fn bold(color: Color) -> Style {
    Style {
        bold: true,
        ..ink(color)
    }
}

struct Sample<'a> {
    text: &'a str,
    size: f32,
    line_height: u32,
    style: Style,
    spans: &'a [StyleSpan<Style>],
    align: Align,
    selection: Option<Selection>,
    cursor: Option<Cursor>,
}

impl<'a> Sample<'a> {
    fn new(text: &'a str, size: f32, line_height: u32, style: Style) -> Self {
        Self {
            text,
            size,
            line_height,
            style,
            spans: &[],
            align: Align::Left,
            selection: None,
            cursor: None,
        }
    }

    fn draw(
        &self,
        fonts: &mut FontSystem<'_>,
        canvas: &mut Canvas<'_>,
        x: i32,
        y: i32,
        width: u32,
    ) -> Result<usize> {
        let block = fonts.shape(
            self.text,
            TypesetOptions {
                size: self.size,
                line_height: NonZeroU32::new(self.line_height),
                ..Default::default()
            },
            self.style,
            self.spans,
        )?;
        if block.missing_glyphs() != 0 {
            return Err(format!(
                "Missing glyphs in {:?}. Supply more fallback fonts.",
                self.text
            )
            .into());
        }
        let mut rows = vec![LineSlot::default(); block.paragraph().line_capacity()];
        let layout = block
            .layout(width.try_into()?, &mut rows)?
            .align(self.align);
        let mut paint = PaintOptions::new(canvas.bounds());
        paint.origin = [x, y];
        paint.selection.clone_from(&self.selection);
        paint.cursor = self.cursor;
        layout.paint(
            canvas,
            &paint,
            &mut vec![VisualSlot::default(); layout.visual_capacity()],
        )?;
        Ok(block.glyph_count())
    }
}

fn specimen(
    fonts: &mut FontSystem<'_>,
    title: &mut FontSystem<'_>,
    canvas: &mut Canvas<'_>,
) -> Result<()> {
    canvas.clear(PAPER);
    for (y, length) in [(43, 38), (55, 24), (67, 32)] {
        canvas.fill(Rect::new(84, y, 84 + length, y + 7), TEAL);
    }
    Sample::new("Laidout", 34., 48, bold(INK)).draw(fonts, canvas, 138, 34, 430)?;
    let mut header = Sample::new("TYPE SPECIMEN     /     01", 17., 36, bold(TEAL));
    header.align = Align::Right;
    header.draw(fonts, canvas, 820, 40, 536)?;
    for y in [112, 336, 829] {
        canvas.fill(Rect::new(84, y, 1356, y + 2), RULE);
    }
    canvas.fill(Rect::new(717, 390, 719, 776), RULE);

    // A structured annotated document and plain text use the same shaper.
    let doc = Doc::concat([
        Doc::text("The shape of "),
        Doc::annotate(1, Doc::text("text.")),
    ])
    .prepare()?;
    let frame = Renderer::new().frame(&doc, RenderOptions::fast(80u32.try_into()?))?;
    let mut slots = [Style::default(); 1];
    let styled = frame.styled(ink(INK), &mut slots, |_, _| Style {
        italic: true,
        ..ink(TEAL)
    })?;
    let mut heading = StyledText::default();
    heading.set_frame(&styled);
    let mut hero = Sample::new(heading.text(), 124., 172, ink(INK));
    hero.spans = heading.spans();
    hero.draw(title, canvas, 78, 132, 1280)?;

    Sample::new("01    /    LIGATURES", 18., 32, bold(TEAL)).draw(fonts, canvas, 84, 380, 570)?;
    Sample::new("02    /    MIXED DIRECTION", 18., 32, bold(TEAL))
        .draw(fonts, canvas, 780, 380, 576)?;
    let mut word = Sample::new("office", 141., 174, ink(INK));
    let colors = [
        StyleSpan::new(1..2, ink(RUBY)),
        StyleSpan::new(
            2..3,
            Style {
                underline: true,
                ..ink(RUBY)
            },
        ),
        StyleSpan::new(3..4, ink(RUBY)),
    ];
    word.spans = &colors;
    let count = word.draw(fonts, canvas, 78, 420, 580)?;
    let mut mixed = Sample::new("Hello שלום مرحبا", 55., 120, ink(INK));
    mixed.selection = Some(Selection {
        bytes: 3..8,
        color: [178, 228, 214, 255],
    });
    mixed.cursor = Some(Cursor {
        byte: 8,
        affinity: Affinity::Upstream,
        color: TEAL,
    });
    mixed.draw(fonts, canvas, 780, 466, 576)?;

    let (label, body) = if count == 4 {
        (
            "Three letters, one glyph.",
            "The font joins ffi into a single shape. Only the second f carries an underline.",
        )
    } else {
        (
            "Six letters, one word.",
            "Each letter keeps its caret position. Only the second f carries an underline.",
        )
    };
    for (x, heading, caption) in [
        (84, label, body),
        (
            780,
            "One selection, two regions.",
            "The selection runs from the last two letters of Hello to the first Hebrew letter.",
        ),
    ] {
        canvas.fill(Rect::new(x, 615, x + 53, 619), TEAL);
        Sample::new(heading, 38., 56, ink(INK)).draw(title, canvas, x, 639, 576)?;
        Sample::new(caption, 23., 34, ink(MUTED)).draw(fonts, canvas, x, 707, 566)?;
    }
    Ok(())
}

fn benchmark(fonts: &mut FontSystem<'_>) -> Result<()> {
    let line = "An office in the city    Hello שלום مرحبا    source_range_for_a_long_identifier    0123456789\n";
    let source = line.repeat(64);
    let spans: Vec<_> = (0..64)
        .map(|n| {
            let offset = n * line.len();
            StyleSpan::new(
                offset + 3..offset + 9,
                Style {
                    underline: true,
                    ..ink(TEAL)
                },
            )
        })
        .collect();
    let start = Instant::now();
    let block = fonts.shape(
        &source,
        TypesetOptions {
            size: 17.,
            line_height: NonZeroU32::new(24),
            ..Default::default()
        },
        ink(INK),
        &spans,
    )?;
    let setup = start.elapsed();
    let mut rows = vec![LineSlot::default(); block.paragraph().line_capacity()];
    let mut scratch = vec![VisualSlot::default(); line.len()];
    let mut pixels = vec![[0; 4]; 1024 * 768];
    let mut canvas = Canvas::new(&mut pixels, 1024, 768).unwrap();
    let mut paint = PaintOptions::new(canvas.bounds());
    let mut samples = Vec::with_capacity(1200);
    for frame in 0..1260 {
        let start = Instant::now();
        let width = 760 + (frame % 528u32).abs_diff(264);
        let view = block.layout(width.try_into()?, &mut rows)?;
        let y = (frame % 720) as i32;
        paint.origin = [0, -y];
        let hit = view.hit_test([236, y + 48], &mut scratch)?;
        paint.cursor = Some(Cursor {
            byte: hit.byte,
            affinity: hit.affinity,
            color: TEAL,
        });
        paint.selection = Some(Selection {
            bytes: hit.byte..hit.byte + 22,
            color: [0, 150, 115, 70],
        });
        canvas.clear(PAPER);
        view.paint(&mut canvas, &paint, &mut scratch)?;
        black_box(canvas.pixels());
        if frame >= 60 {
            samples.push(start.elapsed());
        }
    }
    samples.sort_unstable();
    let us = |p: usize| samples[(samples.len() * p).div_ceil(100) - 1].as_secs_f64() * 1e6;
    let misses = samples
        .iter()
        .filter(|t| **t > Duration::from_secs_f64(1. / 120.))
        .count();
    println!(
        "{} bytes, {} glyphs, setup {:.2?}, {} missing",
        source.len(),
        block.glyph_count(),
        setup,
        block.missing_glyphs()
    );
    println!("1024x768 CPU reflow, pick, clear and draw, 1200 frames, elapsed microseconds");
    println!(
        "p50 {:.1}  p95 {:.1}  p99 {:.1}  max {:.1}  over 8.33 ms {misses}",
        us(50),
        us(95),
        us(99),
        us(100)
    );
    Ok(())
}

fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let path = args.next().ok_or("supply output.png and font files")?;
    let mut bench = false;
    let mut files = Vec::new();
    for arg in args {
        if arg == "--bench" {
            bench = true;
            continue;
        }
        let (role, file) = arg.split_once('=').unwrap_or(("regular", &arg));
        files.push((role.to_owned(), std::fs::read(file)?));
    }
    let mut fonts = FontSystem::new();
    let mut title = FontSystem::new();
    let mut has_title = false;
    for (role, data) in &files {
        match role.as_str() {
            "regular" => {
                fonts.add(data, 0, Variant::Regular)?;
            }
            "bold" => {
                fonts.add(data, 0, Variant::Bold)?;
            }
            "title" => {
                title.add(data, 0, Variant::Regular)?;
                has_title = true;
            }
            "italic" => {
                title.add(data, 0, Variant::Italic)?;
            }
            _ => return Err(format!("unknown font role {role}").into()),
        }
    }
    if !has_title {
        for (role, data) in &files {
            if role == "regular" {
                title.add(data, 0, Variant::Regular)?;
            }
        }
    }
    let mut pixels = vec![[0; 4]; WIDTH * HEIGHT];
    let mut canvas = Canvas::new(&mut pixels, WIDTH, HEIGHT).unwrap();
    specimen(&mut fonts, &mut title, &mut canvas)?;
    // The page is opaque. Its premultiplied bytes are already straight RGBA.
    let mut png = png::Encoder::new(
        BufWriter::new(std::fs::File::create(path)?),
        WIDTH as u32,
        HEIGHT as u32,
    );
    png.set_color(png::ColorType::Rgba);
    png.set_depth(png::BitDepth::Eight);
    let mut output = png.write_header()?;
    output.write_image_data(pixels.as_flattened())?;
    output.finish()?;
    if bench {
        benchmark(&mut fonts)?;
    }
    Ok(())
}

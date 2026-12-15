//! CPU-side command generation for a scrolling, resizable text viewport.
//! Run the release binary with an optional UTF-8 file and sample count.
use std::hint::black_box;
use std::num::NonZeroU32;
use std::time::{Duration, Instant};

use laidout::{
    from_text_wrapped, tags, ClusterSlot, IngestOptions, LineSlot, Paragraph, RenderOptions,
    Renderer, StyledFrame, TextId, TextStyle, WorkspaceMode, WrapMode,
};

const HEIGHT: usize = 48;
const PERIOD: Duration = Duration::from_nanos(1_000_000_000 / 120);

// The consumer can index pre-shaped glyphs with (text ID, style) for
// independent runs. Keep positions in the prepared document's column units.
type Paint = TextStyle<u8>;
type Draw = (TextId, Paint, u32, u32);

fn theme(mut parent: Paint, token: &u32) -> Paint {
    match *token {
        tags::SYMBOL => parent.foreground = Some(1),
        tags::WORD => parent.foreground = Some(2),
        tags::INDENT | tags::WHITESPACE => parent.dim = true,
        _ => {}
    }
    parent
}

fn commands(view: &StyledFrame<'_, u32, Paint>, scroll: usize, out: &mut Vec<Draw>) {
    let frame = view.frame();
    out.clear();
    let first = scroll % (frame.line_count().saturating_sub(HEIGHT) + 1);
    for (row, line) in view.lines(first..first + HEIGHT).enumerate() {
        for run in line.runs_in(0..frame.options().width().get()) {
            out.push((run.text_id(), run.style(), run.column(), row as u32));
        }
    }
}

fn options(width: u32) -> RenderOptions {
    RenderOptions::fast(NonZeroU32::new(width).unwrap())
}

fn report(case: &str, timings: &mut [Duration]) {
    timings.sort_unstable();
    let samples = timings.len();
    let percentile = |p: usize| timings[(samples * p).div_ceil(100) - 1];
    let missed = timings.iter().filter(|&&elapsed| elapsed > PERIOD).count();
    println!(
        "{case}   p50 {:?}   p95 {:?}   p99 {:?}   max {:?}   over 8.33 ms {missed}/{samples}",
        percentile(50),
        percentile(95),
        percentile(99),
        timings[samples - 1]
    );
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let source = match args.next() {
        Some(path) => std::fs::read_to_string(path)?,
        None => include_str!("../README.md").to_owned(),
    };
    let samples: usize = args.next().map_or(Ok(1200), |arg| arg.parse())?;
    if samples == 0 {
        return Err("sample count must be positive".into());
    }
    let start = Instant::now();
    let prepared =
        from_text_wrapped(&source, IngestOptions::default(), WrapMode::Unicode)?.prepare()?;
    let preparation = start.elapsed();
    let start = Instant::now();
    let mut renderer = Renderer::new();
    renderer.reserve_frame(&prepared)?;
    let mut frame = renderer.frame(&prepared, options(96))?;
    renderer.reserve_frame(&prepared)?;
    renderer.workspace_mut().set_mode(WorkspaceMode::Fixed);
    let mut draws = Vec::with_capacity(prepared.bounds().single_plan_nodes_upper().div_ceil(2));
    let mut slots = vec![Paint::default(); prepared.bounds().spans_upper()];
    let view = frame.styled(Paint::default(), &mut slots, theme)?;
    commands(&view, 0, &mut draws);
    println!(
        "{} bytes, {} interned strings, {} lines at 96 columns, {} visible runs",
        source.len(),
        prepared.texts().len(),
        frame.line_count(),
        draws.len(),
    );
    println!(
        "Preparation {preparation:?}, reservation and first frame {:?}",
        start.elapsed()
    );
    println!("Elapsed times for {samples} frames per case, {HEIGHT} visible rows. Excludes shaping, GPU work and presentation.");
    // Keep the resolved view while scrolling. On a resize, resolve only the
    // spans selected by the new layout and reuse the same palette storage.
    let mut timings = Vec::with_capacity(samples);
    let mut total = 0;
    for tick in 0..samples {
        let start = Instant::now();
        assert!(view.frame().matches(&prepared, options(96)));
        commands(&view, tick, &mut draws);
        black_box(&draws);
        timings.push(start.elapsed());
        total += draws.len();
    }
    report(
        &format!("Styled scroll   {} runs/frame", total / samples),
        &mut timings,
    );
    timings.clear();
    total = 0;
    for tick in 0..samples {
        let width = 72 + (tick % 49) as u32;
        let start = Instant::now();
        assert!(renderer.update_frame(&mut frame, &prepared, options(width))?);
        let view = frame.styled(Paint::default(), &mut slots, theme)?;
        commands(&view, tick, &mut draws);
        black_box(&draws);
        timings.push(start.elapsed());
        total += draws.len();
    }
    report(
        &format!(
            "Resize, resolve styles and scroll   {} runs/frame",
            total / samples
        ),
        &mut timings,
    );

    // Measure reflow of the same file and edits to individual source lines.
    // All storage is provisioned outside the timed loops.
    let mut clusters = vec![ClusterSlot::default(); source.len()];
    let mut lines = vec![LineSlot::default(); source.len() + 1];
    timings.clear();
    let start = Instant::now();
    let paragraph = Paragraph::new(
        &source,
        IngestOptions::default(),
        WrapMode::Unicode,
        &mut clusters,
    )?;
    println!(
        "Borrowed text measurement {:?} for {} clusters",
        start.elapsed(),
        paragraph.cluster_count()
    );
    for tick in 0..samples {
        let width = NonZeroU32::new(72 + (tick % 49) as u32).unwrap();
        let start = Instant::now();
        let layout = paragraph.layout(width, &mut lines)?;
        let row = tick % layout.line_count();
        let line = layout.line(row).unwrap();
        black_box((
            layout.line_count(),
            line.text(),
            line.hit_test(width.get() / 2),
        ));
        timings.push(start.elapsed());
    }
    report("Reflow borrowed text and hit-test", &mut timings);

    // Anchor a resizable viewport to the editor's physical line index.
    // Neither the leading nor the trailing offscreen document needs reflow.
    let starts: Vec<_> = paragraph.line_starts().collect();
    timings.clear();
    for tick in 0..samples {
        let width = NonZeroU32::new(72 + (tick % 49) as u32).unwrap();
        let byte = starts[tick % (starts.len().saturating_sub(HEIGHT) + 1)];
        let start = Instant::now();
        for line in paragraph.lines_from(width, byte).unwrap().take(HEIGHT) {
            black_box((line.byte_range(), line.columns(), line.hit_test(24)));
        }
        timings.push(start.elapsed());
    }
    report("Resize visible text and hit-test each row", &mut timings);

    timings.clear();
    for text in source.split('\n').cycle().take(samples) {
        let start = Instant::now();
        let block = Paragraph::new(
            black_box(text),
            IngestOptions::default(),
            WrapMode::Unicode,
            &mut clusters,
        )?;
        let layout = block.layout(NonZeroU32::new(96).unwrap(), &mut lines)?;
        for line in layout.lines(0..layout.line_count()) {
            black_box((line.byte_range(), line.columns(), line.hit_test(24)));
        }
        timings.push(start.elapsed());
    }
    report("Measure and lay out a changed logical line", &mut timings);
    Ok(())
}

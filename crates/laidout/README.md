<p align="center"><img src="docs/assets/icon.svg" width="112" alt="Laidout icon"></p>
<h1 align="center">Laidout</h1>
<p align="center"><strong>Build a document once. Make it look right at every width.</strong></p>

[![CI](https://github.com/bryanmatteson/laidout/actions/workflows/ci.yml/badge.svg)](https://github.com/bryanmatteson/laidout/actions/workflows/ci.yml)
[![crates.io](https://img.shields.io/crates/v/laidout.svg)](https://crates.io/crates/laidout)
[![docs.rs](https://docs.rs/laidout/badge.svg)](https://docs.rs/laidout)
[![MSRV](https://img.shields.io/badge/MSRV-1.85-blue.svg)](https://www.rust-lang.org)
[![license](https://img.shields.io/crates/l/laidout.svg)](LICENSE)

Laidout lays out paragraphs and structured documents. Use display columns,
supply your own shaping metrics, or enable `typography` for OpenType fonts
and pixel rendering. The frame loop can reflow, hit test and draw without
allocating.

```sh
cargo add laidout
```

Laidout 0.4 supports Rust 1.85 and newer. The library forbids unsafe code.
Annotations need no implementation of `Eq`, `Hash`, `Clone`, or `Debug`.

<p align="center"><img src="docs/assets/demo.gif" width="1000" alt="Laidout renders JSON at wide and narrow widths, then aligns a Unicode table and switches to its vertical layout"></p>

The same structured JSON becomes compact or indented as space changes. A
Unicode table keeps its columns aligned and falls back to vertical rows in a
narrow viewport. These are real calls to the library; run
[`examples/readme.rs`](examples/readme.rs) or regenerate the GIF with the
[recording script](scripts/record-readme-demo.py).

## Text in a frame loop

At 120 Hz the whole frame has 8.33 ms. Keep font work and document construction
out of the paint loop. Pick the representation that matches how text changes.

| Workload | Setup | Frame work |
| --- | --- | --- |
| Rendering proportional text | Register fonts and shape changed blocks | Reflow, select, recolor and composite cached glyphs |
| Editing a label or paragraph | Provide cluster and line slices | Measure only changed blocks, reflow from cached advances, pick a caret |
| Scrolling an annotated document | Prepare once and retain a frame | Index visible rows and columns, reuse text IDs for drawing |
| Formatting or exporting | Prepare a `Doc` | Select Fast or Exact and visit, write, or own the output |

### From styled text to pixels

Enable `typography` for the built-in font path. It includes `bidi` and uses
Swash for shaping and rasterization. The default build keeps font handling
with the host. Neither production path uses Serde.

```sh
cargo add laidout --features typography
```

```rust
# #[cfg(feature = "typography")]
# fn draw(font_bytes: &[u8]) -> Result<(), Box<dyn std::error::Error>> {
use laidout::{LineSlot, StyleSpan, VisualSlot};
use laidout::paint::{Canvas, PaintOptions, Selection};
use laidout::typography::{FontSystem, Style, TypesetOptions, Variant};

let mut fonts = FontSystem::new();
fonts.add(font_bytes, 0, Variant::Regular)?;
let accent = Style {
    foreground: Some([0, 96, 88, 255]),
    underline: true,
    ..Style::default()
};
let block = fonts.shape("office hours", TypesetOptions::default(),
                        Style::default(), &[StyleSpan::new(2..3, accent)])?;
let paragraph = block.paragraph();
let mut rows = vec![LineSlot::default(); paragraph.line_capacity()];
let mut scratch = vec![VisualSlot::default(); paragraph.cluster_count()];
let mut pixels = vec![[0; 4]; 400 * 80];
let mut canvas = Canvas::new(&mut pixels, 400, 80).unwrap();

// The frame loop starts here. Retain the view until the width changes.
let view = block.layout(400u32.try_into()?, &mut rows)?;
let mut paint = PaintOptions::new(canvas.bounds());
paint.selection = Some(Selection { bytes: 7..12, color: [45, 120, 230, 60] });
canvas.clear([255; 4]);
view.paint(&mut canvas, &paint, &mut scratch)?;
let hit = view.hit_test([40, 10], &mut scratch)?;
let caret = view.caret(hit.byte, hit.affinity, &mut scratch)?;
# assert!(caret.is_some());
# Ok(())
# }
```

- **Prepare on a worker.** Pass trusted font data and a collection index to
  `FontSystem::add`. Register regular, bold, italic and fallback faces as
  needed. Coverage is resolved per shaping cluster. Check `missing_glyphs()`
  for missing characters. Each text block uses one em size, line height and
  set of language and OpenType feature settings. Use separate blocks for
  headings and body text. Font registration, shaping, bidi analysis and
  populating the glyph cache allocate. Share the font system across edits,
  retain unchanged blocks and call `prune()` off the frame thread.
- **Keep styles independent of shaping.** Supply spans over UTF-8 or append
  fragments to a reusable `StyledText`. Its `set_frame` method also accepts
  an annotated `StyledFrame`, including break styles and indentation. Use
  `WrapMode::NoWrap` to preserve those line choices. Paint changes inside
  a ligature clip a shared glyph. Internal caret stops use OpenType GDEF
  coordinates where available. Missing, incompatible or point-index stops
  fall back to equal intervals. `ShapedText::restyle` changes ink, backgrounds, dimming and rules
  without allocation. A bold or italic change requires shaping again.
- **Resize and scroll.** Pixel layouts default to Unicode wrapping with
  emergency breaks for long words. Joining sequences and multi-grapheme
  glyphs stay intact. `Align::Start` follows each paragraph's base direction.
  Set `PaintOptions::origin` to scroll and `clip` to the damaged device region.
  Hit testing uses coordinates relative to that origin. `visual_capacity()`
  gives the required scratch size. Painting checks visible rows before issuing
  any draw command. Keep the line index for scrolling. On large documents,
  use `block.layout_window(width, byte, rows)` to reflow just the requested
  rows from a physical line anchor, keeping source offsets absolute.
- **Choose a destination.** `Canvas` composites into borrowed premultiplied
  RGBA8, optionally with row padding. Supply straight RGBA colors.
  Implement `PaintTarget` to batch fills and atlas draws in a host renderer.
  Cache by the complete `GlyphKey`, including quarter-pixel phase, and honor
  the clip on every draw. Host callbacks control their own allocations.

Run the [type specimen](examples/typeset.rs) with local font files. Pick a
regular face with an ffi ligature and provide Arabic and Hebrew fallback.
The optional benchmark times 1,200 CPU frames including resize, picking,
clear and raster composition. PNG writing and setup are outside the timings.

```sh
cargo build --release --features typography --example typeset
./target/release/examples/typeset page.png Regular.ttf bold=Bold.ttf \
    title=Serif.ttf italic=SerifItalic.ttf Arabic.ttf Hebrew.ttf --bench
```

### Editing and GPU drawing

Use `typography::TextDocument` when a buffer changes one region at a time.
`replace` accepts a UTF-8 byte range and a styled replacement, recomputes the
affected physical lines and returns their new index range. A split or join
updates shaping and paragraph direction on both sides. A newly combined
grapheme takes the first scalar's style. An invalid edit leaves the source
and prepared blocks intact. Replacement can allocate and adjusts subsequent
line offsets when the byte length changes. Do this work outside the frame.
Use a consistent font stack for the whole document.

For concurrent editing, clone the document once per worker request. Each
clone shares the immutable line index. On the worker, call `prepare_edit`
and load `edit.changed_blocks()` into the atlas. Only edited lines are shaped.
A new index costs O(physical lines) on the worker. Keep an atlas alive for
as long as its frames are in flight and synchronize uploads before display.

At a frame boundary, `doc.publish(edit)` swaps revisions in O(1). It returns
the retired document on success and the unused edit if another revision
won the race. Queue **either** result for cleanup on a worker. Dropping it
immediately can free text, glyphs and index storage on the render thread.
Handle queue backpressure before publishing. A stale edit needs rebasing on
the current text.

Call `doc.layout_window(width, first_physical_line, &mut rows)` each frame.
The row slice limits reflow. The view paints and picks in local pixels with
document-relative byte offsets for selection, the cursor and glyph draws.
Fitting lines reuse their measured width. Painting checks scratch space for
visible rows before emitting commands, draws backgrounds and selections
across the window, then ink and finally the cursor. This keeps overlapping
marks visible even with tight line spacing.
For horizontal scrolling, `NoWrap` retains line indexes and the visual order
of long mixed-direction lines. Ordinary long lines use indexed advances and
a bounded scratch buffer. Size that buffer with `visual_capacity()` because
a shaping cluster can span multiple graphemes.

1. Prepare a `GlyphAtlas` once. Call `atlas.prepare(block)` for each block,
   including new blocks returned by edits. Upload `atlas.pixels()` as
   premultiplied RGBA8 or use `atlas.take_dirty_rows()` for incremental
   transfers. Each returned slice spans whole rows, including any earlier
   row reused by the packer. Old offsets stay valid until an atlas swap.
2. Write directly into a reusable `[Quad]` with `atlas.batch(&mut instances)`.
   Pass the batch to `paint`. Submit only the slice returned by
   `batch.finish()?`. Missing sprites and insufficient capacity are errors.
3. Blend in order with source factor one and destination factor one minus
   source alpha. Use nearest texel reads and the clipped top left UV. Keep
   each instance buffer alive until its GPU work completes.

The [Metal consumer](examples/metal/renderer.rs) uses the
[instanced shader and display link](examples/metal/host.m) on macOS 14+.
Run these from the checkout with the bundled test fonts and Apple Color Emoji.

```sh
./scripts/run-metal.sh offscreen 3600
./scripts/run-metal.sh display 3600
LAIDOUT_FRAME_CSV=frames.csv LAIDOUT_DISPLAY_CSV=display.csv ./scripts/run-metal.sh display 36001
```

All three modes run in an AppKit desktop session. They compare a 1024 × 768
Metal frame with the software canvas, then measure scrolling, width changes,
picking, selection, cursor placement and instanced rendering. A worker
prepares a change and the renderer publishes it during the timed run.
The Rust allocator counter includes publication, frame production and the
first draw. Setup, edit preparation, atlas updates, retirement, the native
host and the driver are outside the counter. All modes use a dedicated
producer that requests a preemptible 1 ms CPU slice and falls back to
interactive scheduling if the request fails. Set `LAIDOUT_FRAME_CSV` to
save per-frame timestamps including drawable requests, buffer availability,
submission, GPU execution and presentation. Set `LAIDOUT_METAL_TEXT` to the
same UTF-8 source file across revisions to compare identical workloads.
Use a Rust source file of at least 41 lines covered by the supplied fonts.

The offscreen test keeps the main event loop active without opening a window.
Its producer uses three reusable buffers and absolute 120 Hz wake times.
A single completion more than one period after the scheduled start fails
the run.

The `display` mode opens a nonactivating panel on the shared desktop.
It stays visible across Spaces without taking keyboard or mouse focus.
It acquires one of two drawables before sampling the scene and asks Metal
to hold the previous frame for at least 1/120 s. Desktop composition can
delay a ready frame. Use `offscreen` to isolate frame production.

The last command above measures just over five minutes at 120 Hz.
Check the elapsed time as well as the exit code. The frame CSV records
Metal drawable IDs, presentation times and callback receipt times.
For a visible run, optionally set `LAIDOUT_DISPLAY_CSV` to a separate
path to record display-link pulses and AppKit visibility transitions.
Each row includes the most recent framebuffer update observed on the
main thread. Both files are written after measurement. A framebuffer
update can include other windows, so only Metal presentations count.

The optional `fullscreen` mode activates a normal
macOS full-screen window. Escape cancels the run. An opaque Metal layer
fills the backing surface, with the scene centered at an integer scale.
The readback checks every backing pixel, including the margins. On Apple
silicon this configuration is eligible for [direct display](https://developer.apple.com/documentation/metal/managing-your-game-window-for-metal-in-macos).
macOS decides whether to use it.

A [Metal display link](https://developer.apple.com/documentation/quartzcore/cametaldisplaylink)
delivers timed drawables on a dedicated thread. The renderer waits for
Metal to schedule the work, requests the swap before returning the update
and keeps the link running through the last presentation callback. VSync
stays enabled. The visible tests prevent idle display sleep while running.
The CSV records the link's CPU deadline in
`commit_deadline_s` and predicted presentation in `due_s` for this mode.
The system can queue multiple refreshes. Check draw-to-presentation delay
separately from throughput.

Both visible modes request 120 Hz and monitor visibility on the main
thread. The host checks actual [Metal presentation times](https://developer.apple.com/documentation/metal/mtldrawable/presentedtime)
starting with the transition out of warmup. A missing or out-of-order
frame, an interval more than a quarter period from 8.333 ms, occlusion
or GPU completion more than one period after drawable acquisition fails
the run. This catches half-period steps on adaptive displays. The host
also reports how many late frames had finished on the GPU before the
preceding presentation. It counts zero-time callbacks as skipped drawables
and measures the next interval from the last successful presentation.
Skipped draws can account for a long interval, so adding the two counts
would overstate the loss. Results depend on the screen, refresh policy
and system load.

### Unicode reference checks

`./scripts/check-unicode.sh` downloads checksum-pinned Unicode test data.
It checks [grapheme boundaries](https://www.unicode.org/reports/tr29/) at
Unicode 17, [line opportunities](https://www.unicode.org/reports/tr14/tr14-49.html)
at Unicode 15 and [bidi levels and order](https://www.unicode.org/reports/tr9/)
at Unicode 16. Line breaks are projected onto extended graphemes with the
documented tab, space and physical line rules. Bidi comparison uses the
leading scalar of each grapheme after removing explicit controls as specified
by rule X9. These checks target Laidout's editing model.

### Changing text with no heap allocation

`Paragraph` borrows the input and two caller-provided slices. Measuring, wrapping,
hit testing, and handling insufficient space make no allocator calls, including
on first use. Tabs retain their source offsets and carry expanded advances.

```rust
use laidout::{ClusterSlot, IngestOptions, LineSlot, Paragraph, WrapMode};

let mut clusters = [ClusterSlot::default(); 64];
let mut lines = [LineSlot::default(); 16];
let text = Paragraph::new("Tokyo 東京", IngestOptions::default(),
                          WrapMode::Unicode, &mut clusters)?;
let view = text.layout(5u32.try_into()?, &mut lines)?;
let second = view.line(1).unwrap();
assert_eq!(second.text(), "東京");
assert_eq!(second.hit_test(2).byte, 9);
# Ok::<(), Box<dyn std::error::Error>>(())
```

Allocate at most one cluster slot per input byte and one more line slot than
clusters. After measurement, `text.line_capacity()` gives a tighter bound.
Smaller slices work when the result fits. `TextError::BufferTooSmall` identifies
the slice and the first missing capacity. Scratch contents can change on failure.

For a large editor, reflow just the rows you paint. Supply the byte offset of
a physical line from your editor's index or collect `paragraph.line_starts()`
once during setup. `paragraph.lines_from(width, byte).unwrap().take(48)`
seeks directly to that anchor and streams up to 48 visual lines without a
line buffer. It reads at most one additional unbreakable segment. Source
offsets stay absolute and visual row numbers start at zero at the anchor.
Use `layout` when you need the total height or arbitrary visual row lookup.

`WrapMode::Whitespace` preserves the original space-based policy.
`Unicode` uses Unicode line opportunities filtered through extended grapheme
boundaries. `Grapheme` allows breaks inside long words, and `NoWrap` keeps
physical lines intact. Use `paragraph.with_emergency_breaks(true)` to keep
words together where possible and split only oversized ones at safe boundaries.
The document API exposes the same policies through
`from_text_wrapped` and `from_text_wrapped_with_annotations`.

### Retained annotated frames

```rust
use laidout::{from_text, RenderOptions, Renderer, WorkspaceMode};

let prepared = from_text("status: ready now")?.prepare()?;
let mut renderer = Renderer::new();
let options = RenderOptions::fast(13u32.try_into()?);
renderer.reserve_frame(&prepared)?;
let mut frame = renderer.frame(&prepared, options)?;
renderer.reserve_frame(&prepared)?;
renderer.workspace_mut().set_mode(WorkspaceMode::Fixed);

assert!(!renderer.update_frame(&mut frame, &prepared, options)?);
let run = frame.line(0).unwrap().hit_test(8).unwrap();
assert_eq!(run.text(), "ready");
assert_eq!(run.column(), 8);
let narrow = RenderOptions::fast(8u32.try_into()?);
assert!(renderer.update_frame(&mut frame, &prepared, narrow)?);
assert_eq!(frame.line_count(), 3);
# Ok::<(), Box<dyn std::error::Error>>(())
```

The first reservation supplies the displayed frame. The second supplies the
renderer’s staging buffer. Fast updates for that preparation can then change
width without allocating. A failed update leaves the displayed frame intact.
A clone of the same preparation and identical options skip the solve entirely.
A different preparation invalidates the frame even when its text is identical.
Exact selection needs its own warmed solver capacity.

Use `frame.lines(first..end)` and `line.runs_in(left..right)` to clip without
scanning preceding text. Runs expose borrowed strings, columns, rendered byte
ranges, and active annotations from inner to outer. Generated indentation is
represented by geometry. The frame holds no flattened copy of the document.
`PreparedDoc::texts` enumerates dense IDs for caching across widths. Scope IDs
to one preparation and account for style and shaping context when caching.
Keep immutable inputs alive across swaps to avoid destroying old data on a
deadline-sensitive thread.

### Semantic styling and themes

Attach application tokens to `Doc` nodes. After layout, resolve a theme into
a caller-owned slice. Resolution starts at the base style and visits each
selected span once, parent before child. A shared token under two different
parents inherits each parent's style. Painting reads `run.style()` in constant
time and `run.token()` still identifies the innermost semantic annotation.

```rust
use laidout::{Doc, Renderer, RenderOptions, StylePatch, StyleValue, TextStyle};

enum Token { Warning, Link }
let doc = Doc::annotate(Token::Warning, Doc::concat([
    Doc::text("Retry or "),
    Doc::annotate(Token::Link, Doc::text("open logs")),
]));
let prepared = doc.prepare()?;
let frame = Renderer::new().frame(&prepared, RenderOptions::fast(40u32.try_into()?))?;
let mut slots = [TextStyle::<u8>::default(); 2];
let view = frame.styled(TextStyle::default(), &mut slots, |parent, token| {
    let patch = match token {
        Token::Warning => StylePatch {
            foreground: StyleValue::Set(3),
            ..StylePatch::default()
        },
        Token::Link => StylePatch { underline: Some(true), ..StylePatch::default() },
    };
    patch.apply(parent)
})?;
let link = view.line(0).unwrap().hit_test(9).unwrap();
assert_eq!(link.text(), "open logs");
assert_eq!(link.style().foreground, Some(3));
assert!(link.style().underline);
# Ok::<(), Box<dyn std::error::Error>>(())
```

Supply `frame.spans().len()` slots or reserve `prepared.bounds().spans_upper()`
once for every width. Retain the styled view while scrolling and recreate it
on a theme or layout change. A paint-only change skips the solver. Use
`line.break_style()` for generated indentation. The kernel neither emits ANSI
escapes nor serializes styles. Color values can be palette indices or host
colors. The entire style can also be any `Copy` value, including a handle to
an application-owned theme. Keep the resolver allocation-free on the frame thread.

For changing text, supply disjoint, sorted style spans over source bytes.
They are checked against grapheme boundaries once when attached to a paragraph.
Visual lines borrow the original slices, with runs clipped at line breaks.

```rust
use laidout::{ClusterSlot, IngestOptions, LineSlot, Paragraph, StyleSpan, WrapMode};

let mut clusters = [ClusterSlot::default(); 16];
let mut rows = [LineSlot::default(); 4];
let colors = [StyleSpan::new(3..9, "accent")];
let paragraph = Paragraph::new("Hi 東京!", IngestOptions::default(),
                               WrapMode::Whitespace, &mut clusters)?
    .styled("body", &colors)?;
let layout = paragraph.layout(5u32.try_into()?, &mut rows)?;
let line = layout.line(1).unwrap();
let run = line.runs().next().unwrap();
assert_eq!((run.text, run.style, run.column, run.advance), ("東京", "accent", 0, 4));
# Ok::<(), Box<dyn std::error::Error>>(())
```

Use `TextLayout::styled` to update highlighting without reflow. If a style
affects metrics, use `Paragraph::with_styled_measure` for a style-aware advance
callback, or rebuild the affected structured runs with `Doc::text_with_columns`.

### Engine integration and measurement

`Paragraph::with_measure` accepts per-grapheme advances from a host shaper.
For proportional fonts use consistent integer units, such as 1/64 pixel.
Paragraph caret offsets address original UTF-8. Frame byte ranges address
rendered UTF-8. On this path the host owns font selection, contextual glyph
shaping, mirroring, and rasterization. Use `Paragraph::with_tab_stops` for
tab intervals larger than 255 advance units.

For long identifiers, `WrapMode::Grapheme` allows emergency breaks without
splitting a combining sequence or emoji. Use `Paragraph::with_shaping` to
supply each grapheme's advance and mark unsafe breaks inside a shaped cluster.
Shape whole directional runs with the same font and features across paint
changes. Use the shaper's caret positions within ligatures. Apply foreground
and selection changes as clips over the shaped glyphs. Changes to font metrics
or joining context at actual line breaks can require reshaping.

### Mixed-direction selection

Logical line order stays available for editing and copying. Use `TextLine::visual`
with the optional `bidi` feature for visual runs, hit testing and selection.
Build `Bidi::new(source, None)` once per edited source block outside the
render loop. That Unicode analysis allocates and is reusable at every width.
The source slice must be the same one used for the paragraph.

If your engine already has resolved embedding levels, `visual_with_levels`
works in the default build. Supply one slot per visible grapheme and levels
after Unicode bidi rule L1. The visual pass, hit testing, and selection use
only the supplied memory on both paths.

```rust
use laidout::{Affinity, ClusterSlot, IngestOptions, Paragraph, VisualSlot, WrapMode};

let mut clusters = [ClusterSlot::default(); 12];
let mut positions = [VisualSlot::default(); 12];
let paragraph = Paragraph::new("ab אבג cd", IngestOptions::default(),
                               WrapMode::Unicode, &mut clusters)?;
let line = paragraph.lines_from(40u32.try_into()?, 0).unwrap().next().unwrap();
// The Hebrew run occupies source bytes 3..9 at level 1 in this example.
let visual = line.visual_with_levels(&mut positions, |byte| u8::from((3..9).contains(&byte)))?;
assert!(visual.selection(1..5).eq([1..3, 5..6]));
assert_eq!(visual.caret(3, Affinity::Upstream).unwrap().column, 3);
assert_eq!(visual.caret(3, Affinity::Downstream).unwrap().column, 6);
# Ok::<(), Box<dyn std::error::Error>>(())
```

`visual.runs()` visits directional runs from left to right and keeps each
slice in logical order for shaping. `visual.selection(source_bytes)` yields
disjoint horizontal intervals. Iterate them for each visible line to paint
a multi-line selection.

### Timing the render loop

Run the [frame-loop example](examples/frame_loop.rs) on your own UTF-8 file.
It reports preparation, styled scrolling, resizing with theme resolution, borrowed reflow,
and changed-line measurement separately. The timings cover CPU layout and
draw-command generation. GPU and presentation time require a host measurement.

```sh
cargo build --release --example frame_loop
./target/release/examples/frame_loop README.md 1200
```

## A layout kernel for your formatter

- 📐 **Express structure.** Compose text, optional and mandatory line breaks,
  groups, nesting, alignment, fill layouts, and explicit alternatives. Keep
  content and layout decisions in the same immutable document.
- 🔁 **Prepare once, render repeatedly.** Reuse a prepared document across
  widths and output sinks, with a retained renderer or caller-owned workspace.
- 🎨 **Carry your annotations.** Attach syntax classes, source references,
  styles, or any application value. Resolve output spans or consume annotation
  events through a visitor; nested annotations retain their identity.
- 🌏 **Measure display columns.** Unicode width is measured when text is
  constructed. Host applications can supply an authoritative column count.
- ⚖️ **Choose your strategy.** Fast rendering makes bounded fit decisions;
  Exact selects a deterministic layout with minimum checked cost.
- 🧰 **Control allocations and output.** Warm and fix workspace capacity,
  render into borrowed output, stream to a text sink, or visit the selected
  layout in a custom protocol. Capacity failures are explicit.
- 📊 **Format tables.** Left, right, and center alignment, headers, ragged
  rows, display-width padding, and compact or vertical layout use ordinary
  document nodes and the same annotation model.

Use it in source formatters, decompilers, terminal tools, structured logs, and
editor presentations. Your application decides how annotations become colors,
links, or source maps.

## Quick start

For occasional rendering, use the owned API:

```rust
use std::num::NonZeroU32;

use laidout::{render, Doc, RenderOptions};

let doc = Doc::<u32>::group(Doc::concat([
    Doc::text("status:"),
    Doc::line(),
    Doc::text("ready"),
]));
let options = RenderOptions::new(NonZeroU32::new(13).unwrap());
let output = render(&doc, options)?;
assert_eq!(output.text(), "status: ready");
# Ok::<(), Box<dyn std::error::Error>>(())
```

For repeated rendering, retain a `Renderer`. It reuses its workspace and can
render owned output or write a prepared document directly to `fmt::Write` and
`io::Write` sinks:

```rust
use std::num::NonZeroU32;

use laidout::{Doc, RenderOptions, Renderer};

let prepared = Doc::<u32>::group(Doc::concat([
    Doc::text("alpha"),
    Doc::line(),
    Doc::text("beta"),
])).prepare()?;
let options = RenderOptions::new(NonZeroU32::new(8).unwrap());
let mut renderer = Renderer::new();

let first = renderer.render_prepared(&prepared, options)?;
assert_eq!(first.text(), "alpha\nbeta");

let mut sink = String::new();
renderer.write_fmt(&prepared, options, &mut sink)?;
assert_eq!(sink, first.text());
# Ok::<(), Box<dyn std::error::Error>>(())
```

## Integration choices

| Need | API |
| --- | --- |
| Render once to owned text and spans | `render(&Doc, options)` |
| Reuse allocations across calls | `Renderer` |
| Prepare once, render at many widths | `Doc::prepare` + `Renderer::render_prepared` |
| Write without cloning owned output | `Renderer::write_fmt` or `write_io` |
| Full allocation control | `render_into` with `RenderWorkspace` |
| Custom output protocol | `solve_into` with `LayoutVisitor` |
| Custom annotation model | `Doc<A>` or `Doc::map_annotations` |
| Ingest and classify unstructured text | `from_text_with_annotations` |
| Override display width from a host system | `Doc::text_with_columns` |

The `prelude` module exports the most common document and renderer types.

## Application-owned annotations

Annotations are retained by shared identity, not deduplicated by value. Dynamic
and foreign annotation models require no comparison or hashing traits:

```rust
use laidout::{from_text_with_annotations, IngestOptions, TextKind};

enum Style {
    Token(TextKind),
}

let doc = from_text_with_annotations(
    "hello, world",
    IngestOptions::default(),
    Style::Token,
)?;
let prepared = doc.prepare()?;
assert!(prepared.annotation_count() > 0);
# Ok::<(), Box<dyn std::error::Error>>(())
```

`Doc::text` measures Unicode width when the run is constructed. If a terminal,
editor, or protocol supplies its own width, use `Doc::text_with_columns` to
store that authoritative measurement.

## Fast, exact, and fixed rendering

`LayoutStrategy::Fast` uses prepared first-stop summaries and makes
constant-time fit decisions. `LayoutStrategy::Exact` uses stable Pareto
frontiers to minimize Laidout's checked overflow-and-burden cost. Exact is the
default; choose Fast when latency and linear work matter more than global cost
optimality.

`RenderWorkspace::growable()` expands named buffers as needed. To guarantee
zero allocator calls during rendering, warm the exact prepared
document/width/strategy combination, retain `workspace.capacity()`, and switch
to `WorkspaceMode::Fixed`. Insufficient storage returns a typed error; Laidout
never silently changes strategy or publishes an approximate result.

## Correctness and scope

- Text is validated and measured once; line breaks are structural nodes.
- Preparation rejects documents whose complete candidate output or cost domain
  cannot be represented.
- The `research` feature exposes arbitrary-precision oracle engines and
  footprint inspection used by the verification suite.
- Tables compile to ordinary document nodes and support the same generic
  annotation type as their cells.
- Laidout owns no terminal styling or downstream application vocabulary.

See the [API documentation](https://docs.rs/laidout), [0.3 migration
guide](docs/migration-0.3.md), [table contract](docs/aligned-tables.md), and
[cost proof](docs/cost-model-proofs.md). Runnable integrations live in
[`examples/standalone.rs`](examples/standalone.rs) and
[`examples/flexible.rs`](examples/flexible.rs).

## Contributing and security

The contribution process is defined in [CONTRIBUTING.md](CONTRIBUTING.md).
Report vulnerabilities through [SECURITY.md](SECURITY.md), never through a
public issue. Community participation is governed by
[CODE_OF_CONDUCT.md](CODE_OF_CONDUCT.md).

The [media recipe](docs/assets/README.md) documents the example and GIF capture.

Laidout is available under the [MIT license](LICENSE).

//! Native consumer built by scripts/run-metal.sh. The library itself forbids
//! unsafe code. Only this host handles the allocator and Metal's mapped bytes.
use laidout::atlas::{GlyphAtlas, Quad};
use laidout::paint::{Canvas, Color, Cursor, PaintOptions, PaintTarget, Rect, Selection};
use laidout::typography::{FontSystem, PreparedEdit, Style, TextDocument, TypesetOptions, Variant};
use laidout::{LineSlot, StyledText, VisualSlot};
use std::alloc::{GlobalAlloc, Layout, System};
use std::num::NonZeroU32;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

struct Counting;
static CALLS: [AtomicUsize; 3] = [const { AtomicUsize::new(0) }; 3];
#[global_allocator]
static ALLOC: Counting = Counting;
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        CALLS[0].fetch_add(1, Relaxed);
        System.alloc(l)
    }
    unsafe fn alloc_zeroed(&self, l: Layout) -> *mut u8 {
        CALLS[0].fetch_add(1, Relaxed);
        System.alloc_zeroed(l)
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, n: usize) -> *mut u8 {
        CALLS[1].fetch_add(1, Relaxed);
        System.realloc(p, l, n)
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        CALLS[2].fetch_add(1, Relaxed);
        System.dealloc(p, l)
    }
}
fn counts() -> [usize; 3] {
    CALLS.each_ref().map(|c| c.load(Relaxed))
}

const W: usize = 1024;
const H: usize = 768;
const INK: Color = [222, 228, 242, 255];
const MINT: Color = [92, 226, 192, 255];
const GOLD: Color = [255, 194, 113, 255];
const BLUE: Color = [129, 167, 255, 255];

fn style(c: Color) -> Style {
    Style {
        foreground: Some(c),
        ..Default::default()
    }
}

struct Scene {
    doc: TextDocument<'static>,
    pending: Option<PreparedEdit>,
    retired: Option<TextDocument<'static>>,
    rows: [LineSlot; 36],
    slots: [VisualSlot; 256],
}
impl Scene {
    fn render(&mut self, target: &mut impl PaintTarget, frame: usize) -> Option<()> {
        if frame == 120 {
            // Publish inside the measured callback. Keep the old revision
            // alive until it can be dropped away from the frame thread.
            let edit = self.pending.take()?;
            self.retired = Some(self.doc.publish(edit).ok()?);
        }
        let width = (984 - (frame % 640).abs_diff(320)) as u32;
        let start = (frame / 12) % (self.doc.line_count() - 40);
        let view = self
            .doc
            .layout_window(NonZeroU32::new(width)?, start, &mut self.rows)?;
        let mut opts = PaintOptions::new(Rect::new(20, 0, 20 + width as i32, H as i32));
        opts.origin = [20, -2 * (frame % 12) as i32];
        let hit = view
            .hit_test([50 + (frame % 560) as i32, 255], &mut self.slots)
            .ok()?;
        opts.cursor = Some(Cursor {
            byte: hit.byte,
            affinity: hit.affinity,
            color: MINT,
        });
        opts.selection = Some(Selection {
            bytes: hit.byte.saturating_sub(14)..hit.byte + 6,
            color: [52, 103, 177, 156],
        });
        target.fill(Rect::new(0, 0, W as i32, H as i32), [19, 24, 36, 255]);
        target.fill(Rect::new(0, 0, 4, H as i32), MINT);
        view.paint(target, &opts, &mut self.slots).ok()
    }
}
struct Renderer {
    scene: Scene,
    atlas: GlyphAtlas,
    calls: [usize; 3],
    frames: usize,
}

// The native host serializes callbacks and joins its producer before it
// returns. Each slot is a 32-byte-stride shared buffer that cannot be
// reused while the GPU is reading it.
unsafe extern "C" fn encode(
    state: *mut std::ffi::c_void,
    frame: u32,
    ptr: *mut Quad,
    capacity: usize,
) -> usize {
    let state = &mut *state.cast::<Renderer>();
    let before = counts();
    let mut batch = state
        .atlas
        .batch(std::slice::from_raw_parts_mut(ptr, capacity));
    // Zero rejects the frame before encoding any commands. Never submit
    // partial output or unwind across the native callback on exhaustion.
    let count = state
        .scene
        .render(&mut batch, frame as usize)
        .and_then(|()| batch.finish().ok())
        .map_or(0, |quads| quads.len());
    let after = counts();
    for i in 0..3 {
        state.calls[i] += after[i] - before[i];
    }
    state.frames += 1;
    count
}
extern "C" {
    fn run_metal(
        state: *mut std::ffi::c_void,
        draw: unsafe extern "C" fn(*mut std::ffi::c_void, u32, *mut Quad, usize) -> usize,
        rgba: *const Color,
        atlas_width: u32,
        atlas_height: u32,
        uploaded_rows: u32,
        reference: *const Color,
        frames: u32,
        mode: u32,
    ) -> i32;
}
fn main() -> Result<(), Box<dyn std::error::Error>> {
    // The first readback runs on the main thread, then a worker takes
    // exclusive access to the scene until presentation is complete.
    fn assert_send<T: Send>() {}
    assert_send::<Renderer>();
    let mut args = std::env::args().skip(1);
    // Keep these values in sync with Mode in host.m.
    let mode = match args.next().as_deref() {
        Some("offscreen") => 0,
        Some("display") => 1,
        Some("fullscreen") => 2,
        _ => return Err("choose offscreen, display or fullscreen".into()),
    };
    let frames: u32 = args.next().unwrap().parse()?;
    assert!((120..=72000).contains(&frames));
    let bytes = args.map(std::fs::read).collect::<Result<Vec<_>, _>>()?;
    let mut fonts = FontSystem::new();
    for face in &bytes {
        fonts.add(face, 0, Variant::Regular)?;
    }
    let mut source = StyledText::default();
    // A frozen input makes cross-revision performance comparisons meaningful.
    let fixture = std::env::var_os("LAIDOUT_METAL_TEXT")
        .map(std::fs::read_to_string)
        .transpose()?;
    let text = fixture
        .as_deref()
        .unwrap_or(include_str!("../../src/typography.rs"));
    for (i, line) in text.lines().enumerate() {
        if i % 6 == 0 {
            source.push("       of", style(INK));
            source.push("f", style(GOLD));
            source.push("ice    שלום   مرحبا   🌅    ", style(INK));
            source.push(
                "draw_styled_text_at_byte_offset",
                Style {
                    underline: true,
                    ..style(MINT)
                },
            );
            source.push("    0123456789\n", style(BLUE));
        }
        source.push(&format!("{:04}     ", i + 1), style([126, 146, 179, 255]));
        let color = if line.trim_start().starts_with("//") {
            MINT
        } else if line.contains("fn ") {
            GOLD
        } else if line.contains("pub ") {
            BLUE
        } else {
            INK
        };
        source.push(line, style(color));
        source.push("\n", style(INK));
    }
    let doc = TextDocument::new(
        &mut fonts,
        source.text(),
        TypesetOptions {
            size: 17.,
            line_height: NonZeroU32::new(24),
            ..Default::default()
        },
        style(INK),
        source.spans(),
    )?;
    if doc.line_count() <= 40 {
        return Err("Metal scene requires more than 40 physical lines".into());
    }
    let mut atlas = GlyphAtlas::new(1024, 1024)?;
    for i in 0..doc.line_count() {
        let line = doc.block(i).unwrap();
        assert_eq!(
            line.missing_glyphs(),
            0,
            "missing glyph in {:?}",
            line.text()
        );
        atlas.prepare(line)?;
    }
    // Prepare an edit on a snapshot. Its line enters the viewport during
    // the measured run. The atlas is append-only until all draws retire.
    let worker = doc.clone();
    let at = worker.line_start(14).unwrap();
    let edit = std::thread::scope(|scope| {
        scope
            .spawn(move || worker.prepare_edit(&mut fonts, at..at, "/* café */ ", style(GOLD)))
            .join()
            .unwrap()
    })?;
    for block in edit.changed_blocks() {
        assert_eq!(block.missing_glyphs(), 0);
        atlas.prepare(block)?;
    }
    let [w, h] = atlas.size();
    let (first, upload) = atlas.take_dirty_rows().unwrap();
    assert_eq!(first, 0);
    let used = (upload.len() / w as usize) as u32;
    println!(
        "{} source bytes, {} lines, {} resident sprites",
        doc.byte_len(),
        doc.line_count(),
        atlas.image_count()
    );
    drop(bytes);
    let mut state = Renderer {
        scene: Scene {
            doc,
            pending: Some(edit),
            retired: None,
            rows: [LineSlot::default(); 36],
            slots: [VisualSlot::default(); 256],
        },
        atlas,
        calls: [0; 3],
        frames: 0,
    };
    let mut reference = vec![[0; 4]; W * H];
    state
        .scene
        .render(&mut Canvas::new(&mut reference, W, H).unwrap(), 0)
        .ok_or("insufficient workspace for reference frame")?;
    assert_eq!(std::mem::size_of::<Quad>(), 32);
    let pixels = state.atlas.pixels().as_ptr();
    // Native code borrows all pointers for this call only.
    let status = unsafe {
        run_metal(
            std::ptr::from_mut(&mut state).cast(),
            encode,
            pixels,
            w,
            h,
            used,
            reference.as_ptr(),
            frames,
            mode,
        )
    };
    println!(
        "{} Rust draws including reference and warmup. Allocations {}, reallocations {}, frees {}",
        state.frames, state.calls[0], state.calls[1], state.calls[2]
    );
    assert_eq!(state.calls, [0; 3]);
    // A pacing failure still represents a complete run. Check scene and
    // counter integrity before reporting its exit status.
    if status == 0 || status == 1 {
        assert_eq!(state.frames, frames as usize + 61);
        let old = state.scene.retired.as_ref().expect("edit was published");
        assert_eq!(
            state.scene.doc.byte_len(),
            old.byte_len() + "/* café */ ".len()
        );
        println!("Published worker edit during draw 120. Uploaded {used}/{h} atlas rows.");
    }
    if status != 0 {
        std::process::exit(status);
    }
    Ok(())
}

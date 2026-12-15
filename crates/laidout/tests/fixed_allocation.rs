use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::hint::black_box;
use std::num::NonZeroU32;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

use laidout::{
    render_into, Doc, LayoutStrategy, RenderError, RenderOptions, RenderWorkspace,
    WorkspaceResource,
};

struct CountingAllocator;
thread_local! {
    static ACTIVE: Cell<bool> = const { Cell::new(false) };
}
static ALLOCATIONS: AtomicU64 = AtomicU64::new(0);
static REALLOCATIONS: AtomicU64 = AtomicU64::new(0);
static DEALLOCATIONS: AtomicU64 = AtomicU64::new(0);
static FAIL_ALLOCATION: AtomicU64 = AtomicU64::new(0);
static MEASUREMENT_LOCK: Mutex<()> = Mutex::new(());

fn active() -> bool {
    ACTIVE.try_with(Cell::get).unwrap_or(false)
}

fn should_fail(call: u64) -> bool {
    let fail = FAIL_ALLOCATION.load(Ordering::Relaxed);
    fail != 0 && call == fail
}

unsafe impl GlobalAlloc for CountingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if active() {
            let call = ALLOCATIONS.fetch_add(1, Ordering::Relaxed) + 1;
            if should_fail(call) {
                return std::ptr::null_mut();
            }
        }
        unsafe { System.alloc(layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        if active() {
            let call = ALLOCATIONS.fetch_add(1, Ordering::Relaxed) + 1;
            if should_fail(call) {
                return std::ptr::null_mut();
            }
        }
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        if active() {
            DEALLOCATIONS.fetch_add(1, Ordering::Relaxed);
        }
        unsafe { System.dealloc(pointer, layout) }
    }

    unsafe fn realloc(&self, pointer: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        if active() {
            let call = REALLOCATIONS.fetch_add(1, Ordering::Relaxed) + 1;
            if should_fail(call) {
                return std::ptr::null_mut();
            }
        }
        unsafe { System.realloc(pointer, layout, size) }
    }
}

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator;

fn measured<T>(operation: impl FnOnce() -> T) -> (T, [u64; 3]) {
    ALLOCATIONS.store(0, Ordering::Relaxed);
    REALLOCATIONS.store(0, Ordering::Relaxed);
    DEALLOCATIONS.store(0, Ordering::Relaxed);
    FAIL_ALLOCATION.store(0, Ordering::Relaxed);
    ACTIVE.with(|active| active.set(true));
    let result = operation();
    ACTIVE.with(|active| active.set(false));
    (
        result,
        [
            ALLOCATIONS.load(Ordering::Relaxed),
            REALLOCATIONS.load(Ordering::Relaxed),
            DEALLOCATIONS.load(Ordering::Relaxed),
        ],
    )
}

fn fail_on_allocation<T>(call: u64, operation: impl FnOnce() -> T) -> T {
    ALLOCATIONS.store(0, Ordering::Relaxed);
    REALLOCATIONS.store(0, Ordering::Relaxed);
    DEALLOCATIONS.store(0, Ordering::Relaxed);
    FAIL_ALLOCATION.store(call, Ordering::Relaxed);
    ACTIVE.with(|active| active.set(true));
    let result = operation();
    ACTIVE.with(|active| active.set(false));
    FAIL_ALLOCATION.store(0, Ordering::Relaxed);
    result
}

fn options(strategy: LayoutStrategy) -> RenderOptions {
    RenderOptions::new(NonZeroU32::new(24).unwrap()).with_strategy(strategy)
}

fn document() -> Doc<&'static str> {
    Doc::group(Doc::concat([
        Doc::annotate("key", Doc::text("alpha")),
        Doc::line(),
        Doc::annotate("value", Doc::text("beta gamma")),
        Doc::choice(Doc::text("!"), Doc::penalize(2, Doc::text("?"))),
    ]))
}

#[test]
fn adequately_reserved_fixed_fast_and_exact_render_without_allocator_calls() {
    let _measurement = MEASUREMENT_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let prepared = document().prepare().unwrap();
    for strategy in [LayoutStrategy::Fast, LayoutStrategy::Exact] {
        let mut warm = RenderWorkspace::growable();
        let rendered = render_into(&prepared, options(strategy), &mut warm).unwrap();
        black_box(rendered.text());
        drop(rendered);
        let capacity = warm.capacity();
        let mut fixed = RenderWorkspace::fixed(capacity).unwrap();
        let (text, calls) = measured(|| {
            let rendered = render_into(&prepared, options(strategy), &mut fixed).unwrap();
            let text = black_box(rendered.text());
            assert!(!text.is_empty());
            let text_len = text.len();
            drop(rendered);
            text_len
        });
        assert!(text > 0);
        assert_eq!(calls, [0, 0, 0], "{strategy:?}");
    }
}

#[test]
fn undersized_fixed_failure_is_typed_and_allocation_free() {
    let _measurement = MEASUREMENT_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let prepared = document().prepare().unwrap();
    let mut warm = RenderWorkspace::growable();
    drop(render_into(&prepared, options(LayoutStrategy::Fast), &mut warm).unwrap());
    let mut capacity = warm.capacity();
    capacity.fast.work_items = capacity.fast.work_items.saturating_sub(1);
    let mut fixed = RenderWorkspace::fixed(capacity).unwrap();
    let (error, calls) =
        measured(
            || match render_into(&prepared, options(LayoutStrategy::Fast), &mut fixed) {
                Ok(_) => panic!("undersized fixed workspace unexpectedly rendered"),
                Err(error) => error,
            },
        );
    assert!(matches!(
        error,
        RenderError::WorkspaceExhausted {
            resource: WorkspaceResource::FastWorkItems,
            ..
        }
    ));
    assert_eq!(calls, [0, 0, 0]);
}

#[test]
fn explicit_reservation_is_transactional_when_a_late_allocation_fails() {
    let _measurement = MEASUREMENT_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let initial = laidout::RenderCapacity::new(
        laidout::FastSolveCapacity::new(2),
        laidout::ExactSolveCapacity::new(2, 2, 2, 2),
        2,
        laidout::VisitCapacity::new(2, 2),
        laidout::MaterializeCapacity::new(2, 2),
    );
    let mut workspace = RenderWorkspace::fixed(initial).unwrap();
    let requested = laidout::RenderCapacity::new(
        laidout::FastSolveCapacity::new(64),
        laidout::ExactSolveCapacity::new(64, 64, 64, 64),
        64,
        laidout::VisitCapacity::new(64, 64),
        laidout::MaterializeCapacity::new(64, 64),
    );

    let error = fail_on_allocation(2, || workspace.reserve(requested)).unwrap_err();
    assert!(matches!(error, laidout::ReserveError::Allocation { .. }));
    assert_eq!(workspace.capacity(), initial);
}

fn assert_one_less_is_allocation_free(
    strategy: LayoutStrategy,
    resource: WorkspaceResource,
    reduce: impl FnOnce(&mut laidout::RenderCapacity),
) {
    let prepared = document().prepare().unwrap();
    let mut warm = RenderWorkspace::growable();
    drop(render_into(&prepared, options(strategy), &mut warm).unwrap());
    let mut capacity = warm.capacity();
    reduce(&mut capacity);
    let mut fixed = RenderWorkspace::fixed(capacity).unwrap();
    let (error, calls) = measured(
        || match render_into(&prepared, options(strategy), &mut fixed) {
            Ok(_) => panic!("one-less {resource:?} capacity unexpectedly rendered"),
            Err(error) => error,
        },
    );
    assert!(matches!(
        error,
        RenderError::WorkspaceExhausted {
            resource: actual,
            ..
        } if actual == resource
    ));
    assert_eq!(calls, [0, 0, 0], "{resource:?}");
}

#[test]
fn every_one_less_fixed_resource_failure_is_allocation_free() {
    let _measurement = MEASUREMENT_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    assert_one_less_is_allocation_free(
        LayoutStrategy::Fast,
        WorkspaceResource::FastWorkItems,
        |capacity| capacity.fast.work_items -= 1,
    );
    for (resource, reduce) in [
        (
            WorkspaceResource::ExactWorkItems,
            (|capacity: &mut laidout::RenderCapacity| capacity.exact.work_items -= 1)
                as fn(&mut laidout::RenderCapacity),
        ),
        (
            WorkspaceResource::MemoEntries,
            (|capacity: &mut laidout::RenderCapacity| capacity.exact.memo_entries -= 1)
                as fn(&mut laidout::RenderCapacity),
        ),
        (
            WorkspaceResource::RetainedCandidates,
            (|capacity: &mut laidout::RenderCapacity| capacity.exact.retained_candidates -= 1)
                as fn(&mut laidout::RenderCapacity),
        ),
        (
            WorkspaceResource::FrontierScratch,
            (|capacity: &mut laidout::RenderCapacity| capacity.exact.frontier_scratch -= 1)
                as fn(&mut laidout::RenderCapacity),
        ),
        (
            WorkspaceResource::PlanNodes,
            (|capacity: &mut laidout::RenderCapacity| capacity.plan_nodes -= 1)
                as fn(&mut laidout::RenderCapacity),
        ),
        (
            WorkspaceResource::VisitWorkItems,
            (|capacity: &mut laidout::RenderCapacity| capacity.visit.work_items -= 1)
                as fn(&mut laidout::RenderCapacity),
        ),
        (
            WorkspaceResource::AnnotationDepth,
            (|capacity: &mut laidout::RenderCapacity| capacity.visit.annotation_depth -= 1)
                as fn(&mut laidout::RenderCapacity),
        ),
        (
            WorkspaceResource::OutputBytes,
            (|capacity: &mut laidout::RenderCapacity| capacity.materialize.output_bytes -= 1)
                as fn(&mut laidout::RenderCapacity),
        ),
        (
            WorkspaceResource::Spans,
            (|capacity: &mut laidout::RenderCapacity| capacity.materialize.spans -= 1)
                as fn(&mut laidout::RenderCapacity),
        ),
    ] {
        assert_one_less_is_allocation_free(LayoutStrategy::Exact, resource, reduce);
    }
}

#[test]
fn fast_frames_scroll_and_reflow_without_allocator_calls_or_materialization() {
    let _measurement = MEASUREMENT_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let prepared = laidout::from_text(include_str!("../support/fluid.rs"))
        .unwrap()
        .prepare()
        .unwrap();
    let mut renderer = laidout::Renderer::new();
    renderer.reserve_frame(&prepared).unwrap();
    renderer
        .workspace_mut()
        .set_mode(laidout::WorkspaceMode::Fixed);
    let mut frame = renderer
        .frame(&prepared, options(LayoutStrategy::Fast))
        .unwrap();
    renderer.reserve_frame(&prepared).unwrap();
    let (visited, calls) = measured(|| {
        let mut visited = 0;
        for width in [21, 40, 70, 100, 4, 60] {
            let options = RenderOptions::fast(NonZeroU32::new(width).unwrap());
            assert!(renderer
                .update_frame(&mut frame, &prepared, options)
                .unwrap());
            for first in 0..20 {
                assert!(!renderer
                    .update_frame(&mut frame, &prepared, options)
                    .unwrap());
                for line in frame.lines(first..first + 8) {
                    for run in line.runs_in(0..width) {
                        black_box((
                            run.text(),
                            run.text_id(),
                            run.annotations().next(),
                            run.column(),
                        ));
                        visited += 1;
                    }
                }
            }
        }
        visited
    });
    assert!(visited > 500);
    assert_eq!(calls, [0, 0, 0]);
    assert_eq!(
        renderer.workspace().capacity().materialize,
        Default::default()
    );
}

#[test]
fn owned_output_obeys_fixed_workspace_limits_before_allocating() {
    let _measurement = MEASUREMENT_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let prepared = document().prepare().unwrap();
    let mut workspace = RenderWorkspace::fixed(Default::default()).unwrap();
    let (error, calls) = measured(|| {
        laidout::render_prepared_into_owned(
            &prepared,
            options(LayoutStrategy::Fast),
            &mut workspace,
        )
        .unwrap_err()
    });
    assert!(matches!(
        error,
        laidout::OwnedRenderError::Render(RenderError::WorkspaceExhausted { .. })
    ));
    assert_eq!(calls, [0, 0, 0]);
}

#[test]
fn borrowed_text_first_use_edits_reflow_and_failure_make_zero_allocator_calls() {
    use laidout::{ClusterSlot, IngestOptions, LineSlot, Paragraph, TextError, WrapMode};
    let _measurement = MEASUREMENT_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let mut clusters = [ClusterSlot::default(); 128];
    let mut lines = [LineSlot::default(); 129];
    let (visits, calls) = measured(|| {
        let mut visits = 0;
        for text in [
            "",
            "line one\r\n\tline two",
            "東京、京都。",
            "cafe\u{301} 👩🏽‍💻 42",
            "👨‍👩‍👧‍👧 🇨🇦",
        ] {
            for mode in [
                WrapMode::Whitespace,
                WrapMode::Unicode,
                WrapMode::Grapheme,
                WrapMode::NoWrap,
            ] {
                let paragraph = Paragraph::new(
                    black_box(text),
                    IngestOptions::default(),
                    mode,
                    &mut clusters,
                )
                .unwrap();
                for width in 1..=20 {
                    let layout = paragraph
                        .layout(NonZeroU32::new(width).unwrap(), &mut lines)
                        .unwrap();
                    for line in layout.lines(0..8) {
                        black_box(line.hit_test(width / 2));
                        for cluster in line.clusters() {
                            black_box(layout.caret(cluster.byte));
                            visits += 1;
                        }
                    }
                }
                assert!(matches!(
                    paragraph.layout(NonZeroU32::MIN, &mut []),
                    Err(TextError::BufferTooSmall { .. })
                ));
            }
        }
        assert!(matches!(
            Paragraph::new("界", IngestOptions::default(), WrapMode::Unicode, &mut []),
            Err(TextError::BufferTooSmall { .. })
        ));
        visits
    });
    assert!(visits > 1000);
    assert_eq!(calls, [0, 0, 0]);
}

#[test]
fn nested_style_resolution_and_styled_paragraphs_do_not_touch_the_allocator() {
    use laidout::{
        ClusterSlot, IngestOptions, LineSlot, Paragraph, Renderer, StyleSpan, TextStyle, WrapMode,
    };
    let _measurement = MEASUREMENT_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let prepared = Doc::annotate(
        7,
        laidout::from_text(include_str!("../examples/frame_loop.rs")).unwrap(),
    )
    .prepare()
    .unwrap();
    let mut slots = vec![TextStyle::default(); prepared.bounds().spans_upper()];
    let mut renderer = Renderer::new();
    renderer.reserve_frame(&prepared).unwrap();
    let mut frame = renderer
        .frame(&prepared, options(LayoutStrategy::Fast))
        .unwrap();
    renderer.reserve_frame(&prepared).unwrap();
    renderer
        .workspace_mut()
        .set_mode(laidout::WorkspaceMode::Fixed);
    let mut clusters = [ClusterSlot::default(); 48];
    let mut lines = [LineSlot::default(); 48];
    let spans = [StyleSpan::new(0..2, 1), StyleSpan::new(3..9, 2)];
    let (draws, calls) = measured(|| {
        let mut draws = 0;
        let paragraph = Paragraph::with_styled_measure(
            "Hi 東京 👋",
            IngestOptions::default(),
            WrapMode::Unicode,
            &mut clusters,
            0,
            &spans,
            |_, _, style| style.max(1),
        )
        .unwrap();
        assert!(paragraph.styled(0, &[StyleSpan::new(3..4, 1)]).is_err());
        for width in [36u32, 9, 2, 80, 1, 5] {
            let width = NonZeroU32::new(width).unwrap();
            let layout = paragraph.layout(width, &mut lines).unwrap();
            for anchor in paragraph.line_starts() {
                for line in paragraph.lines_from(width, anchor).unwrap().take(2) {
                    black_box((line.runs().next(), line.hit_test(3)));
                }
            }
            assert!(paragraph.lines_from(width, usize::MAX).is_none());
            for line in layout.lines(0..usize::MAX) {
                for run in line.runs() {
                    black_box(run);
                    draws += 1;
                }
            }
            renderer
                .update_frame(&mut frame, &prepared, RenderOptions::fast(width))
                .unwrap();
            assert!(frame.styled(0, &mut [], |_, _| unreachable!()).is_err());
            let view = frame
                .styled(TextStyle::default(), &mut slots, |mut parent, token| {
                    parent.foreground = Some(*token);
                    parent.underline |= *token == 7;
                    parent
                })
                .unwrap();
            for first in 0..10 {
                for line in view.lines(first..first + 10) {
                    black_box(line.break_style());
                    for run in line.runs_in(0..width.get()) {
                        black_box((run.text_id(), run.token(), run.style(), run.column()));
                        draws += 1;
                    }
                }
            }
        }
        draws
    });
    assert!(draws > 500);
    assert_eq!(calls, [0, 0, 0]);
}

#[test]
fn visual_selection_and_caret_lookup_use_only_supplied_slots() {
    use laidout::{Affinity, ClusterSlot, IngestOptions, Paragraph, VisualSlot, WrapMode};
    let _measurement = MEASUREMENT_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let text = "abc אבג 42 👩🏽‍💻";
    let mut clusters = [ClusterSlot::default(); 32];
    let mut slots = [VisualSlot::default(); 32];
    #[cfg(feature = "bidi")]
    let bidi = laidout::Bidi::new(text, None);
    let (_, calls) = measured(|| {
        let paragraph = Paragraph::new(
            text,
            IngestOptions::default(),
            WrapMode::Unicode,
            &mut clusters,
        )
        .unwrap();
        for n in 1..20 {
            let width = NonZeroU32::new(n).unwrap();
            for line in paragraph.lines_from(width, 0).unwrap() {
                let view = line
                    .visual_with_levels(&mut slots, |byte| u8::from((4..10).contains(&byte)))
                    .unwrap();
                black_box((
                    view.selection(1..8).count(),
                    view.hit_test(4),
                    view.caret(4, Affinity::Upstream),
                ));
                for run in view.runs() {
                    black_box(run);
                }
                assert!(line.visual_with_levels(&mut [], |_| 0).is_err());
                #[cfg(feature = "bidi")]
                {
                    let view = line.visual(&bidi, &mut slots).unwrap();
                    black_box((
                        view.clusters(),
                        view.selection(1..8).count(),
                        view.hit_test(4),
                    ));
                }
            }
        }
    });
    assert_eq!(calls, [0, 0, 0]);
}

#[cfg(feature = "typography")]
#[test]
fn shaped_pixel_output_and_interaction_make_no_allocator_calls() {
    use laidout::paint::{Canvas, Cursor, PaintOptions, Rect, Selection};
    use laidout::typography::{FontSystem, Style, TypesetOptions, Variant};
    use laidout::{Affinity, LineSlot, StyleSpan, StyledText, VisualSlot};
    let _measurement = MEASUREMENT_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let source = "office שלום سلام e\u{301}\nand_a_very_long_identifier";
    let mut fonts = FontSystem::new();
    fonts
        .add(
            include_bytes!("fixtures/fonts/NotoSans-Regular.ttf"),
            0,
            Variant::Regular,
        )
        .unwrap();
    fonts
        .add(
            include_bytes!("fixtures/fonts/NotoSansHebrew.ttf"),
            0,
            Variant::Regular,
        )
        .unwrap();
    fonts
        .add(
            include_bytes!("fixtures/fonts/NotoSansArabic.ttf"),
            0,
            Variant::Regular,
        )
        .unwrap();
    let mut block = fonts
        .shape(source, TypesetOptions::default(), Style::default(), &[])
        .unwrap();
    assert_eq!(block.missing_glyphs(), 0);
    drop(fonts);
    let mut rows = [LineSlot::default(); 64];
    let mut visuals = [VisualSlot::default(); 64];
    let mut pixels = vec![[0; 4]; 256 * 128];
    let mut buffer = StyledText::with_capacity(64, 4);
    let prepared = Doc::concat([Doc::text("of"), Doc::annotate(1, Doc::text("fice"))])
        .prepare()
        .unwrap();
    let frame = laidout::Renderer::new()
        .frame(&prepared, RenderOptions::fast(64u32.try_into().unwrap()))
        .unwrap();
    let mut styles = [0; 1];
    let styled = frame.styled(0, &mut styles, |_, s| *s).unwrap();
    let (_, calls) = measured(|| {
        let mut canvas = Canvas::new(&mut pixels, 256, 128).unwrap();
        for i in 0..120u32 {
            buffer.set_frame(&styled);
            black_box(buffer.spans());
            let ink = [0, i as u8, 200, 255];
            let style = Style {
                foreground: Some(ink),
                underline: true,
                ..Style::default()
            };
            block
                .restyle(Style::default(), &[StyleSpan::new(2..3, style)])
                .unwrap();
            let width = (60 + i).try_into().unwrap();
            let layout = if i % 2 == 0 {
                block.layout_window(width, 0, &mut rows[..4]).unwrap()
            } else {
                block.layout(width, &mut rows).unwrap()
            };
            let hit = layout.hit_test([i as i32, 7], &mut visuals).unwrap();
            black_box(layout.caret(hit.byte, hit.affinity, &mut visuals).unwrap());
            let mut paint = PaintOptions::new(Rect::new(1, 0, 255, 128));
            paint.origin = [-3, -((i % 15) as i32)];
            paint.cursor = Some(Cursor {
                byte: hit.byte,
                affinity: Affinity::Downstream,
                color: ink,
            });
            paint.selection = Some(Selection {
                bytes: 1..12,
                color: [0, 40, 80, 90],
            });
            assert!(layout.paint(&mut canvas, &paint, &mut []).is_err());
            canvas.clear([255; 4]);
            layout.paint(&mut canvas, &paint, &mut visuals).unwrap();
            black_box(canvas.pixels());
        }
    });
    assert_eq!(calls, [0, 0, 0]);
    assert!(pixels.iter().any(|p| *p != [255; 4]));
}

#[cfg(feature = "typography")]
#[test]
fn document_resize_scroll_pick_and_gpu_batches_never_touch_allocator() {
    use laidout::atlas::{AtlasError, GlyphAtlas, Quad};
    use laidout::paint::{Cursor, PaintOptions, Rect, Selection};
    use laidout::typography::{FontSystem, Style, TextDocument, TypesetOptions, Variant};
    use laidout::{LineSlot, VisualSlot, WrapMode};
    let _measurement = MEASUREMENT_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let mut fonts = FontSystem::new();
    for face in [
        include_bytes!("fixtures/fonts/NotoSans-Regular.ttf").as_slice(),
        include_bytes!("fixtures/fonts/NotoSansHebrew.ttf").as_slice(),
    ] {
        fonts.add(face, 0, Variant::Regular).unwrap();
    }
    let text = format!(
        "{}\n{}\n{}",
        "very_long_identifier".repeat(256),
        "abc אבג ".repeat(512),
        "office שלום\n".repeat(64)
    );
    let mut doc = TextDocument::new(
        &mut fonts,
        &text,
        TypesetOptions {
            wrap: WrapMode::NoWrap,
            ..Default::default()
        },
        Style::default(),
        &[],
    )
    .unwrap();
    let p = doc.line_start(5).unwrap();
    let snapshot = doc.clone();
    let edit = snapshot
        .prepare_edit(&mut fonts, p..p, "local edit", Style::default())
        .unwrap();
    let stale = snapshot
        .prepare_edit(&mut fonts, p..p, "stale edit", Style::default())
        .unwrap();
    let mut atlas = GlyphAtlas::new(512, 512).unwrap();
    for i in 0..doc.line_count() {
        atlas.prepare(doc.block(i).unwrap()).unwrap();
    }
    for block in edit.changed_blocks() {
        atlas.prepare(block).unwrap();
    }
    drop(snapshot);
    drop(fonts);
    let (held, calls) = measured(|| {
        let snapshot = black_box(doc.clone());
        let retired = doc.publish(edit).ok().unwrap();
        let rejected = doc.publish(stale).err().unwrap();
        let upload = atlas.take_dirty_rows().unwrap();
        assert!(!upload.1.is_empty());
        (snapshot, retired, rejected)
    });
    assert_eq!(calls, [0, 0, 0]);
    assert_ne!(
        held.1.block(5).unwrap().text(),
        doc.block(5).unwrap().text()
    );
    assert!(doc.block(5).unwrap().text().starts_with("local edit"));
    drop(held);
    let mut rows = [LineSlot::default(); 16];
    let mut slots = [VisualSlot::default(); 128];
    let mut quads = vec![Quad::default(); 1024];
    let (draws, calls) = measured(|| {
        let mut total = 0;
        for frame in 0..240 {
            let index = frame % 48;
            let width = NonZeroU32::new(512 + frame as u32).unwrap();
            let view = doc.layout_window(width, index, &mut rows).unwrap();
            assert!(view.visual_capacity() <= 128);
            let x = if index < 2 { 8000 } else { 0 };
            let hit = view.hit_test([x + 45, 7], &mut slots).unwrap();
            assert!(hit.byte >= doc.line_start(index).unwrap());
            let mut opts = PaintOptions::new(Rect::new(0, 0, width.get() as i32, 300));
            opts.origin = [-x, -(frame as i32 % 9)];
            opts.selection = Some(Selection {
                bytes: hit.byte..hit.byte + 12,
                color: [0, 0, 99, 122],
            });
            opts.cursor = Some(Cursor {
                byte: hit.byte,
                affinity: hit.affinity,
                color: [255; 4],
            });
            let mut batch = atlas.batch(&mut quads);
            view.paint(&mut batch, &opts, &mut slots).unwrap();
            let n = black_box(batch.finish().unwrap()).len();
            let mut short = atlas.batch(&mut []);
            view.paint(&mut short, &opts, &mut slots).unwrap();
            assert_eq!(short.finish(), Err(AtlasError::Capacity(n)));
            total += n;
        }
        total
    });
    assert_eq!(calls, [0, 0, 0]);
    assert!(draws > 10000);
}

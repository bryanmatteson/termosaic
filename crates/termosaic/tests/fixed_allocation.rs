use std::alloc::{GlobalAlloc, Layout, System};
use std::hint::black_box;
use std::io::{self, Write};
use std::num::NonZeroU16;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use termosaic::{
    AnsiColor, Color, ColorChoice, ColorDepth, Console, ConsoleOptions, DestinationOptions, Doc,
    HumanLayoutError, HumanLayoutOptions, HumanRenderError, HumanWorkspaceResource, OutputClass,
    Stream, StyledRenderWorkspace, TerminalCapabilities, Theme, TokenStyle, tokens,
};

struct CountingAllocator;

static ACTIVE: AtomicBool = AtomicBool::new(false);
static ALLOCATIONS: AtomicU64 = AtomicU64::new(0);
static REALLOCATIONS: AtomicU64 = AtomicU64::new(0);
static DEALLOCATIONS: AtomicU64 = AtomicU64::new(0);
static FIRST_ALLOCATION: AtomicUsize = AtomicUsize::new(0);
static SECOND_ALLOCATION: AtomicUsize = AtomicUsize::new(0);
static MEASUREMENT_LOCK: Mutex<()> = Mutex::new(());

fn record_allocation(size: usize) {
    let call = ALLOCATIONS.fetch_add(1, Ordering::Relaxed);
    match call {
        0 => FIRST_ALLOCATION.store(size, Ordering::Relaxed),
        1 => SECOND_ALLOCATION.store(size, Ordering::Relaxed),
        _ => {}
    }
}

unsafe impl GlobalAlloc for CountingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if ACTIVE.load(Ordering::Relaxed) {
            record_allocation(layout.size());
        }
        unsafe { System.alloc(layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        if ACTIVE.load(Ordering::Relaxed) {
            record_allocation(layout.size());
        }
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn realloc(&self, pointer: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        if ACTIVE.load(Ordering::Relaxed) {
            REALLOCATIONS.fetch_add(1, Ordering::Relaxed);
        }
        unsafe { System.realloc(pointer, layout, size) }
    }

    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        if ACTIVE.load(Ordering::Relaxed) {
            DEALLOCATIONS.fetch_add(1, Ordering::Relaxed);
        }
        unsafe { System.dealloc(pointer, layout) }
    }
}

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator;

struct FixedState {
    bytes: Mutex<[u8; 4096]>,
    length: AtomicUsize,
    writes: AtomicUsize,
}

impl Default for FixedState {
    fn default() -> Self {
        Self {
            bytes: Mutex::new([0; 4096]),
            length: AtomicUsize::new(0),
            writes: AtomicUsize::new(0),
        }
    }
}

struct FixedSink(Arc<FixedState>);

impl Write for FixedSink {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let start = self.0.length.load(Ordering::Relaxed);
        let end = start
            .checked_add(bytes.len())
            .filter(|end| *end <= 4096)
            .ok_or_else(|| io::Error::other("fixed test sink exhausted"))?;
        self.0
            .bytes
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())[start..end]
            .copy_from_slice(bytes);
        self.0.length.store(end, Ordering::Relaxed);
        self.0.writes.fetch_add(1, Ordering::Relaxed);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn measured<T>(operation: impl FnOnce() -> T) -> (T, [u64; 3]) {
    ALLOCATIONS.store(0, Ordering::Relaxed);
    REALLOCATIONS.store(0, Ordering::Relaxed);
    DEALLOCATIONS.store(0, Ordering::Relaxed);
    FIRST_ALLOCATION.store(0, Ordering::Relaxed);
    SECOND_ALLOCATION.store(0, Ordering::Relaxed);
    ACTIVE.store(true, Ordering::SeqCst);
    let result = operation();
    ACTIVE.store(false, Ordering::SeqCst);
    (
        result,
        [
            ALLOCATIONS.load(Ordering::Relaxed),
            REALLOCATIONS.load(Ordering::Relaxed),
            DEALLOCATIONS.load(Ordering::Relaxed),
        ],
    )
}

fn fixture() -> (termosaic::PreparedDoc, Console, Arc<FixedState>) {
    let prepared = Doc::group(Doc::concat([
        Doc::token(tokens::TEXT_LABEL, Doc::text("alpha")),
        Doc::line(),
        Doc::nest(2, Doc::text("beta gamma")),
    ]))
    .prepare()
    .unwrap();
    let state = Arc::new(FixedState::default());
    // The caller-owned sink mutex is initialized before the measured boundary.
    // External `Write` allocation is outside Termosaic's guarantee.
    drop(
        state
            .bytes
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()),
    );
    let terminal = TerminalCapabilities {
        is_terminal: true,
        color_depth: ColorDepth::Ansi16,
        width: NonZeroU16::new(8),
        interactive_cursor: false,
    };
    let destination = DestinationOptions {
        output_class: OutputClass::Human,
        color: ColorChoice::Always,
        terminal,
    };
    let theme = Theme::builder("fixed-allocation")
        .rule(
            tokens::TEXT_LABEL,
            TokenStyle::bold(Color::Ansi(AnsiColor::BrightBlue)),
        )
        .unwrap()
        .build()
        .unwrap();
    let console = Console::with_writers(
        FixedSink(state.clone()),
        io::sink(),
        ConsoleOptions {
            stdout: destination,
            stderr: destination,
            theme,
        },
    )
    .unwrap();
    (prepared, console, state)
}

#[test]
fn complete_strict_fast_and_exact_document_calls_allocate_nothing() {
    let _measurement = MEASUREMENT_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let (prepared, console, state) = fixture();
    let mut writer = console.human(Stream::Stdout).unwrap();

    for options in [HumanLayoutOptions::fast(), HumanLayoutOptions::exact()] {
        writer.warm_rendering(&prepared, options).unwrap();
        let (result, calls) = measured(|| writer.doc_strict(&prepared, options));
        result.unwrap();
        black_box(state.length.load(Ordering::Relaxed));
        assert_eq!(
            calls,
            [0, 0, 0],
            "{:?}, allocation sizes [{}, {}]",
            options.strategy(),
            FIRST_ALLOCATION.load(Ordering::Relaxed),
            SECOND_ALLOCATION.load(Ordering::Relaxed)
        );
    }
}

#[test]
fn warmed_styled_workspace_reuses_layout_lines_runs_and_text() {
    let _measurement = MEASUREMENT_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let doc = Doc::group(Doc::concat([
        Doc::token_text(tokens::TEXT_LABEL, "alpha"),
        Doc::line(),
        Doc::text("beta gamma"),
    ]));
    let prepared = doc.prepare().unwrap();
    let theme = Theme::builder("styled-allocation")
        .rule(
            tokens::TEXT_LABEL,
            TokenStyle::bold(Color::Ansi(AnsiColor::BrightBlue)),
        )
        .unwrap()
        .build()
        .unwrap();
    let mut workspace = StyledRenderWorkspace::new();
    let width = NonZeroU16::new(8).unwrap();

    for options in [HumanLayoutOptions::fast(), HumanLayoutOptions::exact()] {
        workspace.release_capacity();
        prepared
            .render_styled_into(width, &theme, options, &mut workspace)
            .unwrap();
        let (line_count, calls) = measured(|| {
            prepared
                .render_styled_into(width, &theme, options, &mut workspace)
                .map(|lines| lines.len())
        });
        assert!(line_count.unwrap() > 1);
        assert_eq!(
            calls,
            [0, 0, 0],
            "{:?}, allocation sizes [{}, {}]",
            options.strategy(),
            FIRST_ALLOCATION.load(Ordering::Relaxed),
            SECOND_ALLOCATION.load(Ordering::Relaxed)
        );
    }
}

#[test]
fn undersized_ansi_failure_is_typed_and_allocation_free() {
    let _measurement = MEASUREMENT_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let (prepared, console, state) = fixture();
    let mut writer = console.human(Stream::Stdout).unwrap();
    let options = HumanLayoutOptions::exact();
    let mut capacity = writer.warm_rendering(&prepared, options).unwrap();
    capacity.ansi_bytes -= 1;
    writer.release_rendering_capacity();
    writer.reserve_rendering(capacity).unwrap();

    let (result, calls) = measured(|| writer.doc_strict(&prepared, options));
    assert!(matches!(
        result,
        Err(HumanRenderError::Layout(
            HumanLayoutError::WorkspaceExhausted {
                resource: HumanWorkspaceResource::AnsiBytes,
                ..
            }
        ))
    ));
    assert_eq!(
        calls,
        [0, 0, 0],
        "allocation sizes [{}, {}]",
        FIRST_ALLOCATION.load(Ordering::Relaxed),
        SECOND_ALLOCATION.load(Ordering::Relaxed)
    );
    assert_eq!(state.writes.load(Ordering::Relaxed), 0);
}

#[test]
fn prewarmed_growable_document_call_does_not_grow_or_release_storage() {
    let _measurement = MEASUREMENT_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let (prepared, console, _state) = fixture();
    let mut writer = console.human(Stream::Stdout).unwrap();
    let options = HumanLayoutOptions::fast();
    writer.warm_rendering(&prepared, options).unwrap();

    let (result, calls) = measured(|| writer.doc_prepared(&prepared, options));
    result.unwrap();
    assert_eq!(calls, [0, 0, 0]);
}

fn assert_one_less_is_allocation_free(
    options: HumanLayoutOptions,
    resource: HumanWorkspaceResource,
    reduce: impl FnOnce(&mut termosaic::HumanRenderCapacity),
) {
    let (prepared, console, state) = fixture();
    let mut writer = console.human(Stream::Stdout).unwrap();
    let mut capacity = writer.warm_rendering(&prepared, options).unwrap();
    reduce(&mut capacity);
    writer.release_rendering_capacity();
    writer.reserve_rendering(capacity).unwrap();
    let (result, calls) = measured(|| writer.doc_strict(&prepared, options));
    assert!(matches!(
        result,
        Err(HumanRenderError::Layout(
            HumanLayoutError::WorkspaceExhausted {
                resource: actual,
                ..
            }
        )) if actual == resource
    ));
    assert_eq!(calls, [0, 0, 0], "{resource:?}");
    assert_eq!(state.writes.load(Ordering::Relaxed), 0);
}

#[test]
fn every_termosaic_strict_resource_failure_is_allocation_free() {
    let _measurement = MEASUREMENT_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    assert_one_less_is_allocation_free(
        HumanLayoutOptions::fast(),
        HumanWorkspaceResource::FastWorkItems,
        |capacity| capacity.fast.work_items -= 1,
    );
    for (resource, reduce) in [
        (
            HumanWorkspaceResource::ExactWorkItems,
            (|capacity: &mut termosaic::HumanRenderCapacity| capacity.exact.work_items -= 1)
                as fn(&mut termosaic::HumanRenderCapacity),
        ),
        (
            HumanWorkspaceResource::MemoEntries,
            (|capacity: &mut termosaic::HumanRenderCapacity| capacity.exact.memo_entries -= 1)
                as fn(&mut termosaic::HumanRenderCapacity),
        ),
        (
            HumanWorkspaceResource::RetainedCandidates,
            (|capacity: &mut termosaic::HumanRenderCapacity| {
                capacity.exact.retained_candidates -= 1
            }) as fn(&mut termosaic::HumanRenderCapacity),
        ),
        (
            HumanWorkspaceResource::FrontierScratch,
            (|capacity: &mut termosaic::HumanRenderCapacity| capacity.exact.frontier_scratch -= 1)
                as fn(&mut termosaic::HumanRenderCapacity),
        ),
        (
            HumanWorkspaceResource::PlanNodes,
            (|capacity: &mut termosaic::HumanRenderCapacity| capacity.plan_nodes -= 1)
                as fn(&mut termosaic::HumanRenderCapacity),
        ),
        (
            HumanWorkspaceResource::VisitWorkItems,
            (|capacity: &mut termosaic::HumanRenderCapacity| capacity.visit.work_items -= 1)
                as fn(&mut termosaic::HumanRenderCapacity),
        ),
        (
            HumanWorkspaceResource::AnnotationDepth,
            (|capacity: &mut termosaic::HumanRenderCapacity| capacity.visit.annotation_depth -= 1)
                as fn(&mut termosaic::HumanRenderCapacity),
        ),
        (
            HumanWorkspaceResource::AnsiBytes,
            (|capacity: &mut termosaic::HumanRenderCapacity| capacity.ansi_bytes -= 1)
                as fn(&mut termosaic::HumanRenderCapacity),
        ),
    ] {
        assert_one_less_is_allocation_free(HumanLayoutOptions::exact(), resource, reduce);
    }
}

#[test]
fn repeated_styled_frames_reuse_dynamic_tokens_and_patched_attributes() {
    use termosaic::{AttrValue, StyleAttr, ThemeRule, TokenId};
    let _measurement = MEASUREMENT_LOCK
        .lock()
        .unwrap_or_else(|err| err.into_inner());
    let token = TokenId::parse("editor.selection".to_owned()).unwrap();
    let attr = StyleAttr::from_static("grid.fill");
    let theme = Theme::builder("grid")
        .patch(
            token.clone(),
            ThemeRule::new().with_attr(attr, AttrValue::Number(17)),
        )
        .unwrap()
        .build()
        .unwrap();
    let doc = Doc::token_text(token, "office שלום").prepare().unwrap();
    let mut workspace = StyledRenderWorkspace::new();
    let width = NonZeroU16::new(40).unwrap();
    let options = HumanLayoutOptions::fast();
    doc.render_styled_into(width, &theme, options, &mut workspace)
        .unwrap();
    let clone = doc.clone();
    let rules = theme.clone();
    let (_, calls) = measured(|| {
        for _ in 0..120 {
            let lines = clone
                .render_styled_into(width, &rules, options, &mut workspace)
                .unwrap();
            let run = black_box(&lines[0].runs()[0]);
            assert_eq!(run.text(), "office שלום");
            assert_eq!(run.style().attrs.get(attr), Some(AttrValue::Number(17)));
        }
    });
    assert_eq!(calls, [0; 3]);
}

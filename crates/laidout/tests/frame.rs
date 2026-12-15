use std::num::NonZeroU32;

use laidout::{
    from_text_wrapped, render_prepared, Doc, IndentPolicy, IngestOptions, LayoutFrame,
    LayoutStrategy, RenderError, RenderOptions, Renderer, WorkspaceMode, WorkspaceResource,
    WrapMode,
};
use static_assertions::assert_impl_all;

assert_impl_all!(LayoutFrame<String>: Send, Sync);

fn fast(width: u32) -> RenderOptions {
    RenderOptions::fast(NonZeroU32::new(width).unwrap())
}

fn reconstruct<A>(frame: &LayoutFrame<A>) -> String {
    let mut text = String::new();
    let mut widest = 0;
    for line in frame.lines(0..usize::MAX) {
        if line.index() > 0 {
            text.push('\n');
        }
        assert_eq!(line.byte_range().start, text.len());
        let mut column = line.indent();
        text.extend(std::iter::repeat_n(' ', column as usize));
        for run in line.runs() {
            assert_eq!(run.column(), column);
            let range = run.byte_range();
            assert_eq!(range.start, text.len());
            text.push_str(run.text());
            assert_eq!(range.end, text.len());
            if !range.is_empty() {
                assert_eq!(line.run_at_byte(range.end - 1).unwrap().byte_range(), range);
            }
            if run.columns() != 0 {
                assert_eq!(line.hit_test(column).unwrap().byte_range(), range);
            }
            column += run.columns();
        }
        widest = widest.max(column);
        assert_eq!(line.columns(), column);
        assert_eq!(line.byte_range().end, text.len());
        assert!(line.hit_test(column).is_none());
        assert!(line.run_at_byte(text.len()).is_none());
        assert_eq!(
            frame.line_at_byte(text.len()).unwrap().index(),
            line.index()
        );
    }
    assert_eq!(frame.max_columns(), widest);
    assert_eq!(frame.byte_len(), text.len());
    assert!(frame.line_at_byte(text.len() + 1).is_none());
    text
}

#[test]
fn frames_match_materialization_including_empty_lines_indentation_and_spans() {
    let doc = Doc::annotate(
        "outer",
        Doc::concat([
            Doc::annotate("empty", Doc::empty()),
            Doc::text("界"),
            Doc::align(Doc::group(Doc::concat([
                Doc::text("a"),
                Doc::annotate("gap", Doc::line()),
                Doc::annotate("token", Doc::text_with_columns("🪶", 6)),
            ]))),
            Doc::hard_line(),
            Doc::nest(
                9,
                Doc::concat([Doc::hard_line(), Doc::penalize(3, Doc::text("tail"))]),
            ),
            Doc::hard_line(),
        ]),
    );
    let prepared = doc.prepare().unwrap();
    let mut renderer = Renderer::new();
    for strategy in [LayoutStrategy::Fast, LayoutStrategy::Exact] {
        for width in [1, 4, 10, 80] {
            let options = fast(width)
                .with_strategy(strategy)
                .with_indent_policy(IndentPolicy::ClampToWidthMinusOne);
            let frame = renderer.frame(&prepared, options).unwrap();
            let rendered = render_prepared(&prepared, options).unwrap();
            assert_eq!(reconstruct(&frame), rendered.text());
            assert_eq!(frame.line_count(), rendered.text().split('\n').count());
            assert_eq!(frame.spans(), rendered.spans());
            assert_eq!(frame.summary().cost, rendered.cost());
            assert_eq!(frame.summary().stats, rendered.stats());
            assert_eq!(
                frame.resolved_spans().map(|(_, a)| *a).collect::<Vec<_>>(),
                ["outer", "empty", "gap", "token"]
            );
            assert_eq!(
                frame.lines(1..3).map(|l| l.index()).collect::<Vec<_>>(),
                [1, 2]
            );
            assert_eq!(frame.lines(usize::MAX..usize::MAX).len(), 0);
            if width == 4 {
                let line = frame.line(1).unwrap();
                assert_eq!(line.indent(), 2);
                assert!(line.hit_test(1).is_none());
                assert!(line.run_at_byte(line.byte_range().start).is_none());
                assert_eq!(
                    line.break_annotations()
                        .map(|(_, a)| *a)
                        .collect::<Vec<_>>(),
                    ["gap", "outer"]
                );
                let token = line.hit_test(7).unwrap();
                assert_eq!(token.text(), "🪶");
                assert_eq!(token.columns(), 6);
                assert_eq!(
                    token.annotations().map(|(_, a)| *a).collect::<Vec<_>>(),
                    ["token", "outer"]
                );
                assert_eq!(&rendered.text()[token.byte_range()], "🪶");
            }
        }
    }
}

#[test]
fn viewport_culling_and_lookup_handle_zero_width_and_nonstandard_advances() {
    let doc = Doc::<u32>::concat([
        Doc::text_with_columns("a", 3),
        Doc::text("\u{200b}"),
        Doc::text_with_columns("", 2),
        Doc::text_with_columns("a", 1),
        Doc::text_with_columns("a", 3),
    ]);
    let prepared = doc.prepare().unwrap();
    let table = prepared.texts().collect::<Vec<_>>();
    let frame = Renderer::new().frame(&prepared, fast(20)).unwrap();
    assert_eq!(reconstruct(&frame), "a\u{200b}aa");
    let line = frame.line(0).unwrap();
    assert_eq!(line.columns(), 9);
    assert_eq!(line.hit_test(3).unwrap().text(), "");
    assert_eq!(line.run_at_byte(2).unwrap().columns(), 0);
    let ids = line.runs().map(|r| r.text_id()).collect::<Vec<_>>();
    assert_eq!(ids[0], ids[4]);
    assert_ne!(ids[0], ids[3]);
    for run in line.runs() {
        assert_eq!(
            table[run.text_id().index()],
            (run.text_id(), run.text(), run.columns())
        );
    }
    for left in 0..=10 {
        for right in 0..=10 {
            let expected = line
                .runs()
                .filter(|r| {
                    left < right
                        && r.column() < right
                        && (r.column() >= left || r.column() + r.columns() > left)
                })
                .map(|r| r.byte_range())
                .collect::<Vec<_>>();
            assert_eq!(
                line.runs_in(left..right)
                    .map(|r| r.byte_range())
                    .collect::<Vec<_>>(),
                expected
            );
        }
    }
}

#[test]
fn cache_keys_include_every_option_and_annotation_identity_and_failures_are_atomic() {
    struct Style(&'static str);
    let make = |style| {
        Doc::annotate(
            Style(style),
            Doc::group(Doc::concat([
                Doc::text("alpha"),
                Doc::line(),
                Doc::text("beta"),
            ])),
        )
        .prepare()
        .unwrap()
    };
    let first = make("old");
    let second = make("new");
    let mut renderer = Renderer::new();
    renderer.reserve_frame(&first).unwrap();
    let mut frame = renderer.frame(&first, fast(20)).unwrap();
    renderer.workspace_mut().set_mode(WorkspaceMode::Fixed);
    assert!(!renderer
        .update_frame(&mut frame, &first.clone(), fast(20))
        .unwrap());
    assert!(matches!(
        renderer.update_frame(&mut frame, &second, fast(5)),
        Err(RenderError::WorkspaceExhausted {
            resource: WorkspaceResource::FrameSpans,
            ..
        })
    ));
    assert_eq!(reconstruct(&frame), "alpha beta");
    assert_eq!(frame.resolved_spans().next().unwrap().1 .0, "old");
    renderer.reserve_frame(&second).unwrap();
    assert!(renderer
        .update_frame(&mut frame, &second, fast(20))
        .unwrap());
    assert_eq!(frame.resolved_spans().next().unwrap().1 .0, "new");
    for options in [
        fast(5),
        fast(5).with_newline_cost(7),
        fast(5)
            .with_newline_cost(7)
            .with_indent_policy(IndentPolicy::ClampToWidthMinusOne),
    ] {
        assert!(renderer.update_frame(&mut frame, &second, options).unwrap());
        assert_eq!(reconstruct(&frame), "alpha\nbeta");
        assert_eq!(
            frame.summary().cost.burden(),
            u64::from(options.newline_cost())
        );
    }
    let exact = frame.options().with_strategy(LayoutStrategy::Exact);
    assert!(renderer.update_frame(&mut frame, &second, exact).is_err());
    assert_eq!(frame.options().strategy(), LayoutStrategy::Fast);
    renderer.workspace_mut().set_mode(WorkspaceMode::Growable);
    assert!(renderer.update_frame(&mut frame, &second, exact).unwrap());
    assert_eq!(frame.options(), exact);
}

#[test]
fn reserved_frames_cover_real_source_at_changing_widths() {
    let expected = include_str!("../examples/readme.rs").replace("\r\n", "\n");
    check_reserved_source(&expected, &expected);
    check_reserved_source(&expected.replace('\n', "\r\n"), &expected);
}

fn check_reserved_source(source: &str, expected: &str) {
    let prepared = from_text_wrapped(source, IngestOptions::default(), WrapMode::Unicode)
        .unwrap()
        .prepare()
        .unwrap();
    let mut renderer = Renderer::new();
    renderer.reserve_frame(&prepared).unwrap();
    renderer.workspace_mut().set_mode(WorkspaceMode::Fixed);
    let mut frame = renderer.frame(&prepared, fast(240)).unwrap();
    assert_eq!(reconstruct(&frame), expected);
    renderer.reserve_frame(&prepared).unwrap();
    for width in [10, 1, 40, 100, 11, 80, 240] {
        assert!(renderer
            .update_frame(&mut frame, &prepared, fast(width))
            .unwrap());
        let output = render_prepared(&prepared, fast(width)).unwrap();
        assert_eq!(reconstruct(&frame), output.text());
        assert_eq!(frame.spans(), output.spans());
    }
    assert_eq!(renderer.workspace().capacity().materialize.output_bytes, 0);
    assert_eq!(renderer.workspace().capacity().materialize.spans, 0);
}

#[test]
fn fast_linear_events_fit_preallocated_storage_for_deep_annotations_and_empty_fills() {
    let mut doc = Doc::concat([
        Doc::fill([]),
        Doc::text("a"),
        Doc::fill([Doc::text("b"), Doc::text("c")]),
    ]);
    for tag in 0..256 {
        doc = Doc::annotate(tag, doc);
    }
    let prepared = doc.prepare().unwrap();
    let mut renderer = Renderer::new();
    renderer.reserve_frame(&prepared).unwrap();
    renderer.workspace_mut().set_mode(WorkspaceMode::Fixed);
    let frame = renderer.frame(&prepared, fast(2)).unwrap();
    assert_eq!(reconstruct(&frame), "ab\nc");
    assert_eq!(
        frame
            .line(1)
            .unwrap()
            .runs()
            .next()
            .unwrap()
            .annotations()
            .map(|(_, a)| *a)
            .collect::<Vec<_>>(),
        (0..256).collect::<Vec<_>>()
    );
    assert_eq!(renderer.workspace().capacity().visit.work_items, 0);
    assert_eq!(frame.spans().len(), 256);
}

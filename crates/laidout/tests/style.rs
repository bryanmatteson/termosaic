use std::num::NonZeroU32;
use std::sync::Arc;

use laidout::{
    ClusterSlot, Doc, IngestOptions, LayoutStrategy, LineSlot, Paragraph, RenderOptions, Renderer,
    StylePatch, StyleSpan, StyleValue, TextBuffer, TextError, TextStyle, WrapMode,
};

fn width(n: u32) -> NonZeroU32 {
    n.try_into().unwrap()
}

#[test]
fn a_shared_token_inherits_each_parent_even_when_its_text_is_interned() {
    enum Token {
        Panel(u8),
        Link,
        Selection,
    }

    let shared = Doc::annotate_shared(Arc::new(Token::Link), Doc::text("docs"));
    let doc = Doc::concat([
        Doc::text("plain"),
        Doc::annotate(Token::Panel(1), shared.clone()),
        Doc::annotate(
            Token::Panel(2),
            Doc::nest(
                3,
                Doc::concat([
                    Doc::annotate(Token::Selection, Doc::hard_line()),
                    shared,
                    Doc::annotate(Token::Selection, Doc::empty()),
                    Doc::text("!"),
                ]),
            ),
        ),
        Doc::hard_line(),
    ]);
    let prepared = doc.prepare().unwrap();
    let mut renderer = Renderer::new();
    let mut slots = vec![TextStyle::default(); prepared.bounds().spans_upper()];
    for strategy in [LayoutStrategy::Fast, LayoutStrategy::Exact] {
        let options = RenderOptions::new(width(8)).with_strategy(strategy);
        let frame = renderer.frame(&prepared, options).unwrap();
        assert_eq!(frame.spans().len(), 6);
        for theme in [9, 13] {
            let mut calls = 0;
            let base = TextStyle {
                background: Some(theme),
                ..TextStyle::default()
            };
            let view = frame
                .styled(base, &mut slots, |parent, token| {
                    calls += 1;
                    match token {
                        Token::Panel(color) => StylePatch {
                            foreground: StyleValue::Set(*color),
                            bold: Some(true),
                            ..StylePatch::default()
                        },
                        Token::Link => StylePatch {
                            background: StyleValue::Clear,
                            bold: Some(false),
                            underline: Some(true),
                            ..StylePatch::default()
                        },
                        Token::Selection => StylePatch {
                            italic: Some(true),
                            ..StylePatch::default()
                        },
                    }
                    .apply(parent)
                })
                .unwrap();
            assert_eq!(calls, frame.spans().len());
            assert!(view.frame().matches(&prepared, options));
            let first = view.line(0).unwrap();
            assert_eq!(first.break_span(), None);
            assert_eq!(first.break_style(), base);
            let plain = first.hit_test(0).unwrap();
            assert!(plain.token().is_none());
            assert_eq!(plain.style(), base);
            let left = first.run_at_byte(5).unwrap();
            let second = view.lines(1..usize::MAX).next().unwrap();
            assert_eq!(second.indent(), 3);
            let id = second.break_span().unwrap();
            assert_eq!(
                frame.spans()[id.index()].annotation,
                second.break_annotations().next().unwrap().0
            );
            assert!(second.break_style().italic);
            assert!(second.break_style().bold);
            assert_eq!(second.break_style().foreground, Some(2));
            let right = second.runs_in(4..5).next().unwrap();
            assert_eq!(right.text_id(), left.text_id());
            assert_eq!(
                right.token().map(std::ptr::from_ref),
                left.token().map(std::ptr::from_ref)
            );
            for (run, color) in [(left, 1), (right, 2)] {
                assert_eq!(run.text(), "docs");
                assert!(matches!(run.token(), Some(Token::Link)));
                assert_eq!(
                    run.style(),
                    TextStyle {
                        foreground: Some(color),
                        underline: true,
                        ..TextStyle::default()
                    }
                );
            }
            let punctuation = second.runs().next_back().unwrap();
            assert_eq!(punctuation.style().background, Some(theme));
            assert!(punctuation.style().bold);
            assert!(!punctuation.style().italic);
            assert_eq!(view.line(2).unwrap().runs().len(), 0);
            assert!(view.line(3).is_none());
        }
    }
}

#[test]
fn styling_checks_capacity_before_resolving_any_token() {
    let doc = Doc::annotate(1, Doc::annotate(2, Doc::text("ok")));
    let mut renderer = Renderer::new();
    let frame = renderer
        .frame(&doc.prepare().unwrap(), RenderOptions::fast(width(4)))
        .unwrap();
    let mut slots = [42];
    assert!(matches!(
        frame.styled(0, &mut slots, |_, _| unreachable!()),
        Err(TextError::BufferTooSmall {
            buffer: TextBuffer::Styles,
            capacity: 1,
            required: 2
        })
    ));
    assert_eq!(slots, [42]);
    let plain = Doc::<()>::text("plain").prepare().unwrap();
    let frame = renderer
        .frame(&plain, RenderOptions::fast(width(4)))
        .unwrap();
    let view = frame.styled(9, &mut [], |_, _| unreachable!()).unwrap();
    assert_eq!(view.line(0).unwrap().hit_test(1).unwrap().style(), 9);
}

#[test]
fn a_style_can_affect_advances_while_paint_only_changes_reuse_geometry() {
    let mut clusters = [ClusterSlot::default(); 20];
    let mut lines = [LineSlot::default(); 20];
    let spans = [StyleSpan::new(1..6, 3)];
    let mut calls = 0;
    let paragraph = Paragraph::with_styled_measure(
        "ab 界!\n",
        IngestOptions::default(),
        WrapMode::Whitespace,
        &mut clusters,
        1,
        &spans,
        |_, _, style| {
            calls += 1;
            style
        },
    )
    .unwrap();
    assert_eq!(calls, 5);
    for n in [5, 11, 7, 14] {
        let layout = paragraph.layout(width(n), &mut lines).unwrap();
        assert_eq!(layout.line_count(), if n < 11 { 3 } else { 2 });
        let row = layout.line(usize::from(n < 11)).unwrap();
        let glyph = row.runs().find(|r| r.text.contains('界')).unwrap();
        assert_eq!(glyph.style, 3);
        assert_eq!(glyph.column + glyph.advance, row.columns() - 1);
        if n < 11 {
            assert_eq!(glyph.text, "界");
            assert_eq!(glyph.byte, 3);
            assert_eq!(glyph.advance, 3);
            assert_eq!(row.hit_test(2).byte, 6);
        }
        let fresh = [StyleSpan::new(3..6, "selected")];
        let repainted = layout.styled("base", &fresh).unwrap();
        let highlight = repainted
            .line(row.index())
            .unwrap()
            .runs()
            .find(|run| run.style == "selected")
            .unwrap();
        assert_eq!((highlight.text, highlight.advance), ("界", 3));
        assert_eq!(repainted.caret(3), layout.caret(3));
        assert_eq!(repainted.max_columns(), layout.max_columns());
        assert_eq!(calls, 5);
    }
}

#[test]
fn spans_must_be_ordered_and_cannot_split_graphemes_or_crlf() {
    let source = "e\u{301}\r\n👩🏽‍💻";
    let mut slots = [ClusterSlot::default(); 32];
    let paragraph = Paragraph::new(
        source,
        IngestOptions::default(),
        WrapMode::Grapheme,
        &mut slots,
    )
    .unwrap();
    for range in [
        0..1,
        0..2,
        3..4,
        4..5,
        5..9,
        5..5,
        5..usize::MAX,
        9..source.len(),
    ] {
        let span = StyleSpan::new(range.clone(), 1);
        assert_eq!(
            paragraph.styled(0, &[span]).unwrap_err(),
            TextError::InvalidStyleSpan {
                index: 0,
                start: range.start,
                end: range.end,
            }
        );
    }
    for (first, second) in [(0..5, 3..5), (3..5, 0..3), (0..3, 0..3)] {
        assert!(matches!(
            paragraph.styled(0, &[StyleSpan::new(first, 1), StyleSpan::new(second, 2)]),
            Err(TextError::InvalidStyleSpan { index: 1, .. })
        ));
    }
}

#[test]
fn styled_viewports_match_cluster_geometry_through_tabs_wraps_and_hidden_spaces() {
    let source = "  x  e\u{301}\t👩🏽‍💻 界\r\n\nhello\tworld\u{2028}a\u{200b}b ";
    let spans = [
        StyleSpan::new(1..source.find('👩').unwrap(), 1),
        StyleSpan::new(source.find('👩').unwrap()..source.find("ll").unwrap(), 2),
        StyleSpan::new(source.find('\u{200b}').unwrap()..source.len(), 3),
    ];
    let mut slots = [ClusterSlot::default(); 100];
    let mut lines = [LineSlot::default(); 100];
    for mode in [
        WrapMode::Unicode,
        WrapMode::Grapheme,
        WrapMode::Whitespace,
        WrapMode::NoWrap,
    ] {
        let paragraph = Paragraph::new(source, IngestOptions::default(), mode, &mut slots)
            .unwrap()
            .styled(0, &spans)
            .unwrap();
        for w in 1..40 {
            let layout = paragraph.layout(width(w), &mut lines).unwrap();
            for line in layout.lines(0..usize::MAX).rev() {
                let mut column = line.indent();
                let mut byte = line.byte_range().start;
                let mut clusters = line.clusters().peekable();
                for run in line.runs() {
                    assert_eq!((run.column, run.byte), (column, byte));
                    assert!(!run.text.is_empty());
                    assert_eq!(&source[byte..byte + run.text.len()], run.text);
                    let mut advance = 0;
                    while clusters
                        .peek()
                        .is_some_and(|c| c.byte < byte + run.text.len())
                    {
                        let c = clusters.next().unwrap();
                        assert_eq!(
                            run.style,
                            spans
                                .iter()
                                .find(|s| s.range.contains(&c.byte))
                                .map_or(0, |s| s.style)
                        );
                        advance += c.advance;
                    }
                    assert_eq!(run.advance, advance);
                    column += advance;
                    byte += run.text.len();
                }
                assert_eq!(byte, line.byte_range().end);
                assert_eq!(column, line.columns());
                assert_eq!(clusters.len(), 0);
            }
        }
    }
}

#[test]
fn anchored_styled_lines_match_the_full_index_at_every_physical_boundary() {
    for source in [
        "",
        "x\n",
        "  alpha  beta\n\n\tgamma delta\nend",
        " \r\n東京  👩🏽‍💻\rhey there\u{85}\u{2028}  x y\u{2029}",
    ] {
        let mut clusters = [ClusterSlot::default(); 96];
        let mut rows = [LineSlot::default(); 96];
        let spans = [StyleSpan::new(0..source.len(), 9)];
        let mut expected = vec![0];
        for (byte, ch) in source.char_indices() {
            if matches!(ch, '\n' | '\u{85}' | '\u{2028}' | '\u{2029}')
                || (ch == '\r' && !source[byte..].starts_with("\r\n"))
            {
                expected.push(byte + ch.len_utf8());
            }
        }
        for mode in [
            WrapMode::Unicode,
            WrapMode::Whitespace,
            WrapMode::Grapheme,
            WrapMode::NoWrap,
        ] {
            let paragraph = Paragraph::new(source, IngestOptions::default(), mode, &mut clusters)
                .unwrap()
                .styled(0, if source.is_empty() { &[] } else { &spans })
                .unwrap();
            assert_eq!(paragraph.line_starts().collect::<Vec<_>>(), expected);
            for byte in (0..=source.len() + 1).chain([usize::MAX]) {
                assert_eq!(
                    paragraph.lines_from(width(4), byte).is_some(),
                    expected.contains(&byte)
                );
            }
            for n in [1, 4, 9, 30] {
                let full = paragraph.layout(width(n), &mut rows).unwrap();
                for &anchor in &expected {
                    let start = full.caret(anchor).unwrap().line;
                    let mut count = 0;
                    for line in paragraph.lines_from(width(n), anchor).unwrap() {
                        let whole = full.line(start + count).unwrap();
                        assert_eq!(line.index(), count);
                        assert_eq!(line.byte_range(), whole.byte_range());
                        assert_eq!(line.indent(), whole.indent());
                        assert_eq!(line.hit_test(4).line, count);
                        assert_eq!(line.hit_test(4).byte, whole.hit_test(4).byte);
                        assert!(line.runs().eq(whole.runs()));
                        count += 1;
                    }
                    assert_eq!(start + count, full.line_count());
                }
            }
        }
    }
}

#[test]
fn contiguous_styled_text_preserves_rendered_offsets_and_break_styles() {
    use laidout::StyledText;
    let prepared = Doc::concat([
        Doc::text("hi"),
        Doc::nest(
            3,
            Doc::concat([
                Doc::annotate(1, Doc::hard_line()),
                Doc::annotate(2, Doc::text("東京")),
                Doc::annotate(2, Doc::text("!")),
            ]),
        ),
        Doc::hard_line(),
    ])
    .prepare()
    .unwrap();
    let frame = Renderer::new()
        .frame(&prepared, RenderOptions::fast(width(20)))
        .unwrap();
    let mut buffer = StyledText::with_capacity(frame.byte_len(), 6);
    let mut styles = [0; 4];
    let styled = frame.styled(0, &mut styles, |_, s| *s).unwrap();
    for _ in 0..2 {
        buffer.set_frame(&styled);
        assert_eq!(buffer.text(), "hi\n   東京!\n");
        assert_eq!(buffer.text().len(), frame.byte_len());
        assert_eq!(
            buffer.spans(),
            [
                StyleSpan::new(0..2, 0),
                StyleSpan::new(2..6, 1),
                StyleSpan::new(6..13, 2),
                StyleSpan::new(13..14, 0)
            ]
        );
    }
    buffer.clear();
    buffer.push("of", 1);
    buffer.push("", 2);
    buffer.push("fice", 1);
    assert_eq!(buffer.spans(), [StyleSpan::new(0..6, 1)]);
}

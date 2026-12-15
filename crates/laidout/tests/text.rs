use std::num::{NonZeroU32, NonZeroU8};

use laidout::{
    from_text, from_text_with, render, tags, Doc, IngestOptions, LayoutStrategy, RenderOptions,
    TextError, WidthMode,
};

fn options(width: u32) -> RenderOptions {
    RenderOptions::new(NonZeroU32::new(width).unwrap()).with_strategy(LayoutStrategy::Exact)
}

#[test]
fn wide_ingestion_preserves_normalized_text_and_classifies_runs() {
    let doc = from_text("  don't λ_2!\r\n\tnext\tline\r").unwrap();
    let rendered = render(&doc, options(100)).unwrap();
    assert_eq!(rendered.text(), "  don't λ_2!\n        next    line\n");
    let runs = rendered.annotated_runs();
    assert!(runs
        .iter()
        .any(|run| { run.text == "  " && run.annotations.as_slice() == [&tags::INDENT] }));
    assert!(runs
        .iter()
        .any(|run| { run.text == "don't" && run.annotations.as_slice() == [&tags::WORD] }));
    assert!(runs
        .iter()
        .any(|run| { run.text == "!" && run.annotations.as_slice() == [&tags::SYMBOL] }));
}

#[test]
fn tab_expansion_uses_source_column_and_configured_stop() {
    let doc = from_text_with(
        "界\tx",
        IngestOptions {
            width_mode: WidthMode::Narrow,
            tab_width: NonZeroU8::new(4).unwrap(),
        },
    )
    .unwrap();
    assert_eq!(render(&doc, options(80)).unwrap().text(), "界  x");
}

#[test]
fn single_line_text_rejects_every_control_with_a_byte_offset() {
    for (value, offset) in [("a\n", 1), ("界\t", 3), ("x\u{7f}", 1), ("\u{1b}x", 0)] {
        assert!(matches!(
            Doc::<u32>::try_text(value),
            Err(TextError::ControlCharacter { byte_offset, .. }) if byte_offset == offset
        ));
    }
}

#[test]
fn explicit_cjk_width_changes_fit_without_changing_bytes() {
    let narrow = Doc::<u32>::try_text_with("·", WidthMode::Narrow).unwrap();
    let cjk = Doc::<u32>::try_text_with("·", WidthMode::Cjk).unwrap();
    let narrow_doc = Doc::group(Doc::concat([narrow, Doc::line(), Doc::text("x")]));
    let cjk_doc = Doc::group(Doc::concat([cjk, Doc::line(), Doc::text("x")]));
    assert_eq!(render(&narrow_doc, options(3)).unwrap().text(), "· x");
    assert_eq!(render(&cjk_doc, options(3)).unwrap().text(), "·\nx");
}

#[test]
fn fast_packs_the_longest_fitting_prefix_and_preserves_source_indentation() {
    for (input, width, expected) in [
        (
            "one two three four five six",
            10,
            "one two\nthree four\nfive six",
        ),
        ("  one   two three four", 12, "  one   two\n  three four"),
        ("a b c d e", 3, "a b\nc d\ne"),
        ("a b\nc d", 3, "a b\nc d"),
        ("one \t two  three", 9, "one\ntwo\nthree"),
    ] {
        let doc = from_text(input).unwrap();
        let rendered = render(&doc, options(width).with_strategy(LayoutStrategy::Fast)).unwrap();
        assert_eq!(rendered.text(), expected, "{input:?}");
        assert_eq!(rendered.cost().overflow(), 0);
    }
}

#[test]
fn indic_linker_needs_a_preceding_consonant_to_join_the_next_one() {
    use laidout::{text::segments, WrapMode};
    for (source, starts) in [
        ("\u{94d}क", &[0, 3][..]),
        ("\u{94d}\u{308}क", &[0, 5]),
        ("a\u{94d}त", &[0, 4]),
        ("क\u{94d}त", &[0]),
    ] {
        let actual = segments(source, WrapMode::NoWrap).map(|(start, _, _)| start);
        assert!(actual.eq(starts.iter().copied()), "{source:?}");
    }
}

#[test]
fn unicode_boundaries_respect_punctuation_glue_and_graphemes() {
    use laidout::{from_text_wrapped, WrapMode};
    for strategy in [LayoutStrategy::Fast, LayoutStrategy::Exact] {
        for (input, mode, width, expected) in [
            ("東京大阪", WrapMode::Unicode, 4, "東京\n大阪"),
            ("日本、東京", WrapMode::Unicode, 4, "日\n本、\n東京"),
            ("x\u{a0}y z", WrapMode::Unicode, 3, "x\u{a0}y\nz"),
            ("abc\u{200b}def", WrapMode::Unicode, 3, "abc\u{200b}\ndef"),
            ("ab c", WrapMode::NoWrap, 1, "ab c"),
            ("e\u{301}f", WrapMode::Grapheme, 1, "e\u{301}\nf"),
            ("👩🏽‍💻🇯🇵👨‍👩‍👧‍👧", WrapMode::Grapheme, 2, "👩🏽‍💻\n🇯🇵\n👨‍👩‍👧‍👧"),
            ("x👩🏽‍💻y", WrapMode::Grapheme, 1, "x\n👩🏽‍💻\ny"),
        ] {
            let doc = from_text_wrapped(input, IngestOptions::default(), mode).unwrap();
            let rendered = render(&doc, options(width).with_strategy(strategy)).unwrap();
            assert_eq!(rendered.text(), expected, "{strategy:?}, {input:?}");
            assert_eq!(
                render(&doc, options(100).with_strategy(strategy))
                    .unwrap()
                    .text(),
                input
            );
        }
    }
}

#[test]
fn source_tabs_and_annotated_clusters_share_the_same_measurement() {
    let doc = from_text_with(
        "e\u{301}\t👩🏽‍💻\t🇯🇵\r\n界\tx\u{2028}y\u{2029}\u{85}z",
        IngestOptions {
            width_mode: WidthMode::Narrow,
            tab_width: NonZeroU8::new(4).unwrap(),
        },
    )
    .unwrap();
    for strategy in [LayoutStrategy::Fast, LayoutStrategy::Exact] {
        let rendered = render(&doc, options(10).with_strategy(strategy)).unwrap();
        assert_eq!(rendered.text(), "e\u{301}   👩🏽‍💻  🇯🇵\n界  x\ny\n\nz");
        assert_eq!(rendered.cost().overflow(), 0);
        let runs = rendered.annotated_runs();
        for (text, tag) in [
            ("e\u{301}", tags::WORD),
            ("👩🏽‍💻", tags::SYMBOL),
            ("🇯🇵", tags::SYMBOL),
        ] {
            assert!(runs
                .iter()
                .any(|r| r.text == text && r.annotations == [&tag]));
        }
    }
    let mut calls = 0;
    let error =
        laidout::from_text_with_annotations("界\t\r\nx\u{1b}", IngestOptions::default(), |_| {
            calls += 1;
        })
        .unwrap_err();
    assert_eq!(calls, 0);
    assert_eq!(
        error,
        TextError::ControlCharacter {
            character: '\u{1b}',
            byte_offset: 7
        }
    );
}

#[test]
fn a_long_line_does_not_reserve_the_product_of_bytes_and_breaks() {
    let source = "data ".repeat(4000);
    let prepared = from_text(&source).unwrap().prepare().unwrap();
    let mut renderer = laidout::Renderer::new();
    let output = renderer
        .render_prepared(&prepared, options(80).with_strategy(LayoutStrategy::Fast))
        .unwrap();
    assert_eq!(output.text().split_whitespace().count(), 4000);
    assert_eq!(output.text().lines().count(), 250);
    assert_eq!(
        renderer.workspace().capacity().materialize.output_bytes,
        output.text().len()
    );
}

mod paragraph {
    use std::num::NonZeroU32;

    use laidout::{
        from_text_wrapped, render, Caret, ClusterSlot, IngestOptions, LineSlot, Paragraph,
        RenderOptions, TextBuffer, TextError, WrapMode,
    };
    use proptest::prelude::*;

    fn width(n: u32) -> NonZeroU32 {
        NonZeroU32::new(n).unwrap()
    }

    #[test]
    fn original_offsets_survive_wrapping_crlf_spacers_and_multibyte_text() {
        let source = "  hi  👩🏽‍💻\r\n\te\u{301}界\n";
        let mut clusters = [ClusterSlot::default(); 24];
        let mut lines = [LineSlot::default(); 8];
        let paragraph = Paragraph::new(
            source,
            IngestOptions::default(),
            WrapMode::Whitespace,
            &mut clusters,
        )
        .unwrap();
        let layout = paragraph.layout(width(5), &mut lines).unwrap();
        assert_eq!(layout.line_count(), 4);
        assert_eq!(layout.max_columns(), 11);
        assert_eq!(
            layout.lines(0..20).map(|l| l.text()).collect::<Vec<_>>(),
            ["  hi", "👩🏽‍💻", "\te\u{301}界", ""]
        );
        assert_eq!(layout.line(1).unwrap().indent(), 2);
        assert_eq!(
            layout
                .line(2)
                .unwrap()
                .clusters()
                .map(|c| (c.column, c.advance))
                .collect::<Vec<_>>(),
            [(0, 8), (8, 1), (9, 2)]
        );
        assert_eq!(
            layout.caret(5),
            Some(Caret {
                byte: 4,
                line: 0,
                column: 4
            })
        );
        assert_eq!(
            layout.caret(9),
            Some(Caret {
                byte: 6,
                line: 1,
                column: 2
            })
        );
        let cr = source.find('\r').unwrap();
        assert_eq!(
            layout.caret(cr + 1),
            Some(Caret {
                byte: cr,
                line: 1,
                column: 4
            })
        );
        assert_eq!(
            layout.line(1).unwrap().hit_test(3),
            layout.caret(cr).unwrap()
        );
        assert_eq!(layout.line(1).unwrap().hit_test(0).byte, 6);
        assert_eq!(layout.line(1).unwrap().hit_test(100).byte, cr);
        assert_eq!(
            layout.caret(source.len()),
            Some(Caret {
                byte: source.len(),
                line: 3,
                column: 0
            })
        );
        assert_eq!(layout.caret(source.len() + 1), None);
        assert!(layout.line(4).is_none());
        assert_eq!(layout.lines(2..usize::MAX).len(), 2);
    }

    #[test]
    fn custom_advances_are_cached_and_carets_never_split_clusters() {
        let source = "A🇯🇵e\u{301}Z";
        let mut clusters = [ClusterSlot::default(); 4];
        let mut lines = [LineSlot::default(); 5];
        let mut calls = 0;
        let p = Paragraph::with_measure(
            source,
            IngestOptions::default(),
            WrapMode::Grapheme,
            &mut clusters,
            |offset, text| {
                calls += 1;
                assert!(source[offset..].starts_with(text));
                match text {
                    "A" => 10,
                    "🇯🇵" => 18,
                    "e\u{301}" => 7,
                    "Z" => 0,
                    _ => panic!(),
                }
            },
        )
        .unwrap();
        assert_eq!(p.cluster_count(), 4);
        let wide = p.layout(width(35), &mut lines).unwrap();
        assert_eq!(wide.max_columns(), 35);
        let line = wide.line(0).unwrap();
        assert_eq!(line.hit_test(18).byte, 1);
        assert_eq!(line.hit_test(19).byte, 9);
        assert_eq!(line.hit_test(35).byte, source.len());
        let narrow = p.layout(width(28), &mut lines).unwrap();
        assert_eq!(narrow.line(0).unwrap().text(), "A🇯🇵");
        assert_eq!(narrow.line(1).unwrap().text(), "e\u{301}Z");
        assert_eq!(
            narrow.caret(9),
            Some(Caret {
                byte: 9,
                line: 1,
                column: 0
            })
        );
        assert_eq!(narrow.caret(10), narrow.caret(9));
        assert_eq!(calls, 4);
    }

    #[test]
    fn buffer_exhaustion_and_invalid_text_are_precise_and_recoverable() {
        let mut clusters = [ClusterSlot::default(); 4];
        let mut lines = [LineSlot::default(); 2];
        let opts = IngestOptions::default();
        assert_eq!(
            Paragraph::new("abcde", opts, WrapMode::Unicode, &mut clusters).unwrap_err(),
            TextError::BufferTooSmall {
                buffer: TextBuffer::Clusters,
                capacity: 4,
                required: 5
            }
        );
        assert_eq!(
            Paragraph::new("界\u{1b}", opts, WrapMode::Unicode, &mut clusters).unwrap_err(),
            TextError::ControlCharacter {
                character: '\u{1b}',
                byte_offset: 3
            }
        );
        assert_eq!(
            Paragraph::with_measure("界x", opts, WrapMode::Unicode, &mut clusters, |_, _| {
                u32::MAX
            })
            .unwrap_err(),
            TextError::DisplayWidthOverflow { byte_offset: 3 }
        );
        let p = Paragraph::new("ab界", opts, WrapMode::Grapheme, &mut clusters).unwrap();
        assert_eq!(
            p.layout(width(1), &mut lines).unwrap_err(),
            TextError::BufferTooSmall {
                buffer: TextBuffer::Lines,
                capacity: 2,
                required: 3
            }
        );
        assert_eq!(p.layout(width(2), &mut lines).unwrap().line_count(), 2);
        let empty = Paragraph::new("", opts, WrapMode::Unicode, &mut []).unwrap();
        assert_eq!(empty.layout(width(1), &mut lines).unwrap().line_count(), 1);
        assert!(empty.layout(width(1), &mut []).is_err());
    }

    proptest! {
        #[test]
        fn borrowed_layout_matches_fast_document_on_mixed_sources(
            items in prop::collection::vec(prop::sample::select(vec![
                "a","x","b","界","👩🏽‍💻","e\u{301}"," ","  ","\t","\n","\r\n",
            ]),0..45),
            n in 1u32..40,
        ) {
            let source = items.concat();
            for mode in [WrapMode::Whitespace, WrapMode::Grapheme, WrapMode::NoWrap] {
                let mut clusters = vec![ClusterSlot::default();source.len()];
                let paragraph = Paragraph::new(&source, IngestOptions::default(), mode,&mut clusters).unwrap();
                let mut lines = vec![LineSlot::default();paragraph.line_capacity()];
                let layout = paragraph.layout(width(n), &mut lines).unwrap();
                let mut actual = String::new();
                for line in layout.lines(0..layout.line_count()) {
                    if line.index() > 0 {actual.push('\n');}
                    actual.extend(std::iter::repeat_n(' ', line.indent() as usize));
                    let mut columns = line.indent();
                    for c in line.clusters() {
                        prop_assert_eq!(c.column,columns);
                        prop_assert!(source[c.byte..].starts_with(c.text));
                        if c.text == "\t" {
                            actual.extend(std::iter::repeat_n(' ', c.advance as usize));
                        } else {
                            actual.push_str(c.text);
                        }
                        columns += c.advance;
                    }
                    prop_assert_eq!(line.columns(),columns);
                }
                let doc = from_text_wrapped(&source, IngestOptions::default(),mode).unwrap();
                let rendered = render(&doc, RenderOptions::fast(width(n))).unwrap();
                prop_assert_eq!(actual,rendered.text(), "mode {:?} width {} source {:?}", mode, n, source);
            }
        }
    }
}

#[test]
fn emergency_breaks_keep_words_until_they_cannot_fit() {
    use laidout::{ClusterMetrics, ClusterSlot, Paragraph, WrapMode};
    let mut slots = [ClusterSlot::default(); 100];
    let text = "ab cd identifier end\n  ab cdefghi";
    let paragraph = Paragraph::new(
        text,
        IngestOptions::default(),
        WrapMode::Unicode,
        &mut slots,
    )
    .unwrap()
    .with_emergency_breaks(true);
    let rows: Vec<_> = paragraph
        .lines_from(5u32.try_into().unwrap(), 0)
        .unwrap()
        .map(|l| (l.text(), l.indent()))
        .collect();
    assert_eq!(
        rows,
        [
            ("ab cd", 0),
            ("ident", 0),
            ("ifier", 0),
            ("end", 0),
            ("  ab", 0),
            ("cde", 2),
            ("fgh", 2),
            ("i", 2)
        ]
    );
    let text = "a\tb\noffice";
    let paragraph = Paragraph::with_tab_stops(
        text,
        1024u32.try_into().unwrap(),
        WrapMode::Unicode,
        &mut slots,
        |byte, _| ClusterMetrics {
            advance: 256,
            can_break_after: !matches!(byte, 5 | 6),
        },
    )
    .unwrap()
    .with_emergency_breaks(true);
    let wide = paragraph
        .lines_from(4096u32.try_into().unwrap(), 0)
        .unwrap()
        .next()
        .unwrap();
    assert_eq!(wide.columns(), 1280);
    let narrow: Vec<_> = paragraph
        .lines_from(512u32.try_into().unwrap(), 4)
        .unwrap()
        .map(|l| l.text())
        .collect();
    assert_eq!(narrow, ["o", "ffi", "ce"]);
}

#[test]
fn emergency_wrapping_never_loses_text_or_overflows_a_breakable_word() {
    use laidout::{ClusterSlot, Paragraph, WrapMode};
    let mut slots = [ClusterSlot::default(); 80];
    for first in 1..10 {
        for second in 1..12 {
            let input = format!("{} {} abc", "a".repeat(first), "b".repeat(second));
            let paragraph = Paragraph::new(
                &input,
                IngestOptions::default(),
                WrapMode::Whitespace,
                &mut slots,
            )
            .unwrap()
            .with_emergency_breaks(true);
            for width in 1u32..12 {
                let mut actual = String::new();
                for row in paragraph.lines_from(width.try_into().unwrap(), 0).unwrap() {
                    assert!(!row.text().is_empty());
                    assert!(row.columns() <= width, "{input:?} {width} {:?}", row.text());
                    actual.push_str(row.text());
                }
                assert_eq!(actual.replace(' ', ""), input.replace(' ', ""));
            }
        }
    }
}

#[test]
fn unicode_wrap_respects_numeric_context_and_wide_punctuation() {
    let opportunities = |text: &str| {
        laidout::text::segments(text, laidout::WrapMode::Unicode)
            .filter_map(|(offset, g, allowed)| allowed.then_some(offset + g.len()))
            .collect::<Vec<_>>()
    };
    assert_eq!(opportunities("a.2"), [2]);
    assert!(opportunities("1.2").is_empty());
    assert_eq!(opportunities("A（"), [1]);
    assert!(opportunities("( （").is_empty());
    assert!(opportunities("\t \u{200d}").is_empty());
    assert_eq!(opportunities(" \u{308}（"), [3]);
    assert_eq!(opportunities(")$"), [1]);
    assert!(opportunities("3)$").is_empty());
}

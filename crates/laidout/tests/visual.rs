use std::num::NonZeroU32;

use laidout::{
    Affinity, ClusterMetrics, ClusterSlot, Direction, IngestOptions, LineSlot, Paragraph,
    StyleSpan, TextBuffer, TextError, VisualSlot, WrapMode,
};

fn width(n: u32) -> NonZeroU32 {
    NonZeroU32::new(n).unwrap()
}

#[test]
fn long_identifier_wraps_without_splitting_graphemes_or_creating_break_strings() {
    let text = "filter_\u{e9}e\u{301}界👩🏽‍💻".repeat(4096);
    let mut storage = vec![ClusterSlot::default(); text.len()];
    let p = Paragraph::new(
        &text,
        IngestOptions::default(),
        WrapMode::Grapheme,
        &mut storage,
    )
    .unwrap();
    let mut byte = 0;
    let mut count = 0;
    for line in p.lines_from(width(29), 0).unwrap() {
        assert_eq!(byte, line.byte_range().start);
        assert!(line.columns() <= 29);
        assert!(line.columns() >= 28 || line.byte_range().end == text.len());
        assert!(!line.text().starts_with(['\u{301}', '\u{200d}', '🏽', '💻']));
        byte = line.byte_range().end;
        count += 1;
    }
    assert_eq!(byte, text.len());
    assert!(count > 1000);
}

#[test]
fn paint_changes_inside_a_ligature_do_not_change_shaping_or_break_it() {
    let mut clusters = [ClusterSlot::default(); 6];
    let mut lines = [LineSlot::default(); 7];
    let mut positions = [VisualSlot::default(); 6];
    let mut calls = 0;
    // One shaped "ffi" glyph with internal carets at offsets 3 and 7.
    let p = Paragraph::with_shaping(
        "office",
        IngestOptions::default(),
        WrapMode::Grapheme,
        &mut clusters,
        |i, _| {
            calls += 1;
            ClusterMetrics {
                advance: [5, 3, 4, 3, 5, 5][i],
                can_break_after: i != 1 && i != 2,
            }
        },
    )
    .unwrap();
    let spans = [StyleSpan::new(2..3, 9u8)];
    let p = p.styled(0, &spans).unwrap();
    let narrow = p.layout(width(8), &mut lines).unwrap();
    assert_eq!(
        narrow
            .lines(0..usize::MAX)
            .map(|l| l.text())
            .collect::<Vec<_>>(),
        ["o", "ffi", "c", "e"]
    );
    let line = narrow.line(1).unwrap();
    assert_eq!(line.runs().count(), 3);
    let glyph = line.visual_with_levels(&mut positions, |_| 0).unwrap();
    assert_eq!(glyph.runs().next().unwrap().text, "ffi");
    assert_eq!(glyph.selection(2..3).next(), Some(3..7));
    let full = p.layout(width(25), &mut lines).unwrap();
    let line = full.line(0).unwrap();
    assert_eq!(line.columns(), 25);
    let glyph = line.visual_with_levels(&mut positions, |_| 0).unwrap();
    assert_eq!(glyph.runs().count(), 1);
    assert_eq!(glyph.runs().next().unwrap().text, "office");
    assert_eq!(glyph.selection(2..3).next(), Some(8..12));
    assert_eq!(calls, 6);
}

#[test]
fn logical_selection_maps_to_disjoint_visual_intervals_and_dual_carets() {
    let mut clusters = [ClusterSlot::default(); 16];
    let mut visual = [VisualSlot::default(); 16];
    let text = "ab אבג cd";
    let p = Paragraph::new(
        text,
        IngestOptions::default(),
        WrapMode::Unicode,
        &mut clusters,
    )
    .unwrap();
    let line = p.lines_from(width(40), 0).unwrap().next().unwrap();
    assert!(matches!(
        line.visual_with_levels(&mut visual[..8], |_| unreachable!()),
        Err(TextError::BufferTooSmall {
            buffer: TextBuffer::Visual,
            required: 9,
            capacity: 8
        })
    ));
    let view = line
        .visual_with_levels(&mut visual, |byte| u8::from((3..9).contains(&byte)))
        .unwrap();
    assert_eq!(
        view.runs()
            .map(|r| (r.text, r.column, r.advance, r.direction))
            .collect::<Vec<_>>(),
        [
            ("ab ", 0, 3, Direction::LeftToRight),
            ("אבג", 3, 3, Direction::RightToLeft),
            (" cd", 6, 3, Direction::LeftToRight)
        ]
    );
    assert_eq!(
        view.clusters()
            .iter()
            .map(|s| &text[s.byte_range()])
            .collect::<String>(),
        "ab גבא cd"
    );
    assert_eq!(view.selection(1..5).collect::<Vec<_>>(), [1..3, 5..6]);
    assert_eq!(view.selection(1..4).collect::<Vec<_>>(), [1..3, 5..6]);
    assert!(view.selection(3..3).next().is_none());
    let mut full_line = view.selection(0..usize::MAX);
    assert_eq!(full_line.next(), Some(0..9));
    assert_eq!(full_line.next(), None);
    assert_eq!(view.caret(3, Affinity::Upstream).unwrap().column, 3);
    assert_eq!(view.caret(3, Affinity::Downstream).unwrap().column, 6);
    assert_eq!(view.caret(4, Affinity::Upstream).unwrap().column, 6);
    assert_eq!(view.caret(9, Affinity::Downstream).unwrap().column, 6);
    assert_eq!(view.caret(9, Affinity::Upstream).unwrap().column, 3);
    assert!(view.caret(21, Affinity::Upstream).is_none());
    assert_eq!(view.hit_test(4).byte, 7);
    assert_eq!(view.hit_test(5).byte, 5);
    assert_eq!(view.hit_test(u32::MAX).byte, text.len());
}

#[test]
fn rtl_hits_reverse_inside_wide_clusters_and_keep_empty_lines_selectable() {
    let mut storage = [ClusterSlot::default(); 8];
    let mut slots = [VisualSlot::default(); 8];
    let text = "אב\n";
    let paragraph = Paragraph::with_measure(
        text,
        IngestOptions::default(),
        WrapMode::Unicode,
        &mut storage,
        |_, _| 4,
    )
    .unwrap();
    let mut lines = paragraph.lines_from(width(12), 0).unwrap();
    let line = lines.next().unwrap();
    let view = line.visual_with_levels(&mut slots, |_| 1).unwrap();
    assert_eq!(view.hit_test(0).byte, 4);
    assert_eq!(view.hit_test(1).byte, 4);
    assert_eq!(view.hit_test(2).byte, 2);
    assert_eq!(view.hit_test(8).byte, 0);
    assert_eq!(view.hit_test(100).byte, 0);
    let line = lines.next().unwrap();
    let empty = line
        .visual_with_levels(&mut [], |_| unreachable!())
        .unwrap();
    assert_eq!(empty.hit_test(23).byte, 5);
    assert_eq!(empty.caret(5, Affinity::Downstream).unwrap().line, 1);
}

#[cfg(feature = "bidi")]
#[test]
fn prepared_bidi_matches_reference_reordering_including_line_specific_whitespace() {
    use laidout::Bidi;
    for text in [
        "ab אבג cd",
        "טקסט 123 (ab) עוד",
        "abc العربية 123 45 !!!",
        "ab \u{2067}אב 12\u{2069} c",
        "a אב\t  12   b \r\n  42 טקסט  \n",
        "با سلام 23\t東京  abc",
        "123 العربية \u{202b}42 abc\u{202c} yyyy",
    ] {
        let mut storage = [ClusterSlot::default(); 120];
        let mut visual = [VisualSlot::default(); 120];
        let p = Paragraph::new(
            text,
            IngestOptions::default(),
            WrapMode::Grapheme,
            &mut storage,
        )
        .unwrap();
        for (base, level) in [
            (None, None),
            (
                Some(Direction::RightToLeft),
                Some(unicode_bidi::Level::rtl()),
            ),
        ] {
            let cached = Bidi::new(text, base);
            let reference = unicode_bidi::BidiInfo::new(text, level);
            for n in [2, 5, 9, 10, 16, 80] {
                for line in p.lines_from(width(n), 0).unwrap() {
                    if line.text().is_empty() {
                        continue;
                    }
                    let range = line.byte_range();
                    let paragraph = reference
                        .paragraphs
                        .iter()
                        .find(|p| p.range.contains(&range.start))
                        .unwrap();
                    let levels = reference.reordered_levels(paragraph, range);
                    let expected = unicode_bidi::BidiInfo::reorder_visual(
                        &line.clusters().map(|c| levels[c.byte]).collect::<Vec<_>>(),
                    );
                    let logical = line.clusters().map(|c| c.byte).collect::<Vec<_>>();
                    let view = line.visual(&cached, &mut visual).unwrap();
                    assert!(
                        view.clusters()
                            .iter()
                            .map(|c| c.byte_range().start)
                            .eq(expected.iter().map(|&i| logical[i])),
                        "text {text:?} for width {n} with base {base:?}"
                    );
                    assert_eq!(
                        view.runs().map(|r| r.advance).sum::<u32>() + line.indent(),
                        line.columns()
                    );
                }
            }
            let wrong = Bidi::new("other", None);
            let first = p.lines_from(width(80), 0).unwrap().next().unwrap();
            assert_eq!(
                first.visual(&wrong, &mut visual).unwrap_err(),
                TextError::BidiSourceMismatch
            );
        }
    }
}

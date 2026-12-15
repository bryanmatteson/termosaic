use std::num::NonZeroU32;

use laidout::{render, Doc, LayoutStrategy, RenderOptions};
use proptest::prelude::*;

fn fast_options(width: u32) -> RenderOptions {
    RenderOptions::new(NonZeroU32::new(width).unwrap()).with_strategy(LayoutStrategy::Fast)
}

#[test]
fn zero_width_text_is_charged_only_by_display_columns() {
    let doc = Doc::<u32>::group(Doc::concat([
        Doc::text("\u{200b}\u{200b}\u{200b}\u{200b}"),
        Doc::line(),
        Doc::text("x"),
    ]));
    let rendered = render(&doc, fast_options(2)).expect("fast render");
    assert_eq!(rendered.text(), "\u{200b}\u{200b}\u{200b}\u{200b} x");
    assert_eq!(rendered.stats().fit_checks, 1);
}

#[test]
fn hard_line_in_a_group_never_disappears() {
    let doc = Doc::<u32>::group(Doc::concat([
        Doc::text("a"),
        Doc::hard_line(),
        Doc::text("b"),
    ]));
    let rendered = render(&doc, fast_options(80)).expect("fast render");
    assert_eq!(rendered.text(), "a\nb");
}

proptest! {
    #[test]
    fn prepared_group_summary_matches_a_direct_continuation_scan(
        words in prop::collection::vec("[a-z]{0,8}", 1..8),
        trailer in "[a-z]{0,8}",
        width in 1u32..80,
    ) {
        let body = Doc::concat(words.iter().enumerate().flat_map(|(index, word)| {
            let mut nodes: Vec<Doc<u32>> = Vec::new();
            if index != 0 { nodes.push(Doc::line()); }
            nodes.push(Doc::text(word));
            nodes
        }));
        let doc = Doc::concat([Doc::group(body), Doc::text(&trailer)]);
        let rendered = render(&doc, fast_options(width)).unwrap();

        let flat_body = words.join(" ");
        let flat = format!("{flat_body}{trailer}");
        let expected = if unicode_width::UnicodeWidthStr::width(flat.as_str()) <= width as usize {
            flat
        } else {
            format!("{}{trailer}", words.join("\n"))
        };
        prop_assert_eq!(rendered.text(), expected);
        prop_assert_eq!(rendered.stats().fit_checks, 1);
    }
}

#[test]
fn fill_probes_only_the_next_child_at_each_boundary() {
    let doc = Doc::<u32>::fill([
        Doc::text("aa"),
        Doc::text("b"),
        Doc::text("cccc"),
        Doc::text("d"),
    ]);
    let rendered = render(&doc, fast_options(6)).unwrap();
    assert_eq!(rendered.text(), "aa b\ncccc d");
    assert_eq!(rendered.stats().fit_checks, 3);
}

fn zero_width_decisions(count: usize) -> Doc<u32> {
    Doc::concat((0..count).map(|_| {
        Doc::group(Doc::concat([
            Doc::text("\u{200b}"),
            Doc::line(),
            Doc::text("x"),
        ]))
    }))
}

#[test]
fn nested_zero_width_work_has_exactly_one_fit_check_per_decision() {
    for count in [2_000usize, 4_000] {
        let rendered = render(&zero_width_decisions(count), fast_options(u32::MAX)).unwrap();
        assert_eq!(rendered.stats().fit_checks, count as u64);
        assert_eq!(rendered.text().matches('x').count(), count);
        assert!(!rendered.text().contains('\n'));
    }
}

#[test]
fn fill_leaves_room_for_the_suffix_after_its_final_child() {
    let doc = Doc::<u32>::concat([
        Doc::text("["),
        Doc::fill([Doc::text("ab"), Doc::text("cd")]),
        Doc::text("]"),
    ]);
    let narrow = render(&doc, fast_options(6)).unwrap();
    assert_eq!(narrow.text(), "[ab\ncd]");
    assert_eq!(narrow.cost().overflow(), 0);
    assert_eq!(render(&doc, fast_options(7)).unwrap().text(), "[ab cd]");
}

proptest! {
    #[test]
    fn raw_text_fast_matches_independent_greedy_packing(
        words in prop::collection::vec("[a-z]{1,10}", 1..40),
        width in 1u32..80,
    ) {
        let mut lines = Vec::new();
        let mut line = String::new();
        for word in &words {
            if !line.is_empty() && line.len() + 1 + word.len() > width as usize {
                lines.push(std::mem::take(&mut line));
            }
            if !line.is_empty() { line.push(' '); }
            line.push_str(word);
        }
        lines.push(line);
        let doc = laidout::from_text(&words.join(" ")).unwrap();
        let output = render(&doc,fast_options(width)).unwrap();
        prop_assert_eq!(output.text(), lines.join("\n"));
        prop_assert_eq!(output.stats().fit_checks, (words.len()-1) as u64);
    }
}

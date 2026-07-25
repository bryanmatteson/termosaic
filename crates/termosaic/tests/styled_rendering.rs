use std::num::NonZeroU16;

use termosaic::{
    AnsiColor, Color, Doc, HumanLayoutOptions, StyledLine, StyledRenderWorkspace, TextLayout,
    Theme, TokenStyle, tokens,
};

fn width(columns: u16) -> NonZeroU16 {
    NonZeroU16::new(columns).expect("test width is non-zero")
}

fn line_texts(lines: &[StyledLine]) -> Vec<String> {
    lines.iter().map(StyledLine::text).collect()
}

#[test]
fn styled_run_carries_resolved_stack_style() {
    let theme = Theme::builder("test")
        .rule(
            tokens::STATUS,
            TokenStyle::foreground(Color::Ansi(AnsiColor::Red)),
        )
        .expect("status rule is new")
        .rule(
            tokens::STATUS_SUCCESS,
            TokenStyle::foreground(Color::Ansi(AnsiColor::Green)),
        )
        .expect("status.success rule is new")
        .build()
        .expect("theme builds");

    let doc = Doc::token_text(tokens::STATUS_SUCCESS, "ok");
    let lines = doc
        .render_styled(width(20), &theme, HumanLayoutOptions::fast())
        .expect("styled rendering succeeds");

    assert_eq!(lines.len(), 1, "single-line document renders one line");
    let runs = lines[0].runs();
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0].text(), "ok");
    assert_eq!(runs[0].token(), &tokens::STATUS_SUCCESS);
    assert_eq!(
        runs[0].style().foreground,
        Some(Color::Ansi(AnsiColor::Green)),
        "the more specific status.success rule overrides the status ancestor"
    );
}

#[test]
fn inner_token_overrides_outer_token() {
    let theme = Theme::builder("test")
        .rule(
            tokens::TEXT_EMPHASIS,
            TokenStyle::foreground(Color::Ansi(AnsiColor::Red)),
        )
        .expect("emphasis rule is new")
        .rule(
            tokens::TEXT_LINK,
            TokenStyle::foreground(Color::Ansi(AnsiColor::Blue)),
        )
        .expect("link rule is new")
        .build()
        .expect("theme builds");

    let doc = Doc::token(
        tokens::TEXT_EMPHASIS,
        Doc::token_text(tokens::TEXT_LINK, "docs"),
    );
    let lines = doc
        .render_styled(width(20), &theme, HumanLayoutOptions::fast())
        .expect("styled rendering succeeds");

    let runs = lines[0].runs();
    assert_eq!(runs.len(), 1);
    assert_eq!(
        runs[0].token(),
        &tokens::TEXT_LINK,
        "the innermost token is reported"
    );
    assert_eq!(
        runs[0].style().foreground,
        Some(Color::Ansi(AnsiColor::Blue)),
        "the innermost token's rule wins over the outer token"
    );
}

#[test]
fn unannotated_text_resolves_to_text_token() {
    let theme = Theme::builder("test")
        .rule(tokens::TEXT, TokenStyle::dimmed())
        .expect("text rule is new")
        .build()
        .expect("theme builds");

    let doc = Doc::text("plain");
    let lines = doc
        .render_styled(width(20), &theme, HumanLayoutOptions::fast())
        .expect("styled rendering succeeds");

    let runs = lines[0].runs();
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0].token(), &tokens::TEXT);
    assert!(runs[0].style().dim, "the text rule applies to plain text");
}

#[test]
fn hard_lines_produce_empty_lines() {
    let theme = Theme::builder("test").build().expect("theme builds");
    let doc = Doc::concat([
        Doc::text("first"),
        Doc::hard_line(),
        Doc::hard_line(),
        Doc::text("last"),
    ]);
    let lines = doc
        .render_styled(width(20), &theme, HumanLayoutOptions::fast())
        .expect("styled rendering succeeds");

    assert_eq!(line_texts(&lines), ["first", "", "last"]);
    assert!(lines[1].runs().is_empty(), "blank lines carry no runs");
}

#[test]
fn empty_document_renders_one_empty_line() {
    let theme = Theme::builder("test").build().expect("theme builds");
    let lines = Doc::empty()
        .render_styled(width(20), &theme, HumanLayoutOptions::fast())
        .expect("styled rendering succeeds");

    assert_eq!(lines.len(), 1);
    assert!(lines[0].runs().is_empty());
}

#[test]
fn prose_wraps_at_width() {
    let theme = Theme::builder("test").build().expect("theme builds");
    let doc = Doc::from_text("alpha beta gamma", TextLayout::Prose);
    let lines = doc
        .render_styled(width(10), &theme, HumanLayoutOptions::exact())
        .expect("styled rendering succeeds");

    assert_eq!(line_texts(&lines), ["alpha beta", "gamma"]);
}

#[test]
fn adjacent_fragments_with_identical_styling_merge() {
    let theme = Theme::builder("test").build().expect("theme builds");
    let doc = Doc::concat([Doc::text("left"), Doc::text("right")]);
    let lines = doc
        .render_styled(width(20), &theme, HumanLayoutOptions::fast())
        .expect("styled rendering succeeds");

    let runs = lines[0].runs();
    assert_eq!(runs.len(), 1, "identically styled neighbors merge");
    assert_eq!(runs[0].text(), "leftright");
}

#[test]
fn distinct_tokens_stay_separate_runs() {
    let theme = Theme::builder("test")
        .rule(
            tokens::STATUS_SUCCESS,
            TokenStyle::foreground(Color::Ansi(AnsiColor::Green)),
        )
        .expect("status.success rule is new")
        .build()
        .expect("theme builds");

    let doc = Doc::concat([
        Doc::token_text(tokens::STATUS_SUCCESS, "ok"),
        Doc::text(" done"),
    ]);
    let lines = doc
        .render_styled(width(20), &theme, HumanLayoutOptions::fast())
        .expect("styled rendering succeeds");

    let runs = lines[0].runs();
    assert_eq!(runs.len(), 2);
    assert_eq!(runs[0].text(), "ok");
    assert_eq!(runs[0].token(), &tokens::STATUS_SUCCESS);
    assert_eq!(runs[1].text(), " done");
    assert_eq!(runs[1].token(), &tokens::TEXT);
}

#[test]
fn prepared_and_unprepared_rendering_agree() {
    let theme = Theme::builder("test").build().expect("theme builds");
    let doc = Doc::from_text("alpha beta gamma delta", TextLayout::Prose);
    let prepared = doc.prepare().expect("document prepares");

    let from_doc = doc
        .render_styled(width(12), &theme, HumanLayoutOptions::exact())
        .expect("doc rendering succeeds");
    let from_prepared = prepared
        .render_styled(width(12), &theme, HumanLayoutOptions::exact())
        .expect("prepared rendering succeeds");

    assert_eq!(from_doc, from_prepared);
}

#[test]
fn reusable_workspace_matches_owned_output_across_widths_and_strategies() {
    let theme = Theme::builder("test")
        .rule(
            tokens::STATUS_SUCCESS,
            TokenStyle::foreground(Color::Ansi(AnsiColor::Green)),
        )
        .expect("status.success rule is new")
        .build()
        .expect("theme builds");
    let doc = Doc::group(Doc::concat([
        Doc::token_text(tokens::STATUS_SUCCESS, "alpha"),
        Doc::line(),
        Doc::text("beta gamma"),
    ]));
    let prepared = doc.prepare().expect("document prepares");
    let mut workspace = StyledRenderWorkspace::new();

    for (columns, options) in [
        (8, HumanLayoutOptions::fast()),
        (20, HumanLayoutOptions::exact()),
        (12, HumanLayoutOptions::fast()),
    ] {
        let width = width(columns);
        let expected = prepared
            .render_styled(width, &theme, options)
            .expect("owned styled rendering");
        let actual = prepared
            .render_styled_into(width, &theme, options, &mut workspace)
            .expect("reusable styled rendering");
        assert_eq!(actual, expected);
    }

    workspace.release_capacity();
    let after_release = prepared
        .render_styled_into(
            width(12),
            &theme,
            HumanLayoutOptions::fast(),
            &mut workspace,
        )
        .expect("workspace regrows after release");
    assert!(!after_release.is_empty());
}

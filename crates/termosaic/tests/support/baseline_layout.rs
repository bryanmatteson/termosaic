//! Frozen Termosaic 0.1 layout oracle. Do not update to match production.
//! Authorized byte changes require an accepted compatibility-contract update.

use std::num::{NonZeroU8, NonZeroU16};

use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

use crate::{HumanText, TokenId, tokens};

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Doc {
    Text(HumanText),
    Line,
    SoftLine,
    HardLine,
    Concat(Vec<Doc>),
    Group(Box<Doc>),
    Fill(Vec<Doc>),
    Nest(u16, Box<Doc>),
    Token(TokenId, Box<Doc>),
}

impl Doc {
    pub fn text(value: impl AsRef<str>) -> Doc {
        Doc::Text(HumanText::sanitize(value))
    }

    pub fn from_text(value: impl AsRef<str>, layout: TextLayout) -> Doc {
        let normalized = normalize_line_endings(value.as_ref());
        match layout {
            TextLayout::Prose => prose_doc(&normalized),
            TextLayout::Preformatted { tab_width } => preformatted_doc(&normalized, tab_width),
        }
    }

    pub fn token(token: TokenId, doc: Doc) -> Doc {
        Doc::Token(token, Box::new(doc))
    }

    pub fn group(doc: Doc) -> Doc {
        Doc::Group(Box::new(doc))
    }

    pub fn nest(indent: u16, doc: Doc) -> Doc {
        Doc::Nest(indent, Box::new(doc))
    }

    pub fn concat(docs: impl IntoIterator<Item = Doc>) -> Doc {
        Doc::Concat(docs.into_iter().collect())
    }

    pub fn join(separator: Doc, docs: impl IntoIterator<Item = Doc>) -> Doc {
        let mut joined = Vec::new();
        for (index, doc) in docs.into_iter().enumerate() {
            if index > 0 {
                joined.push(separator.clone());
            }
            joined.push(doc);
        }
        Doc::Concat(joined)
    }

    pub fn fill(docs: impl IntoIterator<Item = Doc>) -> Doc {
        Doc::Fill(docs.into_iter().collect())
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TextLayout {
    Prose,
    Preformatted { tab_width: NonZeroU8 },
}

fn normalize_line_endings(value: &str) -> String {
    let mut normalized = String::with_capacity(value.len());
    let mut characters = value.chars().peekable();
    while let Some(character) = characters.next() {
        if character == '\r' {
            if characters.peek() == Some(&'\n') {
                characters.next();
            }
            normalized.push('\n');
        } else {
            normalized.push(character);
        }
    }
    normalized
}

fn prose_doc(normalized: &str) -> Doc {
    let mut paragraphs = Vec::new();
    let mut words = Vec::new();
    for line in normalized.split('\n') {
        if line.trim().is_empty() {
            if !words.is_empty() {
                paragraphs.push(Doc::Fill(std::mem::take(&mut words)));
            }
        } else {
            words.extend(line.split_whitespace().map(Doc::text));
        }
    }
    if !words.is_empty() {
        paragraphs.push(Doc::Fill(words));
    }
    Doc::join(Doc::concat([Doc::HardLine, Doc::HardLine]), paragraphs)
}

fn preformatted_doc(normalized: &str, tab_width: NonZeroU8) -> Doc {
    if normalized.is_empty() {
        return Doc::Concat(Vec::new());
    }
    let mut docs = Vec::new();
    for (index, line) in normalized.split('\n').enumerate() {
        if index > 0 {
            docs.push(Doc::HardLine);
        }
        docs.push(Doc::text(expand_tabs(line, tab_width)));
    }
    Doc::Concat(docs)
}

fn expand_tabs(line: &str, tab_width: NonZeroU8) -> String {
    let tab_width = usize::from(tab_width.get());
    let mut expanded = String::with_capacity(line.len());
    for character in line.chars() {
        if character == '\t' {
            let column = display_width(&expanded);
            let spaces = tab_width - (column % tab_width);
            expanded.push_str(&" ".repeat(spaces));
        } else {
            expanded.push(character);
        }
    }
    expanded
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Mode {
    Flat,
    Broken,
}

#[derive(Clone, Copy)]
struct Frame<'a> {
    doc: &'a Doc,
    indent: u16,
    mode: Mode,
    token: Option<&'a TokenId>,
    candidate: bool,
}

#[derive(Clone, Copy)]
enum Work<'a> {
    Node(Frame<'a>),
    FillBoundary {
        next: &'a Doc,
        indent: u16,
        token: Option<&'a TokenId>,
    },
}

/// The one interpreter for document nodes.
///
/// Both rendering and fitting consume this projection. In particular, `Line`
/// and `SoftLine` are classified here from the frame mode, so fitting cannot
/// silently acquire a second interpretation of the document algebra.
#[derive(Clone, Copy)]
enum Projection<'a> {
    Text(&'a HumanText),
    Space,
    Empty,
    Break,
    HardBreak,
    Concat(&'a [Doc]),
    Group(&'a Doc),
    Fill(&'a [Doc]),
    Nest(u16, &'a Doc),
    Token(&'a TokenId, &'a Doc),
}

fn project(frame: Frame<'_>) -> Projection<'_> {
    match frame.doc {
        Doc::Text(text) => Projection::Text(text),
        Doc::Line if frame.mode == Mode::Flat => Projection::Space,
        Doc::Line => Projection::Break,
        Doc::SoftLine if frame.mode == Mode::Flat => Projection::Empty,
        Doc::SoftLine => Projection::Break,
        Doc::HardLine => Projection::HardBreak,
        Doc::Concat(children) => Projection::Concat(children),
        Doc::Group(child) => Projection::Group(child),
        Doc::Fill(children) => Projection::Fill(children),
        Doc::Nest(indent, child) => Projection::Nest(*indent, child),
        Doc::Token(token, child) => Projection::Token(token, child),
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum LayoutEvent<'a> {
    Text {
        text: &'a str,
        token: Option<&'a TokenId>,
    },
    Newline {
        indent: u16,
    },
}

pub(crate) fn layout(doc: &Doc, width: NonZeroU16) -> Vec<LayoutEvent<'_>> {
    let width = width.get();
    let mut events = Vec::new();
    let root = Frame {
        doc,
        indent: 0,
        mode: Mode::Broken,
        token: None,
        candidate: false,
    };
    let mut stack = Vec::new();
    prime_stack_capacity(root, &mut stack);
    stack.push(Work::Node(root));
    let mut column = 0u16;

    while let Some(work) = stack.pop() {
        let frame = match work {
            Work::Node(frame) => frame,
            Work::FillBoundary {
                next,
                indent,
                token,
            } => {
                if fits(
                    next,
                    &mut stack,
                    0,
                    column.saturating_add(1),
                    width,
                    indent,
                    token,
                ) {
                    column = column.saturating_add(1);
                    events.push(LayoutEvent::Text { text: " ", token });
                } else {
                    push_newline(&mut events, &mut column, indent, width);
                }
                continue;
            }
        };
        match project(frame) {
            Projection::Text(text) => {
                if !text.as_str().is_empty() {
                    column = column.saturating_add(display_width_u16(text.as_str()));
                    events.push(LayoutEvent::Text {
                        text: text.as_str(),
                        token: frame.token,
                    });
                }
            }
            Projection::Space => {
                column = column.saturating_add(1);
                events.push(LayoutEvent::Text {
                    text: " ",
                    token: frame.token,
                });
            }
            Projection::Empty => {}
            Projection::Break | Projection::HardBreak => {
                push_newline(&mut events, &mut column, frame.indent, width);
            }
            Projection::Concat(children) => push_children(&mut stack, children, &frame),
            Projection::Group(child) => {
                let continuation_len = stack.len();
                let mode = if fits(
                    child,
                    &mut stack,
                    continuation_len,
                    column,
                    width,
                    frame.indent,
                    frame.token,
                ) {
                    Mode::Flat
                } else {
                    Mode::Broken
                };
                stack.push(Work::Node(Frame {
                    doc: child,
                    mode,
                    ..frame
                }));
            }
            Projection::Fill(children) => push_fill(&mut stack, children, &frame),
            Projection::Nest(additional, child) => stack.push(Work::Node(Frame {
                doc: child,
                indent: frame
                    .indent
                    .saturating_add(additional)
                    .min(width.saturating_sub(1)),
                ..frame
            })),
            Projection::Token(token, child) => stack.push(Work::Node(Frame {
                doc: child,
                token: Some(token),
                ..frame
            })),
        }
    }
    events
}

/// Populate the explicit work stack once so every fitting walk can reuse its
/// allocation. The doubled total is a conservative bound for retaining the
/// borrowed continuation below an independently expanded candidate walk.
fn prime_stack_capacity<'a>(root: Frame<'a>, stack: &mut Vec<Work<'a>>) {
    stack.push(Work::Node(root));
    let mut total_work = 0usize;
    while let Some(work) = stack.pop() {
        total_work = total_work.saturating_add(1);
        let Work::Node(frame) = work else {
            continue;
        };
        match project(frame) {
            Projection::Concat(children) => push_children(stack, children, &frame),
            Projection::Fill(children) => push_fill(stack, children, &frame),
            Projection::Group(child) | Projection::Nest(_, child) | Projection::Token(_, child) => {
                stack.push(Work::Node(Frame {
                    doc: child,
                    ..frame
                }));
            }
            Projection::Text(_)
            | Projection::Space
            | Projection::Empty
            | Projection::Break
            | Projection::HardBreak => {}
        }
    }
    stack.reserve(total_work.saturating_mul(2));
}

fn push_children<'a>(stack: &mut Vec<Work<'a>>, children: &'a [Doc], parent: &Frame<'a>) {
    for child in children.iter().rev() {
        stack.push(Work::Node(Frame {
            doc: child,
            ..*parent
        }));
    }
}

fn push_fill<'a>(stack: &mut Vec<Work<'a>>, children: &'a [Doc], parent: &Frame<'a>) {
    for index in (0..children.len()).rev() {
        stack.push(Work::Node(Frame {
            doc: &children[index],
            ..*parent
        }));
        if index > 0 {
            stack.push(Work::FillBoundary {
                next: &children[index],
                indent: parent.indent,
                token: parent.token,
            });
        }
    }
}

fn push_newline<'a>(events: &mut Vec<LayoutEvent<'a>>, column: &mut u16, indent: u16, width: u16) {
    let indent = indent.min(width.saturating_sub(1));
    events.push(LayoutEvent::Newline { indent });
    *column = indent;
}

fn fits<'a>(
    candidate: &'a Doc,
    stack: &mut Vec<Work<'a>>,
    continuation_len: usize,
    column: u16,
    width: u16,
    indent: u16,
    token: Option<&'a TokenId>,
) -> bool {
    if column > width {
        return false;
    }
    let mut remaining_columns = width - column;
    let mut scan_units = remaining_columns.saturating_add(1);
    let base_len = stack.len();
    let mut continuation_index = continuation_len.min(base_len);
    stack.push(Work::Node(Frame {
        doc: candidate,
        indent,
        mode: Mode::Flat,
        token,
        candidate: true,
    }));

    loop {
        let work = if stack.len() > base_len {
            match stack.pop() {
                Some(work) => work,
                None => return finish_fit(stack, base_len, true),
            }
        } else if continuation_index > 0 {
            continuation_index -= 1;
            stack[continuation_index]
        } else {
            return finish_fit(stack, base_len, true);
        };
        let Work::Node(frame) = work else {
            return finish_fit(stack, base_len, true);
        };
        match project(frame) {
            Projection::Text(text) => {
                if !charge_text(text.as_str(), &mut remaining_columns, &mut scan_units) {
                    return finish_fit(stack, base_len, false);
                }
            }
            Projection::Space => {
                if !charge_width(1, &mut remaining_columns, &mut scan_units) {
                    return finish_fit(stack, base_len, false);
                }
            }
            Projection::Empty => {}
            Projection::Break => return finish_fit(stack, base_len, true),
            Projection::HardBreak => return finish_fit(stack, base_len, !frame.candidate),
            Projection::Concat(children) => push_children(stack, children, &frame),
            Projection::Group(child) => stack.push(Work::Node(Frame {
                doc: child,
                mode: Mode::Flat,
                ..frame
            })),
            Projection::Fill(children) => push_fill(stack, children, &frame),
            Projection::Nest(_, child) => stack.push(Work::Node(Frame {
                doc: child,
                ..frame
            })),
            Projection::Token(child_token, child) => stack.push(Work::Node(Frame {
                doc: child,
                token: Some(child_token),
                ..frame
            })),
        }
    }
}

fn finish_fit<'a>(stack: &mut Vec<Work<'a>>, base_len: usize, result: bool) -> bool {
    stack.truncate(base_len);
    result
}

fn charge_text(text: &str, remaining_columns: &mut u16, scan_units: &mut u16) -> bool {
    for grapheme in UnicodeSegmentation::graphemes(text, true) {
        let width = display_width_u16(grapheme);
        let cost = width.max(1);
        if cost > *scan_units || width > *remaining_columns {
            return false;
        }
        *scan_units -= cost;
        *remaining_columns -= width;
    }
    true
}

fn charge_width(width: u16, remaining_columns: &mut u16, scan_units: &mut u16) -> bool {
    if width > *remaining_columns || width > *scan_units {
        return false;
    }
    *remaining_columns -= width;
    *scan_units -= width;
    true
}

pub(crate) fn display_width(value: &str) -> usize {
    UnicodeWidthStr::width(value)
}

fn display_width_u16(value: &str) -> u16 {
    u16::try_from(display_width(value)).unwrap_or(u16::MAX)
}

pub(crate) fn default_token() -> TokenId {
    tokens::TEXT
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn generated_doc() -> impl Strategy<Value = Doc> {
        let text = prop_oneof![
            "[a-z]{1,12}".prop_map(Doc::text),
            Just(Doc::text("界")),
            Just(Doc::text("👩‍💻")),
            Just(Doc::text("\u{200b}")),
        ];
        let leaf = prop_oneof![
            text,
            Just(Doc::Line),
            Just(Doc::SoftLine),
            Just(Doc::HardLine),
        ];

        leaf.prop_recursive(4, 64, 8, |inner| {
            prop_oneof![
                prop::collection::vec(inner.clone(), 0..5).prop_map(Doc::concat),
                prop::collection::vec(inner.clone(), 0..5).prop_map(Doc::fill),
                inner.clone().prop_map(Doc::group),
                (0u16..16, inner.clone()).prop_map(|(indent, doc)| Doc::nest(indent, doc)),
                (0u8..4, inner).prop_map(|(token, doc)| {
                    let token = match token {
                        0 => tokens::TEXT,
                        1 => tokens::ENTITY,
                        2 => tokens::STATUS_ERROR,
                        _ => tokens::DATA_COUNT,
                    };
                    Doc::token(token, doc)
                }),
            ]
        })
    }

    proptest! {
        #[test]
        fn repeated_layout_is_identical(
            doc in generated_doc(),
            width in 1u16..80,
        ) {
            let width = NonZeroU16::new(width).expect("generated width is nonzero");
            prop_assert_eq!(layout(&doc, width), layout(&doc, width));
        }

        #[test]
        fn semantic_payload_is_invariant_across_widths(
            doc in generated_doc(),
            narrow in 1u16..20,
            wide in 20u16..100,
        ) {
            let expected = semantic_payload(&doc);
            let narrow_events = layout(&doc, NonZeroU16::new(narrow).expect("nonzero"));
            let wide_events = layout(&doc, NonZeroU16::new(wide).expect("nonzero"));
            prop_assert_eq!(event_payload(&narrow_events), expected.as_str());
            prop_assert_eq!(event_payload(&wide_events), expected.as_str());
        }

        #[test]
        fn lines_only_exceed_width_for_overwide_unbreakable_segments(
            doc in generated_doc(),
            width in 1u16..13,
        ) {
            let segments = maximal_unbreakable_segments(&doc);
            let events = layout(&doc, NonZeroU16::new(width).expect("nonzero"));
            for line in rendered_lines(&events) {
                if display_width(&line) > usize::from(width) {
                    let content = line.trim_start_matches(' ');
                    let indent = line.len() - content.len();
                    let available = usize::from(width).saturating_sub(indent);
                    prop_assert!(
                        segments.iter().any(|segment| {
                            !segment.is_empty()
                                && content.contains(segment)
                                && display_width(segment) > available
                        }),
                        "{line:?} exceeds {width} without one maximal overwide segment"
                    );
                }
            }
        }
    }

    #[test]
    fn group_fitting_is_continuation_aware_and_hard_lines_never_flatten() {
        let group = Doc::group(Doc::concat([
            Doc::text("alpha"),
            Doc::Line,
            Doc::text("beta"),
        ]));
        assert_eq!(plain(&layout(&group, width(10))), "alpha beta");
        let with_trailer = Doc::concat([group.clone(), Doc::text("!")]);
        assert_eq!(plain(&layout(&with_trailer, width(10))), "alpha\nbeta!");

        let hard = Doc::group(Doc::concat([
            Doc::text("alpha"),
            Doc::HardLine,
            Doc::text("beta"),
        ]));
        assert_eq!(plain(&layout(&hard, width(80))), "alpha\nbeta");
    }

    #[test]
    fn root_and_nested_group_modes_are_independent() {
        let root = Doc::concat([
            Doc::text("a"),
            Doc::Line,
            Doc::text("b"),
            Doc::SoftLine,
            Doc::text("c"),
        ]);
        assert_eq!(plain(&layout(&root, width(80))), "a\nb\nc");

        let flat = Doc::group(root.clone());
        assert_eq!(plain(&layout(&flat, width(80))), "a bc");
        assert_eq!(plain(&layout(&flat, width(2))), "a\nb\nc");

        let nested = Doc::group(Doc::concat([
            Doc::text("outer"),
            Doc::nest(
                2,
                Doc::concat([
                    Doc::Line,
                    Doc::group(Doc::concat([Doc::text("in"), Doc::Line, Doc::text("ok")])),
                ]),
            ),
        ]));
        assert_eq!(plain(&layout(&nested, width(8))), "outer\n  in ok");
    }

    #[test]
    fn fill_overwide_children_and_saturating_nest_are_exact() {
        let fill = Doc::fill([Doc::text("aa"), Doc::text("b"), Doc::text("cc")]);
        assert_eq!(plain(&layout(&fill, width(6))), "aa b\ncc");
        assert_eq!(plain(&layout(&fill, width(7))), "aa b cc");

        let overwide = Doc::fill([Doc::text("a"), Doc::text("longword"), Doc::text("b")]);
        assert_eq!(plain(&layout(&overwide, width(4))), "a\nlongword\nb");

        let nested = Doc::nest(10, Doc::concat([Doc::Line, Doc::text("x")]));
        assert_eq!(plain(&layout(&nested, width(4))), "\n   x");
        assert_eq!(plain(&layout(&nested, width(1))), "\nx");
    }

    #[test]
    fn display_width_zero_width_budget_and_adjacent_unbreakable_nodes_are_pinned() {
        for value in ["aa", "界", "👩‍💻"] {
            let grouped = Doc::group(Doc::concat([Doc::text(value), Doc::Line, Doc::text("x")]));
            assert_eq!(plain(&layout(&grouped, width(3))), format!("{value}\nx"));
            assert_eq!(plain(&layout(&grouped, width(4))), format!("{value} x"));
        }

        let zero_width = "\u{200b}".repeat(16);
        let bounded = Doc::group(Doc::concat([
            Doc::text(&zero_width),
            Doc::Line,
            Doc::text("x"),
        ]));
        let first = plain(&layout(&bounded, width(4)));
        assert_eq!(first, format!("{zero_width}\nx"));
        assert_eq!(first, plain(&layout(&bounded, width(4))));

        let adjacent = Doc::concat([
            Doc::text("abc"),
            Doc::token(tokens::ENTITY, Doc::text("def")),
        ]);
        assert_eq!(plain(&layout(&adjacent, width(2))), "abcdef");
    }

    #[test]
    fn token_nesting_and_structural_text_ingestion_are_exact() {
        let nested = Doc::token(
            tokens::STATUS,
            Doc::concat([
                Doc::text("outer"),
                Doc::token(tokens::STATUS_ERROR, Doc::text("inner")),
            ]),
        );
        let events = layout(&nested, width(80));
        assert!(matches!(
            events.as_slice(),
            [
                LayoutEvent::Text {
                    token: Some(outer),
                    ..
                },
                LayoutEvent::Text {
                    token: Some(inner),
                    ..
                }
            ] if **outer == tokens::STATUS && **inner == tokens::STATUS_ERROR
        ));

        let prose = Doc::from_text(" \n alpha\t beta \n\n\n gamma \n ", TextLayout::Prose);
        assert_eq!(plain(&layout(&prose, width(80))), "alpha beta\n\ngamma");
        assert!(layout(&Doc::from_text(" \r\n\t ", TextLayout::Prose), width(80)).is_empty());

        let preformatted = Doc::from_text(
            "a\rb\r\nc\t d\n\n",
            TextLayout::Preformatted {
                tab_width: NonZeroU8::new(4).expect("nonzero"),
            },
        );
        assert_eq!(plain(&layout(&preformatted, width(2))), "a\nb\nc    d\n\n");
        assert!(layout(&Doc::from_text("", TextLayout::Prose), width(80)).is_empty());
        assert_eq!(
            plain(&layout(
                &Doc::concat([Doc::text("x"), Doc::HardLine, Doc::HardLine]),
                width(80)
            )),
            "x\n\n"
        );
    }

    fn width(value: u16) -> NonZeroU16 {
        NonZeroU16::new(value).expect("nonzero test width")
    }

    fn plain(events: &[LayoutEvent<'_>]) -> String {
        let mut output = String::new();
        for event in events {
            match event {
                LayoutEvent::Text { text, .. } => output.push_str(text),
                LayoutEvent::Newline { indent } => {
                    output.push('\n');
                    output.push_str(&" ".repeat(usize::from(*indent)));
                }
            }
        }
        output
    }

    fn semantic_payload(doc: &Doc) -> String {
        let mut payload = String::new();
        let mut stack = vec![doc];
        while let Some(doc) = stack.pop() {
            match doc {
                Doc::Text(text) => payload.push_str(text.as_str()),
                Doc::Concat(children) | Doc::Fill(children) => {
                    stack.extend(children.iter().rev());
                }
                Doc::Group(child) | Doc::Nest(_, child) | Doc::Token(_, child) => {
                    stack.push(child);
                }
                Doc::Line | Doc::SoftLine | Doc::HardLine => {}
            }
        }
        payload
    }

    fn event_payload(events: &[LayoutEvent<'_>]) -> String {
        events
            .iter()
            .filter_map(|event| match event {
                LayoutEvent::Text { text, .. } if *text != " " => Some(*text),
                _ => None,
            })
            .collect()
    }

    fn maximal_unbreakable_segments(doc: &Doc) -> Vec<String> {
        fn flush(current: &mut String, segments: &mut Vec<String>) {
            if !current.is_empty() {
                segments.push(std::mem::take(current));
            }
        }

        fn visit(doc: &Doc, current: &mut String, segments: &mut Vec<String>) {
            match doc {
                Doc::Text(text) => current.push_str(text.as_str()),
                Doc::Concat(children) => {
                    for child in children {
                        visit(child, current, segments);
                    }
                }
                Doc::Fill(children) => {
                    for (index, child) in children.iter().enumerate() {
                        if index > 0 {
                            flush(current, segments);
                        }
                        visit(child, current, segments);
                    }
                }
                Doc::Group(child) | Doc::Nest(_, child) | Doc::Token(_, child) => {
                    visit(child, current, segments);
                }
                Doc::Line | Doc::SoftLine | Doc::HardLine => flush(current, segments),
            }
        }

        let mut segments = Vec::new();
        let mut current = String::new();
        visit(doc, &mut current, &mut segments);
        flush(&mut current, &mut segments);
        segments
    }

    fn rendered_lines(events: &[LayoutEvent<'_>]) -> Vec<String> {
        let mut lines = vec![String::new()];
        for event in events {
            match event {
                LayoutEvent::Text { text, .. } => {
                    if let Some(line) = lines.last_mut() {
                        line.push_str(text);
                    }
                }
                LayoutEvent::Newline { indent } => lines.push(" ".repeat(usize::from(*indent))),
            }
        }
        lines
    }
}

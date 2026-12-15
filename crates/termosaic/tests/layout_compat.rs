use std::io::{self, Write};
use std::num::NonZeroU16;
use std::sync::{Arc, Mutex};

use proptest::prelude::*;
use termosaic::{
    ColorChoice, ColorDepth, Console, ConsoleOptions, DestinationOptions, HumanText, OutputClass,
    Stream, TerminalCapabilities, TokenId, tokens,
};

#[path = "support/baseline_layout.rs"]
#[allow(dead_code)]
mod baseline_layout;

#[path = "support/fill_reference.rs"]
mod fill_reference;
use fill_reference::FillRule;

#[derive(Clone, Debug)]
enum CompatibilityDoc {
    Text(String),
    Line,
    SoftLine,
    HardLine,
    Concat(Vec<Self>),
    Group(Box<Self>),
    Fill(Vec<Self>),
    Nest(u16, Box<Self>),
    Token(TokenId, Box<Self>),
}

impl CompatibilityDoc {
    fn current(&self) -> termosaic::Doc {
        match self {
            Self::Text(value) => termosaic::Doc::text(value),
            Self::Line => termosaic::Doc::line(),
            Self::SoftLine => termosaic::Doc::soft_line(),
            Self::HardLine => termosaic::Doc::hard_line(),
            Self::Concat(children) => termosaic::Doc::concat(children.iter().map(Self::current)),
            Self::Group(child) => termosaic::Doc::group(child.current()),
            Self::Fill(children) => termosaic::Doc::fill(children.iter().map(Self::current)),
            Self::Nest(indent, child) => termosaic::Doc::nest(*indent, child.current()),
            Self::Token(token, child) => termosaic::Doc::token(token.clone(), child.current()),
        }
    }

    fn baseline(&self) -> baseline_layout::Doc {
        match self {
            Self::Text(value) => baseline_layout::Doc::text(value),
            Self::Line => baseline_layout::Doc::Line,
            Self::SoftLine => baseline_layout::Doc::SoftLine,
            Self::HardLine => baseline_layout::Doc::HardLine,
            Self::Concat(children) => {
                baseline_layout::Doc::concat(children.iter().map(Self::baseline))
            }
            Self::Group(child) => baseline_layout::Doc::group(child.baseline()),
            Self::Fill(children) => baseline_layout::Doc::fill(children.iter().map(Self::baseline)),
            Self::Nest(indent, child) => baseline_layout::Doc::nest(*indent, child.baseline()),
            Self::Token(token, child) => {
                baseline_layout::Doc::token(token.clone(), child.baseline())
            }
        }
    }
}

#[derive(Clone, Default)]
struct Capture(Arc<Mutex<Vec<u8>>>);

impl Capture {
    fn bytes(&self) -> Vec<u8> {
        self.0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }
}

impl Write for Capture {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn render_current(doc: &CompatibilityDoc, width: u16) -> Vec<u8> {
    let capture = Capture::default();
    let terminal = TerminalCapabilities {
        is_terminal: false,
        color_depth: ColorDepth::Ansi16,
        width: NonZeroU16::new(width),
        interactive_cursor: false,
    };
    let destination = DestinationOptions {
        output_class: OutputClass::Human,
        color: ColorChoice::Never,
        terminal,
    };
    let console = Console::with_writers(
        capture.clone(),
        io::sink(),
        ConsoleOptions {
            stdout: destination,
            stderr: destination,
            theme: termosaic::themes::default(),
        },
    )
    .expect("compatibility console");
    console
        .human(Stream::Stdout)
        .expect("human writer")
        .doc(&doc.current())
        .expect("render current document");
    capture.bytes()
}

fn render_baseline(doc: &CompatibilityDoc, width: u16) -> Vec<u8> {
    let baseline = doc.baseline();
    let events = baseline_layout::layout(&baseline, NonZeroU16::new(width).expect("nonzero width"));
    let mut bytes = Vec::new();
    for (index, event) in events.iter().enumerate() {
        match event {
            baseline_layout::LayoutEvent::Text { text, .. } => {
                bytes.extend_from_slice(text.as_bytes())
            }
            baseline_layout::LayoutEvent::Newline { indent } => {
                bytes.push(b'\n');
                if events.get(index + 1).is_some_and(
                    |next| matches!(next, baseline_layout::LayoutEvent::Text { text, .. } if !text.is_empty()),
                ) {
                    bytes.extend(std::iter::repeat_n(b' ', usize::from(*indent)));
                }
            }
        }
    }
    if !bytes.ends_with(b"\n") {
        bytes.push(b'\n');
    }
    bytes
}

fn compatibility_strategy() -> impl Strategy<Value = CompatibilityDoc> {
    let leaf = prop_oneof![
        "[a-z]{0,8}".prop_map(CompatibilityDoc::Text),
        Just(CompatibilityDoc::Line),
        Just(CompatibilityDoc::SoftLine),
        Just(CompatibilityDoc::HardLine),
    ];
    leaf.prop_recursive(5, 96, 8, |inner| {
        prop_oneof![
            prop::collection::vec(inner.clone(), 0..5).prop_map(CompatibilityDoc::Concat),
            prop::collection::vec(inner.clone(), 0..5).prop_map(CompatibilityDoc::Fill),
            inner
                .clone()
                .prop_map(|doc| CompatibilityDoc::Group(Box::new(doc))),
            (0u16..8, inner.clone())
                .prop_map(|(indent, doc)| CompatibilityDoc::Nest(indent, Box::new(doc))),
            inner.prop_map(|doc| CompatibilityDoc::Token(tokens::TEXT_EMPHASIS, Box::new(doc))),
        ]
    })
}

#[test]
fn neutral_ast_converts_to_both_independent_document_types() {
    let doc = CompatibilityDoc::Group(Box::new(CompatibilityDoc::Concat(vec![
        CompatibilityDoc::Token(
            tokens::TEXT_LABEL,
            Box::new(CompatibilityDoc::Text("status".to_owned())),
        ),
        CompatibilityDoc::Line,
        CompatibilityDoc::Text("ready".to_owned()),
    ])));
    assert_eq!(render_current(&doc, 80), render_baseline(&doc, 80));
    assert_eq!(render_current(&doc, 8), render_baseline(&doc, 8));
}

proptest! {
    #[test]
    fn frozen_and_current_layout_match_their_fill_contracts(
        doc in compatibility_strategy(),
        width in 1u16..80,
    ) {
        let old = fill_reference::render(&doc, width, FillRule::NextChild);
        let new = fill_reference::render(&doc, width, FillRule::IncludeSuffix);
        prop_assert_eq!(render_baseline(&doc, width), old);
        prop_assert_eq!(render_current(&doc, width), new);
    }
}

#[test]
fn final_fill_boundary_reserves_the_following_columns() {
    use CompatibilityDoc::{Concat, Fill, Line, Text};

    let empty = Concat(vec![
        Fill(vec![Line, Text(String::new())]),
        Fill(vec![Text("a".into())]),
    ]);
    assert_eq!(render_baseline(&empty, 1), b"\n a\n");
    assert_eq!(render_current(&empty, 1), b"\n\na\n");
    assert_eq!(render_current(&empty, 2), b"\n a\n");

    let bracketed = Concat(vec![
        Text("[".into()),
        Fill(vec![Text("ab".into()), Text("cd".into())]),
        Text("]".into()),
    ]);
    assert_eq!(render_baseline(&bracketed, 6), b"[ab cd]\n");
    assert_eq!(render_current(&bracketed, 6), b"[ab\ncd]\n");
    assert_eq!(render_current(&bracketed, 7), b"[ab cd]\n");
}

#[test]
fn retired_scan_budget_fixture_records_the_old_bytes() {
    let fixture_contract: toml::Value =
        toml::from_str(include_str!("fixtures/retired-fast-scan-budget.toml"))
            .expect("valid retired-budget fixture");
    let fixture = CompatibilityDoc::Group(Box::new(CompatibilityDoc::Concat(vec![
        CompatibilityDoc::Text("\u{200b}\u{200b}\u{200b}\u{200b}".to_owned()),
        CompatibilityDoc::Line,
        CompatibilityDoc::Text("x".to_owned()),
    ])));
    let old = "\u{200b}\u{200b}\u{200b}\u{200b}\nx\n".as_bytes();
    let new = "\u{200b}\u{200b}\u{200b}\u{200b} x\n".as_bytes();
    assert_eq!(render_baseline(&fixture, 2), old);
    assert_eq!(render_current(&fixture, 2), new);
    assert_eq!(
        fixture_contract["baseline_trace"].as_str(),
        Some("SyntheticBudgetExhausted")
    );
    assert_eq!(
        fixture_contract["column_only_replay"].as_str(),
        Some("Fits")
    );
    assert_eq!(
        fixture_contract["baseline_bytes"]
            .as_str()
            .map(str::as_bytes),
        Some(old)
    );
    assert_eq!(
        fixture_contract["prepared_bytes"]
            .as_str()
            .map(str::as_bytes),
        Some(new)
    );
}

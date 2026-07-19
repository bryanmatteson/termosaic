//! Frozen self-contained Termosaic 0.1 human-document benchmark adapter.
//!
//! This snapshots the production document ownership, fitting interpreter,
//! default-theme storage, console 0.16.4 styling, and buffered destination
//! handoff used by the pinned baseline. It imports no Termosaic production
//! module and changes only when the pinned baseline is deliberately recaptured.

use std::borrow::{Borrow, Cow};
use std::collections::BTreeMap;
use std::io::{self, Write};
use std::sync::{Arc, Mutex};

use console::{Attribute, Color as BackendColor, Style};
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

use crate::harness_v1::{BenchmarkAdapter, RunResult, Workload};

pub struct BaselineAdapter;

#[derive(Clone, Eq, Ord, PartialEq, PartialOrd)]
struct Token(Cow<'static, str>);

impl Token {
    const fn static_value(value: &'static str) -> Self {
        Self(Cow::Borrowed(value))
    }

    fn as_str(&self) -> &str {
        &self.0
    }
}

impl Borrow<str> for Token {
    fn borrow(&self) -> &str {
        self.as_str()
    }
}

const TEXT: Token = Token::static_value("text");
static DEFAULT_TOKEN: Token = Token::static_value("text");
const HEADING: Token = Token::static_value("text.heading");
const LABEL: Token = Token::static_value("text.label");
const SUCCESS: Token = Token::static_value("status.success");

enum Doc {
    Text(String),
    Line,
    HardLine,
    Concat(Vec<Self>),
    Group(Box<Self>),
    Fill(Vec<Self>),
    Nest(u16, Box<Self>),
    Token(Token, Box<Self>),
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum Mode {
    Flat,
    Broken,
}

#[derive(Clone, Copy)]
struct Frame<'a> {
    doc: &'a Doc,
    indent: u16,
    mode: Mode,
    token: Option<&'a Token>,
    candidate: bool,
}

#[derive(Clone, Copy)]
enum Work<'a> {
    Node(Frame<'a>),
    FillBoundary {
        next: &'a Doc,
        indent: u16,
        token: Option<&'a Token>,
    },
}

#[derive(Clone, Copy)]
enum Projection<'a> {
    Text(&'a str),
    Space,
    Break,
    HardBreak,
    Concat(&'a [Doc]),
    Group(&'a Doc),
    Fill(&'a [Doc]),
    Nest(u16, &'a Doc),
    Token(&'a Token, &'a Doc),
}

#[derive(Clone, Copy)]
enum Event<'a> {
    Text {
        text: &'a str,
        token: Option<&'a Token>,
    },
    Newline {
        indent: u16,
    },
}

#[derive(Clone, Copy, Default)]
struct TokenStyle {
    foreground: Option<AnsiColor>,
    bold: bool,
    dim: bool,
    underline: bool,
}

#[derive(Clone, Copy)]
enum AnsiColor {
    Black,
    Red,
    Green,
    Yellow,
    Blue,
    Magenta,
    Cyan,
    White,
    BrightBlack,
    BrightRed,
    BrightGreen,
    BrightYellow,
    BrightBlue,
    BrightMagenta,
    BrightCyan,
    BrightWhite,
}

struct ThemeData {
    name: String,
    rules: BTreeMap<Token, TokenStyle>,
}

#[derive(Clone)]
struct Theme(Arc<ThemeData>);

impl Theme {
    fn resolve(&self, token: &Token) -> TokenStyle {
        let mut value = token.as_str();
        loop {
            if let Some(style) = self.0.rules.get(value) {
                return *style;
            }
            let Some(index) = value.rfind('.') else {
                break;
            };
            value = &value[..index];
        }
        self.0.rules.get("text").copied().unwrap_or_default()
    }
}

#[derive(Clone, Default)]
struct DigestSink(Arc<Mutex<DigestState>>);

#[derive(Default)]
struct DigestState {
    hash: u64,
    bytes: u64,
}

impl DigestSink {
    fn reset(&self) {
        let mut state = self
            .0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        state.hash = 0xcbf29ce484222325;
        state.bytes = 0;
    }

    fn fingerprint(&self) -> u64 {
        let state = self
            .0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        state.hash ^ state.bytes.rotate_left(17)
    }
}

impl Write for DigestSink {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let mut state = self
            .0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        for byte in bytes {
            state.hash = (state.hash ^ u64::from(*byte)).wrapping_mul(0x100000001b3);
        }
        state.bytes = state.bytes.saturating_add(bytes.len() as u64);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

pub struct BaselineCase {
    doc: Doc,
    width: u16,
    color: bool,
    theme: Theme,
    destination: Arc<Mutex<Box<dyn Write + Send>>>,
    sink: DigestSink,
}

impl BenchmarkAdapter for BaselineAdapter {
    type Prepared = BaselineCase;

    fn implementation(&self) -> &'static str {
        "termosaic-0.1-baseline"
    }

    fn prepare(&self, workload: Workload) -> Result<Self::Prepared, String> {
        let sink = DigestSink::default();
        Ok(BaselineCase {
            doc: representative_doc(),
            width: workload.width,
            color: workload.color,
            theme: default_theme(),
            destination: Arc::new(Mutex::new(Box::new(sink.clone()))),
            sink,
        })
    }

    fn run(&self, prepared: &mut Self::Prepared) -> Result<RunResult, String> {
        prepared.sink.reset();
        let events = layout(&prepared.doc, prepared.width);
        let mut bytes = render_layout(&prepared.theme, &events, prepared.color);
        if !bytes.ends_with(b"\n") {
            bytes.push(b'\n');
        }
        prepared
            .destination
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .write_all(&bytes)
            .map_err(|error| error.to_string())?;
        Ok(RunResult {
            fingerprint: prepared.sink.fingerprint(),
        })
    }
}

fn representative_doc() -> Doc {
    Doc::Concat(vec![
        Doc::Token(
            HEADING,
            Box::new(Doc::Text("Prepared layout kernel".to_owned())),
        ),
        Doc::HardLine,
        Doc::Group(Box::new(Doc::Concat(vec![
            Doc::Token(LABEL, Box::new(Doc::Text("status:".to_owned()))),
            Doc::Line,
            Doc::Token(SUCCESS, Box::new(Doc::Text("ready".to_owned()))),
            Doc::Line,
            Doc::Text("with Unicode 界 and nested output".to_owned()),
        ]))),
        Doc::HardLine,
        Doc::Fill(vec![
            Doc::Text("alpha".to_owned()),
            Doc::Line,
            Doc::Text("beta".to_owned()),
            Doc::Line,
            Doc::Text("gamma".to_owned()),
            Doc::Line,
            Doc::Text("delta".to_owned()),
        ]),
        Doc::Nest(0, Box::new(Doc::Concat(Vec::new()))),
    ])
}

fn project(frame: Frame<'_>) -> Projection<'_> {
    match frame.doc {
        Doc::Text(text) => Projection::Text(text),
        Doc::Line if frame.mode == Mode::Flat => Projection::Space,
        Doc::Line => Projection::Break,
        Doc::HardLine => Projection::HardBreak,
        Doc::Concat(children) => Projection::Concat(children),
        Doc::Group(child) => Projection::Group(child),
        Doc::Fill(children) => Projection::Fill(children),
        Doc::Nest(indent, child) => Projection::Nest(*indent, child),
        Doc::Token(token, child) => Projection::Token(token, child),
    }
}

fn layout(doc: &Doc, width: u16) -> Vec<Event<'_>> {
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
                    events.push(Event::Text { text: " ", token });
                } else {
                    push_newline(&mut events, &mut column, indent, width);
                }
                continue;
            }
        };
        match project(frame) {
            Projection::Text(text) => {
                if !text.is_empty() {
                    column = column.saturating_add(display_width(text));
                    events.push(Event::Text {
                        text,
                        token: frame.token,
                    });
                }
            }
            Projection::Space => {
                column = column.saturating_add(1);
                events.push(Event::Text {
                    text: " ",
                    token: frame.token,
                });
            }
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
            Projection::Text(_) | Projection::Space | Projection::Break | Projection::HardBreak => {
            }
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

fn push_newline<'a>(events: &mut Vec<Event<'a>>, column: &mut u16, indent: u16, width: u16) {
    let indent = indent.min(width.saturating_sub(1));
    events.push(Event::Newline { indent });
    *column = indent;
}

#[allow(clippy::too_many_arguments)]
fn fits<'a>(
    candidate: &'a Doc,
    stack: &mut Vec<Work<'a>>,
    continuation_len: usize,
    column: u16,
    width: u16,
    indent: u16,
    token: Option<&'a Token>,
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
                if !charge_text(text, &mut remaining_columns, &mut scan_units) {
                    return finish_fit(stack, base_len, false);
                }
            }
            Projection::Space => {
                if !charge_width(1, &mut remaining_columns, &mut scan_units) {
                    return finish_fit(stack, base_len, false);
                }
            }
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
        let width = display_width(grapheme);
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

fn display_width(text: &str) -> u16 {
    u16::try_from(UnicodeWidthStr::width(text)).unwrap_or(u16::MAX)
}

fn render_layout(theme: &Theme, events: &[Event<'_>], color: bool) -> Vec<u8> {
    let mut output = Vec::new();
    let mut pending_text = String::new();
    let mut pending_token: Option<&Token> = None;
    for (index, event) in events.iter().enumerate() {
        match event {
            Event::Text { text, token } => {
                let token = token.unwrap_or(&DEFAULT_TOKEN);
                if pending_token.is_some_and(|current| current != token) {
                    flush_run(
                        theme,
                        color,
                        &mut output,
                        &mut pending_text,
                        &mut pending_token,
                    );
                }
                pending_token = Some(token);
                pending_text.push_str(text);
            }
            Event::Newline { indent } => {
                flush_run(
                    theme,
                    color,
                    &mut output,
                    &mut pending_text,
                    &mut pending_token,
                );
                output.push(b'\n');
                if events.get(index + 1).is_some_and(
                    |next| matches!(next, Event::Text { text, .. } if !text.is_empty()),
                ) {
                    output.extend_from_slice(&vec![b' '; usize::from(*indent)]);
                }
            }
        }
    }
    flush_run(
        theme,
        color,
        &mut output,
        &mut pending_text,
        &mut pending_token,
    );
    output
}

fn flush_run(
    theme: &Theme,
    color: bool,
    output: &mut Vec<u8>,
    text: &mut String,
    token: &mut Option<&Token>,
) {
    if text.is_empty() {
        *token = None;
        return;
    }
    let resolved = token.unwrap_or(&DEFAULT_TOKEN);
    output.extend_from_slice(render_text(theme, resolved, text, color).as_bytes());
    text.clear();
    *token = None;
}

fn render_text(theme: &Theme, token: &Token, text: &str, color: bool) -> String {
    if !color || text.is_empty() {
        return text.to_owned();
    }
    let style = theme.resolve(token);
    if style.foreground.is_none() && !style.bold && !style.dim && !style.underline {
        return text.to_owned();
    }
    let mut backend = Style::new().for_stdout().force_styling(true);
    let mut explicit_bright = None;
    if let Some(foreground) = style.foreground {
        let (color, bright) = backend_color(foreground);
        explicit_bright = bright;
        if explicit_bright.is_none() {
            backend = backend.fg(color);
        }
    }
    if style.bold {
        backend = backend.attr(Attribute::Bold);
    }
    if style.dim {
        backend = backend.attr(Attribute::Dim);
    }
    if style.underline {
        backend = backend.attr(Attribute::Underlined);
    }
    let rendered = backend.apply_to(text).to_string();
    match explicit_bright {
        Some(code) => format!("\x1b[{code}m{rendered}\x1b[0m"),
        None => rendered,
    }
}

fn backend_color(color: AnsiColor) -> (BackendColor, Option<u8>) {
    match color {
        AnsiColor::Black => (BackendColor::Black, None),
        AnsiColor::Red => (BackendColor::Red, None),
        AnsiColor::Green => (BackendColor::Green, None),
        AnsiColor::Yellow => (BackendColor::Yellow, None),
        AnsiColor::Blue => (BackendColor::Blue, None),
        AnsiColor::Magenta => (BackendColor::Magenta, None),
        AnsiColor::Cyan => (BackendColor::Cyan, None),
        AnsiColor::White => (BackendColor::White, None),
        AnsiColor::BrightBlack => (BackendColor::Black, Some(90)),
        AnsiColor::BrightRed => (BackendColor::Red, Some(91)),
        AnsiColor::BrightGreen => (BackendColor::Green, Some(92)),
        AnsiColor::BrightYellow => (BackendColor::Yellow, Some(93)),
        AnsiColor::BrightBlue => (BackendColor::Blue, Some(94)),
        AnsiColor::BrightMagenta => (BackendColor::Magenta, Some(95)),
        AnsiColor::BrightCyan => (BackendColor::Cyan, Some(96)),
        AnsiColor::BrightWhite => (BackendColor::White, Some(97)),
    }
}

fn default_theme() -> Theme {
    let mut rules = BTreeMap::new();
    for name in [
        "text",
        "text.heading",
        "text.subheading",
        "text.emphasis",
        "text.link",
        "text.label",
        "text.muted",
        "table.header",
        "syntax.code",
        "syntax.keyword",
        "syntax.comment",
        "prompt",
        "entity",
        "entity.identifier",
        "entity.path",
        "entity.revision",
        "entity.capability",
        "entity.runtime",
        "entity.profile",
        "data.format",
        "data.number",
        "data.count",
        "data.size",
        "data.duration",
        "status",
        "status.success",
        "status.info",
        "status.warning",
        "status.error",
        "progress",
    ] {
        rules.insert(Token::static_value(name), TokenStyle::default());
    }
    rules.insert(
        HEADING,
        TokenStyle {
            foreground: Some(AnsiColor::BrightCyan),
            bold: true,
            ..TokenStyle::default()
        },
    );
    rules.insert(
        LABEL,
        TokenStyle {
            foreground: Some(AnsiColor::BrightBlue),
            bold: true,
            ..TokenStyle::default()
        },
    );
    rules.insert(
        SUCCESS,
        TokenStyle {
            foreground: Some(AnsiColor::Green),
            bold: true,
            ..TokenStyle::default()
        },
    );
    Theme(Arc::new(ThemeData {
        name: "default".to_owned(),
        rules,
    }))
}

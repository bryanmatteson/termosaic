use std::env;
use std::io::{self, Write};
use std::num::NonZeroU16;
use std::sync::{Arc, Mutex, MutexGuard};

#[cfg(all(test, feature = "progress"))]
use std::sync::atomic::{AtomicU64, Ordering};

use crate::layout::{LayoutEvent, default_token, layout};
use crate::render::render_text;
use crate::table::{FixedTable, fixed_records};
use crate::{Doc, HumanText, MachineText, TextSafetyError, Theme, TokenId};

#[cfg(feature = "adaptive-tables")]
use crate::table::{AdaptiveTable, adaptive_lines};

const DEFAULT_LAYOUT_WIDTH: NonZeroU16 = match NonZeroU16::new(80) {
    Some(width) => width,
    None => panic!("default layout width must be nonzero"),
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OutputClass {
    Human,
    MachineText,
    OpaqueBytes,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Stream {
    Stdout,
    Stderr,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ColorChoice {
    Auto,
    Always,
    Never,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ColorDepth {
    Ansi16,
    Ansi256,
    TrueColor,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TerminalCapabilities {
    pub is_terminal: bool,
    pub color_depth: ColorDepth,
    pub width: Option<NonZeroU16>,
    pub interactive_cursor: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DestinationOptions {
    pub output_class: OutputClass,
    pub color: ColorChoice,
    pub terminal: TerminalCapabilities,
}

#[derive(Clone)]
pub struct ConsoleOptions {
    pub stdout: DestinationOptions,
    pub stderr: DestinationOptions,
    pub theme: Theme,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct StdioDestinationOptions {
    pub output_class: OutputClass,
    pub color: ColorChoice,
}

#[derive(Clone)]
pub struct StdioOptions {
    pub stdout: StdioDestinationOptions,
    pub stderr: StdioDestinationOptions,
    pub theme: Theme,
}

pub struct Console {
    pub(crate) stdout: Arc<DestinationState>,
    pub(crate) stderr: Arc<DestinationState>,
    theme: Theme,
}

pub(crate) struct DestinationState {
    pub(crate) stream: Stream,
    pub(crate) options: DestinationOptions,
    pub(crate) color_enabled: bool,
    pub(crate) sink: Arc<Mutex<Box<dyn Write + Send>>>,
    #[cfg(all(test, feature = "progress"))]
    lock_count: AtomicU64,
    #[cfg(feature = "progress")]
    pub(crate) progress: Arc<crate::progress::ProgressCoordinator>,
}

impl Console {
    pub fn stdio(options: StdioOptions) -> Result<Self, ConsoleError> {
        let stdout_terminal = detect_terminal(Stream::Stdout);
        let stderr_terminal = detect_terminal(Stream::Stderr);
        let console_options = ConsoleOptions {
            stdout: DestinationOptions {
                output_class: options.stdout.output_class,
                color: options.stdout.color,
                terminal: stdout_terminal,
            },
            stderr: DestinationOptions {
                output_class: options.stderr.output_class,
                color: options.stderr.color,
                terminal: stderr_terminal,
            },
            theme: options.theme,
        };
        Self::construct(
            io::stdout(),
            io::stderr(),
            console_options,
            EnvironmentPolicy::Stdio,
        )
    }

    pub fn with_writers<Out, Err>(
        stdout: Out,
        stderr: Err,
        options: ConsoleOptions,
    ) -> Result<Self, ConsoleError>
    where
        Out: Write + Send + 'static,
        Err: Write + Send + 'static,
    {
        Self::construct(stdout, stderr, options, EnvironmentPolicy::Injected)
    }

    fn construct<Out, Err>(
        stdout: Out,
        stderr: Err,
        options: ConsoleOptions,
        environment: EnvironmentPolicy,
    ) -> Result<Self, ConsoleError>
    where
        Out: Write + Send + 'static,
        Err: Write + Send + 'static,
    {
        validate_terminal(Stream::Stdout, options.stdout.terminal)?;
        validate_terminal(Stream::Stderr, options.stderr.terminal)?;
        let stdout = destination(
            Stream::Stdout,
            stdout,
            options.stdout,
            environment.color_enabled(options.stdout),
        );
        let stderr = destination(
            Stream::Stderr,
            stderr,
            options.stderr,
            environment.color_enabled(options.stderr),
        );
        Ok(Self {
            stdout,
            stderr,
            theme: options.theme,
        })
    }

    pub fn human(&self, stream: Stream) -> Result<HumanWriter, ConsoleError> {
        let destination = self.destination(stream);
        require_class(&destination, OutputClass::Human)?;
        Ok(HumanWriter {
            destination,
            theme: self.theme.clone(),
        })
    }

    pub fn machine_text(&self, stream: Stream) -> Result<MachineTextWriter, ConsoleError> {
        let destination = self.destination(stream);
        require_class(&destination, OutputClass::MachineText)?;
        Ok(MachineTextWriter { destination })
    }

    pub fn opaque(&self, stream: Stream) -> Result<OpaqueWriter, ConsoleError> {
        let destination = self.destination(stream);
        require_class(&destination, OutputClass::OpaqueBytes)?;
        Ok(OpaqueWriter { destination })
    }

    #[cfg(feature = "progress")]
    pub fn stderr_progress(
        &self,
        options: crate::ProgressOptions,
    ) -> Result<crate::ProgressHandle, ConsoleError> {
        require_class(&self.stderr, OutputClass::Human)?;
        crate::progress::start(self.stderr.clone(), self.theme.clone(), options)
    }

    fn destination(&self, stream: Stream) -> Arc<DestinationState> {
        match stream {
            Stream::Stdout => self.stdout.clone(),
            Stream::Stderr => self.stderr.clone(),
        }
    }
}

fn destination<W: Write + Send + 'static>(
    stream: Stream,
    writer: W,
    options: DestinationOptions,
    color_enabled: bool,
) -> Arc<DestinationState> {
    Arc::new(DestinationState {
        stream,
        options,
        color_enabled: color_enabled && options.output_class == OutputClass::Human,
        sink: Arc::new(Mutex::new(Box::new(writer))),
        #[cfg(all(test, feature = "progress"))]
        lock_count: AtomicU64::new(0),
        #[cfg(feature = "progress")]
        progress: Arc::new(crate::progress::ProgressCoordinator::new()),
    })
}

fn validate_terminal(stream: Stream, terminal: TerminalCapabilities) -> Result<(), ConsoleError> {
    if terminal.interactive_cursor && !terminal.is_terminal {
        return Err(ConsoleError::InvalidTerminalCapabilities { stream });
    }
    Ok(())
}

fn require_class(
    destination: &Arc<DestinationState>,
    requested: OutputClass,
) -> Result<(), ConsoleError> {
    if destination.options.output_class != requested {
        return Err(ConsoleError::OutputClassMismatch {
            stream: destination.stream,
            configured: destination.options.output_class,
            requested,
        });
    }
    Ok(())
}

#[derive(Clone, Copy)]
enum EnvironmentPolicy {
    Stdio,
    Injected,
}

impl EnvironmentPolicy {
    fn color_enabled(self, options: DestinationOptions) -> bool {
        match options.color {
            ColorChoice::Always => true,
            ColorChoice::Never => false,
            ColorChoice::Auto => {
                if !options.terminal.is_terminal {
                    return false;
                }
                match self {
                    EnvironmentPolicy::Injected => true,
                    EnvironmentPolicy::Stdio => stdio_auto_color(
                        options.terminal.is_terminal,
                        env::var_os("NO_COLOR").is_some(),
                        env::var("TERM").ok().as_deref(),
                    ),
                }
            }
        }
    }
}

fn stdio_auto_color(is_terminal: bool, no_color: bool, term: Option<&str>) -> bool {
    is_terminal && !no_color && !term.is_some_and(|value| value.eq_ignore_ascii_case("dumb"))
}

fn detect_terminal(stream: Stream) -> TerminalCapabilities {
    let term = match stream {
        Stream::Stdout => console::Term::stdout(),
        Stream::Stderr => console::Term::stderr(),
    };
    let is_terminal = term.is_term();
    let width = term
        .size_checked()
        .and_then(|(_, columns)| NonZeroU16::new(columns));
    TerminalCapabilities {
        is_terminal,
        color_depth: detect_color_depth(),
        width,
        interactive_cursor: is_terminal,
    }
}

fn detect_color_depth() -> ColorDepth {
    let colorterm = env::var("COLORTERM").ok();
    let term = env::var("TERM").ok();
    detect_color_depth_from(colorterm.as_deref(), term.as_deref())
}

fn detect_color_depth_from(colorterm: Option<&str>, term: Option<&str>) -> ColorDepth {
    if colorterm.is_some_and(|value| {
        value.eq_ignore_ascii_case("truecolor") || value.eq_ignore_ascii_case("24bit")
    }) {
        ColorDepth::TrueColor
    } else if term.is_some_and(|value| value.to_ascii_lowercase().contains("256color")) {
        ColorDepth::Ansi256
    } else {
        ColorDepth::Ansi16
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Span {
    pub token: TokenId,
    pub text: HumanText,
}

impl Span {
    pub fn new(token: TokenId, text: impl AsRef<str>) -> Self {
        Self {
            token,
            text: HumanText::sanitize(text),
        }
    }
}

pub struct HumanWriter {
    destination: Arc<DestinationState>,
    theme: Theme,
}

impl HumanWriter {
    pub fn spans(&mut self, spans: &[Span]) -> Result<(), ConsoleError> {
        let mut output = Vec::new();
        self.render_spans(spans, &mut output);
        self.destination.write_human_flushed(&output)
    }

    pub fn line(&mut self, spans: &[Span]) -> Result<(), ConsoleError> {
        let mut output = Vec::new();
        self.render_spans(spans, &mut output);
        output.push(b'\n');
        self.destination.write_human(&output)
    }

    pub fn blank_line(&mut self) -> Result<(), ConsoleError> {
        self.destination.write_human(b"\n")
    }

    pub fn doc(&mut self, doc: &Doc) -> Result<(), ConsoleError> {
        let width = self
            .destination
            .options
            .terminal
            .width
            .unwrap_or(DEFAULT_LAYOUT_WIDTH);
        let events = layout(doc, width);
        let mut output = self.render_layout(&events);
        if !output.ends_with(b"\n") {
            output.push(b'\n');
        }
        self.destination.write_human(&output)
    }

    pub fn fixed_table<const N: usize>(
        &mut self,
        table: &FixedTable<N>,
    ) -> Result<(), ConsoleError> {
        let records = fixed_records(table);
        let mut output = Vec::new();
        for record in records {
            for (index, (text, token)) in record.cells.iter().enumerate() {
                if index > 0 {
                    output.extend_from_slice(&vec![b' '; usize::from(table.options.gutter_width)]);
                }
                output.extend_from_slice(self.render(token, text).as_bytes());
            }
            output.push(b'\n');
        }
        self.destination.write_human(&output)
    }

    #[cfg(feature = "adaptive-tables")]
    pub fn adaptive_table(&mut self, table: &AdaptiveTable) -> Result<(), ConsoleError> {
        let width = self
            .destination
            .options
            .terminal
            .width
            .unwrap_or(table.fallback_width);
        let mut output = Vec::new();
        for line in adaptive_lines(table, width, self.destination.options.terminal.is_terminal) {
            for (index, (text, token)) in line.cells.iter().enumerate() {
                if index > 0 {
                    output.push(b' ');
                }
                output.extend_from_slice(self.render(token, text).as_bytes());
            }
            output.push(b'\n');
        }
        self.destination.write_human(&output)
    }

    fn render_spans(&self, spans: &[Span], output: &mut Vec<u8>) {
        for span in spans {
            output.extend_from_slice(self.render(&span.token, span.text.as_str()).as_bytes());
        }
    }

    fn render(&self, token: &TokenId, text: &str) -> String {
        render_text(
            &self.theme,
            token,
            text,
            self.destination.options.terminal.color_depth,
            self.destination.color_enabled,
            self.destination.stream,
        )
    }

    fn render_layout(&self, events: &[LayoutEvent<'_>]) -> Vec<u8> {
        let mut output = Vec::new();
        let mut pending_text = String::new();
        let mut pending_token: Option<&TokenId> = None;
        let default = default_token();

        for (index, event) in events.iter().enumerate() {
            match event {
                LayoutEvent::Text { text, token } => {
                    let token = (*token).unwrap_or(&default);
                    if pending_token.is_some_and(|current| current != token) {
                        flush_run(self, &mut output, &mut pending_text, &mut pending_token);
                    }
                    pending_token = Some(token);
                    pending_text.push_str(text);
                }
                LayoutEvent::Newline { indent } => {
                    flush_run(self, &mut output, &mut pending_text, &mut pending_token);
                    output.push(b'\n');
                    if events.get(index + 1).is_some_and(
                        |next| matches!(next, LayoutEvent::Text { text, .. } if !text.is_empty()),
                    ) {
                        output.extend_from_slice(&vec![b' '; usize::from(*indent)]);
                    }
                }
            }
        }
        flush_run(self, &mut output, &mut pending_text, &mut pending_token);
        output
    }
}

fn flush_run(
    writer: &HumanWriter,
    output: &mut Vec<u8>,
    text: &mut String,
    token: &mut Option<&TokenId>,
) {
    if text.is_empty() {
        *token = None;
        return;
    }
    let default = default_token();
    let resolved_token = (*token).unwrap_or(&default);
    output.extend_from_slice(writer.render(resolved_token, text).as_bytes());
    text.clear();
    *token = None;
}

pub struct MachineTextWriter {
    destination: Arc<DestinationState>,
}

impl MachineTextWriter {
    pub fn write(&mut self, value: &MachineText) -> Result<(), ConsoleError> {
        self.destination.write_exact(value.as_str().as_bytes())
    }

    pub fn write_str(&mut self, value: &str) -> Result<(), MachineOutputError> {
        let value = MachineText::parse(value.to_owned()).map_err(MachineOutputError::UnsafeText)?;
        self.write(&value).map_err(MachineOutputError::Write)
    }

    pub fn flush(&mut self) -> Result<(), ConsoleError> {
        self.destination.flush()
    }

    #[cfg(feature = "json")]
    pub fn write_json<T: serde::Serialize + ?Sized>(
        &mut self,
        value: &T,
        style: JsonStyle,
    ) -> Result<(), JsonOutputError> {
        let mut encoded = match style {
            JsonStyle::Compact => serde_json::to_vec(value),
            JsonStyle::Pretty => serde_json::to_vec_pretty(value),
        }
        .map_err(|error| {
            JsonOutputError::Serialize(JsonSerializeError {
                message: error.to_string(),
            })
        })?;
        encoded.push(b'\n');
        let encoded = String::from_utf8(encoded).map_err(|error| {
            JsonOutputError::Serialize(JsonSerializeError {
                message: error.to_string(),
            })
        })?;
        let text = MachineText::parse(encoded).map_err(|error| {
            JsonOutputError::Serialize(JsonSerializeError {
                message: error.to_string(),
            })
        })?;
        self.write(&text).map_err(JsonOutputError::Write)
    }

    #[cfg(feature = "json")]
    pub fn write_json_line<T: serde::Serialize + ?Sized>(
        &mut self,
        value: &T,
    ) -> Result<(), JsonOutputError> {
        self.write_json(value, JsonStyle::Compact)
    }
}

pub struct OpaqueWriter {
    destination: Arc<DestinationState>,
}

impl OpaqueWriter {
    pub fn write_all(&mut self, bytes: &[u8]) -> Result<(), ConsoleError> {
        self.destination.write_exact(bytes)
    }

    pub fn flush(&mut self) -> Result<(), ConsoleError> {
        self.destination.flush()
    }
}

impl DestinationState {
    fn write_exact(&self, bytes: &[u8]) -> Result<(), ConsoleError> {
        let mut sink = self.lock_sink();
        sink.write_all(bytes).map_err(|source| ConsoleError::Write {
            stream: self.stream,
            source,
        })
    }

    fn write_human(&self, bytes: &[u8]) -> Result<(), ConsoleError> {
        #[cfg(feature = "progress")]
        {
            self.progress.suspend(|| self.write_exact(bytes))
        }
        #[cfg(not(feature = "progress"))]
        {
            self.write_exact(bytes)
        }
    }

    fn write_human_flushed(&self, bytes: &[u8]) -> Result<(), ConsoleError> {
        let operation = || {
            let mut sink = self.lock_sink();
            sink.write_all(bytes)
                .and_then(|()| sink.flush())
                .map_err(|source| ConsoleError::Write {
                    stream: self.stream,
                    source,
                })
        };
        #[cfg(feature = "progress")]
        {
            self.progress.suspend(operation)
        }
        #[cfg(not(feature = "progress"))]
        {
            operation()
        }
    }

    fn flush(&self) -> Result<(), ConsoleError> {
        let mut sink = self.lock_sink();
        sink.flush().map_err(|source| ConsoleError::Write {
            stream: self.stream,
            source,
        })
    }

    pub(crate) fn lock_sink(&self) -> MutexGuard<'_, Box<dyn Write + Send>> {
        #[cfg(all(test, feature = "progress"))]
        self.lock_count.fetch_add(1, Ordering::Relaxed);
        self.sink
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    #[cfg(all(test, feature = "progress"))]
    pub(crate) fn take_lock_count(&self) -> u64 {
        self.lock_count.swap(0, Ordering::Relaxed)
    }
}

#[derive(Debug, thiserror::Error)]
pub enum ConsoleError {
    #[error("{stream:?} enables interactive cursor operations without being a terminal")]
    InvalidTerminalCapabilities { stream: Stream },
    #[error("{stream:?} is configured for {configured:?}, not {requested:?}")]
    OutputClassMismatch {
        stream: Stream,
        configured: OutputClass,
        requested: OutputClass,
    },
    #[cfg(feature = "progress")]
    #[error("stderr already has an active progress handle")]
    ProgressAlreadyActive,
    #[error("failed to write {stream:?}: {source}")]
    Write {
        stream: Stream,
        #[source]
        source: io::Error,
    },
}

#[derive(Debug, thiserror::Error)]
pub enum MachineOutputError {
    #[error(transparent)]
    UnsafeText(#[from] TextSafetyError),
    #[error(transparent)]
    Write(#[from] ConsoleError),
}

#[cfg(feature = "json")]
#[derive(Clone, Debug, Eq, PartialEq, thiserror::Error)]
#[error("{message}")]
pub struct JsonSerializeError {
    pub message: String,
}

#[cfg(feature = "json")]
#[derive(Debug, thiserror::Error)]
pub enum JsonOutputError {
    #[error("failed to serialize JSON output: {0}")]
    Serialize(JsonSerializeError),
    #[error(transparent)]
    Write(ConsoleError),
}

#[cfg(feature = "json")]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum JsonStyle {
    Compact,
    Pretty,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Clone, Default)]
    struct OrderedCapture(Arc<Mutex<Vec<String>>>);

    impl Write for OrderedCapture {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.0
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .push(format!("write:{}", String::from_utf8_lossy(bytes)));
            Ok(bytes.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            self.0
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .push("flush".to_owned());
            Ok(())
        }
    }

    struct FlushFailingWriter;

    impl Write for FlushFailingWriter {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            Ok(bytes.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Err(io::Error::new(
                io::ErrorKind::BrokenPipe,
                "injected prompt flush failure",
            ))
        }
    }

    fn human_options(color: ColorChoice, is_terminal: bool) -> DestinationOptions {
        DestinationOptions {
            output_class: OutputClass::Human,
            color,
            terminal: TerminalCapabilities {
                is_terminal,
                color_depth: ColorDepth::Ansi16,
                width: None,
                interactive_cursor: false,
            },
        }
    }

    #[test]
    fn color_choice_and_stdio_environment_precedence_are_pinned() {
        assert!(
            EnvironmentPolicy::Injected.color_enabled(human_options(ColorChoice::Always, false))
        );
        assert!(
            !EnvironmentPolicy::Injected.color_enabled(human_options(ColorChoice::Never, true))
        );
        assert!(EnvironmentPolicy::Injected.color_enabled(human_options(ColorChoice::Auto, true)));
        assert!(
            !EnvironmentPolicy::Injected.color_enabled(human_options(ColorChoice::Auto, false))
        );

        assert!(stdio_auto_color(true, false, Some("xterm-256color")));
        assert!(!stdio_auto_color(true, true, Some("xterm-256color")));
        assert!(!stdio_auto_color(true, false, Some("DuMb")));
        assert!(!stdio_auto_color(false, false, Some("xterm")));
    }

    #[test]
    fn mixed_case_stdio_depth_detection_is_pinned() {
        assert_eq!(
            detect_color_depth_from(Some("TrUeCoLoR"), Some("xterm")),
            ColorDepth::TrueColor
        );
        assert_eq!(
            detect_color_depth_from(Some("24BiT"), Some("xterm")),
            ColorDepth::TrueColor
        );
        assert_eq!(
            detect_color_depth_from(None, Some("XTERM-256CoLoR")),
            ColorDepth::Ansi256
        );
        assert_eq!(
            detect_color_depth_from(None, Some("xterm")),
            ColorDepth::Ansi16
        );
    }

    #[test]
    fn span_records_are_flushed_before_returning() {
        let stderr = OrderedCapture::default();
        let events = stderr.0.clone();
        let console = Console::with_writers(
            io::sink(),
            stderr,
            ConsoleOptions {
                stdout: human_options(ColorChoice::Never, false),
                stderr: human_options(ColorChoice::Never, false),
                theme: crate::themes::default(),
            },
        )
        .expect("injected console");

        console
            .human(Stream::Stderr)
            .expect("human stderr")
            .spans(&[Span::new(crate::tokens::PROMPT, "Choice: ")])
            .expect("prompt span");

        assert_eq!(
            *events
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner()),
            ["write:Choice: ", "flush"]
        );
    }

    #[test]
    fn span_flush_failures_are_typed_write_errors() {
        let console = Console::with_writers(
            io::sink(),
            FlushFailingWriter,
            ConsoleOptions {
                stdout: human_options(ColorChoice::Never, false),
                stderr: human_options(ColorChoice::Never, false),
                theme: crate::themes::default(),
            },
        )
        .expect("injected console");

        let error = console
            .human(Stream::Stderr)
            .expect("human stderr")
            .spans(&[Span::new(crate::tokens::PROMPT, "Choice: ")])
            .expect_err("flush failure must propagate");
        assert!(matches!(
            error,
            ConsoleError::Write {
                stream: Stream::Stderr,
                ..
            }
        ));
    }
}

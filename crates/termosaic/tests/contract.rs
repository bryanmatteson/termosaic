use std::io::{self, Write};
use std::num::{NonZeroU8, NonZeroU16};
use std::sync::{Arc, Mutex};

#[cfg(feature = "progress")]
use std::sync::Barrier;

use termosaic::{
    Alignment, AnsiColor, Cell, Color, ColorChoice, ColorDepth, Console, ConsoleError,
    ConsoleOptions, DestinationOptions, Doc, FixedColumn, FixedTable, FixedTableOptions, HumanText,
    MachineOutputError, MachineText, OutputClass, Overflow, Span, StdioDestinationOptions,
    StdioOptions, Stream, TableError, TerminalCapabilities, TextLayout, Theme, ThemeCatalog,
    ThemeCatalogError, ThemeError, ThemeName, TokenId, TokenIdError, TokenStyle, tokens,
};

#[test]
fn public_error_surface_has_direct_invalid_fixtures() {
    let registry = include_str!("fixtures/console-invalid-cases.toml");
    let public_variants = [
        "TokenIdError::Empty",
        "TokenIdError::TooLong",
        "TokenIdError::EmptySegment",
        "TokenIdError::InvalidSegmentStart",
        "TokenIdError::InvalidCharacter",
        "TokenIdError::TrailingHyphen",
        "ThemeError::InvalidName",
        "ThemeError::DuplicateRule",
        "ThemeError::MissingOverrideTarget",
        "ThemeCatalogError::DuplicateTheme",
        "ThemeCatalogError::ThemeNotFound",
        "TextSafetyError::ControlCharacter",
        "ConsoleError::InvalidTerminalCapabilities",
        "ConsoleError::OutputClassMismatch",
        "ConsoleError::ProgressAlreadyActive",
        "ConsoleError::HumanLayout",
        "ConsoleError::Write",
        "HumanPrepareError::RepresentationExceeded",
        "HumanPrepareError::CostDomainExceeded",
        "HumanReserveError::CapacityOverflow",
        "HumanReserveError::Allocation",
        "HumanLayoutError::Prepare",
        "HumanLayoutError::WorkspaceCapacityOverflow",
        "HumanLayoutError::WorkspaceExhausted",
        "HumanLayoutError::WorkspaceGrowthFailed",
        "HumanLayoutError::StatisticsOverflow",
        "HumanLayoutError::CostDomainViolation",
        "HumanLayoutError::CostWitnessMismatch",
        "HumanLayoutError::AnsiSizeOverflow",
        "HumanRenderError::Layout",
        "HumanRenderError::Destination",
        "MachineOutputError::UnsafeText",
        "MachineOutputError::Write",
        "TableError::NoColumns",
        "TableError::InvalidWidthRange",
        "TableError::RowArity",
        "JsonOutputError::Serialize",
        "JsonOutputError::Write",
    ];

    for variant in public_variants {
        assert!(
            registry.contains(&format!("error = \"{variant}\"")),
            "missing direct invalid fixture for {variant}"
        );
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

    fn text(&self) -> String {
        String::from_utf8(self.bytes()).expect("capture is UTF-8")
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

#[test]
fn explicit_console_presets_cover_stdio_and_injected_writer_onboarding() {
    let theme = Theme::builder("presets").build().expect("theme builds");
    let stdio = StdioOptions::human(theme.clone());
    assert_eq!(stdio.stdout, StdioDestinationOptions::human());
    assert_eq!(stdio.stderr, StdioDestinationOptions::human());
    assert_eq!(
        StdioDestinationOptions::machine_text(),
        StdioDestinationOptions::new(OutputClass::MachineText, ColorChoice::Never)
    );
    assert_eq!(
        StdioDestinationOptions::opaque_bytes(),
        StdioDestinationOptions::new(OutputClass::OpaqueBytes, ColorChoice::Never)
    );
    assert_eq!(
        StdioDestinationOptions::human().with_color(ColorChoice::Always),
        StdioDestinationOptions::new(OutputClass::Human, ColorChoice::Always)
    );

    let terminal = TerminalCapabilities::non_terminal();
    assert!(!terminal.is_terminal);
    assert_eq!(terminal.width, None);
    assert!(!terminal.interactive_cursor);
    let destination = DestinationOptions::non_terminal(OutputClass::Human);
    assert_eq!(
        destination,
        DestinationOptions::new(OutputClass::Human, ColorChoice::Never, terminal)
    );

    let capture = Capture::default();
    let console = Console::with_writers(
        capture.clone(),
        io::sink(),
        ConsoleOptions::non_terminal(OutputClass::Human, OutputClass::Human, theme),
    )
    .expect("non-terminal console");
    console
        .human(Stream::Stdout)
        .expect("human writer")
        .line(&[Span::new(tokens::STATUS_SUCCESS, "ready")])
        .expect("write preset console");
    assert_eq!(capture.text(), "ready\n");
}

#[cfg(feature = "adaptive-tables")]
#[derive(Clone, Default)]
struct CountingCapture {
    bytes: Arc<Mutex<Vec<u8>>>,
    writes: Arc<Mutex<usize>>,
}

#[cfg(feature = "adaptive-tables")]
impl CountingCapture {
    fn text(&self) -> String {
        String::from_utf8(
            self.bytes
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .clone(),
        )
        .expect("counting capture is UTF-8")
    }

    fn write_count(&self) -> usize {
        *self
            .writes
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

#[cfg(feature = "adaptive-tables")]
impl Write for CountingCapture {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        *self
            .writes
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) += 1;
        self.bytes
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

struct FailingWriter;

impl Write for FailingWriter {
    fn write(&mut self, _bytes: &[u8]) -> io::Result<usize> {
        Err(io::Error::new(
            io::ErrorKind::BrokenPipe,
            "injected failure",
        ))
    }

    fn flush(&mut self) -> io::Result<()> {
        Err(io::Error::new(
            io::ErrorKind::BrokenPipe,
            "injected failure",
        ))
    }
}

fn terminal(width: u16, color_depth: ColorDepth) -> TerminalCapabilities {
    TerminalCapabilities {
        is_terminal: true,
        color_depth,
        width: NonZeroU16::new(width),
        interactive_cursor: true,
    }
}

fn pipe(width: Option<u16>) -> TerminalCapabilities {
    TerminalCapabilities {
        is_terminal: false,
        color_depth: ColorDepth::Ansi16,
        width: width.and_then(NonZeroU16::new),
        interactive_cursor: false,
    }
}

fn options(
    stdout_class: OutputClass,
    stderr_class: OutputClass,
    stdout_terminal: TerminalCapabilities,
    stderr_terminal: TerminalCapabilities,
    color: ColorChoice,
) -> ConsoleOptions {
    ConsoleOptions {
        stdout: DestinationOptions {
            output_class: stdout_class,
            color,
            terminal: stdout_terminal,
        },
        stderr: DestinationOptions {
            output_class: stderr_class,
            color,
            terminal: stderr_terminal,
        },
        theme: termosaic::themes::default(),
    }
}

fn captured_console(width: u16, color: ColorChoice) -> (Console, Capture, Capture) {
    let stdout = Capture::default();
    let stderr = Capture::default();
    let console = Console::with_writers(
        stdout.clone(),
        stderr.clone(),
        options(
            OutputClass::Human,
            OutputClass::Human,
            pipe(Some(width)),
            pipe(Some(width)),
            color,
        ),
    )
    .expect("console");
    (console, stdout, stderr)
}

#[test]
fn token_validation_variants_and_ancestry_are_pinned() {
    assert_eq!(TokenId::parse(""), Err(TokenIdError::Empty));
    assert_eq!(
        TokenId::parse("a".repeat(256)),
        Err(TokenIdError::TooLong { length: 256 })
    );
    assert_eq!(
        TokenId::parse("entity..runtime"),
        Err(TokenIdError::EmptySegment { byte_offset: 7 })
    );
    assert!(matches!(
        TokenId::parse("Entity.runtime"),
        Err(TokenIdError::InvalidSegmentStart {
            byte_offset: 0,
            found: 'E'
        })
    ));
    assert!(matches!(
        TokenId::parse("1entity.runtime"),
        Err(TokenIdError::InvalidSegmentStart {
            byte_offset: 0,
            found: '1'
        })
    ));
    assert!(matches!(
        TokenId::parse("entity/runtime"),
        Err(TokenIdError::InvalidCharacter {
            byte_offset: 6,
            found: '/'
        })
    ));
    assert!(matches!(
        TokenId::parse("entity_runtime"),
        Err(TokenIdError::InvalidCharacter {
            byte_offset: 6,
            found: '_'
        })
    ));
    assert!(matches!(
        TokenId::parse("entity\x1b.runtime"),
        Err(TokenIdError::InvalidCharacter {
            byte_offset: 6,
            found: '\x1b'
        })
    ));
    assert_eq!(
        TokenId::parse("entity.runtime-"),
        Err(TokenIdError::TrailingHyphen { byte_offset: 14 })
    );

    let token = TokenId::parse("entity.runtime.example.gpu").expect("valid token");
    assert_eq!(
        token.ancestors().collect::<Vec<_>>(),
        vec![
            "entity.runtime.example.gpu",
            "entity.runtime.example",
            "entity.runtime",
            "entity"
        ]
    );
}

#[test]
fn theme_validation_building_catalog_and_fallback_are_pinned() {
    for invalid in ["", &"a".repeat(65), "Dracula", "solarized_dark", "nord-"] {
        assert!(matches!(
            ThemeName::parse(invalid),
            Err(ThemeError::InvalidName { .. })
        ));
    }
    let custom_token = TokenId::parse("entity.runtime.example.gpu").expect("token");
    let base = termosaic::themes::default();
    let custom_style = TokenStyle::bold(Color::Ansi(AnsiColor::BrightGreen));
    let custom = Theme::inheriting("example", &base)
        .rule(custom_token.clone(), custom_style.clone())
        .expect("new selector")
        .build()
        .expect("theme");
    assert_eq!(custom.resolve(&custom_token), custom_style);
    assert_eq!(
        custom.resolve(&TokenId::parse("entity.runtime.unknown").expect("token")),
        base.resolve(&tokens::ENTITY_RUNTIME)
    );

    assert!(matches!(
        Theme::inheriting("duplicate", &base).rule(tokens::TEXT, TokenStyle::default()),
        Err(ThemeError::DuplicateRule { .. })
    ));
    assert!(matches!(
        Theme::builder("missing").override_rule(tokens::TEXT, TokenStyle::default()),
        Err(ThemeError::MissingOverrideTarget { .. })
    ));
    let catalog = ThemeCatalog::builder()
        .theme(custom.clone())
        .expect("catalog entry")
        .build();
    assert_eq!(
        catalog
            .get(&ThemeName::parse("example").expect("name"))
            .expect("theme")
            .name()
            .as_str(),
        "example"
    );
    assert!(matches!(
        ThemeCatalog::builder()
            .theme(custom.clone())
            .and_then(|builder| builder.theme(custom)),
        Err(ThemeCatalogError::DuplicateTheme { .. })
    ));
    assert!(matches!(
        catalog.get(&ThemeName::parse("absent").expect("name")),
        Err(ThemeCatalogError::ThemeNotFound { .. })
    ));

    let builtins = [
        termosaic::themes::default(),
        termosaic::themes::light(),
        termosaic::themes::high_contrast(),
        termosaic::themes::monochrome(),
        termosaic::themes::dracula(),
        termosaic::themes::nord(),
        termosaic::themes::solarized_dark(),
        termosaic::themes::gruvbox_dark(),
    ];
    assert_eq!(
        builtins
            .iter()
            .map(|theme| theme.name().as_str())
            .collect::<Vec<_>>(),
        vec![
            "default",
            "light",
            "high-contrast",
            "monochrome",
            "dracula",
            "nord",
            "solarized-dark",
            "gruvbox-dark",
        ]
    );
}

#[cfg(feature = "serde")]
#[test]
fn serde_string_interoperability_revalidates_tokens_and_theme_names() {
    let token = TokenId::parse("entity.runtime.example").expect("token");
    let name = ThemeName::parse("example-theme").expect("theme name");
    assert_eq!(
        serde_json::to_string(&token).expect("serialize"),
        "\"entity.runtime.example\""
    );
    assert_eq!(
        serde_json::to_string(&name).expect("serialize"),
        "\"example-theme\""
    );
    assert_eq!(
        serde_json::from_str::<TokenId>("\"entity.runtime.example\"").expect("deserialize"),
        token
    );
    assert_eq!(
        serde_json::from_str::<ThemeName>("\"example-theme\"").expect("deserialize"),
        name
    );
    assert!(serde_json::from_str::<TokenId>("\"Entity\"").is_err());
    assert!(serde_json::from_str::<ThemeName>("\"Example\"").is_err());
}

#[test]
fn human_and_machine_text_safety_are_disjoint() {
    let unsafe_human = "a\x00\x1b[31m\x1b]8;;url\x07\u{0085}\u{202e}\u{2067}z";
    let sanitized = HumanText::sanitize(unsafe_human);
    assert_eq!(
        sanitized.as_str(),
        format!("a{}[31m�]8;;url{}z", "�".repeat(2), "�".repeat(4))
    );
    assert_eq!(HumanText::sanitize(sanitized.as_str()), sanitized);

    let disallowed = (0u32..=0x1f)
        .filter(|code| !matches!(code, 0x09 | 0x0a | 0x0d))
        .chain(0x7f..=0x9f);
    for code_point in disallowed {
        let character = char::from_u32(code_point).expect("valid control scalar");
        assert_eq!(
            MachineText::parse(format!("é{character}")),
            Err(termosaic::TextSafetyError::ControlCharacter {
                byte_offset: 2,
                code_point,
            }),
            "U+{code_point:04X}"
        );
    }
    assert_eq!(
        MachineText::parse("a\tb\nc\rd")
            .expect("allowed structure")
            .as_str(),
        "a\tb\nc\rd"
    );
}

#[test]
fn output_classes_are_capabilities_and_mixed_streams_do_not_leak_policy() {
    let stdout = Capture::default();
    let stderr = Capture::default();
    let console = Console::with_writers(
        stdout.clone(),
        stderr.clone(),
        options(
            OutputClass::MachineText,
            OutputClass::Human,
            terminal(80, ColorDepth::TrueColor),
            terminal(80, ColorDepth::TrueColor),
            ColorChoice::Always,
        ),
    )
    .expect("console");
    assert!(matches!(
        console.human(Stream::Stdout),
        Err(ConsoleError::OutputClassMismatch { .. })
    ));
    console
        .machine_text(Stream::Stdout)
        .expect("machine writer")
        .write_str("{\"status\":\"ok\"}\n")
        .expect("machine output");
    console
        .human(Stream::Stderr)
        .expect("human writer")
        .line(&[Span::new(tokens::STATUS_SUCCESS, "OK")])
        .expect("human output");
    assert_eq!(stdout.text(), "{\"status\":\"ok\"}\n");
    assert!(!stdout.text().contains('\x1b'));
    assert!(stderr.text().contains('\x1b'));
}

#[test]
fn rgb_depth_mapping_and_console_instance_isolation_are_pinned() {
    let rgb = TokenStyle::bold(Color::Rgb {
        red: 255,
        green: 85,
        blue: 85,
        fallback: AnsiColor::BrightRed,
    });
    let token = TokenId::parse("status.error.example").expect("token");
    let theme = Theme::inheriting("rgb-example", &termosaic::themes::default())
        .rule(token.clone(), rgb)
        .expect("rule")
        .build()
        .expect("theme");

    let render = |depth| {
        let stdout = Capture::default();
        let console = Console::with_writers(
            stdout.clone(),
            Capture::default(),
            ConsoleOptions {
                stdout: DestinationOptions {
                    output_class: OutputClass::Human,
                    color: ColorChoice::Always,
                    terminal: terminal(80, depth),
                },
                stderr: DestinationOptions {
                    output_class: OutputClass::Human,
                    color: ColorChoice::Never,
                    terminal: pipe(None),
                },
                theme: theme.clone(),
            },
        )
        .expect("console");
        console
            .human(Stream::Stdout)
            .expect("writer")
            .line(&[Span::new(token.clone(), "failed")])
            .expect("line");
        stdout.text()
    };
    let truecolor = render(ColorDepth::TrueColor);
    let ansi256 = render(ColorDepth::Ansi256);
    let ansi16 = render(ColorDepth::Ansi16);
    assert!(truecolor.contains("38;2;255;85;85"));
    assert!(ansi256.contains("38;5;203"));
    assert!(ansi16.contains("91m"));
    assert!(!ansi16.contains("38;2;") && !ansi16.contains("38;5;"));

    let (plain_console, plain_stdout, _) = captured_console(80, ColorChoice::Never);
    plain_console
        .human(Stream::Stdout)
        .expect("writer")
        .line(&[Span::new(tokens::STATUS_ERROR, "failed")])
        .expect("plain line");
    assert_eq!(plain_stdout.text(), "failed\n");
    assert!(truecolor.contains('\x1b'));
}

#[test]
fn invalid_cursor_capabilities_and_write_failures_are_typed() {
    let invalid = TerminalCapabilities {
        is_terminal: false,
        color_depth: ColorDepth::Ansi16,
        width: None,
        interactive_cursor: true,
    };
    assert!(matches!(
        Console::with_writers(
            Capture::default(),
            Capture::default(),
            options(
                OutputClass::Human,
                OutputClass::Human,
                invalid,
                pipe(None),
                ColorChoice::Never
            )
        ),
        Err(ConsoleError::InvalidTerminalCapabilities {
            stream: Stream::Stdout
        })
    ));

    let console = Console::with_writers(
        FailingWriter,
        Capture::default(),
        options(
            OutputClass::MachineText,
            OutputClass::Human,
            pipe(None),
            pipe(None),
            ColorChoice::Never,
        ),
    )
    .expect("console");
    let error = console
        .machine_text(Stream::Stdout)
        .expect("writer")
        .write_str("safe")
        .expect_err("write fails");
    assert!(matches!(
        error,
        MachineOutputError::Write(ConsoleError::Write {
            stream: Stream::Stdout,
            ..
        })
    ));

    let console = Console::with_writers(
        FailingWriter,
        Capture::default(),
        options(
            OutputClass::MachineText,
            OutputClass::Human,
            pipe(None),
            pipe(None),
            ColorChoice::Never,
        ),
    )
    .expect("console");
    assert!(matches!(
        console
            .machine_text(Stream::Stdout)
            .expect("writer")
            .flush(),
        Err(ConsoleError::Write {
            stream: Stream::Stdout,
            ..
        })
    ));

    let console = Console::with_writers(
        Capture::default(),
        FailingWriter,
        options(
            OutputClass::Human,
            OutputClass::Human,
            pipe(None),
            pipe(None),
            ColorChoice::Never,
        ),
    )
    .expect("console");
    assert!(matches!(
        console
            .human(Stream::Stderr)
            .expect("writer")
            .line(&[Span::new(tokens::STATUS_ERROR, "failed")]),
        Err(ConsoleError::Write {
            stream: Stream::Stderr,
            ..
        })
    ));

    let console = Console::with_writers(
        FailingWriter,
        Capture::default(),
        options(
            OutputClass::OpaqueBytes,
            OutputClass::Human,
            pipe(None),
            pipe(None),
            ColorChoice::Never,
        ),
    )
    .expect("console");
    let mut writer = console.opaque(Stream::Stdout).expect("opaque writer");
    assert!(matches!(
        writer.write_all(b"bytes"),
        Err(ConsoleError::Write {
            stream: Stream::Stdout,
            ..
        })
    ));
    assert!(matches!(
        writer.flush(),
        Err(ConsoleError::Write {
            stream: Stream::Stdout,
            ..
        })
    ));
}

#[test]
fn rejected_machine_text_writes_nothing_and_opaque_bytes_are_exact() {
    let machine = Capture::default();
    let console = Console::with_writers(
        machine.clone(),
        Capture::default(),
        options(
            OutputClass::MachineText,
            OutputClass::Human,
            pipe(None),
            pipe(None),
            ColorChoice::Always,
        ),
    )
    .expect("console");
    assert!(matches!(
        console
            .machine_text(Stream::Stdout)
            .expect("writer")
            .write_str("bad\x1bvalue"),
        Err(MachineOutputError::UnsafeText(
            termosaic::TextSafetyError::ControlCharacter {
                byte_offset: 3,
                code_point: 0x1b
            }
        ))
    ));
    assert!(machine.bytes().is_empty());

    let opaque = Capture::default();
    let console = Console::with_writers(
        opaque.clone(),
        Capture::default(),
        options(
            OutputClass::OpaqueBytes,
            OutputClass::Human,
            pipe(None),
            pipe(None),
            ColorChoice::Always,
        ),
    )
    .expect("console");
    let bytes = b"\x00\x1b\xffraw";
    console
        .opaque(Stream::Stdout)
        .expect("opaque writer")
        .write_all(bytes)
        .expect("write bytes");
    assert_eq!(opaque.bytes(), bytes);
}

#[test]
fn document_layout_root_groups_fill_and_structural_ingestion_are_stable() {
    let (console, stdout, _) = captured_console(12, ColorChoice::Never);
    let grouped = Doc::group(Doc::concat([
        Doc::text("alpha"),
        Doc::line(),
        Doc::text("beta"),
    ]));
    console
        .human(Stream::Stdout)
        .expect("writer")
        .doc(&grouped)
        .expect("doc");
    assert_eq!(stdout.text(), "alpha beta\n");

    let (console, stdout, _) = captured_console(9, ColorChoice::Never);
    console
        .human(Stream::Stdout)
        .expect("writer")
        .doc(&grouped)
        .expect("doc");
    assert_eq!(stdout.text(), "alpha\nbeta\n");

    let (console, stdout, _) = captured_console(7, ColorChoice::Never);
    let root = Doc::concat([
        Doc::text("a"),
        Doc::line(),
        Doc::text("b"),
        Doc::soft_line(),
        Doc::text("c"),
    ]);
    console
        .human(Stream::Stdout)
        .expect("writer")
        .doc(&root)
        .expect("doc");
    assert_eq!(stdout.text(), "a\nb\nc\n");

    let (console, stdout, _) = captured_console(8, ColorChoice::Never);
    console
        .human(Stream::Stdout)
        .expect("writer")
        .doc(&Doc::fill([
            Doc::text("one"),
            Doc::text("two"),
            Doc::text("three"),
        ]))
        .expect("doc");
    assert_eq!(stdout.text(), "one two\nthree\n");

    let (console, stdout, _) = captured_console(80, ColorChoice::Never);
    let prose = Doc::from_text(
        "\r\n  one \t two\r\nthree\r\n\r\n four \r",
        TextLayout::Prose,
    );
    console
        .human(Stream::Stdout)
        .expect("writer")
        .doc(&prose)
        .expect("doc");
    assert_eq!(stdout.text(), "one two three\n\nfour\n");

    let (console, stdout, _) = captured_console(80, ColorChoice::Never);
    let preformatted = Doc::from_text(
        "a\tb\r\n\r\n",
        TextLayout::Preformatted {
            tab_width: NonZeroU8::new(4).expect("nonzero"),
        },
    );
    console
        .human(Stream::Stdout)
        .expect("writer")
        .doc(&preformatted)
        .expect("doc");
    assert_eq!(stdout.text(), "a   b\n\n");
}

#[test]
fn document_writer_empty_trailing_default_width_and_styling_contracts_are_exact() {
    let (console, stdout, _) = captured_console(80, ColorChoice::Never);
    let mut writer = console.human(Stream::Stdout).expect("writer");
    writer
        .doc(&Doc::concat(Vec::<Doc>::new()))
        .expect("empty doc");
    writer
        .doc(&Doc::concat([
            Doc::text("x"),
            Doc::hard_line(),
            Doc::hard_line(),
        ]))
        .expect("trailing hard lines");
    assert_eq!(stdout.text(), "\nx\n\n");

    let stdout = Capture::default();
    let console = Console::with_writers(
        stdout.clone(),
        Capture::default(),
        options(
            OutputClass::Human,
            OutputClass::Human,
            pipe(None),
            pipe(None),
            ColorChoice::Never,
        ),
    )
    .expect("console");
    let default_width_doc = Doc::group(Doc::concat([
        Doc::text("a".repeat(75)),
        Doc::line(),
        Doc::text("b".repeat(10)),
    ]));
    console
        .human(Stream::Stdout)
        .expect("writer")
        .doc(&default_width_doc)
        .expect("default width");
    assert_eq!(
        stdout.text(),
        format!("{}\n{}\n", "a".repeat(75), "b".repeat(10))
    );

    let nested_tokens = Doc::group(Doc::concat([
        Doc::token(tokens::STATUS, Doc::text("status")),
        Doc::line(),
        Doc::token(
            tokens::STATUS_ERROR,
            Doc::token(tokens::ENTITY_IDENTIFIER, Doc::text("failure")),
        ),
    ]));
    let (plain_console, plain_stdout, _) = captured_console(12, ColorChoice::Never);
    plain_console
        .human(Stream::Stdout)
        .expect("writer")
        .doc(&nested_tokens)
        .expect("plain");
    let (styled_console, styled_stdout, _) = captured_console(12, ColorChoice::Always);
    styled_console
        .human(Stream::Stdout)
        .expect("writer")
        .doc(&nested_tokens)
        .expect("styled");
    assert_eq!(
        ::console::strip_ansi_codes(&styled_stdout.text()),
        plain_stdout.text()
    );
}

#[test]
fn fixed_tables_pin_gutters_headers_unicode_and_trailing_bytes() {
    let columns = [
        FixedColumn {
            width: NonZeroU16::new(6).expect("nonzero"),
            alignment: Alignment::Left,
            overflow: Overflow::TruncateMiddle,
        },
        FixedColumn {
            width: NonZeroU16::new(4).expect("nonzero"),
            alignment: Alignment::Right,
            overflow: Overflow::Clip,
        },
    ];
    let mut table = FixedTable::new(columns, FixedTableOptions { gutter_width: 3 }).expect("table");
    table.header([
        Cell::new("MODEL", tokens::STATUS_ERROR),
        Cell::new("N", tokens::STATUS_ERROR),
    ]);
    table.header([
        Cell::new("NAME", tokens::STATUS_ERROR),
        Cell::new("COUNT", tokens::STATUS_ERROR),
    ]);
    table.row([
        Cell::new("模型-registry", tokens::ENTITY_IDENTIFIER),
        Cell::new("12", tokens::DATA_COUNT),
    ]);
    let (console, stdout, _) = captured_console(4, ColorChoice::Never);
    console
        .human(Stream::Stdout)
        .expect("writer")
        .fixed_table(&table)
        .expect("table output");
    let rendered = stdout.text();
    assert_eq!(rendered, "NAME     COUN\n模…try     12\n");
    assert!(rendered.lines().all(|line| !line.ends_with(' ')));

    let (styled_console, styled_stdout, _) = captured_console(4, ColorChoice::Always);
    styled_console
        .human(Stream::Stdout)
        .expect("writer")
        .fixed_table(&table)
        .expect("styled table");
    let styled = styled_stdout.text();
    assert_eq!(::console::strip_ansi_codes(&styled), rendered);
    assert!(
        styled.contains("\x1b[0m   \x1b["),
        "configured gutter must remain outside styled cell runs: {styled:?}"
    );

    assert!(matches!(
        FixedTable::<0>::new([], FixedTableOptions::default()),
        Err(TableError::NoColumns)
    ));
}

#[test]
fn fixed_table_empty_header_gutters_alignment_and_overflow_matrix_is_exact() {
    let one_column = [FixedColumn {
        width: NonZeroU16::new(4).expect("nonzero"),
        alignment: Alignment::Left,
        overflow: Overflow::Clip,
    }];
    let empty = FixedTable::new(one_column, FixedTableOptions::default()).expect("empty table");
    let (console, stdout, _) = captured_console(1, ColorChoice::Never);
    console
        .human(Stream::Stdout)
        .expect("writer")
        .fixed_table(&empty)
        .expect("empty render");
    assert!(stdout.bytes().is_empty());

    let mut header_only =
        FixedTable::new(one_column, FixedTableOptions::default()).expect("header table");
    header_only.header([Cell::new("HEAD", tokens::STATUS_ERROR)]);
    let (console, stdout, _) = captured_console(1, ColorChoice::Never);
    console
        .human(Stream::Stdout)
        .expect("writer")
        .fixed_table(&header_only)
        .expect("header render");
    assert_eq!(stdout.text(), "HEAD\n");

    for (gutter_width, expected) in [(0, "aab\n"), (1, "aa b\n"), (3, "aa   b\n")] {
        let columns = [
            FixedColumn {
                width: NonZeroU16::new(2).expect("nonzero"),
                alignment: Alignment::Left,
                overflow: Overflow::Clip,
            },
            FixedColumn {
                width: NonZeroU16::new(1).expect("nonzero"),
                alignment: Alignment::Left,
                overflow: Overflow::Clip,
            },
        ];
        let mut table =
            FixedTable::new(columns, FixedTableOptions { gutter_width }).expect("table");
        table.row([Cell::new("aa", tokens::TEXT), Cell::new("b", tokens::TEXT)]);
        let (console, stdout, _) = captured_console(1, ColorChoice::Never);
        console
            .human(Stream::Stdout)
            .expect("writer")
            .fixed_table(&table)
            .expect("gutter render");
        assert_eq!(stdout.text(), expected);
    }

    let columns = [
        FixedColumn {
            width: NonZeroU16::new(5).expect("nonzero"),
            alignment: Alignment::Left,
            overflow: Overflow::Clip,
        },
        FixedColumn {
            width: NonZeroU16::new(5).expect("nonzero"),
            alignment: Alignment::Center,
            overflow: Overflow::TruncateEnd,
        },
        FixedColumn {
            width: NonZeroU16::new(5).expect("nonzero"),
            alignment: Alignment::Right,
            overflow: Overflow::TruncateMiddle,
        },
    ];
    let mut table = FixedTable::new(columns, FixedTableOptions { gutter_width: 1 }).expect("table");
    table.row([
        Cell::new("abcdef", tokens::TEXT),
        Cell::new("abcdef", tokens::TEXT),
        Cell::new("abcdef", tokens::TEXT),
    ]);
    table.row([
        Cell::new("e\u{301}", tokens::TEXT),
        Cell::new("👍🏽", tokens::TEXT),
        Cell::new("👩‍💻", tokens::TEXT),
    ]);
    let (console, stdout, _) = captured_console(1, ColorChoice::Never);
    console
        .human(Stream::Stdout)
        .expect("writer")
        .fixed_table(&table)
        .expect("matrix render");
    assert_eq!(
        stdout.text(),
        format!(
            "abcde abcd… ab…ef\né{}👍🏽{}👩‍💻\n",
            " ".repeat(7),
            " ".repeat(5)
        )
    );
}

#[cfg(feature = "json")]
#[test]
fn json_modes_are_byte_stable_and_serialization_errors_are_owned() {
    use serde::ser::Error as _;
    use termosaic::{JsonOutputError, JsonStyle};

    let theme_builders: [fn() -> Theme; 8] = [
        termosaic::themes::default,
        termosaic::themes::light,
        termosaic::themes::high_contrast,
        termosaic::themes::monochrome,
        termosaic::themes::dracula,
        termosaic::themes::nord,
        termosaic::themes::solarized_dark,
        termosaic::themes::gruvbox_dark,
    ];
    let expected = "{\"status\":\"ok\"}\n{\n  \"count\": 2\n}\n{\"line\":3}\n";
    for color in [ColorChoice::Auto, ColorChoice::Always, ColorChoice::Never] {
        for build_theme in theme_builders {
            let theme = build_theme();
            let theme_name = theme.name().as_str().to_owned();
            let output = Capture::default();
            let console = Console::with_writers(
                output.clone(),
                Capture::default(),
                ConsoleOptions {
                    stdout: DestinationOptions {
                        output_class: OutputClass::MachineText,
                        color,
                        terminal: terminal(80, ColorDepth::TrueColor),
                    },
                    stderr: DestinationOptions {
                        output_class: OutputClass::Human,
                        color,
                        terminal: pipe(None),
                    },
                    theme,
                },
            )
            .expect("console");
            let mut writer = console.machine_text(Stream::Stdout).expect("writer");
            writer
                .write_json(&serde_json::json!({"status":"ok"}), JsonStyle::Compact)
                .expect("compact");
            writer
                .write_json(&serde_json::json!({"count":2}), JsonStyle::Pretty)
                .expect("pretty");
            writer
                .write_json_line(&serde_json::json!({"line":3}))
                .expect("JSON line");
            writer
                .write_ndjson(&serde_json::json!({"named":"ndjson"}))
                .expect("named NDJSON line");
            assert_eq!(
                output.text(),
                format!("{expected}{{\"named\":\"ndjson\"}}\n"),
                "JSON bytes changed for color={color:?}, theme={theme_name}"
            );
        }
    }

    struct BadSerialize;
    impl serde::Serialize for BadSerialize {
        fn serialize<S>(&self, _serializer: S) -> Result<S::Ok, S::Error>
        where
            S: serde::Serializer,
        {
            Err(S::Error::custom("deliberate serializer failure"))
        }
    }
    let output = Capture::default();
    let console = Console::with_writers(
        output,
        Capture::default(),
        options(
            OutputClass::MachineText,
            OutputClass::Human,
            pipe(None),
            pipe(None),
            ColorChoice::Never,
        ),
    )
    .expect("console");
    let mut writer = console.machine_text(Stream::Stdout).expect("writer");
    let error = writer
        .write_json(&BadSerialize, JsonStyle::Compact)
        .expect_err("serializer fails");
    assert!(matches!(
        error,
        JsonOutputError::Serialize(ref source)
            if source.message.contains("deliberate serializer failure")
    ));

    let console = Console::with_writers(
        FailingWriter,
        Capture::default(),
        options(
            OutputClass::MachineText,
            OutputClass::Human,
            pipe(None),
            pipe(None),
            ColorChoice::Always,
        ),
    )
    .expect("console");
    let error = console
        .machine_text(Stream::Stdout)
        .expect("writer")
        .write_json_line(&serde_json::json!({"write":"fails"}))
        .expect_err("sink failure");
    assert!(matches!(
        error,
        JsonOutputError::Write(ConsoleError::Write {
            stream: Stream::Stdout,
            ..
        })
    ));
}

#[cfg(feature = "progress")]
#[test]
fn hidden_progress_owns_one_slot_and_drop_releases_it() {
    use termosaic::{ProgressOptions, themes};

    let stderr = Capture::default();
    let console = Console::with_writers(
        Capture::default(),
        stderr.clone(),
        ConsoleOptions {
            stdout: DestinationOptions {
                output_class: OutputClass::Human,
                color: ColorChoice::Never,
                terminal: pipe(None),
            },
            stderr: DestinationOptions {
                output_class: OutputClass::Human,
                color: ColorChoice::Never,
                terminal: pipe(None),
            },
            theme: themes::default(),
        },
    )
    .expect("console");
    let options = ProgressOptions {
        length: Some(10),
        message_token: tokens::PROGRESS,
        message: HumanText::sanitize("working"),
        refresh_hz: NonZeroU8::new(10).expect("nonzero"),
    };
    let handle = console
        .stderr_progress(options.clone())
        .expect("first handle");
    assert!(handle.is_hidden());
    assert!(matches!(
        console.stderr_progress(options.clone()),
        Err(ConsoleError::ProgressAlreadyActive)
    ));
    drop(handle);
    console
        .stderr_progress(options)
        .expect("slot released")
        .clear()
        .expect("clear");
    assert!(stderr.bytes().is_empty());
}

#[cfg(feature = "progress")]
#[test]
fn concurrent_progress_start_reserves_exactly_one_active_slot() {
    use termosaic::ProgressOptions;

    let console = Arc::new(
        Console::with_writers(
            Capture::default(),
            Capture::default(),
            options(
                OutputClass::Human,
                OutputClass::Human,
                pipe(None),
                pipe(None),
                ColorChoice::Never,
            ),
        )
        .expect("console"),
    );
    let options = ProgressOptions {
        length: None,
        message_token: tokens::PROGRESS,
        message: HumanText::sanitize("working"),
        refresh_hz: NonZeroU8::new(10).expect("nonzero"),
    };
    let barrier = Arc::new(Barrier::new(2));
    let threads = (0..2)
        .map(|_| {
            let console = console.clone();
            let options = options.clone();
            let barrier = barrier.clone();
            std::thread::spawn(move || {
                let result = console.stderr_progress(options);
                barrier.wait();
                result
            })
        })
        .collect::<Vec<_>>();
    let results = threads
        .into_iter()
        .map(|thread| thread.join().expect("thread"))
        .collect::<Vec<_>>();
    assert_eq!(results.iter().filter(|result| result.is_ok()).count(), 1);
    assert_eq!(
        results
            .iter()
            .filter(|result| matches!(result, Err(ConsoleError::ProgressAlreadyActive)))
            .count(),
        1
    );
    for handle in results.into_iter().flatten() {
        handle.clear().expect("clear winner");
    }
}

#[cfg(feature = "progress")]
#[test]
fn progress_requires_human_stderr_and_surfaces_adapter_write_failures() {
    use termosaic::ProgressOptions;

    let progress_options = ProgressOptions {
        length: Some(2),
        message_token: tokens::PROGRESS,
        message: HumanText::sanitize("working"),
        refresh_hz: NonZeroU8::new(10).expect("nonzero"),
    };
    let non_human = Console::with_writers(
        Capture::default(),
        Capture::default(),
        options(
            OutputClass::Human,
            OutputClass::MachineText,
            pipe(None),
            pipe(None),
            ColorChoice::Never,
        ),
    )
    .expect("console");
    assert!(matches!(
        non_human.stderr_progress(progress_options.clone()),
        Err(ConsoleError::OutputClassMismatch {
            stream: Stream::Stderr,
            ..
        })
    ));

    let console = Console::with_writers(
        Capture::default(),
        FailingWriter,
        options(
            OutputClass::Human,
            OutputClass::Human,
            pipe(None),
            terminal(80, ColorDepth::Ansi16),
            ColorChoice::Never,
        ),
    )
    .expect("console");
    assert!(matches!(
        console.stderr_progress(progress_options),
        Err(ConsoleError::Write {
            stream: Stream::Stderr,
            source,
        }) if source.kind() == io::ErrorKind::BrokenPipe
    ));
}

#[cfg(feature = "progress")]
#[test]
fn visible_progress_and_multiline_diagnostics_share_the_injected_stderr_sink() {
    use termosaic::ProgressOptions;

    let stderr = Capture::default();
    let console = Console::with_writers(
        Capture::default(),
        stderr.clone(),
        options(
            OutputClass::Human,
            OutputClass::Human,
            pipe(None),
            terminal(40, ColorDepth::Ansi16),
            ColorChoice::Never,
        ),
    )
    .expect("console");
    let progress = console
        .stderr_progress(ProgressOptions {
            length: Some(2),
            message_token: tokens::PROGRESS,
            message: HumanText::sanitize("working"),
            refresh_hz: NonZeroU8::new(20).expect("nonzero"),
        })
        .expect("progress");
    console
        .human(Stream::Stderr)
        .expect("writer")
        .doc(&Doc::concat([
            Doc::text("first diagnostic"),
            Doc::hard_line(),
            Doc::text("second diagnostic"),
        ]))
        .expect("diagnostic");
    progress
        .finish(tokens::STATUS_SUCCESS, "done")
        .expect("finish");

    let rendered = stderr.text();
    let plain = ::console::strip_ansi_codes(&rendered);
    assert!(plain.contains("first diagnostic\nsecond diagnostic\n"));
    assert!(plain.contains("done"));
}

#[cfg(feature = "adaptive-tables")]
#[test]
fn adaptive_tables_validate_shape_and_render_borderlessly() {
    use termosaic::{AdaptiveColumn, AdaptiveTable};

    let columns = vec![
        AdaptiveColumn {
            min_width: NonZeroU16::new(3).expect("nonzero"),
            max_width: NonZeroU16::new(8).expect("nonzero"),
            alignment: Alignment::Left,
        },
        AdaptiveColumn {
            min_width: NonZeroU16::new(2).expect("nonzero"),
            max_width: NonZeroU16::new(5).expect("nonzero"),
            alignment: Alignment::Right,
        },
    ];
    let mut table =
        AdaptiveTable::new(columns, NonZeroU16::new(20).expect("nonzero")).expect("table");
    assert!(matches!(
        table.row(vec![Cell::new("only", tokens::TEXT)]),
        Err(TableError::RowArity {
            expected: 2,
            actual: 1
        })
    ));
    table
        .header(vec![
            Cell::new("name", tokens::TEXT),
            Cell::new("n", tokens::TEXT),
        ])
        .expect("header");
    table
        .row(vec![
            Cell::new("long model name", tokens::ENTITY_IDENTIFIER),
            Cell::new("2", tokens::DATA_COUNT),
        ])
        .expect("row");
    let (console, stdout, _) = captured_console(14, ColorChoice::Never);
    console
        .human(Stream::Stdout)
        .expect("writer")
        .adaptive_table(&table)
        .expect("render");
    let rendered = stdout.text();
    assert_eq!(rendered, "name     n\nlong     2\nmodel\nname\n");
    assert!(!rendered.contains(['│', '─', '┌', '┐']));
    assert!(rendered.ends_with('\n'));
    assert!(rendered.lines().all(|line| !line.ends_with(' ')));

    let (styled_console, styled_stdout, _) = captured_console(14, ColorChoice::Always);
    styled_console
        .human(Stream::Stdout)
        .expect("writer")
        .adaptive_table(&table)
        .expect("styled render");
    assert_eq!(
        ::console::strip_ansi_codes(&styled_stdout.text()),
        rendered,
        "styling must not change adaptive width allocation or wrapping"
    );
}

#[cfg(feature = "adaptive-tables")]
#[test]
fn adaptive_public_narrow_wide_fallback_and_empty_bytes_are_exact() {
    use termosaic::{AdaptiveColumn, AdaptiveTable};

    let columns = vec![
        AdaptiveColumn {
            min_width: NonZeroU16::new(2).expect("nonzero"),
            max_width: NonZeroU16::new(20).expect("nonzero"),
            alignment: Alignment::Left,
        },
        AdaptiveColumn {
            min_width: NonZeroU16::new(1).expect("nonzero"),
            max_width: NonZeroU16::new(5).expect("nonzero"),
            alignment: Alignment::Right,
        },
    ];
    let empty = AdaptiveTable::new(
        columns.clone(),
        NonZeroU16::new(12).expect("nonzero fallback"),
    )
    .expect("empty table");
    let (console, stdout, _) = captured_console(8, ColorChoice::Never);
    console
        .human(Stream::Stdout)
        .expect("writer")
        .adaptive_table(&empty)
        .expect("empty render");
    assert!(stdout.bytes().is_empty());

    let mut table =
        AdaptiveTable::new(columns, NonZeroU16::new(12).expect("nonzero fallback")).expect("table");
    table
        .header(vec![
            Cell::new("name", tokens::TEXT),
            Cell::new("n", tokens::TEXT),
        ])
        .expect("header");
    table
        .row(vec![
            Cell::new("alpha beta", tokens::ENTITY_IDENTIFIER),
            Cell::new("2", tokens::DATA_COUNT),
        ])
        .expect("first row");
    table
        .row(vec![
            Cell::new("gamma", tokens::ENTITY_IDENTIFIER),
            Cell::new("10", tokens::DATA_COUNT),
        ])
        .expect("second row");

    let render = |capabilities: TerminalCapabilities| {
        let stdout = Capture::default();
        let console = Console::with_writers(
            stdout.clone(),
            Capture::default(),
            options(
                OutputClass::Human,
                OutputClass::Human,
                capabilities,
                pipe(None),
                ColorChoice::Never,
            ),
        )
        .expect("console");
        console
            .human(Stream::Stdout)
            .expect("writer")
            .adaptive_table(&table)
            .expect("render");
        stdout.text()
    };
    assert_eq!(
        render(terminal(8, ColorDepth::Ansi16)),
        "name   n\nalpha  2\nbeta\ngamma 10\n"
    );
    assert_eq!(
        render(terminal(30, ColorDepth::Ansi16)),
        "name        n\nalpha beta  2\ngamma      10\n"
    );
    assert_eq!(render(pipe(None)), "name   n\nalpha  2\nbeta\ngamma 10\n");
}

#[cfg(feature = "adaptive-tables")]
#[test]
fn adaptive_header_tokens_are_overridden_and_the_render_is_one_sink_write() {
    use termosaic::{AdaptiveColumn, AdaptiveTable};

    let theme = Theme::inheriting("adaptive-evidence", &termosaic::themes::default())
        .override_rule(
            tokens::TABLE_HEADER,
            TokenStyle::foreground(Color::Ansi(AnsiColor::Green)),
        )
        .and_then(|builder| {
            builder.override_rule(
                tokens::STATUS_ERROR,
                TokenStyle::foreground(Color::Ansi(AnsiColor::BrightRed)),
            )
        })
        .and_then(termosaic::ThemeBuilder::build)
        .expect("evidence theme");
    let columns = vec![
        AdaptiveColumn {
            min_width: NonZeroU16::new(4).expect("nonzero"),
            max_width: NonZeroU16::new(8).expect("nonzero"),
            alignment: Alignment::Left,
        },
        AdaptiveColumn {
            min_width: NonZeroU16::new(1).expect("nonzero"),
            max_width: NonZeroU16::new(4).expect("nonzero"),
            alignment: Alignment::Right,
        },
    ];
    let mut table =
        AdaptiveTable::new(columns, NonZeroU16::new(14).expect("nonzero")).expect("table");
    table
        .header(vec![
            Cell::new("name", tokens::STATUS_ERROR),
            Cell::new("n", tokens::STATUS_ERROR),
        ])
        .expect("header");
    table
        .row(vec![
            Cell::new("failed", tokens::STATUS_ERROR),
            Cell::new("1", tokens::DATA_COUNT),
        ])
        .expect("row");

    let stdout = CountingCapture::default();
    let console = Console::with_writers(
        stdout.clone(),
        Capture::default(),
        ConsoleOptions {
            stdout: DestinationOptions {
                output_class: OutputClass::Human,
                color: ColorChoice::Always,
                terminal: terminal(14, ColorDepth::Ansi16),
            },
            stderr: DestinationOptions {
                output_class: OutputClass::Human,
                color: ColorChoice::Never,
                terminal: pipe(None),
            },
            theme,
        },
    )
    .expect("console");
    console
        .human(Stream::Stdout)
        .expect("writer")
        .adaptive_table(&table)
        .expect("adaptive render");

    assert_eq!(stdout.write_count(), 1, "one complete adaptive sink write");
    let rendered = stdout.text();
    let mut lines = rendered.lines();
    let header = lines.next().expect("header line");
    let row = lines.next().expect("row line");
    assert!(
        header.contains("\u{1b}[32m"),
        "header did not use table.header: {header:?}"
    );
    assert!(
        !header.contains("\u{1b}[91m"),
        "caller header token leaked through override: {header:?}"
    );
    assert!(
        row.contains("\u{1b}[91m"),
        "row token was not preserved: {row:?}"
    );
}

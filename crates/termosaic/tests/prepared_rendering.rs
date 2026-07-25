use std::io::{self, Write};
use std::num::NonZeroU16;
use std::sync::{Arc, Mutex};

use static_assertions::assert_impl_all;
use termosaic::{
    AnsiColor, AttrValue, Color, ColorChoice, ColorDepth, Console, ConsoleOptions,
    DestinationOptions, Doc, HumanLayoutError, HumanLayoutOptions, HumanRenderError, HumanWriter,
    MachineTextWriter, OpaqueWriter, OutputClass, Stream, StyleAttr, TerminalCapabilities, Theme,
    TokenStyle, tokens,
};

const ANSI_COLORS: [AnsiColor; 16] = [
    AnsiColor::Black,
    AnsiColor::Red,
    AnsiColor::Green,
    AnsiColor::Yellow,
    AnsiColor::Blue,
    AnsiColor::Magenta,
    AnsiColor::Cyan,
    AnsiColor::White,
    AnsiColor::BrightBlack,
    AnsiColor::BrightRed,
    AnsiColor::BrightGreen,
    AnsiColor::BrightYellow,
    AnsiColor::BrightBlue,
    AnsiColor::BrightMagenta,
    AnsiColor::BrightCyan,
    AnsiColor::BrightWhite,
];

const RGB_VECTORS: [(u8, u8, u8); 9] = [
    (0, 0, 0),
    (255, 255, 255),
    (95, 135, 175),
    (8, 8, 8),
    (91, 91, 91),
    (92, 92, 92),
    (4, 4, 4),
    (255, 0, 0),
    (254, 254, 254),
];

#[derive(Clone, Default)]
struct Sink {
    state: Arc<Mutex<SinkState>>,
    maximum_write: usize,
}

#[derive(Default)]
struct SinkState {
    bytes: Vec<u8>,
    writes: usize,
}

impl Sink {
    fn short(maximum_write: usize) -> Self {
        Self {
            state: Arc::default(),
            maximum_write,
        }
    }

    fn snapshot(&self) -> (Vec<u8>, usize) {
        let state = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        (state.bytes.clone(), state.writes)
    }
}

impl Write for Sink {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let length = if self.maximum_write == 0 {
            bytes.len()
        } else {
            bytes.len().min(self.maximum_write)
        };
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        state.writes += 1;
        state.bytes.extend_from_slice(&bytes[..length]);
        Ok(length)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn destination(width: u16, depth: ColorDepth, color: ColorChoice) -> DestinationOptions {
    DestinationOptions {
        output_class: OutputClass::Human,
        color,
        terminal: TerminalCapabilities {
            is_terminal: color != ColorChoice::Never,
            color_depth: depth,
            width: NonZeroU16::new(width),
            interactive_cursor: false,
        },
    }
}

fn console_with(sink: Sink, width: u16, depth: ColorDepth, theme: Theme) -> Console {
    let human = destination(width, depth, ColorChoice::Always);
    Console::with_writers(
        sink,
        io::sink(),
        ConsoleOptions {
            stdout: human,
            stderr: human,
            theme,
        },
    )
    .expect("valid console")
}

fn styled_theme() -> Theme {
    Theme::builder("prepared-test")
        .rule(
            tokens::TEXT_LABEL,
            TokenStyle {
                foreground: Some(Color::Ansi(AnsiColor::BrightCyan)),
                bold: true,
                dim: false,
                underline: true,
                ..TokenStyle::default()
            },
        )
        .unwrap()
        .build()
        .unwrap()
}

fn document() -> Doc {
    Doc::group(Doc::concat([
        Doc::token(tokens::TEXT_LABEL, Doc::text("alpha")),
        Doc::token(tokens::TEXT_LABEL, Doc::text("+beta")),
        Doc::line(),
        Doc::nest(2, Doc::text("gamma")),
    ]))
}

fn render_style(style: TokenStyle, depth: ColorDepth) -> Vec<u8> {
    let sink = Sink::default();
    let theme = Theme::builder("style-matrix")
        .rule(tokens::TEXT_LABEL, style)
        .unwrap()
        .build()
        .unwrap();
    let console = console_with(sink.clone(), 80, depth, theme);
    console
        .human(Stream::Stdout)
        .unwrap()
        .doc(&Doc::token(tokens::TEXT_LABEL, Doc::text("x")))
        .unwrap();
    sink.snapshot().0
}

fn oracle_attributes(mut style: console::Style, mask: u8) -> console::Style {
    if mask & 1 != 0 {
        style = style.bold();
    }
    if mask & 2 != 0 {
        style = style.dim();
    }
    if mask & 4 != 0 {
        style = style.underlined();
    }
    style.force_styling(true)
}

fn oracle_ansi(color: AnsiColor, mask: u8) -> Vec<u8> {
    let (color, bright) = match color {
        AnsiColor::Black => (console::Color::Black, None),
        AnsiColor::Red => (console::Color::Red, None),
        AnsiColor::Green => (console::Color::Green, None),
        AnsiColor::Yellow => (console::Color::Yellow, None),
        AnsiColor::Blue => (console::Color::Blue, None),
        AnsiColor::Magenta => (console::Color::Magenta, None),
        AnsiColor::Cyan => (console::Color::Cyan, None),
        AnsiColor::White => (console::Color::White, None),
        AnsiColor::BrightBlack => (console::Color::Black, Some(90)),
        AnsiColor::BrightRed => (console::Color::Red, Some(91)),
        AnsiColor::BrightGreen => (console::Color::Green, Some(92)),
        AnsiColor::BrightYellow => (console::Color::Yellow, Some(93)),
        AnsiColor::BrightBlue => (console::Color::Blue, Some(94)),
        AnsiColor::BrightMagenta => (console::Color::Magenta, Some(95)),
        AnsiColor::BrightCyan => (console::Color::Cyan, Some(96)),
        AnsiColor::BrightWhite => (console::Color::White, Some(97)),
    };
    let style = console::Style::new().fg(color);
    let inner = oracle_attributes(style, mask).apply_to("x").to_string();
    match bright {
        // `console` has no bright colors, so it is an oracle for the normal
        // color and the attributes only. The aixterm code is Termosaic's own
        // contract: it follows the normal fallback it overrides, so that
        // terminals ignoring 90-97 keep the fallback. That ordering is asserted
        // directly by the unit tests in `src/render.rs`; here it is applied to
        // the oracle's output so the rest of the matrix stays independent.
        Some(code) => {
            let fallback_end = inner.find('m').expect("leading SGR sequence") + 1;
            let (fallback, rest) = inner.split_at(fallback_end);
            format!("{fallback}\x1b[{code}m{rest}\x1b[0m\n").into_bytes()
        }
        None => format!("{inner}\n").into_bytes(),
    }
}

fn oracle_rgb(red: u8, green: u8, blue: u8, depth: ColorDepth, mask: u8) -> Vec<u8> {
    let style = match depth {
        ColorDepth::TrueColor => console::Style::new().true_color(red, green, blue),
        ColorDepth::Ansi256 => {
            let fixture = include_str!("fixtures/console-color-quantization.toml");
            let parsed: toml::Value = toml::from_str(fixture).unwrap();
            let cases = parsed["case"].as_array().unwrap();
            let index = cases
                .iter()
                .find(|case| {
                    case["red"].as_integer() == Some(i64::from(red))
                        && case["green"].as_integer() == Some(i64::from(green))
                        && case["blue"].as_integer() == Some(i64::from(blue))
                })
                .and_then(|case| case["expected_index"].as_integer())
                .expect("RGB vector exists in the independent fixture");
            console::Style::new().color256(u8::try_from(index).unwrap())
        }
        ColorDepth::Ansi16 => console::Style::new().red(),
    };
    format!("{}\n", oracle_attributes(style, mask).apply_to("x")).into_bytes()
}

#[test]
fn public_writer_traits_and_document_debug_opacity_are_preserved() {
    assert_impl_all!(Console: Send, Sync);
    assert_impl_all!(HumanWriter: Send, Sync);
    assert_impl_all!(MachineTextWriter: Send, Sync);
    assert_impl_all!(OpaqueWriter: Send, Sync);

    let debug = format!("{:?}", document());
    assert!(!debug.to_ascii_lowercase().contains("laidout"));
    assert!(!debug.contains("0x"));
}

#[test]
fn backend_owned_attributes_do_not_change_ansi_document_bytes() {
    let style = TokenStyle::default().with_attr(
        StyleAttr::from_static("ratatui.reversed"),
        AttrValue::Flag(true),
    );
    assert_eq!(render_style(style, ColorDepth::TrueColor), b"x\n");
}

#[test]
fn innermost_token_alone_controls_the_ansi_run() {
    let theme = Theme::builder("innermost-token")
        .rule(
            tokens::STATUS,
            TokenStyle {
                foreground: Some(Color::Ansi(AnsiColor::BrightRed)),
                bold: true,
                dim: false,
                underline: false,
                ..TokenStyle::default()
            },
        )
        .unwrap()
        .rule(
            tokens::ENTITY_IDENTIFIER,
            TokenStyle {
                foreground: Some(Color::Ansi(AnsiColor::BrightGreen)),
                bold: false,
                dim: false,
                underline: true,
                ..TokenStyle::default()
            },
        )
        .unwrap()
        .build()
        .unwrap();
    let render = |doc| {
        let sink = Sink::default();
        console_with(sink.clone(), 80, ColorDepth::Ansi16, theme.clone())
            .human(Stream::Stdout)
            .unwrap()
            .doc(&doc)
            .unwrap();
        sink.snapshot().0
    };
    let inner = Doc::token(tokens::ENTITY_IDENTIFIER, Doc::text("value"));
    let nested = Doc::token(tokens::STATUS, inner.clone());
    assert_eq!(render(nested), render(inner));
}

#[test]
fn complete_direct_ansi_style_matrix_matches_console_0_16_4() {
    let fixture: toml::Value =
        toml::from_str(include_str!("fixtures/console-ansi-style-matrix.toml")).unwrap();
    assert_eq!(fixture["oracle_package"].as_str(), Some("console"));
    assert_eq!(fixture["oracle_version"].as_str(), Some("0.16.4"));

    for depth in [
        ColorDepth::Ansi16,
        ColorDepth::Ansi256,
        ColorDepth::TrueColor,
    ] {
        for color in ANSI_COLORS {
            for mask in 0..8u8 {
                let style = TokenStyle {
                    foreground: Some(Color::Ansi(color)),
                    bold: mask & 1 != 0,
                    dim: mask & 2 != 0,
                    underline: mask & 4 != 0,
                    ..TokenStyle::default()
                };
                assert_eq!(
                    render_style(style, depth),
                    oracle_ansi(color, mask),
                    "ANSI {color:?}, {depth:?}, mask {mask}"
                );
            }
        }

        for (index, (red, green, blue)) in RGB_VECTORS.into_iter().enumerate() {
            let fallback = ANSI_COLORS[index % 8];
            for mask in 0..8u8 {
                let style = TokenStyle {
                    foreground: Some(Color::Rgb {
                        red,
                        green,
                        blue,
                        fallback,
                    }),
                    bold: mask & 1 != 0,
                    dim: mask & 2 != 0,
                    underline: mask & 4 != 0,
                    ..TokenStyle::default()
                };
                let expected = match depth {
                    ColorDepth::Ansi16 => oracle_ansi(fallback, mask),
                    _ => oracle_rgb(red, green, blue, depth, mask),
                };
                assert_eq!(
                    render_style(style, depth),
                    expected,
                    "RGB ({red}, {green}, {blue}), {depth:?}, mask {mask}"
                );
            }
        }
    }
}

#[test]
fn warm_freeze_release_and_regrow_preserve_bytes_for_both_strategies() {
    for options in [HumanLayoutOptions::fast(), HumanLayoutOptions::exact()] {
        let sink = Sink::default();
        let console = console_with(sink.clone(), 8, ColorDepth::Ansi16, styled_theme());
        let mut writer = console.human(Stream::Stdout).unwrap();
        let prepared = document().prepare().unwrap();

        let capacity = writer.warm_rendering(&prepared, options).unwrap();
        assert_eq!(sink.snapshot(), (Vec::new(), 0), "warming must not write");
        assert_eq!(capacity, writer.rendering_capacity());

        writer.doc_strict(&prepared, options).unwrap();
        let (first, writes) = sink.snapshot();
        assert_eq!(writes, 1, "one document has one logical sink handoff");
        assert_eq!(
            first,
            b"\x1b[36m\x1b[96m\x1b[1m\x1b[4malpha+beta\x1b[0m\x1b[0m\ngamma\n"
        );

        writer.release_rendering_capacity();
        assert_eq!(writer.rendering_capacity(), Default::default());
        let error = writer.doc_strict(&prepared, options).unwrap_err();
        assert!(matches!(
            error,
            HumanRenderError::Layout(HumanLayoutError::WorkspaceExhausted { .. })
        ));
        assert_eq!(sink.snapshot().1, 1, "pre-write failure must not hand off");

        writer.doc_prepared(&prepared, options).unwrap();
        assert_ne!(writer.rendering_capacity(), Default::default());
        assert_eq!(sink.snapshot().1, 2);
    }
}

#[test]
fn exact_honors_penalties_while_fast_uses_the_preferred_branch() {
    let doc = Doc::choice(
        Doc::penalize(10, Doc::text("preferred")),
        Doc::text("cheaper"),
    );
    let prepared = doc.prepare().unwrap();

    for (options, expected) in [
        (HumanLayoutOptions::fast(), b"preferred\n".as_slice()),
        (HumanLayoutOptions::exact(), b"cheaper\n".as_slice()),
    ] {
        let sink = Sink::default();
        let console = console_with(
            sink.clone(),
            80,
            ColorDepth::Ansi16,
            Theme::builder("plain").build().unwrap(),
        );
        let mut writer = console.human(Stream::Stdout).unwrap();
        writer.doc_prepared(&prepared, options).unwrap();
        assert_eq!(sink.snapshot().0, expected);
    }
}

#[test]
fn one_handoff_remains_complete_when_the_underlying_sink_short_writes() {
    let sink = Sink::short(2);
    let console = console_with(
        sink.clone(),
        80,
        ColorDepth::Ansi16,
        Theme::builder("plain").build().unwrap(),
    );
    console
        .human(Stream::Stdout)
        .unwrap()
        .doc(&Doc::text("short-write"))
        .unwrap();
    let (bytes, writes) = sink.snapshot();
    assert_eq!(bytes, b"short-write\n");
    assert!(writes > 1, "Write::write_all must retry a short writer");
}

#[test]
fn one_less_ansi_capacity_fails_before_destination_handoff_and_is_reusable() {
    let sink = Sink::default();
    let console = console_with(sink.clone(), 8, ColorDepth::Ansi16, styled_theme());
    let mut writer = console.human(Stream::Stdout).unwrap();
    let prepared = document().prepare().unwrap();
    let options = HumanLayoutOptions::exact();
    let mut capacity = writer.warm_rendering(&prepared, options).unwrap();
    capacity.ansi_bytes -= 1;
    writer.release_rendering_capacity();
    writer.reserve_rendering(capacity).unwrap();

    let error = writer.doc_strict(&prepared, options).unwrap_err();
    assert!(matches!(
        error,
        HumanRenderError::Layout(HumanLayoutError::WorkspaceExhausted {
            resource: termosaic::HumanWorkspaceResource::AnsiBytes,
            ..
        })
    ));
    assert_eq!(sink.snapshot(), (Vec::new(), 0));

    writer.doc_prepared(&prepared, options).unwrap();
    assert_eq!(sink.snapshot().1, 1);
}

use std::io::{self, Write};
use std::num::{NonZeroU8, NonZeroU16};
use std::sync::{Arc, Mutex};

use termosaic::{
    ColorChoice, ColorDepth, ComponentError, Console, ConsoleOptions, DestinationOptions, Doc,
    List, OutputClass, Stream, TerminalCapabilities,
};

#[derive(Clone, Default)]
struct Capture(Arc<Mutex<Vec<u8>>>);

impl Capture {
    fn text(&self) -> String {
        String::from_utf8(
            self.0
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .clone(),
        )
        .expect("captured output is UTF-8")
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

fn render(doc: &Doc, width: u16) -> String {
    let capture = Capture::default();
    let destination = DestinationOptions {
        output_class: OutputClass::Human,
        color: ColorChoice::Never,
        terminal: TerminalCapabilities {
            is_terminal: false,
            color_depth: ColorDepth::Ansi16,
            width: NonZeroU16::new(width),
            interactive_cursor: false,
        },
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
    .expect("formatter test console");
    console
        .human(Stream::Stdout)
        .expect("human writer")
        .doc(doc)
        .expect("render formatter document");
    capture.text()
}

#[test]
fn word_wrapping_collapses_horizontal_space_and_preserves_explicit_lines() {
    let doc = termosaic::formatters::word_wrapped("alpha  beta\r\nthird\n\nlast\n");
    assert_eq!(render(&doc, 80), "alpha beta\nthird\n\nlast\n");
    assert_eq!(render(&doc, 7), "alpha\nbeta\nthird\n\nlast\n");

    assert_eq!(
        render(&termosaic::formatters::word_wrapped("界\u{2003}面"), 80),
        "界 面\n"
    );
    assert_eq!(render(&termosaic::formatters::word_wrapped(""), 80), "\n");
}

#[test]
fn fixed_width_and_line_helpers_preserve_structure_and_expand_tabs() {
    let tab_width = NonZeroU8::new(4).expect("nonzero tab width");
    let doc = termosaic::formatters::fixed_width_with_tab_width("a\t界\r\nx\tz\n", tab_width);
    assert_eq!(render(&doc, 80), "a   界\nx   z\n");
    assert_eq!(
        render(&termosaic::formatters::fixed_width("abcdef"), 3),
        "abcdef\n"
    );

    let lines = termosaic::formatters::lines_with_tab_width("a\tb\n\n", tab_width);
    assert_eq!(lines.len(), 3);
    assert_eq!(render(&Doc::join(Doc::hard_line(), lines), 80), "a   b\n\n");

    let words = termosaic::formatters::words(" α\tbeta  γ ");
    assert_eq!(render(&Doc::fill(words), 80), "α beta γ\n");
    assert!(termosaic::formatters::lines("").is_empty());
    assert!(termosaic::formatters::words("").is_empty());
}

#[test]
fn ordered_list_overflow_is_reported_before_a_document_is_returned() {
    let error = List::ordered([Doc::text("first"), Doc::text("second")])
        .start(u64::MAX)
        .into_doc()
        .expect_err("second ordinal exceeds u64");
    assert_eq!(
        error,
        ComponentError::OrderedListIndexOverflow {
            start: u64::MAX,
            index: 1,
        }
    );
}

#[cfg(feature = "json")]
mod json {
    use std::io;
    use std::num::NonZeroU16;

    use serde::ser::Error as _;
    use termosaic::formatters::json::{JsonFormatError, Pretty, ndjson, ndjson_records, pretty};
    use termosaic::{
        AnsiColor, Color, ColorChoice, ColorDepth, Console, ConsoleOptions, DestinationOptions,
        OutputClass, Stream, TerminalCapabilities, Theme, TokenStyle, tokens,
    };

    use super::{Capture, render};

    #[test]
    fn pretty_json_is_adaptive_valid_and_configurable() {
        let value = serde_json::json!({
            "message": "hello",
            "values": [1, true, null]
        });
        let wide = render(&pretty(&value).expect("pretty JSON"), 80);
        assert_eq!(
            wide,
            "{\"message\": \"hello\", \"values\": [1, true, null]}\n"
        );
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(wide.trim_end()).expect("valid wide JSON"),
            value
        );

        let narrow = render(
            &Pretty::new()
                .indent(4)
                .format(&value)
                .expect("custom pretty JSON"),
            12,
        );
        assert!(narrow.contains("\n    \"message\""));
        assert!(narrow.contains("\n        \"hello\""));
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(narrow.trim_end())
                .expect("valid narrow JSON"),
            value
        );
    }

    #[test]
    fn ndjson_is_compact_complete_and_machine_validated() {
        let one = ndjson(&serde_json::json!({"status": "ok"})).expect("one record");
        assert_eq!(one.as_str(), "{\"status\":\"ok\"}\n");

        let records = ndjson_records([serde_json::json!({"id": 1}), serde_json::json!({"id": 2})])
            .expect("multiple records");
        assert_eq!(records.as_str(), "{\"id\":1}\n{\"id\":2}\n");
        for line in records.as_str().lines() {
            serde_json::from_str::<serde_json::Value>(line).expect("valid NDJSON record");
        }

        assert_eq!(
            ndjson_records(Vec::<serde_json::Value>::new())
                .expect("empty record set")
                .as_str(),
            ""
        );
    }

    #[test]
    fn pretty_json_carries_native_property_and_value_tokens() {
        let theme = Theme::builder("json-token-proof")
            .rule(
                tokens::SYNTAX_PROPERTY,
                TokenStyle::foreground(Color::Ansi(AnsiColor::Red)),
            )
            .expect("property rule")
            .rule(
                tokens::SYNTAX_STRING,
                TokenStyle::foreground(Color::Ansi(AnsiColor::Green)),
            )
            .expect("string rule")
            .build()
            .expect("theme");
        let capture = Capture::default();
        let destination = DestinationOptions {
            output_class: OutputClass::Human,
            color: ColorChoice::Always,
            terminal: TerminalCapabilities {
                is_terminal: true,
                color_depth: ColorDepth::Ansi16,
                width: NonZeroU16::new(80),
                interactive_cursor: false,
            },
        };
        let console = Console::with_writers(
            capture.clone(),
            io::sink(),
            ConsoleOptions {
                stdout: destination,
                stderr: destination,
                theme,
            },
        )
        .expect("semantic JSON console");
        console
            .human(Stream::Stdout)
            .expect("human writer")
            .doc(&pretty(&serde_json::json!({"key": "value"})).expect("pretty JSON"))
            .expect("render semantic JSON");
        assert_eq!(
            capture.text(),
            "{\u{1b}[31m\"key\"\u{1b}[0m: \u{1b}[32m\"value\"\u{1b}[0m}\n"
        );
    }

    #[test]
    fn formatter_errors_are_concrete_and_preserve_machine_safety() {
        struct BadSerialize;
        impl serde::Serialize for BadSerialize {
            fn serialize<S>(&self, _serializer: S) -> Result<S::Ok, S::Error>
            where
                S: serde::Serializer,
            {
                Err(S::Error::custom("deliberate formatter failure"))
            }
        }

        assert!(matches!(
            pretty(&BadSerialize),
            Err(JsonFormatError::Serialize { ref message })
                if message.contains("deliberate formatter failure")
        ));
        assert!(matches!(
            ndjson("\u{85}"),
            Err(JsonFormatError::UnsafeMachineText(
                termosaic::TextSafetyError::ControlCharacter {
                    byte_offset: 1,
                    code_point: 0x85,
                }
            ))
        ));
    }
}

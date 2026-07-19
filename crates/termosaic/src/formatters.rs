//! Ready-made semantic formatters for common terminal content.

use std::borrow::Cow;
use std::num::NonZeroU8;

use crate::{Doc, TextLayout};

const DEFAULT_TAB_WIDTH: NonZeroU8 = match NonZeroU8::new(4) {
    Some(width) => width,
    None => panic!("default tab width must be nonzero"),
};

/// Build prose whose horizontal whitespace may become line breaks.
///
/// Horizontal whitespace is collapsed. Explicit line boundaries, including
/// blank and trailing lines, remain hard boundaries.
pub fn word_wrapped(content: impl AsRef<str>) -> Doc {
    let normalized = normalize_line_endings(content.as_ref());
    if normalized.is_empty() {
        return Doc::empty();
    }

    let lines = normalized
        .split('\n')
        .map(|line| Doc::fill(words(line)))
        .collect::<Vec<_>>();
    Doc::join(Doc::hard_line(), lines)
}

/// Build fixed-width text using a four-column tab policy.
///
/// Horizontal spacing and explicit lines are preserved; tabs are expanded to
/// the next configured tab stop before layout.
pub fn fixed_width(content: impl AsRef<str>) -> Doc {
    fixed_width_with_tab_width(content, DEFAULT_TAB_WIDTH)
}

/// Build fixed-width text with an explicit tab width.
pub fn fixed_width_with_tab_width(content: impl AsRef<str>, tab_width: NonZeroU8) -> Doc {
    Doc::from_text(content, TextLayout::Preformatted { tab_width })
}

/// Split text into fixed-width line documents without line separators.
///
/// Empty interior and trailing lines are retained. Empty input has no lines.
pub fn lines(content: impl AsRef<str>) -> Vec<Doc> {
    lines_with_tab_width(content, DEFAULT_TAB_WIDTH)
}

/// Split text into fixed-width line documents using an explicit tab width.
pub fn lines_with_tab_width(content: impl AsRef<str>, tab_width: NonZeroU8) -> Vec<Doc> {
    let normalized = normalize_line_endings(content.as_ref());
    if normalized.is_empty() {
        return Vec::new();
    }
    normalized
        .split('\n')
        .map(|line| fixed_width_with_tab_width(line, tab_width))
        .collect()
}

/// Split one text fragment into Unicode-whitespace-delimited word documents.
pub fn words(content: impl AsRef<str>) -> Vec<Doc> {
    content.as_ref().split_whitespace().map(Doc::text).collect()
}

fn normalize_line_endings(value: &str) -> Cow<'_, str> {
    if !value.contains('\r') {
        return Cow::Borrowed(value);
    }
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
    Cow::Owned(normalized)
}

#[cfg(feature = "json")]
pub mod json {
    use serde::Serialize;
    use serde_json::Value;

    use crate::{Doc, MachineText, TextSafetyError, tokens};

    /// Adaptive semantic JSON formatter.
    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    pub struct Pretty {
        indent: u16,
    }

    impl Default for Pretty {
        fn default() -> Self {
            Self { indent: 2 }
        }
    }

    impl Pretty {
        pub const fn new() -> Self {
            Self { indent: 2 }
        }

        pub const fn indent(mut self, indent: u16) -> Self {
            self.indent = indent;
            self
        }

        pub const fn configured_indent(self) -> u16 {
            self.indent
        }

        /// Serialize a value into an adaptive, semantically tokenized document.
        pub fn format<T: Serialize + ?Sized>(self, value: &T) -> Result<Doc, JsonFormatError> {
            let value = serde_json::to_value(value).map_err(serialization_error)?;
            Ok(Doc::tokens(
                [tokens::SYNTAX_CODE, tokens::LANGUAGE_JSON],
                value_doc(&value, self.indent),
            ))
        }
    }

    /// Format a serializable value as adaptive semantic JSON.
    pub fn pretty<T: Serialize + ?Sized>(value: &T) -> Result<Doc, JsonFormatError> {
        Pretty::default().format(value)
    }

    /// Serialize one compact newline-delimited JSON record.
    pub fn ndjson<T: Serialize + ?Sized>(value: &T) -> Result<MachineText, JsonFormatError> {
        let mut encoded = serde_json::to_string(value).map_err(serialization_error)?;
        encoded.push('\n');
        machine_text(encoded)
    }

    /// Serialize multiple compact newline-delimited JSON records.
    pub fn ndjson_records<I>(records: I) -> Result<MachineText, JsonFormatError>
    where
        I: IntoIterator,
        I::Item: Serialize,
    {
        let mut encoded = String::new();
        for record in records {
            let record = serde_json::to_string(&record).map_err(serialization_error)?;
            encoded.push_str(&record);
            encoded.push('\n');
        }
        machine_text(encoded)
    }

    #[derive(Clone, Debug, Eq, PartialEq, thiserror::Error)]
    pub enum JsonFormatError {
        #[error("failed to serialize JSON: {message}")]
        Serialize { message: String },
        #[error("serialized NDJSON is not valid machine text: {0}")]
        UnsafeMachineText(TextSafetyError),
    }

    fn serialization_error(error: serde_json::Error) -> JsonFormatError {
        JsonFormatError::Serialize {
            message: error.to_string(),
        }
    }

    fn machine_text(encoded: String) -> Result<MachineText, JsonFormatError> {
        MachineText::parse(encoded).map_err(JsonFormatError::UnsafeMachineText)
    }

    fn value_doc(value: &Value, indent: u16) -> Doc {
        match value {
            Value::Null => atom(tokens::DATA_NULL, tokens::SYNTAX_CONSTANT, "null"),
            Value::Bool(value) => atom(
                tokens::DATA_BOOLEAN,
                tokens::SYNTAX_BOOLEAN,
                if *value { "true" } else { "false" },
            ),
            Value::Number(value) => atom(
                tokens::DATA_NUMBER,
                tokens::SYNTAX_NUMBER,
                value.to_string(),
            ),
            Value::String(value) => atom(
                tokens::DATA_STRING,
                tokens::SYNTAX_STRING,
                serde_json::to_string(value).expect("JSON strings always serialize"),
            ),
            Value::Array(values) => {
                let values = values.iter().map(|value| value_doc(value, indent));
                delimited("[", "]", values, indent)
            }
            Value::Object(values) => {
                let entries = values.iter().map(|(key, value)| {
                    let key = atom(
                        tokens::DATA_STRING,
                        tokens::SYNTAX_PROPERTY,
                        serde_json::to_string(key).expect("JSON object keys always serialize"),
                    );
                    Doc::concat([
                        key,
                        punctuation(tokens::SYNTAX_PUNCTUATION_DELIMITER, ":"),
                        Doc::nest(indent, Doc::concat([Doc::line(), value_doc(value, indent)])),
                    ])
                });
                delimited("{", "}", entries, indent)
            }
        }
    }

    fn atom(
        data_token: crate::TokenId,
        syntax_token: crate::TokenId,
        text: impl AsRef<str>,
    ) -> Doc {
        Doc::tokens([tokens::DATA, data_token, syntax_token], Doc::text(text))
    }

    fn delimited(
        open: &'static str,
        close: &'static str,
        values: impl IntoIterator<Item = Doc>,
        indent: u16,
    ) -> Doc {
        let values = values.into_iter().collect::<Vec<_>>();
        let open = punctuation(tokens::SYNTAX_PUNCTUATION_BRACKET, open);
        let close = punctuation(tokens::SYNTAX_PUNCTUATION_BRACKET, close);
        if values.is_empty() {
            return Doc::concat([open, close]);
        }
        let separator = Doc::concat([
            punctuation(tokens::SYNTAX_PUNCTUATION_DELIMITER, ","),
            Doc::line(),
        ]);
        let body = Doc::join(separator, values);
        Doc::group(Doc::concat([
            open,
            Doc::nest(indent, Doc::concat([Doc::soft_line(), body])),
            Doc::soft_line(),
            close,
        ]))
    }

    fn punctuation(token: crate::TokenId, text: &'static str) -> Doc {
        Doc::token_text(token, text)
    }
}

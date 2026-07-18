use std::borrow::Borrow;
use std::borrow::Cow;
use std::fmt;

/// A validated hierarchical semantic token identifier.
#[derive(Clone, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct TokenId(Cow<'static, str>);

impl TokenId {
    /// Construct a token identifier from a static string, failing at compile time
    /// when the literal violates the token grammar.
    pub const fn from_static(value: &'static str) -> Self {
        if !valid_static_token(value) {
            panic!("invalid static console token identifier");
        }
        Self(Cow::Borrowed(value))
    }

    pub fn parse(value: impl Into<String>) -> Result<Self, TokenIdError> {
        let value = value.into();
        validate_token(&value)?;
        Ok(Self(Cow::Owned(value)))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Iterate from the full token to its least-specific ancestor.
    pub fn ancestors(&self) -> TokenAncestors<'_> {
        TokenAncestors {
            value: self.as_str(),
            next_end: Some(self.as_str().len()),
        }
    }
}

impl fmt::Debug for TokenId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_tuple("TokenId")
            .field(&self.as_str())
            .finish()
    }
}

impl fmt::Display for TokenId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

impl Borrow<str> for TokenId {
    fn borrow(&self) -> &str {
        self.as_str()
    }
}

/// Iterator returned by [`TokenId::ancestors`].
pub struct TokenAncestors<'a> {
    value: &'a str,
    next_end: Option<usize>,
}

impl<'a> Iterator for TokenAncestors<'a> {
    type Item = &'a str;

    fn next(&mut self) -> Option<Self::Item> {
        let end = self.next_end?;
        let current = &self.value[..end];
        self.next_end = current.rfind('.');
        Some(current)
    }
}

#[derive(Clone, Debug, Eq, PartialEq, thiserror::Error)]
pub enum TokenIdError {
    #[error("token identifier is empty")]
    Empty,
    #[error("token identifier is {length} bytes; maximum is 255")]
    TooLong { length: usize },
    #[error("token identifier has an empty segment at byte {byte_offset}")]
    EmptySegment { byte_offset: usize },
    #[error("token segment starts with {found:?} at byte {byte_offset}")]
    InvalidSegmentStart { byte_offset: usize, found: char },
    #[error("token identifier contains {found:?} at byte {byte_offset}")]
    InvalidCharacter { byte_offset: usize, found: char },
    #[error("token segment ends with a hyphen at byte {byte_offset}")]
    TrailingHyphen { byte_offset: usize },
}

fn validate_token(value: &str) -> Result<(), TokenIdError> {
    if value.is_empty() {
        return Err(TokenIdError::Empty);
    }
    if value.len() > 255 {
        return Err(TokenIdError::TooLong {
            length: value.len(),
        });
    }

    let bytes = value.as_bytes();
    let mut segment_start = 0usize;
    for (offset, character) in value.char_indices() {
        if character == '.' {
            if offset == segment_start {
                return Err(TokenIdError::EmptySegment {
                    byte_offset: offset,
                });
            }
            if bytes[offset - 1] == b'-' {
                return Err(TokenIdError::TrailingHyphen {
                    byte_offset: offset - 1,
                });
            }
            segment_start = offset + 1;
            continue;
        }

        if offset == segment_start {
            if !character.is_ascii_lowercase() {
                return Err(TokenIdError::InvalidSegmentStart {
                    byte_offset: offset,
                    found: character,
                });
            }
        } else if !(character.is_ascii_lowercase()
            || character.is_ascii_digit()
            || character == '-')
        {
            return Err(TokenIdError::InvalidCharacter {
                byte_offset: offset,
                found: character,
            });
        }
    }

    if segment_start == value.len() {
        return Err(TokenIdError::EmptySegment {
            byte_offset: value.len(),
        });
    }
    if bytes.last() == Some(&b'-') {
        return Err(TokenIdError::TrailingHyphen {
            byte_offset: value.len() - 1,
        });
    }
    Ok(())
}

const fn valid_static_token(value: &str) -> bool {
    let bytes = value.as_bytes();
    if bytes.is_empty() || bytes.len() > 255 {
        return false;
    }
    let mut index = 0usize;
    let mut segment_start = true;
    let mut previous_hyphen = false;
    while index < bytes.len() {
        let byte = bytes[index];
        if byte == b'.' {
            if segment_start || previous_hyphen {
                return false;
            }
            segment_start = true;
            previous_hyphen = false;
        } else if segment_start {
            if !(byte >= b'a' && byte <= b'z') {
                return false;
            }
            segment_start = false;
            previous_hyphen = false;
        } else if (byte >= b'a' && byte <= b'z') || (byte >= b'0' && byte <= b'9') {
            previous_hyphen = false;
        } else if byte == b'-' {
            previous_hyphen = true;
        } else {
            return false;
        }
        index += 1;
    }
    !segment_start && !previous_hyphen
}

#[cfg(feature = "serde")]
impl serde::Serialize for TokenId {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        serializer.serialize_str(self.as_str())
    }
}

#[cfg(feature = "serde")]
impl<'de> serde::Deserialize<'de> for TokenId {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let value = <String as serde::Deserialize>::deserialize(deserializer)?;
        Self::parse(value).map_err(serde::de::Error::custom)
    }
}

/// Standard semantic token vocabulary.
pub mod tokens {
    use super::TokenId;

    pub const TEXT: TokenId = TokenId::from_static("text");
    pub const TEXT_HEADING: TokenId = TokenId::from_static("text.heading");
    pub const TEXT_SUBHEADING: TokenId = TokenId::from_static("text.subheading");
    pub const TEXT_EMPHASIS: TokenId = TokenId::from_static("text.emphasis");
    pub const TEXT_LINK: TokenId = TokenId::from_static("text.link");
    pub const TEXT_LABEL: TokenId = TokenId::from_static("text.label");
    pub const TEXT_MUTED: TokenId = TokenId::from_static("text.muted");
    pub const TABLE_HEADER: TokenId = TokenId::from_static("table.header");
    pub const SYNTAX_CODE: TokenId = TokenId::from_static("syntax.code");
    pub const SYNTAX_KEYWORD: TokenId = TokenId::from_static("syntax.keyword");
    pub const SYNTAX_COMMENT: TokenId = TokenId::from_static("syntax.comment");
    pub const PROMPT: TokenId = TokenId::from_static("prompt");
    pub const ENTITY: TokenId = TokenId::from_static("entity");
    pub const ENTITY_IDENTIFIER: TokenId = TokenId::from_static("entity.identifier");
    pub const ENTITY_PATH: TokenId = TokenId::from_static("entity.path");
    pub const ENTITY_REVISION: TokenId = TokenId::from_static("entity.revision");
    pub const ENTITY_CAPABILITY: TokenId = TokenId::from_static("entity.capability");
    pub const ENTITY_RUNTIME: TokenId = TokenId::from_static("entity.runtime");
    pub const ENTITY_PROFILE: TokenId = TokenId::from_static("entity.profile");
    pub const DATA_FORMAT: TokenId = TokenId::from_static("data.format");
    pub const DATA_NUMBER: TokenId = TokenId::from_static("data.number");
    pub const DATA_COUNT: TokenId = TokenId::from_static("data.count");
    pub const DATA_SIZE: TokenId = TokenId::from_static("data.size");
    pub const DATA_DURATION: TokenId = TokenId::from_static("data.duration");
    pub const STATUS: TokenId = TokenId::from_static("status");
    pub const STATUS_SUCCESS: TokenId = TokenId::from_static("status.success");
    pub const STATUS_INFO: TokenId = TokenId::from_static("status.info");
    pub const STATUS_WARNING: TokenId = TokenId::from_static("status.warning");
    pub const STATUS_ERROR: TokenId = TokenId::from_static("status.error");
    pub const PROGRESS: TokenId = TokenId::from_static("progress");
}

//! Ingest unstructured text into the document algebra.
//!
//! Each inter-token whitespace run is a choice between preserving the run
//! and breaking the line. Physical newlines remain hard boundaries, and
//! leading indentation is preserved as a classified text run. [`Doc::align`]
//! makes reflowed lines return to the source line's content column.

use crate::doc::{measured_columns, Doc, TagId, TextError, WidthMode};
use crate::tags;
use std::borrow::Cow;
use std::num::NonZeroU8;

use unicode_linebreak::linebreaks;
use unicode_segmentation::UnicodeSegmentation;

/// Optional wrapping boundaries for [`from_text_wrapped`]. Physical lines
/// and their leading indentation are preserved by every mode.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub enum WrapMode {
    /// Wrap only at runs of ASCII spaces, including expanded tabs.
    #[default]
    Whitespace,
    /// Use Unicode line break opportunities at extended grapheme boundaries.
    /// Useful for CJK text, punctuation, and zero-width break hints.
    Unicode,
    /// Allow a break between any two extended graphemes. A single cluster
    /// wider than the available measure is emitted intact.
    Grapheme,
    /// Preserve every physical line, allowing horizontal overflow.
    NoWrap,
}

/// Policy for normalizing raw text into measured document runs.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct IngestOptions {
    /// Unicode display-width policy for emitted text runs.
    pub width_mode: WidthMode,
    /// Distance between tab stops while normalizing source text.
    pub tab_width: NonZeroU8,
}

impl Default for IngestOptions {
    fn default() -> Self {
        Self {
            width_mode: WidthMode::Narrow,
            tab_width: NonZeroU8::new(8).expect("eight is nonzero"),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
/// Semantic class assigned to a run produced by text ingestion.
pub enum TextKind {
    /// An alphanumeric or identifier-like run.
    Word,
    /// One punctuation or symbol grapheme.
    Symbol,
    /// Horizontal space within a source line.
    Whitespace,
    /// Leading horizontal space on a source line.
    Indent,
    /// A selected reflow opportunity, including generated indentation.
    Newline,
}

impl TextKind {
    /// Map this class to the corresponding built-in numeric tag.
    pub const fn built_in_tag(self) -> TagId {
        match self {
            Self::Word => tags::WORD,
            Self::Symbol => tags::SYMBOL,
            Self::Whitespace => tags::WHITESPACE,
            Self::Indent => tags::INDENT,
            Self::Newline => tags::NEWLINE,
        }
    }
}

fn is_word_char(ch: char, previous: Option<char>) -> bool {
    ch.is_alphanumeric()
        || ch == '_'
        || ((ch == '\'' || ch == '\u{2019}') && previous.is_some_and(char::is_alphabetic))
}

fn classified<A>(
    kind: TextKind,
    value: &str,
    width_mode: WidthMode,
    annotation: &mut impl FnMut(TextKind) -> A,
) -> Result<Doc<A>, TextError> {
    Ok(Doc::annotate(
        annotation(kind),
        Doc::try_text_with(value, width_mode)?,
    ))
}

/// Whether a grapheme terminates a physical line in Laidout.
pub fn hard_break(value: &str) -> bool {
    matches!(
        value,
        "\n" | "\r" | "\r\n" | "\u{85}" | "\u{2028}" | "\u{2029}"
    )
}

// UAX #14, Unicode 15. The pair table uses the conservative LB25 pairs
// even outside numbers and applies LB30 to all opening punctuation. Look
// through marks only at candidate punctuation, never per character in a word.
fn contextual_break(input: &str, end: usize) -> bool {
    use unicode_linebreak::{break_property, BreakClass::*};
    use unicode_width::UnicodeWidthChar;

    let Some(&next) = input.as_bytes().get(end) else {
        return false;
    };
    if next.is_ascii() && !matches!(next, b'0'..=b'9' | b'%' | b'$' | b'(' | b'[' | b'{') {
        return false;
    }
    let class = |ch: char| break_property(ch as u32);
    let mut after = input[end..].chars();
    let ch = after.next().unwrap();
    let right = class(ch);
    if !matches!(right, Numeric | Prefix | Postfix | OpenPunctuation) {
        return false;
    }
    let mut before = input[..end].chars().rev().map(class).peekable();
    // LB14 and LB15 can prohibit breaks across a space after opening
    // punctuation. A combining mark *following* a space is its own base.
    if matches!(before.peek(), Some(ZeroWidthJoiner | Space)) {
        return false;
    }
    let mut significant = before.filter(|c| !matches!(c, CombiningMark | ZeroWidthJoiner));
    let left = significant.next().unwrap_or(Alphabetic);
    match (left, right) {
        (Symbol | InfixSeparator, Numeric)
        | (ClosePunctuation | CloseParenthesis, Prefix | Postfix) => {
            significant.find(|c| !matches!(c, Symbol | InfixSeparator)) != Some(Numeric)
        }
        (Prefix | Postfix, OpenPunctuation) => {
            after
                .map(class)
                .find(|c| !matches!(c, CombiningMark | ZeroWidthJoiner))
                != Some(Numeric)
        }
        (
            Alphabetic | HebrewLetter | Numeric | Ambiguous | Unknown | ComplexContext | Space
            | ZeroWidthSpace | Mandatory | NextLine | CarriageReturn | LineFeed,
            OpenPunctuation,
        ) => ch.width() == Some(2) || ch == '\u{ff62}',
        _ => false,
    }
}

/// Scan extended graphemes, yielding the starting byte, source slice and
/// whether a discretionary break can follow. Physical breaks are separate
/// (see [`hard_break`]). Runs of ASCII spaces and tabs stay together.
pub fn segments(input: &str, wrap: WrapMode) -> impl Iterator<Item = (usize, &str, bool)> {
    let mut opportunities = (wrap == WrapMode::Unicode).then(|| linebreaks(input).peekable());
    let mut unicode = (!input.is_ascii()).then(|| input.grapheme_indices(true));
    let mut index = 0;
    let mut clusters = std::iter::from_fn(move || {
        if let Some(unicode) = &mut unicode {
            return unicode.next();
        }
        let start = index;
        let byte = *input.as_bytes().get(index)?;
        index += 1;
        if byte == b'\r' && input.as_bytes().get(index) == Some(&b'\n') {
            index += 1;
        }
        Some((start, &input[start..index]))
    })
    .peekable();
    std::iter::from_fn(move || {
        let (start, cluster) = clusters.next()?;
        let end = start + cluster.len();
        let next = clusters.peek().map(|(_, value)| *value);
        // Discard any line opportunities internal to an extended grapheme.
        let boundary = match &mut opportunities {
            Some(breaks) => {
                while breaks.next_if(|(offset, _)| *offset < end).is_some() {}
                let allowed = breaks.next_if(|(offset, _)| *offset == end).is_some();
                (allowed || cluster == "\t" || contextual_break(input, end))
                    && next.is_some_and(|s| !hard_break(s))
            }
            None => match wrap {
                WrapMode::Whitespace => matches!(cluster, " " | "\t"),
                WrapMode::Grapheme => next.is_some_and(|s| !hard_break(s)),
                WrapMode::NoWrap => false,
                WrapMode::Unicode => unreachable!(),
            },
        };
        Some((
            start,
            cluster,
            boundary && !matches!(input.as_bytes().get(end), Some(b' ' | b'\t')),
        ))
    })
}

fn content_doc<A>(
    content: &str,
    width_mode: WidthMode,
    wrap: WrapMode,
    annotation: &mut impl FnMut(TextKind) -> A,
) -> Result<Doc<A>, TextError> {
    let mut docs = Vec::new();
    let mut previous = None;
    let mut start = 0;
    let mut graphemes = segments(content, wrap).peekable();
    while let Some((offset, cluster, can_break)) = graphemes.next() {
        let ch = cluster.chars().next().expect("nonempty grapheme");
        let kind = if cluster == " " {
            TextKind::Whitespace
        } else if is_word_char(ch, previous) {
            TextKind::Word
        } else {
            TextKind::Symbol
        };
        previous = Some(ch);
        let end = offset + cluster.len();
        let space = kind == TextKind::Whitespace;
        let continues = graphemes.peek().is_some_and(|&(_, value, _)| match kind {
            TextKind::Word => is_word_char(value.chars().next().unwrap(), previous),
            TextKind::Whitespace => value == " ",
            _ => false,
        });
        if !can_break && continues {
            continue;
        }
        let run = classified(kind, &content[start..end], width_mode, annotation)?;
        if can_break && space {
            docs.push(Doc::choice(
                run,
                Doc::annotate(annotation(TextKind::Newline), Doc::line()),
            ));
        } else {
            docs.push(run);
            if can_break {
                docs.push(Doc::choice(
                    Doc::empty(),
                    Doc::annotate(annotation(TextKind::Newline), Doc::soft_line()),
                ));
            }
        }
        start = end;
    }
    Ok(Doc::concat(docs))
}

fn line_doc<A>(
    source_line: &str,
    width_mode: WidthMode,
    wrap: WrapMode,
    annotation: &mut impl FnMut(TextKind) -> A,
) -> Result<Doc<A>, TextError> {
    let indent_end = source_line
        .grapheme_indices(true)
        .find_map(|(index, cluster)| (cluster != " ").then_some(index))
        .unwrap_or(source_line.len());
    let (leading, content) = source_line.split_at(indent_end);
    let indent = if leading.is_empty() {
        None
    } else {
        Some(classified(
            TextKind::Indent,
            leading,
            width_mode,
            annotation,
        )?)
    };
    let body = Doc::align(content_doc(content, width_mode, wrap, annotation)?);
    Ok(match indent {
        Some(indent) => Doc::concat([indent, body]),
        None => body,
    })
}

// Tabs depend on the source column, even if a later solve reflows the line.
// Measure disjoint slices between stops rather than every prefix. Plain input
// can be classified directly without constructing a normalized copy.
fn normalize(input: &str, options: IngestOptions) -> Result<Cow<'_, str>, TextError> {
    let mut output = String::new();
    let mut copied = 0;
    let mut chunk = 0;
    let mut columns = 0u32;
    let mut chars = input.char_indices().peekable();
    while let Some((byte_offset, character)) = chars.next() {
        match character {
            '\n' | '\r' | '\u{85}' | '\u{2028}' | '\u{2029}' | '\t' => {}
            _ if character.is_control() => {
                return Err(TextError::ControlCharacter {
                    character,
                    byte_offset,
                });
            }
            _ => continue,
        }
        let end = byte_offset + character.len_utf8();
        if character == '\t' {
            let width =
                measured_columns(&input[chunk..byte_offset], options.width_mode, byte_offset)?;
            columns = columns
                .checked_add(width)
                .ok_or(TextError::DisplayWidthOverflow { byte_offset })?;
            let tab = u32::from(options.tab_width.get());
            let spaces = tab - columns % tab;
            columns = columns
                .checked_add(spaces)
                .ok_or(TextError::DisplayWidthOverflow { byte_offset })?;
            output.push_str(&input[copied..byte_offset]);
            output.extend(std::iter::repeat_n(' ', spaces as usize));
            copied = end;
            chunk = end;
        } else {
            columns = 0;
            chunk = end;
            if character != '\n' {
                output.push_str(&input[copied..byte_offset]);
                output.push('\n');
                if character == '\r' && chars.next_if(|(_, ch)| *ch == '\n').is_some() {
                    chunk += 1;
                }
                copied = chunk;
            }
        }
    }
    if copied == 0 {
        Ok(Cow::Borrowed(input))
    } else {
        output.push_str(&input[copied..]);
        Ok(Cow::Owned(output))
    }
}

/// Convert arbitrary text into a reflowable document.
///
/// Wide layouts reproduce normalized input. CRLF, CR, NEL, and Unicode line
/// and paragraph separators become LF. Tabs expand to source-line tab stops.
/// Narrow layouts can replace runs of ASCII spaces with a line break.
pub fn from_text(input: &str) -> Result<Doc, TextError> {
    from_text_with(input, IngestOptions::default())
}

/// Convert arbitrary text under an explicit width and tab-stop policy.
pub fn from_text_with(input: &str, options: IngestOptions) -> Result<Doc, TextError> {
    from_text_wrapped(input, options, WrapMode::Whitespace)
}

/// Convert arbitrary text with an explicit wrap policy and built-in tags.
///
/// ```
/// use laidout::{from_text_wrapped, IngestOptions, RenderOptions, Renderer, WrapMode};
/// let doc = from_text_wrapped("東京大阪", IngestOptions::default(), WrapMode::Unicode)?;
/// let options = RenderOptions::fast(4u32.try_into()?);
/// assert_eq!(Renderer::new().render(&doc, options)?.text(), "東京\n大阪");
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
pub fn from_text_wrapped(
    input: &str,
    options: IngestOptions,
    wrap: WrapMode,
) -> Result<Doc, TextError> {
    from_text_wrapped_with_annotations(input, options, wrap, TextKind::built_in_tag)
}

/// Convert arbitrary text while choosing the annotation type for classified runs.
///
/// The callback is invoked for every emitted semantic run. It need not return
/// values implementing `Eq` or `Hash`.
pub fn from_text_with_annotations<A>(
    input: &str,
    options: IngestOptions,
    annotation: impl FnMut(TextKind) -> A,
) -> Result<Doc<A>, TextError> {
    from_text_wrapped_with_annotations(input, options, WrapMode::Whitespace, annotation)
}

/// Classify extended graphemes with application-owned annotations, preserving
/// hard line boundaries. The callback runs at construction, never at paint time.
/// Unicode opportunities preserve the source bytes except for breaking spaces
/// and normalization. No dictionary segmentation or hyphenation is performed.
pub fn from_text_wrapped_with_annotations<A>(
    input: &str,
    options: IngestOptions,
    wrap: WrapMode,
    mut annotation: impl FnMut(TextKind) -> A,
) -> Result<Doc<A>, TextError> {
    if input.is_empty() {
        return Ok(Doc::empty());
    }
    let normalized = normalize(input, options)?;
    let mut docs = Vec::new();
    for (index, source_line) in normalized.split('\n').enumerate() {
        if index > 0 {
            docs.push(Doc::hard_line());
        }
        docs.push(line_doc(
            source_line,
            options.width_mode,
            wrap,
            &mut annotation,
        )?);
    }
    Ok(Doc::concat(docs))
}

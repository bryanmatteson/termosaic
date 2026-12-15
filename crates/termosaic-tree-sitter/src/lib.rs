#![doc = include_str!("../README.md")]

use std::num::NonZeroU8;
use std::sync::Arc;
use std::sync::atomic::AtomicUsize;

use termosaic::{Doc, TokenId, tokens};
use tree_sitter::{Language, Node, QueryError, Tree};
use tree_sitter_highlight::{Highlight, HighlightConfiguration, HighlightEvent, Highlighter};
use unicode_width::UnicodeWidthStr;

pub use tree_sitter;
pub use tree_sitter_highlight;

#[derive(Clone, Debug, Eq, PartialEq)]
struct CaptureMapping {
    name: String,
    tokens: Box<[TokenId]>,
}

#[derive(Debug, Eq, PartialEq)]
struct CaptureMapData {
    entries: Box<[CaptureMapping]>,
}

/// Ordered Tree-sitter highlight names and their Termosaic semantic tokens.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CaptureMap(Arc<CaptureMapData>);

impl CaptureMap {
    pub fn builder() -> CaptureMapBuilder {
        CaptureMapBuilder::default()
    }

    /// Common Tree-sitter capture names mapped to Termosaic's native syntax vocabulary.
    pub fn standard() -> Self {
        let mut builder = CaptureMapBuilder::default();
        for (name, token) in standard_captures() {
            builder.push_static(name, token);
        }
        builder.build()
    }

    pub fn entries(&self) -> impl ExactSizeIterator<Item = (&str, &[TokenId])> {
        self.0
            .entries
            .iter()
            .map(|entry| (entry.name.as_str(), entry.tokens.as_ref()))
    }

    pub fn customize(&self) -> CaptureMapBuilder {
        CaptureMapBuilder {
            entries: self.0.entries.to_vec(),
        }
    }

    /// Whether two maps assign the same ordered capture names and token stacks.
    ///
    /// Tree-sitter highlight indices are positional, so injection-compatible
    /// maps must match in both content and order. Independently constructed
    /// equivalent maps are compatible.
    pub fn is_compatible_with(&self, other: &Self) -> bool {
        self == other
    }

    fn configure(&self, configuration: &mut HighlightConfiguration) {
        let names = self
            .0
            .entries
            .iter()
            .map(|entry| entry.name.as_str())
            .collect::<Vec<_>>();
        configuration.configure(&names);
    }

    fn tokens(&self, highlight: Highlight) -> Option<&[TokenId]> {
        self.0
            .entries
            .get(highlight.0)
            .map(|entry| entry.tokens.as_ref())
    }
}

#[derive(Default)]
pub struct CaptureMapBuilder {
    entries: Vec<CaptureMapping>,
}

impl CaptureMapBuilder {
    pub fn capture(
        mut self,
        name: impl Into<String>,
        tokens: impl IntoIterator<Item = TokenId>,
    ) -> Result<Self, CaptureMapError> {
        self.insert(name, tokens)?;
        Ok(self)
    }

    pub fn insert(
        &mut self,
        name: impl Into<String>,
        tokens: impl IntoIterator<Item = TokenId>,
    ) -> Result<&mut Self, CaptureMapError> {
        let name = name.into();
        if name.is_empty() {
            return Err(CaptureMapError::EmptyName);
        }
        if self.entries.iter().any(|entry| entry.name == name) {
            return Err(CaptureMapError::DuplicateName { name });
        }
        let tokens = tokens.into_iter().collect::<Vec<_>>().into_boxed_slice();
        if tokens.is_empty() {
            return Err(CaptureMapError::NoTokens { name });
        }
        self.entries.push(CaptureMapping { name, tokens });
        Ok(self)
    }

    pub fn build(self) -> CaptureMap {
        CaptureMap(Arc::new(CaptureMapData {
            entries: self.entries.into_boxed_slice(),
        }))
    }

    pub fn replace(
        &mut self,
        name: &str,
        tokens: impl IntoIterator<Item = TokenId>,
    ) -> Result<&mut Self, CaptureMapError> {
        let Some(entry) = self.entries.iter_mut().find(|entry| entry.name == name) else {
            return Err(CaptureMapError::UnknownName {
                name: name.to_owned(),
            });
        };
        let tokens = tokens.into_iter().collect::<Vec<_>>().into_boxed_slice();
        if tokens.is_empty() {
            return Err(CaptureMapError::NoTokens {
                name: name.to_owned(),
            });
        }
        entry.tokens = tokens;
        Ok(self)
    }

    /// Inserts or replaces one capture mapping.
    ///
    /// Applies application overrides and language-specific additions through
    /// one operation.
    pub fn set(
        &mut self,
        name: impl Into<String>,
        tokens: impl IntoIterator<Item = TokenId>,
    ) -> Result<&mut Self, CaptureMapError> {
        let name = name.into();
        if name.is_empty() {
            return Err(CaptureMapError::EmptyName);
        }
        let tokens = tokens.into_iter().collect::<Vec<_>>().into_boxed_slice();
        if tokens.is_empty() {
            return Err(CaptureMapError::NoTokens { name });
        }
        if let Some(entry) = self.entries.iter_mut().find(|entry| entry.name == name) {
            entry.tokens = tokens;
        } else {
            self.entries.push(CaptureMapping { name, tokens });
        }
        Ok(self)
    }

    pub fn remove(&mut self, name: &str) -> Result<&mut Self, CaptureMapError> {
        let Some(index) = self.entries.iter().position(|entry| entry.name == name) else {
            return Err(CaptureMapError::UnknownName {
                name: name.to_owned(),
            });
        };
        self.entries.remove(index);
        Ok(self)
    }

    fn push_static(&mut self, name: &'static str, token: TokenId) {
        self.entries.push(CaptureMapping {
            name: name.to_owned(),
            tokens: Box::new([token]),
        });
    }
}

#[derive(Clone, Debug, Eq, PartialEq, thiserror::Error)]
pub enum CaptureMapError {
    #[error("Tree-sitter capture name is empty")]
    EmptyName,
    #[error("Tree-sitter capture {name:?} is already mapped")]
    DuplicateName { name: String },
    #[error("Tree-sitter capture {name:?} has no semantic tokens")]
    NoTokens { name: String },
    #[error("Tree-sitter capture {name:?} is not mapped")]
    UnknownName { name: String },
}

/// A Tree-sitter language configuration bound to one capture map.
pub struct LanguageConfiguration {
    inner: HighlightConfiguration,
    captures: CaptureMap,
}

impl LanguageConfiguration {
    /// Builds and binds a Tree-sitter highlight configuration in one step.
    ///
    /// Tree-sitter 0.26 uses the last matching highlight pattern for a node.
    /// Place specific patterns after general ones in `highlights_query`.
    /// The capture map assigns tokens once Tree-sitter has chosen a capture.
    pub fn from_language(
        language: Language,
        name: impl Into<String>,
        highlights_query: &str,
        injection_query: &str,
        locals_query: &str,
        captures: CaptureMap,
    ) -> Result<Self, QueryError> {
        let configuration = HighlightConfiguration::new(
            language,
            name,
            highlights_query,
            injection_query,
            locals_query,
        )?;
        Ok(Self::new(configuration, captures))
    }

    /// Builds a highlight-only language configuration using
    /// [`CaptureMap::standard`].
    pub fn standard(
        language: Language,
        name: impl Into<String>,
        highlights_query: &str,
    ) -> Result<Self, QueryError> {
        Self::standard_with_queries(language, name, highlights_query, "", "")
    }

    /// Builds a language configuration with injection and local-variable
    /// queries using [`CaptureMap::standard`].
    pub fn standard_with_queries(
        language: Language,
        name: impl Into<String>,
        highlights_query: &str,
        injection_query: &str,
        locals_query: &str,
    ) -> Result<Self, QueryError> {
        Self::from_language(
            language,
            name,
            highlights_query,
            injection_query,
            locals_query,
            CaptureMap::standard(),
        )
    }

    /// Builds an injection configuration with the parent's capture map.
    ///
    /// Sharing one map guarantees that highlight indices from the injected
    /// language resolve through the same Termosaic token vocabulary.
    pub fn for_injection(
        parent: &Self,
        language: Language,
        name: impl Into<String>,
        highlights_query: &str,
        injection_query: &str,
        locals_query: &str,
    ) -> Result<Self, QueryError> {
        Self::from_language(
            language,
            name,
            highlights_query,
            injection_query,
            locals_query,
            parent.captures.clone(),
        )
    }

    pub fn new(mut configuration: HighlightConfiguration, captures: CaptureMap) -> Self {
        captures.configure(&mut configuration);
        Self {
            inner: configuration,
            captures,
        }
    }

    pub fn inner(&self) -> &HighlightConfiguration {
        &self.inner
    }

    pub fn capture_map(&self) -> &CaptureMap {
        &self.captures
    }
}

#[derive(Clone, Debug)]
pub struct CodeOptions {
    tab_width: NonZeroU8,
    root_tokens: Vec<TokenId>,
}

impl Default for CodeOptions {
    fn default() -> Self {
        Self {
            tab_width: NonZeroU8::new(4).expect("default tab width is nonzero"),
            root_tokens: vec![tokens::SYNTAX_CODE],
        }
    }
}

impl CodeOptions {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn tab_width(mut self, tab_width: NonZeroU8) -> Self {
        self.tab_width = tab_width;
        self
    }

    pub fn root_token(mut self, token: TokenId) -> Self {
        self.root_tokens.push(token);
        self
    }

    pub fn root_tokens(mut self, tokens: impl IntoIterator<Item = TokenId>) -> Self {
        self.root_tokens.extend(tokens);
        self
    }

    pub const fn configured_tab_width(&self) -> NonZeroU8 {
        self.tab_width
    }

    pub fn configured_root_tokens(&self) -> &[TokenId] {
        &self.root_tokens
    }
}

/// Source access and semantic leaf construction for language-specific tree formatters.
pub struct TreeLayoutContext<'source> {
    source: &'source str,
    tab_width: NonZeroU8,
}

impl<'source> TreeLayoutContext<'source> {
    pub fn source(&self) -> &'source str {
        self.source
    }

    pub const fn tab_width(&self) -> NonZeroU8 {
        self.tab_width
    }

    pub fn node_text(&self, node: Node<'_>) -> Result<&'source str, TreeSourceError> {
        let range = node.byte_range();
        self.source
            .get(range.clone())
            .ok_or(TreeSourceError::InvalidNodeRange {
                start: range.start,
                end: range.end,
                source_len: self.source.len(),
            })
    }

    pub fn text(&self, node: Node<'_>) -> Result<Doc, TreeSourceError> {
        Ok(Doc::from_text(
            self.node_text(node)?,
            termosaic::TextLayout::Preformatted {
                tab_width: self.tab_width,
            },
        ))
    }

    pub fn token_text(&self, node: Node<'_>, token: TokenId) -> Result<Doc, TreeSourceError> {
        Ok(Doc::token(token, self.text(node)?))
    }

    pub fn tokens_text(
        &self,
        node: Node<'_>,
        tokens: impl IntoIterator<Item = TokenId>,
    ) -> Result<Doc, TreeSourceError> {
        Ok(Doc::tokens(tokens, self.text(node)?))
    }
}

/// Language-owned conversion from syntax nodes to structural Termosaic layout.
pub trait TreeFormatter {
    type Error: From<TreeSourceError>;

    fn format(&self, context: &TreeLayoutContext<'_>, node: Node<'_>) -> Result<Doc, Self::Error>;
}

/// Walk a parsed tree through a language formatter and attach configured root semantics.
pub fn document_from_tree<F: TreeFormatter>(
    tree: &Tree,
    source: &str,
    formatter: &F,
    options: &CodeOptions,
) -> Result<Doc, F::Error> {
    let context = TreeLayoutContext {
        source,
        tab_width: options.tab_width,
    };
    let document = formatter.format(&context, tree.root_node())?;
    Ok(Doc::tokens(options.root_tokens.clone(), document))
}

#[derive(Clone, Debug, Eq, PartialEq, thiserror::Error)]
pub enum TreeSourceError {
    #[error("Tree-sitter node range {start}..{end} is invalid for {source_len} UTF-8 bytes")]
    InvalidNodeRange {
        start: usize,
        end: usize,
        source_len: usize,
    },
}

/// Reusable Tree-sitter parser/query state.
pub struct SemanticHighlighter {
    inner: Highlighter,
}

impl Default for SemanticHighlighter {
    fn default() -> Self {
        Self::new()
    }
}

impl SemanticHighlighter {
    pub fn new() -> Self {
        Self {
            inner: Highlighter::new(),
        }
    }

    pub fn highlighter(&mut self) -> &mut Highlighter {
        &mut self.inner
    }

    pub fn document(
        &mut self,
        configuration: &LanguageConfiguration,
        source: &str,
        options: &CodeOptions,
    ) -> Result<Doc, HighlightError> {
        self.document_with_injections(configuration, source, options, None, |_| None)
    }

    pub fn document_with_injections<'a>(
        &'a mut self,
        configuration: &'a LanguageConfiguration,
        source: &'a str,
        options: &CodeOptions,
        cancellation_flag: Option<&'a AtomicUsize>,
        mut injection_callback: impl FnMut(&str) -> Option<&'a LanguageConfiguration> + 'a,
    ) -> Result<Doc, HighlightError> {
        let captures = configuration.captures.clone();
        let mut mismatched_capture_map = false;
        let events = self.inner.highlight(
            &configuration.inner,
            source.as_bytes(),
            cancellation_flag,
            |name| match injection_callback(name) {
                Some(injection) if captures.is_compatible_with(&injection.captures) => {
                    Some(&injection.inner)
                }
                Some(_) => {
                    mismatched_capture_map = true;
                    None
                }
                None => None,
            },
        )?;

        let mut builder = SourceBuilder::new(source, options.tab_width, &captures);
        for event in events {
            builder.event(event?)?;
        }
        let document = builder.finish()?;
        if mismatched_capture_map {
            return Err(HighlightError::InjectionCaptureMapMismatch);
        }
        Ok(Doc::tokens(options.root_tokens.clone(), document))
    }
}

struct SourceBuilder<'a> {
    source: &'a str,
    tab_width: usize,
    captures: &'a CaptureMap,
    active: Vec<Highlight>,
    docs: Vec<Doc>,
    cursor: usize,
    column: usize,
    pending_carriage_return: bool,
}

impl<'a> SourceBuilder<'a> {
    fn new(source: &'a str, tab_width: NonZeroU8, captures: &'a CaptureMap) -> Self {
        Self {
            source,
            tab_width: usize::from(tab_width.get()),
            captures,
            active: Vec::new(),
            docs: Vec::new(),
            cursor: 0,
            column: 0,
            pending_carriage_return: false,
        }
    }

    fn event(&mut self, event: HighlightEvent) -> Result<(), HighlightError> {
        match event {
            HighlightEvent::Source { start, end } => {
                if start < self.cursor || end < start || end > self.source.len() {
                    return Err(HighlightError::InvalidSourceRange {
                        start,
                        end,
                        source_len: self.source.len(),
                    });
                }
                if start > self.cursor {
                    self.push_range(self.cursor, start)?;
                }
                self.push_range(start, end)?;
                self.cursor = end;
            }
            HighlightEvent::HighlightStart(highlight) => {
                if self.captures.tokens(highlight).is_none() {
                    return Err(HighlightError::UnknownHighlight { index: highlight.0 });
                }
                self.active.push(highlight);
            }
            HighlightEvent::HighlightEnd => {
                self.active
                    .pop()
                    .ok_or(HighlightError::UnbalancedHighlightEnd)?;
            }
        }
        Ok(())
    }

    fn finish(mut self) -> Result<Doc, HighlightError> {
        if self.cursor < self.source.len() {
            self.push_range(self.cursor, self.source.len())?;
        }
        if !self.active.is_empty() {
            return Err(HighlightError::UnclosedHighlights {
                count: self.active.len(),
            });
        }
        if self.pending_carriage_return {
            self.docs.push(Doc::hard_line());
        }
        Ok(Doc::concat(self.docs))
    }

    fn push_range(&mut self, start: usize, end: usize) -> Result<(), HighlightError> {
        let value = self
            .source
            .get(start..end)
            .ok_or(HighlightError::InvalidUtf8Boundary { start, end })?;
        let mut segment_start = 0usize;
        for (offset, character) in value.char_indices() {
            if self.pending_carriage_return {
                self.docs.push(Doc::hard_line());
                self.column = 0;
                self.pending_carriage_return = false;
                if character == '\n' {
                    segment_start = offset + character.len_utf8();
                    continue;
                }
            }
            if character == '\r'
                || character == '\n'
                || character == '\t'
                || unsafe_human(character)
            {
                self.push_segment(&value[segment_start..offset])?;
                segment_start = offset + character.len_utf8();
                match character {
                    '\r' => self.pending_carriage_return = true,
                    '\n' => {
                        self.docs.push(Doc::hard_line());
                        self.column = 0;
                    }
                    '\t' => {
                        let spaces = self.tab_width - (self.column % self.tab_width);
                        self.push_segment(&" ".repeat(spaces))?;
                    }
                    _ => self.push_segment("\u{fffd}")?,
                }
            }
        }
        self.push_segment(&value[segment_start..])
    }

    fn push_segment(&mut self, value: &str) -> Result<(), HighlightError> {
        if value.is_empty() {
            return Ok(());
        }
        self.column = self
            .column
            .checked_add(UnicodeWidthStr::width(value))
            .ok_or(HighlightError::DisplayColumnOverflow)?;
        let mut tokens = Vec::new();
        for highlight in &self.active {
            tokens.extend_from_slice(
                self.captures
                    .tokens(*highlight)
                    .ok_or(HighlightError::UnknownHighlight { index: highlight.0 })?,
            );
        }
        self.docs.push(Doc::tokens(tokens, Doc::text(value)));
        Ok(())
    }
}

fn unsafe_human(character: char) -> bool {
    matches!(character as u32,
        0x0000..=0x001f
        | 0x007f..=0x009f
        | 0x202a..=0x202e
        | 0x2066..=0x2069)
}

#[derive(Debug, thiserror::Error)]
pub enum HighlightError {
    #[error(transparent)]
    TreeSitter(#[from] tree_sitter_highlight::Error),
    #[error("Tree-sitter source range {start}..{end} is invalid for {source_len} bytes")]
    InvalidSourceRange {
        start: usize,
        end: usize,
        source_len: usize,
    },
    #[error("Tree-sitter source range {start}..{end} is not on UTF-8 boundaries")]
    InvalidUtf8Boundary { start: usize, end: usize },
    #[error("Tree-sitter emitted unknown highlight index {index}")]
    UnknownHighlight { index: usize },
    #[error("Tree-sitter emitted a highlight end without a matching start")]
    UnbalancedHighlightEnd,
    #[error("Tree-sitter left {count} highlight scopes open")]
    UnclosedHighlights { count: usize },
    #[error("an injected language uses an incompatible capture map or capture order")]
    InjectionCaptureMapMismatch,
    #[error("highlighted source display column overflowed usize")]
    DisplayColumnOverflow,
}

fn standard_captures() -> Vec<(&'static str, TokenId)> {
    vec![
        ("attribute", tokens::SYNTAX_ATTRIBUTE),
        ("boolean", tokens::SYNTAX_BOOLEAN),
        ("character", tokens::SYNTAX_CHARACTER),
        ("comment", tokens::SYNTAX_COMMENT),
        ("conditional", tokens::SYNTAX_CONDITIONAL),
        ("constant", tokens::SYNTAX_CONSTANT),
        ("constant.builtin", tokens::SYNTAX_CONSTANT_BUILTIN),
        ("constructor", tokens::SYNTAX_CONSTRUCTOR),
        ("embedded", tokens::SYNTAX_EMBEDDED),
        ("exception", tokens::SYNTAX_EXCEPTION),
        ("field", tokens::SYNTAX_FIELD),
        ("float", tokens::SYNTAX_FLOAT),
        ("function", tokens::SYNTAX_FUNCTION),
        ("function.builtin", tokens::SYNTAX_FUNCTION_BUILTIN),
        ("function.call", tokens::SYNTAX_FUNCTION_CALL),
        ("function.macro", tokens::SYNTAX_FUNCTION_MACRO),
        ("include", tokens::SYNTAX_INCLUDE),
        ("keyword", tokens::SYNTAX_KEYWORD),
        ("keyword.function", tokens::SYNTAX_KEYWORD_FUNCTION),
        ("keyword.operator", tokens::SYNTAX_KEYWORD_OPERATOR),
        ("label", tokens::SYNTAX_LABEL),
        ("method", tokens::SYNTAX_METHOD),
        ("method.call", tokens::SYNTAX_METHOD_CALL),
        ("namespace", tokens::SYNTAX_NAMESPACE),
        ("number", tokens::SYNTAX_NUMBER),
        ("operator", tokens::SYNTAX_OPERATOR),
        ("parameter", tokens::SYNTAX_PARAMETER),
        ("property", tokens::SYNTAX_PROPERTY),
        ("punctuation", tokens::SYNTAX_PUNCTUATION),
        ("punctuation.bracket", tokens::SYNTAX_PUNCTUATION_BRACKET),
        (
            "punctuation.delimiter",
            tokens::SYNTAX_PUNCTUATION_DELIMITER,
        ),
        ("punctuation.special", tokens::SYNTAX_PUNCTUATION_SPECIAL),
        ("repeat", tokens::SYNTAX_REPEAT),
        ("string", tokens::SYNTAX_STRING),
        ("string.escape", tokens::SYNTAX_STRING_ESCAPE),
        ("string.regexp", tokens::SYNTAX_STRING_REGEXP),
        ("tag", tokens::SYNTAX_TAG),
        ("type", tokens::SYNTAX_TYPE),
        ("type.builtin", tokens::SYNTAX_TYPE_BUILTIN),
        ("variable", tokens::SYNTAX_VARIABLE),
        ("variable.builtin", tokens::SYNTAX_VARIABLE_BUILTIN),
    ]
}

#[cfg(test)]
mod tests {
    use std::io::{self, Write};
    use std::num::{NonZeroU8, NonZeroU16};
    use std::sync::{Arc, Mutex};

    use termosaic::{
        AnsiColor, Color, ColorChoice, ColorDepth, Console, ConsoleOptions, DestinationOptions,
        OutputClass, Stream, TerminalCapabilities, Theme, TokenStyle,
    };
    use tree_sitter::Parser;
    use tree_sitter_highlight::{Highlight, HighlightEvent};

    use super::*;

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

    fn render(doc: &Doc, theme: Theme, color: ColorChoice) -> String {
        let capture = Capture::default();
        let destination = DestinationOptions::new(
            OutputClass::Human,
            color,
            TerminalCapabilities {
                is_terminal: color == ColorChoice::Always,
                color_depth: ColorDepth::Ansi16,
                width: NonZeroU16::new(80),
                interactive_cursor: false,
            },
        );
        let console = Console::with_writers(
            capture.clone(),
            io::sink(),
            ConsoleOptions::new(destination, destination, theme),
        )
        .expect("Tree-sitter test console");
        console
            .human(Stream::Stdout)
            .expect("human writer")
            .doc(doc)
            .expect("render Tree-sitter document");
        capture.text()
    }

    fn capture_map() -> CaptureMap {
        let mut builder = CaptureMap::standard().customize();
        builder
            .set("string.special.key", [tokens::SYNTAX_PROPERTY])
            .expect("JSON property capture");
        builder
            .set("escape", [tokens::SYNTAX_STRING_ESCAPE])
            .expect("JSON escape capture");
        builder.build()
    }

    fn json_configuration(captures: CaptureMap) -> LanguageConfiguration {
        // The grammar's generic string rule follows its key rule. Give
        // the key pattern precedence when both match the same string.
        let highlights = format!(
            "{}\n(pair key: (string) @string.special.key)",
            tree_sitter_json::HIGHLIGHTS_QUERY
        );
        LanguageConfiguration::from_language(
            tree_sitter_json::LANGUAGE.into(),
            "json",
            &highlights,
            "",
            "",
            captures,
        )
        .expect("JSON highlight query")
    }

    #[test]
    fn json_keys_values_and_nested_escapes_have_distinct_tokens() {
        let configuration = json_configuration(capture_map());
        let source = r#"{"key":"a\nb"}"#;
        let lines = SemanticHighlighter::new()
            .document(&configuration, source, &CodeOptions::new())
            .expect("highlight JSON")
            .render_styled(
                NonZeroU16::new(40).unwrap(),
                &termosaic::themes::default(),
                termosaic::HumanLayoutOptions::fast(),
            )
            .expect("layout JSON");
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].text(), source);
        let runs = lines[0].runs();
        for (text, token) in [
            (r#""key""#, tokens::SYNTAX_PROPERTY),
            (r#""a"#, tokens::SYNTAX_STRING),
            (r"\n", tokens::SYNTAX_STRING_ESCAPE),
            (r#"b""#, tokens::SYNTAX_STRING),
        ] {
            assert!(
                runs.iter()
                    .any(|run| run.text() == text && run.token() == &token),
                "expected {text:?} with token {token:?} in {runs:?}"
            );
        }
    }

    #[test]
    fn real_json_highlighting_preserves_source_and_supports_reuse() {
        let configuration = json_configuration(capture_map());
        let options = CodeOptions::new().root_token(tokens::LANGUAGE_JSON);
        let mut highlighter = SemanticHighlighter::new();

        for source in [r#"{"name":"value","ready":true}"#, r#"[1,null,false]"#] {
            let doc = highlighter
                .document(&configuration, source, &options)
                .expect("highlight JSON");
            assert_eq!(
                render(&doc, termosaic::themes::default(), ColorChoice::Never),
                format!("{source}\n")
            );
        }
    }

    #[test]
    fn standard_language_configuration_handles_common_captures() {
        let configuration = LanguageConfiguration::standard(
            tree_sitter_json::LANGUAGE.into(),
            "json",
            tree_sitter_json::HIGHLIGHTS_QUERY,
        )
        .expect("JSON highlight query");
        let doc = SemanticHighlighter::new()
            .document(&configuration, "true", &CodeOptions::new())
            .expect("highlight JSON");
        assert_eq!(
            render(&doc, termosaic::themes::default(), ColorChoice::Never),
            "true\n"
        );
    }

    #[test]
    fn capture_set_adds_and_overrides_without_branching() {
        let mut captures = CaptureMap::standard().customize();
        captures
            .set("keyword", [tokens::STATUS_WARNING])
            .expect("override existing capture")
            .set("custom", [tokens::STATUS_SUCCESS])
            .expect("add custom capture");
        let captures = captures.build();

        assert_eq!(
            captures
                .entries()
                .find(|(name, _)| *name == "keyword")
                .expect("keyword mapping")
                .1,
            &[tokens::STATUS_WARNING]
        );
        assert_eq!(
            captures
                .entries()
                .find(|(name, _)| *name == "custom")
                .expect("custom mapping")
                .1,
            &[tokens::STATUS_SUCCESS]
        );
    }

    #[test]
    fn independently_built_equivalent_capture_maps_are_injection_compatible() {
        let first = CaptureMap::standard();
        let second = CaptureMap::standard();
        assert!(first.is_compatible_with(&second));

        let mut changed = second.customize();
        changed
            .set("keyword", [tokens::STATUS_WARNING])
            .expect("change keyword mapping");
        assert!(!first.is_compatible_with(&changed.build()));

        let parent = LanguageConfiguration::standard(
            tree_sitter_json::LANGUAGE.into(),
            "json",
            tree_sitter_json::HIGHLIGHTS_QUERY,
        )
        .expect("parent language");
        let injection = LanguageConfiguration::for_injection(
            &parent,
            tree_sitter_json::LANGUAGE.into(),
            "json-injection",
            tree_sitter_json::HIGHLIGHTS_QUERY,
            "",
            "",
        )
        .expect("injection language");
        assert!(
            parent
                .capture_map()
                .is_compatible_with(injection.capture_map())
        );
    }

    #[test]
    fn structural_formatter_receives_a_real_tree_and_source_context() {
        struct RootFormatter;

        impl TreeFormatter for RootFormatter {
            type Error = TreeSourceError;

            fn format(
                &self,
                context: &TreeLayoutContext<'_>,
                node: Node<'_>,
            ) -> Result<Doc, Self::Error> {
                context.tokens_text(node, [tokens::LANGUAGE_JSON, tokens::SYNTAX_CODE])
            }
        }

        let source = r#"{"value":1}"#;
        let mut parser = Parser::new();
        parser
            .set_language(&tree_sitter_json::LANGUAGE.into())
            .expect("load JSON grammar");
        let tree = parser.parse(source, None).expect("parse JSON");
        assert!(!tree.root_node().has_error());

        let doc = document_from_tree(&tree, source, &RootFormatter, &CodeOptions::new())
            .expect("format parsed tree");
        assert_eq!(
            render(&doc, termosaic::themes::default(), ColorChoice::Never),
            format!("{source}\n")
        );

        let mismatched_context = TreeLayoutContext {
            source: "",
            tab_width: NonZeroU8::new(4).expect("tab width"),
        };
        assert!(matches!(
            mismatched_context.node_text(tree.root_node()),
            Err(TreeSourceError::InvalidNodeRange {
                start: 0,
                end,
                source_len: 0,
            }) if end == source.len()
        ));
    }

    #[test]
    fn source_events_preserve_semantics_and_normalize_terminal_text_safely() {
        let captures = CaptureMap::builder()
            .capture("property", [tokens::SYNTAX_PROPERTY])
            .expect("property capture")
            .build();
        let source = "a\t界\r\nb\u{85}";
        let split_after_carriage_return = source.find('\n').expect("line feed");
        let mut builder =
            SourceBuilder::new(source, NonZeroU8::new(4).expect("tab width"), &captures);
        builder
            .event(HighlightEvent::HighlightStart(Highlight(0)))
            .expect("start property");
        builder
            .event(HighlightEvent::Source {
                start: 0,
                end: split_after_carriage_return,
            })
            .expect("first source range");
        builder
            .event(HighlightEvent::Source {
                start: split_after_carriage_return,
                end: source.len(),
            })
            .expect("second source range");
        builder
            .event(HighlightEvent::HighlightEnd)
            .expect("end property");
        let doc = builder.finish().expect("finish source events");

        let theme = Theme::builder("tree-sitter-test")
            .rule(
                tokens::SYNTAX_PROPERTY,
                TokenStyle::foreground(Color::Ansi(AnsiColor::Red)),
            )
            .expect("property rule")
            .build()
            .expect("test theme");
        assert_eq!(
            render(&doc, theme, ColorChoice::Always),
            "\u{1b}[31ma   界\u{1b}[0m\n\u{1b}[31mb�\u{1b}[0m\n"
        );
    }

    #[test]
    fn capture_map_validation_and_customization_are_typed() {
        assert!(matches!(
            CaptureMap::builder().capture("", [tokens::SYNTAX_STRING]),
            Err(CaptureMapError::EmptyName)
        ));
        assert!(matches!(
            CaptureMap::builder().capture("string", []),
            Err(CaptureMapError::NoTokens { name }) if name == "string"
        ));
        let mut builder = CaptureMap::builder()
            .capture("string", [tokens::SYNTAX_STRING])
            .expect("initial string capture");
        assert!(matches!(
            builder.insert("string", [tokens::DATA_STRING]),
            Err(CaptureMapError::DuplicateName { name }) if name == "string"
        ));
        assert!(matches!(
            builder.replace("missing", [tokens::SYNTAX_STRING]),
            Err(CaptureMapError::UnknownName { name }) if name == "missing"
        ));
        assert!(matches!(
            builder.remove("missing"),
            Err(CaptureMapError::UnknownName { name }) if name == "missing"
        ));
        builder
            .replace("string", [tokens::DATA_STRING])
            .expect("replace capture");
        let map = builder.build();
        assert_eq!(
            map.entries().collect::<Vec<_>>(),
            vec![("string", &[tokens::DATA_STRING][..])]
        );
    }

    #[test]
    fn malformed_highlight_event_streams_return_specific_errors() {
        let captures = CaptureMap::builder()
            .capture("string", [tokens::SYNTAX_STRING])
            .expect("string capture")
            .build();
        let tab_width = NonZeroU8::new(4).expect("tab width");

        let mut invalid_range = SourceBuilder::new("x", tab_width, &captures);
        assert!(matches!(
            invalid_range.event(HighlightEvent::Source { start: 0, end: 2 }),
            Err(HighlightError::InvalidSourceRange {
                start: 0,
                end: 2,
                source_len: 1,
            })
        ));

        let mut invalid_boundary = SourceBuilder::new("é", tab_width, &captures);
        assert!(matches!(
            invalid_boundary.event(HighlightEvent::Source { start: 0, end: 1 }),
            Err(HighlightError::InvalidUtf8Boundary { start: 0, end: 1 })
        ));

        let mut unknown = SourceBuilder::new("x", tab_width, &captures);
        assert!(matches!(
            unknown.event(HighlightEvent::HighlightStart(Highlight(1))),
            Err(HighlightError::UnknownHighlight { index: 1 })
        ));

        let mut unbalanced = SourceBuilder::new("x", tab_width, &captures);
        assert!(matches!(
            unbalanced.event(HighlightEvent::HighlightEnd),
            Err(HighlightError::UnbalancedHighlightEnd)
        ));

        let mut unclosed = SourceBuilder::new("x", tab_width, &captures);
        unclosed
            .event(HighlightEvent::HighlightStart(Highlight(0)))
            .expect("start highlight");
        assert!(matches!(
            unclosed.finish(),
            Err(HighlightError::UnclosedHighlights { count: 1 })
        ));

        let mut overflowing_column = SourceBuilder::new("x", tab_width, &captures);
        overflowing_column.column = usize::MAX;
        assert!(matches!(
            overflowing_column.event(HighlightEvent::Source { start: 0, end: 1 }),
            Err(HighlightError::DisplayColumnOverflow)
        ));
    }
}

//! Structured styled rendering for cell-grid and widget consumers.
//!
//! [`Doc::render_styled`] and [`PreparedDoc::render_styled`] lay out a semantic
//! document exactly like terminal output does, but produce theme-resolved
//! [`StyledLine`] values instead of ANSI bytes. Cell-grid hosts (for example a
//! `ratatui` surface) paint each [`StyledRun`] with its resolved
//! [`TokenStyle`]; color depth and fallback selection remain the consumer's
//! concern because cell renderers own their terminal capabilities.

use std::fmt;
use std::num::{NonZeroU16, NonZeroU32};

use crate::console_api::map_render_error;
use crate::layout::render_options;
use crate::{
    Doc, HumanLayoutError, HumanLayoutOptions, PreparedDoc, Theme, TokenId, TokenStyle, tokens,
};

/// One semantically styled fragment of a rendered line.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct StyledRun {
    text: String,
    token: TokenId,
    style: TokenStyle,
}

impl StyledRun {
    /// Fragment text without line breaks.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// The innermost semantic token covering this fragment.
    pub const fn token(&self) -> &TokenId {
        &self.token
    }

    /// Theme style resolved from the fragment's full token stack.
    pub fn style(&self) -> TokenStyle {
        self.style.clone()
    }
}

/// One rendered line of styled fragments, without a trailing line break.
#[derive(Default)]
pub struct StyledLine {
    runs: Vec<StyledRun>,
    used_runs: usize,
}

impl Clone for StyledLine {
    fn clone(&self) -> Self {
        Self {
            runs: self.runs().to_vec(),
            used_runs: self.used_runs,
        }
    }
}

impl fmt::Debug for StyledLine {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("StyledLine")
            .field("runs", &self.runs())
            .finish()
    }
}

impl PartialEq for StyledLine {
    fn eq(&self, other: &Self) -> bool {
        self.runs() == other.runs()
    }
}

impl Eq for StyledLine {}

impl StyledLine {
    /// Styled fragments in display order.
    pub fn runs(&self) -> &[StyledRun] {
        &self.runs[..self.used_runs]
    }

    /// Concatenated text of the line.
    pub fn text(&self) -> String {
        self.runs().iter().map(StyledRun::text).collect()
    }
}

/// Retained storage for repeated styled rendering.
///
/// Repeated draws of the same preparation, width, options and theme
/// return the retained lines without solving, copying or allocating.
/// Changing just the theme reuses the layout and resolves each span once.
/// New layouts and theme changes can grow storage. Returned lines borrow
/// the workspace and remain valid until its next mutable use.
pub struct StyledRenderWorkspace {
    layout: laidout::Renderer,
    frame: Option<laidout::LayoutFrame<TokenId>>,
    theme: Option<Theme>,
    styles: Vec<TokenStyle>,
    output: StyledOutputWorkspace,
}

#[derive(Default)]
struct StyledOutputWorkspace {
    lines: Vec<StyledLine>,
    used_lines: usize,
}

impl Default for StyledRenderWorkspace {
    fn default() -> Self {
        Self::new()
    }
}

impl StyledRenderWorkspace {
    /// Creates an empty growable styled-rendering workspace.
    pub fn new() -> Self {
        Self {
            layout: laidout::Renderer::new(),
            frame: None,
            theme: None,
            styles: Vec::new(),
            output: StyledOutputWorkspace::default(),
        }
    }

    /// Releases every retained layout and styled-output allocation.
    pub fn release_capacity(&mut self) {
        *self = Self::new();
    }
}

impl StyledOutputWorkspace {
    fn reset(&mut self) {
        self.used_lines = 0;
        self.push_line();
    }

    fn push_line(&mut self) {
        if self.used_lines == self.lines.len() {
            self.lines.push(StyledLine::default());
        }
        self.lines[self.used_lines].used_runs = 0;
        self.used_lines += 1;
    }

    fn push_text(&mut self, value: &str, token: &TokenId, style: TokenStyle) {
        if value.is_empty() {
            return;
        }
        let line = self
            .lines
            .get_mut(self.used_lines - 1)
            .expect("styled output always has a current line");
        if line.used_runs > 0 {
            let last = &mut line.runs[line.used_runs - 1];
            if last.token == *token && last.style == style {
                last.text.push_str(value);
                return;
            }
        }
        if line.used_runs == line.runs.len() {
            line.runs.push(StyledRun {
                text: String::new(),
                token: token.clone(),
                style,
            });
        } else {
            let run = &mut line.runs[line.used_runs];
            run.text.clear();
            run.token.clone_from(token);
            run.style = style;
        }
        let run = &mut line.runs[line.used_runs];
        run.text.push_str(value);
        line.used_runs += 1;
    }

    fn push_indent(&mut self, indent: u32, token: &TokenId, style: TokenStyle) {
        if indent == 0 {
            return;
        }
        let line = self
            .lines
            .get_mut(self.used_lines - 1)
            .expect("styled output always has a current line");
        if line.used_runs == line.runs.len() {
            line.runs.push(StyledRun {
                text: String::new(),
                token: token.clone(),
                style,
            });
        } else {
            let run = &mut line.runs[line.used_runs];
            run.text.clear();
            run.token.clone_from(token);
            run.style = style;
        }
        let run = &mut line.runs[line.used_runs];
        for _ in 0..indent {
            run.text.push(' ');
        }
        line.used_runs += 1;
    }

    fn output(&self) -> &[StyledLine] {
        &self.lines[..self.used_lines]
    }
}

impl Doc {
    /// Prepares and renders this document as styled lines at `width` columns.
    ///
    /// Equivalent to [`Doc::prepare`] followed by
    /// [`PreparedDoc::render_styled`]. Repeated rendering uses the prepared
    /// form.
    pub fn render_styled(
        &self,
        width: NonZeroU16,
        theme: &Theme,
        options: HumanLayoutOptions,
    ) -> Result<Vec<StyledLine>, HumanLayoutError> {
        self.prepare()?.render_styled(width, theme, options)
    }

    /// Prepares and renders this document through reusable styled storage.
    ///
    /// Repeated rendering prepares the document once and calls
    /// [`PreparedDoc::render_styled_into`].
    pub fn render_styled_into<'workspace>(
        &self,
        width: NonZeroU16,
        theme: &Theme,
        options: HumanLayoutOptions,
        workspace: &'workspace mut StyledRenderWorkspace,
    ) -> Result<&'workspace [StyledLine], HumanLayoutError> {
        self.prepare()?
            .render_styled_into(width, theme, options, workspace)
    }
}

impl PreparedDoc {
    /// Renders this document as styled lines at `width` columns.
    ///
    /// Layout semantics match terminal document output for the same options
    /// and width. Every fragment carries the style resolved from its full
    /// semantic token stack, outermost token first, so nested tokens override
    /// outer rules exactly as they do in terminal rendering.
    ///
    /// A document with `n` line breaks renders as `n + 1` lines; an empty
    /// document renders as one empty line, and blank lines carry no runs.
    pub fn render_styled(
        &self,
        width: NonZeroU16,
        theme: &Theme,
        options: HumanLayoutOptions,
    ) -> Result<Vec<StyledLine>, HumanLayoutError> {
        let mut workspace = StyledRenderWorkspace::new();
        Ok(self
            .render_styled_into(width, theme, options, &mut workspace)?
            .to_vec())
    }

    /// Renders through retained layout and styled-output storage.
    ///
    /// Layout and styling semantics match [`PreparedDoc::render_styled`].
    /// The returned slice borrows `workspace` and remains valid until its next
    /// mutable use.
    pub fn render_styled_into<'workspace>(
        &self,
        width: NonZeroU16,
        theme: &Theme,
        options: HumanLayoutOptions,
        workspace: &'workspace mut StyledRenderWorkspace,
    ) -> Result<&'workspace [StyledLine], HumanLayoutError> {
        let options = render_options(NonZeroU32::from(width), options);
        let changed = if let Some(frame) = &mut workspace.frame {
            workspace
                .layout
                .update_frame(frame, self.inner(), options)
                .map_err(map_render_error)?
        } else {
            workspace.frame = Some(
                workspace
                    .layout
                    .frame(self.inner(), options)
                    .map_err(map_render_error)?,
            );
            true
        };
        if !changed
            && workspace
                .theme
                .as_ref()
                .is_some_and(|prev| prev.same_rules(theme))
        {
            return Ok(workspace.output.output());
        }

        // The outer TEXT annotation on a prepared document is explicit.
        // Start with the same default as resolve_stack, then apply one
        // child per occurrence, even for tokens reused under many parents.
        let frame = workspace.frame.as_ref().unwrap();
        let base = theme.resolve_stack(std::iter::empty());
        workspace.styles.clear();
        for (span, token) in frame.resolved_spans() {
            let parent = span
                .parent
                .map_or(&base, |id| &workspace.styles[id.index()]);
            workspace
                .styles
                .push(theme.resolve_child(parent.clone(), token));
        }
        let style = |span: Option<laidout::SpanId>| {
            span.map_or(&base, |id| &workspace.styles[id.index()])
                .clone()
        };
        let default_token = tokens::TEXT;
        let output = &mut workspace.output;
        output.reset();
        for line in frame.lines(0..frame.line_count()) {
            if line.index() > 0 {
                output.push_line();
                if line.indent() > 0 {
                    let token = line
                        .break_annotations()
                        .next()
                        .map_or(&default_token, |(_, token)| token);
                    output.push_indent(line.indent(), token, style(line.break_span()));
                }
            }
            for run in line.runs() {
                output.push_text(
                    run.text(),
                    run.token().unwrap_or(&default_token),
                    style(run.span()),
                );
            }
        }
        workspace.theme = Some(theme.clone());
        Ok(workspace.output.output())
    }
}

//! End-to-end proof that a TurtleTap surface can present a Termosaic document.
//!
//! The surface re-renders its prepared document whenever the content area
//! width changes and paints the converted text through the shell's
//! deterministic off-screen renderer.

use std::borrow::Cow;
use std::num::NonZeroU16;

use termosaic::{
    Doc, HumanLayoutOptions, PreparedDoc, StyledLine, TextLayout, Theme, TokenStyle, tokens,
};
use turtletap::{
    Frame, InputPolicy, Rect, Shell, ShellConfig, Surface, SurfaceAction, SurfaceEvent,
    SurfaceStatus,
};

struct ReportSurface {
    document: PreparedDoc,
    theme: Theme,
    lines: Vec<StyledLine>,
    laid_out_width: u16,
}

impl ReportSurface {
    fn new(document: &Doc, theme: Theme) -> Self {
        Self {
            document: document.prepare().expect("report document prepares"),
            theme,
            lines: Vec::new(),
            laid_out_width: 0,
        }
    }
}

impl Surface for ReportSurface {
    fn title(&self) -> Cow<'_, str> {
        "report".into()
    }

    fn status(&self) -> SurfaceStatus {
        SurfaceStatus::Ready
    }

    fn input_policy(&self) -> InputPolicy {
        InputPolicy::Shell
    }

    fn render(&mut self, frame: &mut Frame<'_>, area: Rect) {
        if area.width == 0 || area.height == 0 {
            return;
        }
        if self.laid_out_width != area.width {
            let width = NonZeroU16::new(area.width).expect("area width is non-zero");
            self.lines = self
                .document
                .render_styled(width, &self.theme, HumanLayoutOptions::exact())
                .expect("styled rendering succeeds");
            self.laid_out_width = area.width;
        }
        frame.render_widget(termosaic_ratatui::to_text(&self.lines), area);
    }

    fn handle(&mut self, _event: SurfaceEvent) -> SurfaceAction {
        SurfaceAction::Ignored
    }
}

fn report_theme() -> Theme {
    Theme::builder("integration")
        .rule(tokens::TEXT_HEADING, TokenStyle::emphasized())
        .expect("heading rule is new")
        .build()
        .expect("theme builds")
}

fn report_doc() -> Doc {
    Doc::concat([
        Doc::token_text(tokens::TEXT_HEADING, "Build report"),
        Doc::hard_line(),
        Doc::from_text("alpha beta gamma delta epsilon zeta", TextLayout::Prose),
    ])
}

#[test]
fn termosaic_document_renders_through_a_turtletap_shell() {
    let mut shell = Shell::new(ShellConfig::new("Termosaic"));
    shell.add_surface(ReportSurface::new(&report_doc(), report_theme()));

    let output = shell
        .render_to_string(40, 8)
        .expect("off-screen rendering succeeds");

    assert!(
        output.contains("Build report"),
        "heading renders in the shell content area:\n{output}"
    );
    assert!(
        output.contains("alpha beta gamma delta epsilon zeta"),
        "prose fits one 40-column line:\n{output}"
    );
}

#[test]
fn narrower_shells_relayout_the_same_surface() {
    let mut shell = Shell::new(ShellConfig::new("Termosaic"));
    shell.add_surface(ReportSurface::new(&report_doc(), report_theme()));

    let output = shell
        .render_to_string(18, 10)
        .expect("off-screen rendering succeeds");

    assert!(
        output.contains("alpha beta"),
        "first prose fragment wraps at the narrow width:\n{output}"
    );
    assert!(
        !output.contains("alpha beta gamma delta"),
        "the 18-column shell cannot hold the full sentence on one line:\n{output}"
    );
}

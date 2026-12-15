//! Borrowed paragraphs, annotated documents and reusable layout storage.
//! Enable the `typography` feature for OpenType shaping, font fallback,
//! bidirectional editing geometry and painting to a canvas or host renderer.
//!
//! # Example
//!
//! ```
//! use std::num::NonZeroU32;
//!
//! use laidout::{render, Doc, RenderOptions};
//!
//! let doc = Doc::<u32>::group(Doc::concat([
//!     Doc::text("status"),
//!     Doc::line(),
//!     Doc::text("ready"),
//! ]));
//! let options = RenderOptions::new(NonZeroU32::new(12).unwrap());
//! let output = render(&doc, options)?;
//! assert_eq!(output.text(), "status ready");
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
#![forbid(unsafe_code)]
#![warn(missing_docs)]

#[cfg(feature = "typography")]
pub mod atlas;
pub mod cost;
pub mod doc;
pub mod frame;
mod kernel;
#[cfg(feature = "typography")]
pub mod paint;
pub mod paragraph;
mod prepare;
mod render;
pub mod style;
#[allow(deprecated)]
pub mod table;
pub mod tags;
#[allow(deprecated)]
pub mod text;
#[allow(deprecated)]
pub mod tokens;
#[cfg(feature = "typography")]
pub mod typography;
pub mod visual;

#[cfg(feature = "research")]
pub mod measure;

pub use cost::ConsumerCost;
#[allow(deprecated)]
pub use doc::{
    align, choice, concat, concat2, empty, flatten, group, hardline, join, line, nest, penalize,
    softline, tag, text, try_text, try_text_with, Doc, TagId, TextBuffer, TextError, TextErrorKind,
    TextRun, WidthMode,
};
pub use frame::{FrameLine, LayoutFrame, PositionedRun, SpanStyles, StyledFrame};
pub use kernel::{
    render_into, solve_into, ActiveAnnotations, AnnotationSpan, ExactSolveCapacity,
    FastSolveCapacity, IndentPolicy, LayoutRef, LayoutStrategy, LayoutVisitor, MaterializeCapacity,
    RenderCapacity, RenderError, RenderErrorKind, RenderOptions, RenderWorkspace, RenderedRef,
    ReserveError, ReserveErrorKind, SolveCounter, SolveStats, SpanId, VisitCapacity, VisitError,
    WorkspaceMode, WorkspaceResource,
};
pub use paragraph::{
    Caret, ClusterMetrics, ClusterSlot, LineSlot, Paragraph, PositionedCluster, StyledTextRun,
    TextLayout, TextLine, TextStyles,
};
pub use prepare::{
    AnnotationId, CostComponent, PrepareError, PrepareErrorKind, PreparedBounds, PreparedDoc,
    PreparedResource, TextId,
};
pub use render::{
    render, AnnotatedRun, OwnedOutputResource, OwnedRenderError, OwnedRenderErrorKind, Rendered,
};
pub use style::{StylePatch, StyleSpan, StyleValue, StyledText, TextStyle};
pub use table::{table, Alignment, Column, Table, TableError, TableErrorKind};
pub use text::{
    from_text, from_text_with, from_text_with_annotations, from_text_wrapped,
    from_text_wrapped_with_annotations, IngestOptions, TextKind, WrapMode,
};
#[cfg(feature = "bidi")]
pub use visual::Bidi;
pub use visual::{Affinity, Direction, DirectionalRun, VisualLine, VisualSlot};

pub use render::{
    render_prepared, render_prepared_into_owned, RenderSummary, RenderedParts, Renderer, WriteError,
};

/// Version of the linked library, including when embedded in a host tool.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Common document construction and rendering types.
///
/// Import this module when a formatter only needs the primary document,
/// options, workspace, and rendering entry points.
pub mod prelude {
    pub use crate::{
        render, render_into, ClusterSlot, Doc, IngestOptions, LayoutFrame, LayoutStrategy,
        LineSlot, Paragraph, RenderOptions, RenderWorkspace, Renderer, StylePatch, StyleSpan,
        StyleValue, TextStyle, WrapMode,
    };
}

#[cfg(feature = "research")]
pub mod research;

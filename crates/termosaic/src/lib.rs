//! Semantic console output for human, machine-text, and opaque-byte destinations.
//!
//! `termosaic` owns presentation policy and output safety. Applications provide
//! semantic tokens and explicit destination capabilities; the crate never installs
//! process-global color, theme, progress, stdout, or stderr state.

mod console_api;
mod layout;
mod render;
mod table;
mod text;
mod theme;
mod token;

#[cfg(feature = "progress")]
mod progress;

pub use console_api::{
    ColorChoice, ColorDepth, Console, ConsoleError, ConsoleOptions, DestinationOptions,
    HumanWriter, MachineOutputError, MachineTextWriter, OpaqueWriter, OutputClass, Span,
    StdioDestinationOptions, StdioOptions, Stream, TerminalCapabilities,
};
pub use layout::{Doc, TextLayout};
pub use table::{
    Alignment, Cell, FixedColumn, FixedTable, FixedTableOptions, Overflow, TableError,
};
pub use text::{HumanText, MachineText, TextSafetyError};
pub use theme::{
    AnsiColor, Color, Theme, ThemeBuilder, ThemeCatalog, ThemeCatalogBuilder, ThemeCatalogError,
    ThemeError, ThemeName, TokenStyle, themes,
};
pub use token::{TokenAncestors, TokenId, TokenIdError, tokens};

#[cfg(feature = "adaptive-tables")]
pub use table::{AdaptiveColumn, AdaptiveTable};

#[cfg(feature = "json")]
pub use console_api::{JsonOutputError, JsonSerializeError, JsonStyle};

#[cfg(feature = "progress")]
pub use progress::{ProgressHandle, ProgressOptions};

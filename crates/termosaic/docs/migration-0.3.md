# Migrating to Termosaic 0.3

Termosaic 0.3 adds background colors, backend-owned style attributes, and a
public re-export of its Laidout layout engine.

The complete Laidout crate is available under `termosaic::laidout`. This
preserves Laidout's namespace and exposes its generic documents, preparation,
rendering, allocation-control, table, text-ingestion, prelude, and
feature-gated research surfaces. Applications that already depend on Termosaic
do not need a separate Laidout dependency declaration. Enable Termosaic's
`laidout-research` feature when the Laidout `research` module is required.

Termosaic's own `Doc`, `PreparedDoc`, and rendering APIs remain the semantic
console layer. Use `termosaic::laidout` when the application needs the generic
layout kernel directly.

`TokenStyle` is now `Clone` rather than `Copy`. Code that reuses a style after
passing it by value must clone it explicitly. Attribute sets use compact shared
storage and have no fixed capacity.

Use `TokenStyle::with_attr` to attach a backend-owned value. Theme patches use
`ThemeRule::with_attr` to set a value and `ThemeRule::clear_attr` to remove an
inherited value. Termosaic's ANSI writers ignore backend-owned attributes.

`Color::resolve(ColorDepth)` returns `ResolvedColor`. Renderers should use this
operation instead of implementing their own RGB preservation, xterm-256
quantization, or ANSI fallback selection. Stdio-backed widgets can obtain the
same enablement and depth decision as `Console::stdio` through
`TerminalColorPolicy`.

The adapter releases for this line are `termosaic-ratatui = "0.2.0"` and
`termosaic-tree-sitter = "0.2.1"`. Both require `termosaic = "0.3.0"`.

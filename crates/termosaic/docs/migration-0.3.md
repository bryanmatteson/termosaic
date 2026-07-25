# Migrating to Termosaic 0.3

Termosaic 0.3 adds background colors and backend-owned style attributes without
exposing backend types through Termosaic's public API.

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

# Changelog

All notable changes to Termosaic are documented here.

## 0.4.0 (unreleased)

- Re-export Laidout 0.4 and add opt-in typography.
- Fast layout reserves space for the suffix after a fill's last item.
  For example, at width six, `[ab cd]` now breaks before `cd` so the
  closing bracket fits. Earlier boundaries still look only one item ahead.
- Cache styled frames by preparation, layout options and theme identity.
  Theme changes reuse geometry and resolve each selected span once.
- Report frame line, run and span storage failures explicitly.

## 0.3.0 - 2026-07-25

### Added

- `TokenStyle::background`, with `TokenStyle::background`, `TokenStyle::on`, and
  `TokenStyle::with_background` constructors. Cell-grid hosts signal selection
  and active affordances with a background fill rather than a foreground.
- `ThemeRule::with_background` and `ThemeRule::clear_background`, following the
  same inherit/set/clear patch semantics as the foreground.
- The `attr` module: `StyleAttr`, `AttrValue`, and `AttrSet`, an open vocabulary
  of backend-owned style attributes carried through theme resolution. Termosaic
  never interprets them; a backend mints its own names and reads them back.
  Attribute names use the `TokenId` grammar, values are a closed domain, and
  immutable sets share compact backing storage without a fixed capacity.
- `TerminalColorPolicy`, exposing the same stdio color enablement and depth
  detection used by `Console::stdio` to widget and cell-grid renderers.
- `ResolvedColor` and `Color::resolve`, the single backend-neutral color-depth
  conversion used by ANSI and Ratatui renderers.
- The complete Laidout layout engine is re-exported as `termosaic::laidout`.
  Consumers can use its generic documents, renderers, workspaces, tables,
  ingestion helpers, prelude, and feature-gated research APIs through the
  preserved Laidout namespace. Termosaic's `laidout-research` feature enables
  Laidout's `research` feature.

### Changed

- `TokenStyle` gained the `background` and `attrs` fields. Code that constructs
  it with a struct literal must add them or `..TokenStyle::default()`; every
  constructor function is unaffected.
- `TokenStyle` is `Clone` rather than `Copy`; its shared attribute handle keeps
  the value compact while allowing an open number of backend attributes.
- `ThemeRule::clear_attr` removes an inherited backend attribute.
- Backgrounds are written as SGR 48 at every color depth: `48;2` for truecolor,
  `48;5` for 256-color, and the color's declared ANSI fallback at 16-color depth.

### Fixed

- `AnsiColor::Bright*` rendered as its non-bright counterpart at
  `ColorDepth::Ansi16`. The aixterm code was written before the normal fallback,
  and SGR is last-wins, so the fallback overrode the bright color on every
  terminal. The fallback now comes first and the bright code follows it, so
  terminals implementing 90-97 and 100-107 get the bright color and terminals
  ignoring those codes keep the fallback. Output for bright colors changes from
  `\x1b[94m\x1b[34m` to `\x1b[34m\x1b[94m`.

## 0.2.2 - 2026-07-25

### Changed

- Updated the private layout backend to Laidout 0.3.0.
- Adopted Laidout's constructor-based capacity contract while keeping backend
  types and version evolution behind Termosaic's private integration seam.

## 0.2.1 - 2026-07-24

### Added

- `StyledRenderWorkspace` and `render_styled_into` for retained, allocation-free
  styled rendering after warm-up.
- Explicit stdio and injected-writer presets for common human, machine-text,
  opaque-byte, and non-terminal console configurations.

### Changed

- Updated the optional progress backend to Indicatif 0.18.6, removing the
  unmaintained `number_prefix` dependency.

## 0.2.0 - 2026-07-19

### Added

- Prepared human documents with reusable Growable and zero-allocation Fixed
  rendering workspaces.
- Fast and Exact layout strategies backed by the standalone Laidout kernel.
- Native semantic components for diagnostics, lists, pairs, tables, structured
  text, syntax tokens, and customizable default themes.
- Theme-resolved `StyledLine` and `StyledRun` output for cell-grid and widget
  consumers, with a separately versioned Ratatui adapter.
- Adaptive semantic pretty-JSON, validated NDJSON, word wrapping, fixed-width
  text, line, and word formatters.
- Exact `ByteSize` formatting with human-scale binary units.
- Background-aware dark, light, and agnostic theme selection, with optional
  bounded OSC 11 probing behind `background-probe`.
- The `termosaic-tree-sitter` integration crate for highlighted or structurally
  formatted syntax trees.

### Changed

- `Doc` is now an opaque semantic document constructed through methods rather
  than public enum variants.
- Human preparation, reservation, layout, and rendering failures use distinct
  Termosaic-owned error types.
- Fast fitting is display-column accurate, including zero-width text.

### Compatibility

This is a breaking pre-1.0 release. See
[`docs/migration-0.2.md`](docs/migration-0.2.md) for constructor, error,
rendering, and dependency migration guidance.

## 0.1.1 - 2026-07-18

- Removed repository-root tool auto-loading that interfered with Git consumers.

## 0.1.0 - 2026-07-18

- Initial standalone Termosaic release.

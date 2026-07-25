# Changelog

All notable changes to Termosaic are documented here.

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

# Changelog

All notable changes to `termosaic-ratatui` are documented here.

## 0.3.0 (unreleased)

- Use Termosaic 0.4 and its Laidout 0.4 integration.

## 0.2.0 - 2026-07-25

### Added

- `TokenStyle::background` converts to a ratatui background color.
- `StyleConverter::attrs`, a hook for giving a host's own attribute vocabulary
  an effect ratatui can express but Termosaic's core fields cannot. The default
  implementation ignores every attribute, matching Termosaic's own writers.
- `to_color_at_depth`, for hosts that need Termosaic RGB colors converted to
  truecolor, the nearest xterm-256 index, or the declared ANSI fallback.

### Changed

- Requires Termosaic 0.3.

## 0.1.0 - 2026-07-24

### Added

- Conversion from Termosaic `TokenStyle` and `Color` values to matching
  `ratatui-core` styles and colors.
- Borrowing conversion of `StyledLine` collections into Ratatui `Line` and
  `Text` values without ANSI escapes.
- Area-aware `render_doc` and reusable `render_prepared_doc` integration paths
  that paint directly into Ratatui buffers.
- `RatatuiRenderer` for retained frame-to-frame rendering without intermediate
  Ratatui text vectors.
- `StyleConverter` for application-owned color quantization and palette policy.
- Buffer-level integration coverage for semantic styling and wrapped layout.

# Changelog

All notable changes to `termosaic-ratatui` are documented here.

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

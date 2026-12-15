# Changelog

All notable changes to Laidout are documented here.

## 0.4.0 (unreleased)

- Kept the Metal test panel visible across Spaces and checked visibility
  changes between display-link callbacks. Added drawable IDs, an optional
  display trace and separate counts for skipped draws and long intervals.
- Matched the Unicode 17 grapheme corpus and the Rust 1.85 dependency
  requirements on fresh builds. Tested retained frames with LF and CRLF.
- Added full-screen Metal presentation with display-link scheduling, a
  full-resolution readback check and a wait for the last visible frame.
  Both visible modes now reject half-period changes on adaptive displays.

- Preserved glyph overhangs and cursor order across physical lines.
  Document painting only needs scratch for visible rows.
- Used cached widths for fitting document lines, direct placement for
  left-to-right text and sparse glyph indexes for atlas batches.
- Checked every Metal presentation interval, including short intervals
  and the transition out of warmup. Reported long intervals where the GPU
  had already finished before the preceding presentation.

- Added shared document snapshots, worker-prepared edits, constant-time
  publication with stale-edit rejection and incremental atlas row uploads.
- Added break span IDs for consumers retaining non-copyable styles.
- Measured edit publication and presentation latency in the Metal example.
  The offscreen test now enforces the single-frame deadline.

- Added editable `TextDocument` blocks with paragraph-local reshaping and
  viewport painting in document byte coordinates.
- Added an append-only `GlyphAtlas`, fixed-capacity GPU instance batches
  and a Metal example with software readback comparison and presentation
  timing. Production dependencies contain no serialization framework.
- Corrected terminal kerning at soft wraps and caret ownership at viewport
  boundaries. Indexed long unwrapped lines for horizontal scrolling.
- Added pinned Unicode grapheme, line break and bidi checks. Improved breaks
  around numbers, currency and wide opening punctuation.
- Added optional `typography` support for reusable OpenType shaping, font
  fallback, cached subpixel glyphs, clipped host drawing and a premultiplied
  RGBA canvas. Pixel layouts share geometry for painting and editing.
- Added `StyledText` for contiguous styled fragments and annotated frames,
  full-width tab intervals, safe emergency wrapping and hit-test affinity.
- Added visual bidi runs, disjoint selection rectangles, caret affinity and
  shaper-controlled breaks. Host-provided levels work in the default build.
  The optional `bidi` feature provides reusable Unicode analysis.
- Added anchored viewport reflow with `Paragraph::lines_from`. Visible lines
  can be streamed directly from an editor's source line index.
- Added caller-buffered frame styling, inherited paint overrides and borrowed
  source style spans with optional style-aware measurement. Repainting can
  reuse the existing geometry.
- Added caller-buffered `Paragraph` layout, source-aware caret lookup and
  optional host-measured grapheme advances. Cluster and line slices can be
  reused across edits without allocating.
- Added retained `LayoutFrame` indexes, visible-range iteration, text IDs,
  measured visitor events, and fixed-capacity frame updates.
- Added Unicode, grapheme, and no-wrap policies. Ingestion keeps extended
  graphemes together, normalizes Unicode line separators, and measures
  disjoint source slices for tab stops.
- Fixed Fast lookahead for optional whitespace, suffixes after fills, and
  compact multiline tables. Exact costs and tie ordering are unchanged.
- Removed worst-case output reservation from owned rendering, respected fixed
  workspace limits, and made annotation splitting linear in spans plus output.

## 0.3.1 - 2026-07-25

### Changed

- Updated the optional `num-bigint` research dependency to 0.5.
- Updated the checkout and artifact-upload GitHub Actions to v7.
- Manifest contract tests now verify feature relationships without coupling
  them to dependency versions.

### Fixed

- Allocation tests now scope measurement to the active test thread, preventing
  unrelated test-harness allocations from affecting results.

## 0.3.0 - 2026-07-25

### Added

- A reusable `Renderer` with owned, `fmt::Write`, and `io::Write` paths.
- Generic classified-text ingestion, token constructors, and aligned tables.
- Explicit-width text runs for host-controlled display measurement.
- DAG-preserving `Doc::map_annotations` and a common `prelude`.
- Stable error-kind enums, capacity constructors, and complete public API
  documentation.
- GitHub workflows for cross-platform verification, dependency policy, API
  compatibility, and trusted publishing.
- Repository contribution, security, conduct, issue, and review policies.

### Changed

- Annotation preparation now interns shared values by identity and no longer
  requires `Eq + Hash`.
- Public error and capacity types are non-exhaustive so compatible variants and
  fields can be added in later releases.
- Release verification captures fresh benchmark evidence from a clean checkout
  instead of depending on untracked local artifacts.
- Benchmark artifacts identify source, harness, adapters, workloads,
  dependencies, toolchain, and host without external design artifacts.
- GitHub Actions dependencies are pinned to immutable commits.
- Published package contents use an explicit allowlist.

### Compatibility

This is a breaking pre-1.0 release. See
[`docs/migration-0.3.md`](docs/migration-0.3.md) for migration guidance.

## 0.2.0 - 2026-07-19

### Added

- Immutable prepared documents and reusable Growable or Fixed render
  workspaces.
- Column-accurate Fast rendering and exact cost-minimizing rendering.
- Strict rendering with zero allocator calls after capacity reservation.
- Structural annotations, penalties, prepared tables, deterministic resource
  accounting, and typed exhaustion or domain failures.
- A sealed exact-cost production kernel plus research-only arbitrary-precision
  oracle engines and machine-checked cost laws.

### Changed

- Consumer documents use an opaque generic `Doc<A>` and explicit preparation
  before allocation-controlled rendering.
- Cost and output limits are checked instead of saturated or silently clamped.
- Research engines and arbitrary-precision costs require the `research` feature.

### Compatibility

This is a breaking pre-1.0 release. See
[`docs/migration-0.2.md`](docs/migration-0.2.md) for migration guidance.

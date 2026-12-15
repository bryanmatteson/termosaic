# Changelog

All notable changes to `termosaic-tree-sitter` are documented here.

## 0.3.0 (unreleased)

- Use Termosaic 0.4 and its Laidout 0.4 integration.

## 0.2.1 - 2026-07-25

### Changed

- Requires Termosaic 0.3.

## 0.2.0 - 2026-07-24

### Added

- Reusable Tree-sitter highlighting that produces fixed-width semantic
  Termosaic documents while preserving source text.
- A validated, customizable mapping from Tree-sitter capture names to
  Termosaic token stacks, including insert-or-replace customization.
- One-step standard and customized language configuration constructors.
- Structurally compatible injection capture maps and a `for_injection`
  constructor that guarantees shared capture ordering.
- A structural `TreeFormatter` path for language-owned layout choices.
- Typed malformed-event, source-range, capture-map, and injection failures.

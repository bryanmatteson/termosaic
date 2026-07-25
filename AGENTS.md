# Termosaic workspace contributor contract

This workspace contains independently publishable crates. Laidout is a
standalone layout kernel and must not depend on Termosaic. Termosaic re-exports
the complete Laidout crate as `termosaic::laidout` while retaining its own
semantic document and rendering APIs. Tree-sitter integration remains optional
and isolated in `termosaic-tree-sitter`.

Preserve the hard separation between human, machine-text, and opaque-byte
output; instance-owned destination policy; semantic tokens and
application-owned themes; Unicode-safe layout; and the absence of
process-global output state.

Run `./scripts/verify.sh` after public API, rendering, feature, dependency, or
workspace changes. Do not introduce catch-all public error variants to make a
failing contract test pass. Optional backends remain private implementation
details; Laidout is the explicit public exception.

# Termosaic workspace

This repository contains four independently publishable Rust libraries:

- [`laidout`](crates/laidout): a standalone prepared-document layout kernel;
- [`termosaic`](crates/termosaic): semantic, structured console output built on
  Laidout through a private backend seam;
- [`termosaic-ratatui`](crates/termosaic-ratatui): ratatui rendering for
  Termosaic styled documents;
- [`termosaic-tree-sitter`](crates/termosaic-tree-sitter): Tree-sitter semantic
  highlighting integration for Termosaic.

Laidout has no dependency on Termosaic and is usable on its own. The dependency
direction is `termosaic-ratatui -> termosaic -> laidout`, and likewise
`termosaic-tree-sitter -> termosaic -> laidout`.

Run the complete workspace verifier with:

```sh
./scripts/verify.sh
```

Crates are versioned and published independently. Registry publication follows
dependency order: Laidout, Termosaic, then `termosaic-ratatui` and
`termosaic-tree-sitter` in either order.

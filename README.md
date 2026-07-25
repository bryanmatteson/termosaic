# Termosaic workspace

This repository contains four independently publishable Rust libraries:

- [`laidout`](crates/laidout): a standalone prepared-document layout kernel;
- [`termosaic`](crates/termosaic): semantic, structured console output built on
  Laidout, with the complete kernel available as `termosaic::laidout`;
- [`termosaic-ratatui`](crates/termosaic-ratatui): ratatui rendering for
  Termosaic styled documents;
- [`termosaic-tree-sitter`](crates/termosaic-tree-sitter): Tree-sitter semantic
  highlighting integration for Termosaic.

Laidout has no dependency on Termosaic and is usable on its own. Termosaic also
re-exports the full crate under the `termosaic::laidout` namespace for
applications that need direct kernel access without a second dependency
declaration. The dependency direction is
`termosaic-ratatui -> termosaic -> laidout`, and likewise
`termosaic-tree-sitter -> termosaic -> laidout`.

Run the complete workspace verifier with:

```sh
./scripts/verify.sh
```

Crates are versioned and published independently. Registry publication follows
dependency order: Laidout, Termosaic, then `termosaic-ratatui` and
`termosaic-tree-sitter` in either order.

For a coordinated Termosaic release, verify and push the release commit, create
its `vMAJOR.MINOR.PATCH` tag locally, publish the changed crates in dependency
order, then push the tag. The `Release` workflow verifies the tagged workspace
and exact registry versions before creating the GitHub release. Registry
credentials remain local to the publisher and are not stored in GitHub.

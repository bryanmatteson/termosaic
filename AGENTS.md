# Termosaic contributor contract

Termosaic is a standalone semantic console-output library. Preserve the hard
separation between human, machine-text, and opaque-byte output; instance-owned
destination policy; semantic tokens and application-owned themes; Unicode-safe
layout; and the absence of process-global output state.

Run `./scripts/verify.sh` after public API, rendering, feature, or dependency changes.
Do not introduce catch-all public error variants to make a failing contract test
pass. Optional backends remain private implementation details.

# Migrating Termosaic from 0.1 to 0.2

Termosaic 0.2 replaces its public document enum and production layout-event
interpreter with an opaque semantic document backed by Laidout’s standalone
prepared kernel. Laidout is a private implementation dependency: no public
Termosaic signature exposes it.

## Document constructors

Replace direct enum variants with methods:

```rust
// 0.1: Doc::Concat(vec![Doc::Text(...), Doc::Line])
// 0.2:
let doc = termosaic::Doc::concat([termosaic::Doc::text("value"), termosaic::Doc::line()]);
```

Available methods include `empty`, `text`, `from_text`, `line`, `soft_line`,
`hard_line`, `token`, `group`, `fill`, `nest`, `align`, `concat`, `join`,
`choice`, `penalize`, and `prepare`. Equality is semantic/canonical rather than
enum-tree identity, and Debug intentionally hides backend handles.

The new `formatters` module provides named constructors for common policies:
`word_wrapped`, `fixed_width`, configurable tab expansion, `lines`, and
`words`. With the `json` feature, `formatters::json::pretty` returns an adaptive
semantic human `Doc`; `formatters::json::ndjson` and `ndjson_records` return
validated `MachineText` instead. `MachineTextWriter::write_ndjson` is the
explicitly named streaming equivalent of `write_json_line`.

Termosaic text construction remains infallible and sanitizing. Extremely large
aggregate documents can now fail at `prepare`/write with a typed
`HumanPrepareError` if their complete consumer output or cost domain is not
representable.

## Rendering choices

`HumanWriter::doc` remains the ergonomic Fast wrapper. `doc_with` selects Fast
or Exact for an unprepared document. Repeated callers should retain a writer,
prepare once, and call `doc_prepared`; strict callers warm or reserve capacity
then call `doc_strict`.

New failures are Termosaic-owned `HumanPrepareError`, `HumanReserveError`,
`HumanLayoutError`, and `HumanRenderError` variants. Fixed exhaustion never
falls back to another strategy and never writes partial document bytes.

## Fast zero-width correction

The old interpreter charged a synthetic fit unit even for zero-width text. It
could therefore break a group that fit in display columns. At width two, the
canonical bytes change from
`"\u{200b}\u{200b}\u{200b}\u{200b}\nx\n"` to
`"\u{200b}\u{200b}\u{200b}\u{200b} x\n"`. This is the only authorized
compatibility class and has no switch; use `hard_line` to request a break.

## Dependencies

The crate version is `0.2.0`, it requires `laidout = "0.2.0"`, and its private
ANSI oracle is pinned to `console = "=0.16.4"`. Existing output-class, theme,
Unicode, JSON, progress, and table boundaries are unchanged.

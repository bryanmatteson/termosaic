# termosaic-tree-sitter

Tree-sitter integration for Termosaic's semantic document model.

The crate supports two complementary paths:

- `SemanticHighlighter` converts Tree-sitter highlight events into fixed-width,
  semantically tokenized `termosaic::Doc` values.
- `TreeFormatter` lets a language integration walk its syntax tree and construct
  structural layout choices directly.

It owns no grammar dependencies. Applications provide a Tree-sitter language,
queries, and optional injection configurations while Termosaic supplies the
semantic vocabulary and theme resolution.

## Highlighting JSON

Tree-sitter 0.26 uses the last matching highlight pattern for a node.
In `tree-sitter-json` 0.24.8 the general string rule follows the key rule.
Append the key pattern once during setup so a theme can distinguish property
names from string values.

```toml
[dependencies]
termosaic = { version = "0.4", default-features = false }
termosaic-tree-sitter = "0.3"
tree-sitter-json = "0.24.8"
```

```rust
use termosaic::{HumanLayoutOptions, StyledRenderWorkspace, themes, tokens};
use termosaic_tree_sitter::{
    CaptureMap, CodeOptions, LanguageConfiguration, SemanticHighlighter,
};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut captures = CaptureMap::standard().customize();
    captures.set("string.special.key", [tokens::SYNTAX_PROPERTY])?;
    captures.set("escape", [tokens::SYNTAX_STRING_ESCAPE])?;
    let highlights = format!(
        "{}\n(pair key: (string) @string.special.key)",
        tree_sitter_json::HIGHLIGHTS_QUERY
    );
    let language = LanguageConfiguration::from_language(
        tree_sitter_json::LANGUAGE.into(),
        "json",
        &highlights,
        "",
        "",
        captures.build(),
    )?;
    let options = CodeOptions::new().root_token(tokens::LANGUAGE_JSON);
    let mut highlighter = SemanticHighlighter::new();
    let source = r#"{"status":"ready"}"#;
    let prepared = highlighter.document(&language, source, &options)?.prepare()?;
    let mut workspace = StyledRenderWorkspace::new();
    let lines = prepared.render_styled_into(
        40u16.try_into()?,
        &themes::default(),
        HumanLayoutOptions::fast(),
        &mut workspace,
    )?;
    assert_eq!(lines[0].text(), source);
    assert!(lines[0].runs().iter().any(|run| run.token() == &tokens::SYNTAX_PROPERTY));
    Ok(())
}
```

Reuse the language configuration and highlighter for the next edit.
Keep the prepared document, theme and workspace for redraws and resizes.
Use `runs()` to paint each styled fragment directly. The `text()` call in
the assertion builds an owned string for comparison.

Applications select their own grammar. The crate supports Rust 1.88 and
newer, matching Termosaic itself. `LanguageConfiguration::standard(language,
name, highlights_query)` is the shortest path for grammars whose queries use
the standard capture vocabulary. `standard_with_queries` adds injection and
local-variable queries, `from_language` accepts a customized `CaptureMap`, and
`new` remains available for applications that already own a raw
`HighlightConfiguration`.

Injected languages use the same ordered capture vocabulary because Tree-sitter
highlight indices are positional. `LanguageConfiguration::for_injection`
reuses the parent map. Independently built maps are accepted when
`CaptureMap::is_compatible_with` confirms matching names, order, and token
stacks.

## Dependency compatibility

This release targets `tree-sitter` and `tree-sitter-highlight` 0.26.11 and
compatible 0.26 patch releases. Both crates are re-exported as
`termosaic_tree_sitter::tree_sitter` and
`termosaic_tree_sitter::tree_sitter_highlight`. These paths avoid
duplicate-version type mismatches. Grammar crates remain application-selected
and are not dependencies of this adapter.

## License

MIT

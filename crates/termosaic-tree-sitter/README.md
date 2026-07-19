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

```rust
use termosaic::tokens;
use termosaic_tree_sitter::{
    CaptureMap, CodeOptions, LanguageConfiguration, SemanticHighlighter,
};
use tree_sitter_highlight::HighlightConfiguration;

# fn example() -> Result<(), Box<dyn std::error::Error>> {
let mut captures = CaptureMap::standard().customize();
captures.insert("string.special.key", [tokens::SYNTAX_PROPERTY])?;
captures.insert("escape", [tokens::SYNTAX_STRING_ESCAPE])?;

let highlights = HighlightConfiguration::new(
    tree_sitter_json::LANGUAGE.into(),
    "json",
    tree_sitter_json::HIGHLIGHTS_QUERY,
    "",
    "",
)?;
let language = LanguageConfiguration::new(highlights, captures.build());
let options = CodeOptions::new().root_token(tokens::LANGUAGE_JSON);
let doc = SemanticHighlighter::new().document(
    &language,
    r#"{"status":"ready"}"#,
    &options,
)?;
# let _ = doc;
# Ok(())
# }
```

The grammar in this example is a development dependency only; consumers select
and version their own Tree-sitter grammars. The crate supports Rust 1.88 and
newer, matching Termosaic itself.

## License

MIT

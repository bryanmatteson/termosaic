# termosaic-ratatui

Ratatui rendering for Termosaic styled documents.

Termosaic lays out semantic documents with application-owned themes.
`termosaic-ratatui` converts styled lines into `ratatui-core` text without ANSI
escapes. It integrates with Ratatui hosts that resolve a compatible
`ratatui-core`.

## Example

```toml
[dependencies]
termosaic = { version = "0.4", default-features = false }
termosaic-ratatui = "0.3"
```

```rust
use termosaic::{AnsiColor, Color, Doc, HumanLayoutOptions, Theme, TokenStyle, tokens};
use termosaic_ratatui::ratatui_core::{buffer::Buffer, layout::Rect};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let theme = Theme::builder("demo")
        .rule(
            tokens::STATUS_SUCCESS,
            TokenStyle::bold(Color::Ansi(AnsiColor::Green)),
        )?
        .build()?;
    let doc = Doc::token_text(tokens::STATUS_SUCCESS, "ready");

    let area = Rect::new(0, 0, 20, 1);
    let mut buffer = Buffer::empty(area);
    let prepared = doc.prepare()?;
    let mut renderer = termosaic_ratatui::RatatuiRenderer::new();
    renderer.render_prepared_doc(
        &prepared,
        &theme,
        HumanLayoutOptions::fast(),
        area,
        &mut buffer,
    )?;
    assert_eq!(buffer.cell((0, 0)).unwrap().symbol(), "r");
    Ok(())
}
```

Termosaic performs layout at the selected column width. Conversion is
width-independent. Resizable hosts prepare the document once, retain a
`RatatuiRenderer`, and call `render_prepared_doc` with the current area each
frame. The renderer reuses layout and styled buffers and paints runs directly,
without intermediate Ratatui `Text` or `Line` vectors.

The lower-level `to_style`, `to_color`, `to_color_at_depth`, `to_line`, and
`to_text` functions serve hosts that own layout or painting. `StyleConverter` and
`RatatuiRenderer::with_converter` define application color quantization and
palette substitution.

RGB colors convert to `ratatui` RGB values directly; the ANSI fallback carried
by Termosaic colors is not consulted because color-depth policy belongs to the
ratatui backend. Hosts with a detected `ColorDepth` can use
`to_color_at_depth` to preserve RGB, select the nearest xterm-256 color, or use
the declared ANSI fallback.

## Dependency compatibility

This release uses `ratatui-core = "0.1.2"`. Public Ratatui types are re-exported
through `termosaic_ratatui::ratatui_core`, preventing duplicate-version type
mismatches. Full `ratatui` integrations resolve a `ratatui-core` release
compatible with this adapter.

## Backgrounds and host attributes

Termosaic backgrounds convert to ratatui backgrounds. Backend-owned attributes
are ignored by default; implement `StyleConverter::attrs` to act on a vocabulary
your host mints:

```rust
use termosaic::{AttrSet, AttrValue, Color, StyleAttr};
use termosaic_ratatui::{StyleConverter, ratatui_core};
use ratatui_core::style::{Modifier, Style};

const REVERSED: StyleAttr = StyleAttr::from_static("ratatui.reversed");

struct HostConverter;

impl StyleConverter for HostConverter {
    fn color(&self, color: Color) -> ratatui_core::style::Color {
        termosaic_ratatui::to_color(color)
    }

    fn attrs(&self, attrs: AttrSet, style: Style) -> Style {
        match attrs.get(REVERSED).and_then(AttrValue::as_flag) {
            Some(true) => style.add_modifier(Modifier::REVERSED),
            _ => style,
        }
    }
}
```

## License

MIT

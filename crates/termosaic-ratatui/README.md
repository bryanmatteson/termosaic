# termosaic-ratatui

Ratatui rendering for Termosaic styled documents.

Termosaic lays out semantic documents with application-owned themes;
`termosaic-ratatui` converts the resulting styled lines into `ratatui-core`
text so cell-grid hosts can paint them without ANSI escapes. It targets
`ratatui-core` only, so it works with any ratatui version or backend built on
the same core — including hosting shells such as TurtleTap surfaces.

## Example

```rust
use std::num::NonZeroU16;

use ratatui_core::buffer::Buffer;
use ratatui_core::layout::Rect;
use ratatui_core::widgets::Widget;
use termosaic::{AnsiColor, Color, Doc, HumanLayoutOptions, Theme, TokenStyle, tokens};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let theme = Theme::builder("demo")
        .rule(
            tokens::STATUS_SUCCESS,
            TokenStyle::bold(Color::Ansi(AnsiColor::Green)),
        )?
        .build()?;
    let doc = Doc::token_text(tokens::STATUS_SUCCESS, "ready");
    let lines = doc.render_styled(
        NonZeroU16::new(20).expect("non-zero"),
        &theme,
        HumanLayoutOptions::fast(),
    )?;

    let area = Rect::new(0, 0, 20, 1);
    let mut buffer = Buffer::empty(area);
    termosaic_ratatui::to_text(&lines).render(area, &mut buffer);
    Ok(())
}
```

Layout happens in Termosaic at a chosen column width; conversion here is
width-independent. Hosts that resize — a TurtleTap `Surface`, for example —
re-render the prepared document when the target area's width changes and paint
the converted text each frame.

RGB colors convert to `ratatui` RGB values directly; the ANSI fallback carried
by Termosaic colors is not consulted because color-depth policy belongs to the
ratatui backend.

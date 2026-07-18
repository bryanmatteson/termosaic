# Termosaic

Semantic terminal output, composed.

Termosaic is a reusable Rust library for structured CLI presentation. It keeps
human output, machine-readable text, and opaque bytes as distinct capabilities;
renders semantic tokens through application-owned themes; lays out documents and
tables without splitting Unicode graphemes; and coordinates human diagnostics with
stderr progress.

The library owns no process-global stdout, stderr, color, theme, or progress state.
Each `Console` instance receives explicit destination capabilities and output
classes, so mixed human and machine streams cannot silently contaminate each other.

## Features

| Feature | Default | Capability |
|---|---:|---|
| `serde` | via `json` | Validated serialization for names and tokens |
| `json` | yes | Compact and pretty machine-readable JSON writers |
| `progress` | yes | Coordinated stderr progress handles |
| `adaptive-tables` | no | Width-aware borderless tables |

The core library, including human and machine-text writers, opaque bytes,
semantic tokens, themes, document layout, and fixed tables, builds with default
features disabled.

## Example

```rust
use termosaic::{
    ColorChoice, ColorDepth, Console, ConsoleOptions, DestinationOptions,
    OutputClass, Span, Stream, TerminalCapabilities, themes, tokens,
};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let destination = DestinationOptions {
        output_class: OutputClass::Human,
        color: ColorChoice::Never,
        terminal: TerminalCapabilities {
            is_terminal: false,
            color_depth: ColorDepth::Ansi16,
            width: None,
            interactive_cursor: false,
        },
    };
    let console = Console::with_writers(
        std::io::stdout(),
        std::io::stderr(),
        ConsoleOptions {
            stdout: destination,
            stderr: destination,
            theme: themes::default(),
        },
    )?;

    console
        .human(Stream::Stdout)?
        .line(&[Span::new(tokens::STATUS_SUCCESS, "composed")])?;
    Ok(())
}
```

See [`examples/basic.rs`](examples/basic.rs) for a compilable example and
[`docs/original-koda-console-proposal.md`](docs/original-koda-console-proposal.md)
for the accepted design from which the standalone library was extracted.

## Verification

```sh
./scripts/verify.sh
```

This checks formatting, every feature lane, core/default/all-feature tests,
the example, and Clippy with warnings denied.

## License

MIT

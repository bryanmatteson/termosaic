use termosaic::{
    ColorChoice, ColorDepth, Console, ConsoleOptions, DestinationOptions, OutputClass, Span,
    Stream, TerminalCapabilities, formatters, themes, tokens,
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
    console
        .human(Stream::Stdout)?
        .doc(&formatters::word_wrapped(
            "Semantic documents wrap to the destination width.",
        ))?;
    Ok(())
}

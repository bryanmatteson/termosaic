use termosaic::{Console, ConsoleOptions, OutputClass, Span, Stream, formatters, themes, tokens};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let console = Console::with_writers(
        std::io::stdout(),
        std::io::stderr(),
        ConsoleOptions::non_terminal(OutputClass::Human, OutputClass::Human, themes::default()),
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

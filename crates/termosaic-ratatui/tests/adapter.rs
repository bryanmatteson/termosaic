use std::num::NonZeroU16;

use ratatui_core::buffer::Buffer;
use ratatui_core::layout::Rect;
use ratatui_core::style::{Color as RatatuiColor, Modifier};
use ratatui_core::widgets::Widget;
use termosaic::{AnsiColor, Color, Doc, HumanLayoutOptions, Theme, TokenStyle, tokens};
use termosaic_ratatui::{to_color, to_style, to_text};

fn width(columns: u16) -> NonZeroU16 {
    NonZeroU16::new(columns).expect("test width is non-zero")
}

#[test]
fn ansi_colors_map_to_matching_escape_codes() {
    assert_eq!(to_color(Color::Ansi(AnsiColor::White)), RatatuiColor::Gray);
    assert_eq!(
        to_color(Color::Ansi(AnsiColor::BrightBlack)),
        RatatuiColor::DarkGray
    );
    assert_eq!(
        to_color(Color::Ansi(AnsiColor::BrightWhite)),
        RatatuiColor::White
    );
    assert_eq!(to_color(Color::Ansi(AnsiColor::Red)), RatatuiColor::Red);
}

#[test]
fn rgb_colors_convert_directly_and_ignore_the_ansi_fallback() {
    let color = Color::Rgb {
        red: 95,
        green: 135,
        blue: 175,
        fallback: AnsiColor::Blue,
    };
    assert_eq!(to_color(color), RatatuiColor::Rgb(95, 135, 175));
}

#[test]
fn attributes_become_modifiers() {
    let style = to_style(TokenStyle {
        foreground: Some(Color::Ansi(AnsiColor::Green)),
        bold: true,
        dim: true,
        underline: true,
    });
    assert_eq!(style.fg, Some(RatatuiColor::Green));
    assert!(style.add_modifier.contains(Modifier::BOLD));
    assert!(style.add_modifier.contains(Modifier::DIM));
    assert!(style.add_modifier.contains(Modifier::UNDERLINED));
}

#[test]
fn default_style_converts_to_the_neutral_ratatui_style() {
    let style = to_style(TokenStyle::default());
    assert_eq!(style.fg, None);
    assert!(style.add_modifier.is_empty());
}

#[test]
fn styled_document_paints_into_a_buffer() {
    let theme = Theme::builder("test")
        .rule(
            tokens::STATUS_SUCCESS,
            TokenStyle::bold(Color::Ansi(AnsiColor::Green)),
        )
        .expect("status.success rule is new")
        .build()
        .expect("theme builds");
    let doc = Doc::concat([
        Doc::token_text(tokens::STATUS_SUCCESS, "ok"),
        Doc::hard_line(),
        Doc::text("plain"),
    ]);
    let lines = doc
        .render_styled(width(10), &theme, HumanLayoutOptions::fast())
        .expect("styled rendering succeeds");

    let area = Rect::new(0, 0, 10, 2);
    let mut buffer = Buffer::empty(area);
    to_text(&lines).render(area, &mut buffer);

    let first = buffer.cell((0, 0)).expect("cell inside area");
    assert_eq!(first.symbol(), "o");
    assert_eq!(first.fg, RatatuiColor::Green);
    assert!(first.modifier.contains(Modifier::BOLD));

    let second_line = buffer.cell((0, 1)).expect("cell inside area");
    assert_eq!(second_line.symbol(), "p");
    assert_eq!(second_line.fg, RatatuiColor::Reset);
}

#[test]
fn wrapped_prose_fills_multiple_ratatui_lines() {
    let theme = Theme::builder("test").build().expect("theme builds");
    let doc = Doc::from_text("alpha beta gamma", termosaic::TextLayout::Prose);
    let lines = doc
        .render_styled(width(10), &theme, HumanLayoutOptions::exact())
        .expect("styled rendering succeeds");

    let text = to_text(&lines);
    assert_eq!(text.lines.len(), 2);
    assert_eq!(text.lines[0].to_string(), "alpha beta");
    assert_eq!(text.lines[1].to_string(), "gamma");
}

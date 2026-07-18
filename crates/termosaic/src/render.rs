use console::{Attribute, Color as BackendColor, Style};

use crate::{AnsiColor, Color, ColorDepth, Stream, Theme, TokenId, TokenStyle};

pub(crate) fn render_text(
    theme: &Theme,
    token: &TokenId,
    text: &str,
    depth: ColorDepth,
    color_enabled: bool,
    stream: Stream,
) -> String {
    if !color_enabled || text.is_empty() {
        return text.to_owned();
    }
    let token_style = theme.resolve(token);
    let Some((style, explicit_bright_ansi)) = backend_style(token_style, depth, stream) else {
        return text.to_owned();
    };
    let rendered = style.apply_to(text).to_string();
    match explicit_bright_ansi {
        Some(code) => format!("\x1b[{code}m{rendered}\x1b[0m"),
        None => rendered,
    }
}

fn backend_style(
    style: TokenStyle,
    depth: ColorDepth,
    stream: Stream,
) -> Option<(Style, Option<u8>)> {
    if style == TokenStyle::default() {
        return None;
    }

    let mut backend = match stream {
        Stream::Stdout => Style::new().for_stdout(),
        Stream::Stderr => Style::new().for_stderr(),
    }
    .force_styling(true);

    let mut explicit_bright_ansi = None;
    if let Some(foreground) = style.foreground {
        (backend, explicit_bright_ansi) = match foreground {
            Color::Ansi(color) => apply_ansi(backend, color),
            Color::Rgb {
                red,
                green,
                blue,
                fallback,
            } => match depth {
                ColorDepth::TrueColor => {
                    (backend.fg(BackendColor::TrueColor(red, green, blue)), None)
                }
                ColorDepth::Ansi256 => (
                    backend.fg(BackendColor::Color256(quantize_ansi256(red, green, blue))),
                    None,
                ),
                ColorDepth::Ansi16 => apply_ansi(backend, fallback),
            },
        };
    }
    if style.bold {
        backend = backend.attr(Attribute::Bold);
    }
    if style.dim {
        backend = backend.attr(Attribute::Dim);
    }
    if style.underline {
        backend = backend.attr(Attribute::Underlined);
    }
    Some((backend, explicit_bright_ansi))
}

fn apply_ansi(style: Style, color: AnsiColor) -> (Style, Option<u8>) {
    let (color, bright_code) = match color {
        AnsiColor::Black => (BackendColor::Black, None),
        AnsiColor::Red => (BackendColor::Red, None),
        AnsiColor::Green => (BackendColor::Green, None),
        AnsiColor::Yellow => (BackendColor::Yellow, None),
        AnsiColor::Blue => (BackendColor::Blue, None),
        AnsiColor::Magenta => (BackendColor::Magenta, None),
        AnsiColor::Cyan => (BackendColor::Cyan, None),
        AnsiColor::White => (BackendColor::White, None),
        AnsiColor::BrightBlack => (BackendColor::Black, Some(90)),
        AnsiColor::BrightRed => (BackendColor::Red, Some(91)),
        AnsiColor::BrightGreen => (BackendColor::Green, Some(92)),
        AnsiColor::BrightYellow => (BackendColor::Yellow, Some(93)),
        AnsiColor::BrightBlue => (BackendColor::Blue, Some(94)),
        AnsiColor::BrightMagenta => (BackendColor::Magenta, Some(95)),
        AnsiColor::BrightCyan => (BackendColor::Cyan, Some(96)),
        AnsiColor::BrightWhite => (BackendColor::White, Some(97)),
    };
    match bright_code {
        Some(code) => (style, Some(code)),
        None => (style.fg(color), None),
    }
}

/// Deterministically quantize RGB into xterm indices 16 through 255.
pub(crate) fn quantize_ansi256(red: u8, green: u8, blue: u8) -> u8 {
    const CUBE: [u8; 6] = [0, 95, 135, 175, 215, 255];
    let mut best_index = 16u8;
    let mut best_distance = u64::MAX;

    for (r_index, &candidate_red) in CUBE.iter().enumerate() {
        for (g_index, &candidate_green) in CUBE.iter().enumerate() {
            for (b_index, &candidate_blue) in CUBE.iter().enumerate() {
                let index = 16 + 36 * r_index as u8 + 6 * g_index as u8 + b_index as u8;
                choose_candidate(
                    red,
                    green,
                    blue,
                    candidate_red,
                    candidate_green,
                    candidate_blue,
                    index,
                    &mut best_index,
                    &mut best_distance,
                );
            }
        }
    }

    for gray_index in 0u8..=23 {
        let value = 8 + 10 * gray_index;
        choose_candidate(
            red,
            green,
            blue,
            value,
            value,
            value,
            232 + gray_index,
            &mut best_index,
            &mut best_distance,
        );
    }
    best_index
}

#[allow(clippy::too_many_arguments)]
fn choose_candidate(
    red: u8,
    green: u8,
    blue: u8,
    candidate_red: u8,
    candidate_green: u8,
    candidate_blue: u8,
    candidate_index: u8,
    best_index: &mut u8,
    best_distance: &mut u64,
) {
    let distance = red_mean_distance(
        red,
        green,
        blue,
        candidate_red,
        candidate_green,
        candidate_blue,
    );
    if distance < *best_distance || (distance == *best_distance && candidate_index < *best_index) {
        *best_distance = distance;
        *best_index = candidate_index;
    }
}

fn red_mean_distance(
    red: u8,
    green: u8,
    blue: u8,
    candidate_red: u8,
    candidate_green: u8,
    candidate_blue: u8,
) -> u64 {
    let red_mean = (u64::from(red) + u64::from(candidate_red)) / 2;
    let delta_red = i64::from(red) - i64::from(candidate_red);
    let delta_green = i64::from(green) - i64::from(candidate_green);
    let delta_blue = i64::from(blue) - i64::from(candidate_blue);
    let red_squared = delta_red.unsigned_abs().pow(2);
    let green_squared = delta_green.unsigned_abs().pow(2);
    let blue_squared = delta_blue.unsigned_abs().pow(2);
    (((512 + red_mean) * red_squared) >> 8)
        + 4 * green_squared
        + (((767 - red_mean) * blue_squared) >> 8)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rgb_quantization_matches_independent_reference_boundaries() {
        let fixture = include_str!("../tests/fixtures/console-color-quantization.toml");
        let mut red = None;
        let mut green = None;
        let mut blue = None;
        let mut cases = Vec::new();
        for line in fixture.lines() {
            let Some((key, value)) = line.split_once(" = ") else {
                continue;
            };
            let parsed = value.parse::<u8>();
            match (key, parsed) {
                ("red", Ok(value)) => red = Some(value),
                ("green", Ok(value)) => green = Some(value),
                ("blue", Ok(value)) => blue = Some(value),
                ("expected_index", Ok(expected)) => {
                    if let (Some(red), Some(green), Some(blue)) = (red, green, blue) {
                        cases.push((red, green, blue, expected));
                    }
                    red = None;
                    green = None;
                    blue = None;
                }
                _ => {}
            }
        }
        assert_eq!(cases.len(), 9, "fixture case count changed");
        for (red, green, blue, expected) in cases {
            assert_eq!(
                quantize_ansi256(red, green, blue),
                expected,
                "vector ({red}, {green}, {blue})"
            );
            assert_eq!(expected, reference_quantize(red, green, blue));
        }
    }

    #[test]
    fn pinned_rgb_index_and_direct_ansi_color_are_depth_invariant() {
        assert_eq!(quantize_ansi256(255, 85, 85), 203);

        let token = TokenId::from_static("status.error.test");
        let theme = Theme::inheriting("ansi-depth-test", &crate::themes::default())
            .rule(
                token.clone(),
                TokenStyle {
                    foreground: Some(Color::Ansi(AnsiColor::BrightCyan)),
                    bold: true,
                    dim: false,
                    underline: false,
                },
            )
            .and_then(crate::ThemeBuilder::build)
            .expect("valid test theme");
        let rendered = [
            ColorDepth::Ansi16,
            ColorDepth::Ansi256,
            ColorDepth::TrueColor,
        ]
        .map(|depth| render_text(&theme, &token, "value", depth, true, Stream::Stdout));
        assert_eq!(rendered[0], rendered[1]);
        assert_eq!(rendered[1], rendered[2]);
        assert!(!rendered[0].contains("38;5;") && !rendered[0].contains("38;2;"));
    }

    fn reference_quantize(red: u8, green: u8, blue: u8) -> u8 {
        let cube = [0u8, 95, 135, 175, 215, 255];
        let mut candidates = Vec::new();
        for (r, &candidate_red) in cube.iter().enumerate() {
            for (g, &candidate_green) in cube.iter().enumerate() {
                for (b, &candidate_blue) in cube.iter().enumerate() {
                    candidates.push((
                        16 + 36 * r as u8 + 6 * g as u8 + b as u8,
                        candidate_red,
                        candidate_green,
                        candidate_blue,
                    ));
                }
            }
        }
        candidates.extend((0u8..=23).map(|index| {
            let value = 8 + 10 * index;
            (232 + index, value, value, value)
        }));
        candidates
            .into_iter()
            .map(|(index, candidate_red, candidate_green, candidate_blue)| {
                let red_mean = (u64::from(red) + u64::from(candidate_red)) / 2;
                let dr = (i64::from(red) - i64::from(candidate_red)).unsigned_abs();
                let dg = (i64::from(green) - i64::from(candidate_green)).unsigned_abs();
                let db = (i64::from(blue) - i64::from(candidate_blue)).unsigned_abs();
                let distance = (((512 + red_mean) * dr * dr) >> 8)
                    + 4 * dg * dg
                    + (((767 - red_mean) * db * db) >> 8);
                (distance, index)
            })
            .min()
            .map_or(16, |(_, index)| index)
    }
}

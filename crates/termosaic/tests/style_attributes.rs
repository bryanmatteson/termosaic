//! Background colors and backend-owned style attributes.

use std::num::NonZeroU16;

use termosaic::{
    AnsiColor, AttrSet, AttrValue, Color, Doc, HumanLayoutOptions, StyleAttr,
    StyledRenderWorkspace, Theme, ThemeBuilder, ThemeRule, TokenId, TokenStyle, tokens,
};

const UI: TokenId = TokenId::from_static("ui");
const SELECTION: TokenId = TokenId::from_static("ui.selection");
const GRID_FILL: StyleAttr = StyleAttr::from_static("grid.fill");
const REVERSED: StyleAttr = StyleAttr::from_static("ratatui.reversed");

const NAVY: Color = Color::Rgb {
    red: 47,
    green: 53,
    blue: 73,
    fallback: AnsiColor::Blue,
};
const CREAM: Color = Color::Rgb {
    red: 192,
    green: 202,
    blue: 245,
    fallback: AnsiColor::White,
};

fn theme_with(token: TokenId, style: TokenStyle) -> Theme {
    Theme::builder("attributes-test")
        .rule(token, style)
        .and_then(ThemeBuilder::build)
        .expect("valid theme")
}

#[test]
fn background_survives_theme_resolution() {
    let theme = theme_with(SELECTION, TokenStyle::on(CREAM, NAVY));
    let style = theme.resolve(&SELECTION);

    assert_eq!(style.foreground, Some(CREAM));
    assert_eq!(style.background, Some(NAVY));
}

#[test]
fn background_only_styles_leave_the_foreground_alone() {
    let theme = theme_with(SELECTION, TokenStyle::background(NAVY));
    let style = theme.resolve(&SELECTION);

    assert_eq!(style.foreground, None);
    assert_eq!(style.background, Some(NAVY));
}

/// A theme where `ui` carries the colors and `ui.selection` patches on top.
fn hierarchy(child: ThemeRule) -> Theme {
    Theme::builder("attributes-test")
        .rule(UI, TokenStyle::on(CREAM, NAVY))
        .and_then(|builder| builder.patch(SELECTION, child))
        .and_then(ThemeBuilder::build)
        .expect("valid theme")
}

#[test]
fn a_patch_can_set_and_clear_the_background_independently() {
    let cleared = hierarchy(ThemeRule::new().clear_background());
    let style = cleared.resolve(&SELECTION);
    assert_eq!(style.background, None);
    assert_eq!(
        style.foreground,
        Some(CREAM),
        "clearing the background must not disturb the foreground"
    );

    let recolored = hierarchy(ThemeRule::new().with_background(CREAM));
    assert_eq!(recolored.resolve(&SELECTION).background, Some(CREAM));
}

#[test]
fn inherited_backgrounds_pass_through_untouched_patches() {
    let bolded = hierarchy(ThemeRule::new().with_bold(true));

    let style = bolded.resolve(&SELECTION);
    assert!(style.bold);
    assert_eq!(
        style.background,
        Some(NAVY),
        "an ancestor's background is inherited"
    );
}

#[test]
fn attributes_survive_theme_resolution() {
    let theme = theme_with(
        SELECTION,
        TokenStyle::background(NAVY)
            .with_attr(GRID_FILL, AttrValue::Number(0x2591))
            .with_attr(REVERSED, AttrValue::Flag(true)),
    );

    let style = theme.resolve(&SELECTION);
    assert_eq!(style.attrs.get(GRID_FILL), Some(AttrValue::Number(0x2591)));
    assert_eq!(style.attrs.get(REVERSED), Some(AttrValue::Flag(true)));
}

#[test]
fn a_patch_overlays_attributes_without_dropping_inherited_ones() {
    let patched = Theme::builder("attributes-test")
        .rule(
            UI,
            TokenStyle::foreground(CREAM).with_attr(GRID_FILL, AttrValue::Number(1)),
        )
        .and_then(|builder| {
            builder.patch(
                SELECTION,
                ThemeRule::new().with_attr(REVERSED, AttrValue::Flag(true)),
            )
        })
        .and_then(ThemeBuilder::build)
        .expect("valid theme");

    let style = patched.resolve(&SELECTION);
    assert_eq!(
        style.attrs.get(GRID_FILL),
        Some(AttrValue::Number(1)),
        "an untouched attribute is inherited"
    );
    assert_eq!(style.attrs.get(REVERSED), Some(AttrValue::Flag(true)));
}

#[test]
fn a_patch_replaces_an_attribute_it_names() {
    let patched = Theme::builder("attributes-test")
        .rule(
            UI,
            TokenStyle::foreground(CREAM).with_attr(GRID_FILL, AttrValue::Number(1)),
        )
        .and_then(|builder| {
            builder.patch(
                SELECTION,
                ThemeRule::new().with_attr(GRID_FILL, AttrValue::Number(2)),
            )
        })
        .and_then(ThemeBuilder::build)
        .expect("valid theme");

    assert_eq!(
        patched.resolve(&SELECTION).attrs.get(GRID_FILL),
        Some(AttrValue::Number(2))
    );
    assert_eq!(patched.resolve(&SELECTION).attrs.len(), 1);
}

#[test]
fn a_patch_can_clear_an_inherited_attribute() {
    let patched = Theme::builder("attributes-test")
        .rule(
            UI,
            TokenStyle::foreground(CREAM).with_attr(GRID_FILL, AttrValue::Number(1)),
        )
        .and_then(|builder| builder.patch(SELECTION, ThemeRule::new().clear_attr(GRID_FILL)))
        .and_then(ThemeBuilder::build)
        .expect("valid theme");

    assert_eq!(patched.resolve(&SELECTION).attrs.get(GRID_FILL), None);
}

#[test]
fn resolved_attribute_sets_are_not_capacity_bounded() {
    let mut parent = TokenStyle::default();
    for name in [
        "grid.a0", "grid.a1", "grid.a2", "grid.a3", "grid.a4", "grid.a5", "grid.a6", "grid.a7",
        "grid.a8", "grid.a9", "grid.a10", "grid.a11",
    ] {
        parent = parent.with_attr(
            StyleAttr::checked(name).expect("valid attribute"),
            AttrValue::Flag(true),
        );
    }
    let child_attr = StyleAttr::from_static("grid.child");
    let theme = Theme::builder("attributes-test")
        .rule(UI, parent)
        .and_then(|builder| {
            builder.patch(
                SELECTION,
                ThemeRule::new().with_attr(child_attr, AttrValue::Number(13)),
            )
        })
        .and_then(ThemeBuilder::build)
        .expect("valid theme");

    let resolved = theme.resolve(&SELECTION);
    assert_eq!(resolved.attrs.len(), 13);
    assert_eq!(resolved.attrs.get(child_attr), Some(AttrValue::Number(13)));
}

#[test]
fn replacement_rules_clear_inherited_extensions() {
    let theme = Theme::builder("attributes-test")
        .rule(
            UI,
            TokenStyle::background(NAVY).with_attr(GRID_FILL, AttrValue::Number(1)),
        )
        .and_then(|builder| builder.rule(SELECTION, TokenStyle::default()))
        .and_then(ThemeBuilder::build)
        .expect("valid theme");

    let resolved = theme.resolve(&SELECTION);
    assert_eq!(resolved.background, None);
    assert!(resolved.attrs.is_empty());
}

#[test]
fn token_style_retains_a_compact_shared_attribute_handle() {
    assert!(
        std::mem::size_of::<TokenStyle>() <= 32,
        "TokenStyle grew beyond its compact shared-storage contract"
    );
}

#[test]
fn default_styles_carry_no_background_and_no_attributes() {
    let style = TokenStyle::default();
    assert_eq!(style.background, None);
    assert_eq!(style.attrs, AttrSet::new());
    assert!(style.attrs.is_empty());
}

#[test]
fn styled_runs_expose_background_and_attributes_to_cell_grid_hosts() {
    let theme = theme_with(
        SELECTION,
        TokenStyle::on(CREAM, NAVY).with_attr(REVERSED, AttrValue::Flag(true)),
    );
    let prepared = Doc::token_text(SELECTION, "selected")
        .prepare()
        .expect("prepare");
    let mut workspace = StyledRenderWorkspace::new();
    let lines = prepared
        .render_styled_into(
            NonZeroU16::new(40).expect("width"),
            &theme,
            HumanLayoutOptions::fast(),
            &mut workspace,
        )
        .expect("render");

    let run = lines[0].runs().first().expect("one run");
    assert_eq!(run.text(), "selected");
    assert_eq!(run.style().background, Some(NAVY));
    assert_eq!(run.style().attrs.get(REVERSED), Some(AttrValue::Flag(true)));
}

#[test]
fn unstyled_text_is_unaffected_by_the_new_fields() {
    let theme = termosaic::themes::default();
    let style = theme.resolve(&tokens::TEXT);
    assert_eq!(style.background, None);
    assert!(style.attrs.is_empty());
}

#[test]
fn retained_layers_invalidate_on_theme_identity_and_preserve_break_inheritance() {
    let first = theme_with(UI, TokenStyle::on(CREAM, NAVY));
    let second = theme_with(UI, TokenStyle::on(NAVY, CREAM));
    let doc = Doc::token(
        UI,
        Doc::nest(
            2,
            Doc::concat([
                Doc::text("first"),
                Doc::hard_line(),
                Doc::token_text(SELECTION, "second"),
            ]),
        ),
    )
    .prepare()
    .unwrap();
    let mut workspace = StyledRenderWorkspace::new();
    let width = NonZeroU16::new(18).unwrap();
    let options = HumanLayoutOptions::fast();
    for theme in [&first, &second, &first] {
        let lines = doc
            .render_styled_into(width, theme, options, &mut workspace)
            .unwrap();
        assert_eq!(lines[1].text(), "  second");
        let runs = lines[1].runs();
        assert_eq!(runs[0].token(), &UI);
        assert_eq!(runs[0].style(), theme.resolve_stack([&tokens::TEXT, &UI]));
        assert_eq!(runs[1].token(), &SELECTION);
        assert_eq!(
            runs[1].style(),
            theme.resolve_stack([&tokens::TEXT, &UI, &SELECTION])
        );
    }
    let other = Doc::token_text(UI, "other").prepare().unwrap();
    let changed = other
        .render_styled_into(width, &first, options, &mut workspace)
        .unwrap();
    assert_eq!(changed.len(), 1);
    assert_eq!(changed[0].text(), "other");
}

#[cfg(feature = "typography")]
#[test]
fn termosaic_reexports_the_pixel_renderer() {
    use termosaic::laidout::paint::Canvas;
    use termosaic::laidout::typography::FontSystem;
    assert_eq!(termosaic::laidout::VERSION, "0.4.0");
    assert_eq!(FontSystem::new().cached_glyphs(), 0);
    let mut pixels = [[0u8; 4]; 2];
    Canvas::new(&mut pixels, 2, 1)
        .unwrap()
        .clear([1, 2, 3, 255]);
    assert_eq!(pixels, [[1, 2, 3, 255]; 2]);
}

//! Shared look: Mica layers, cards and the type scale, in the spirit of
//! Windows 11 (Fluent) surfaces. The window background is Mica; everything
//! drawn on top is translucent so the material still shows.

use gpui::{App, Global, Hsla, IntoElement, ParentElement, Styled, div, hsla, px};
use gpui_component::{ActiveTheme as _, StyledExt as _};

/// Height of the tab bar and of the sidebar header next to it, so their
/// bottom edges form one line.
pub const BAR_H: f32 = 40.;
/// Height of controls in those bars (tabs, profile switcher).
pub const BAR_CONTROL_H: f32 = 30.;

/// Translucent surface colors for the current theme (light or dark).
#[derive(Clone, Copy)]
pub struct Surfaces {
    /// Content layer under the tabs (the "page" on top of Mica).
    pub layer: Hsla,
    pub layer_border: Hsla,
    /// Layer behind a terminal grid: more opaque for readable text, the
    /// backdrop tint still shows.
    pub terminal: Hsla,
    /// Cards on the layer (settings rows, panels).
    pub card: Hsla,
    pub card_border: Hsla,
    /// Divider between rows inside a card.
    pub divider: Hsla,
    /// Hover and selected fill for list and nav items.
    pub hover: Hsla,
    pub selected: Hsla,
}

/// Set while the window background is a picture: a picture has more
/// contrast than Mica, so the terminal layer covers it a little more.
pub struct PictureBackdrop(pub bool);

impl Global for PictureBackdrop {}

pub fn surfaces(cx: &App) -> Surfaces {
    let white = |a: f32| hsla(0., 0., 1., a);
    let black = |a: f32| hsla(0., 0., 0., a);
    let picture = cx.try_global::<PictureBackdrop>().is_some_and(|p| p.0);
    if cx.theme().is_dark() {
        Surfaces {
            layer: white(0.035),
            layer_border: white(0.07),
            terminal: black(if picture { 0.45 } else { 0.32 }),
            card: white(0.045),
            card_border: black(0.25),
            divider: black(0.3),
            hover: white(0.06),
            selected: white(0.09),
        }
    } else {
        Surfaces {
            layer: white(0.5),
            layer_border: black(0.07),
            terminal: white(if picture { 0.8 } else { 0.72 }),
            card: white(0.7),
            card_border: black(0.08),
            divider: black(0.06),
            hover: black(0.04),
            selected: black(0.06),
        }
    }
}

/// Large page title (settings pages, welcome).
pub fn page_title(text: impl Into<gpui::SharedString>) -> impl IntoElement {
    div()
        .text_2xl()
        .font_semibold()
        .line_height(px(32.))
        .child(text.into())
}

/// Heading above a group of cards.
pub fn section_title(text: impl Into<gpui::SharedString>) -> impl IntoElement {
    div()
        .pt_4()
        .pb_1p5()
        .px_1()
        .text_sm()
        .font_semibold()
        .child(text.into())
}

/// Description under a page or section title, above its cards.
pub fn section_desc(text: impl Into<gpui::SharedString>, cx: &App) -> gpui::Div {
    div()
        .px_1()
        .pb_2()
        .text_xs()
        .text_color(cx.theme().muted_foreground)
        .child(text.into())
}

/// The frame of a card: translucent, rounded, bordered, content clipped at the
/// corners.
pub fn card(s: &Surfaces) -> gpui::Div {
    div()
        .v_flex()
        .rounded_lg()
        .border_1()
        .border_color(s.card_border)
        .bg(s.card)
        .overflow_hidden()
}

/// The "add" row at the end of a list, the same in every list (settings
/// rows like "New profile", macros, identities): a card with a plus icon,
/// what gets added, and the button that adds it.
pub fn add_row(
    text: impl Into<gpui::SharedString>,
    button: impl IntoElement,
    cx: &App,
) -> gpui::Div {
    let s = surfaces(cx);
    let muted = cx.theme().muted_foreground;
    div()
        .h_flex()
        .w_full()
        .min_h(px(64.))
        .gap_4()
        .px_4()
        .py_2()
        .rounded_lg()
        .border_1()
        .border_color(s.card_border)
        .bg(s.card)
        .child(
            div()
                .flex_none()
                .w(px(20.))
                .flex()
                .justify_center()
                .child(gpui_component::Icon::new(gpui_component::IconName::Plus).text_color(muted)),
        )
        .child(div().flex_1().min_w_0().text_sm().child(text.into()))
        .child(div().flex_none().child(button))
}

/// WCAG relative luminance of an opaque color.
pub fn luminance(c: Hsla) -> f32 {
    let c = c.to_rgb();
    let lin = |v: f32| {
        if v <= 0.040_45 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * lin(c.r) + 0.7152 * lin(c.g) + 0.0722 * lin(c.b)
}

/// WCAG contrast ratio of two opaque colors (1 to 21).
pub fn contrast(a: Hsla, b: Hsla) -> f32 {
    let (la, lb) = (luminance(a), luminance(b));
    (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
}

/// White or near-black, whichever reads better on `bg` (text on an accent
/// fill: white on Rift purple, black on orange or green).
pub fn text_on(bg: Hsla) -> Hsla {
    let white: Hsla = gpui::white();
    let black: Hsla = gpui::rgb(0x111111).into();
    if contrast(white, bg) >= 4.5 || contrast(white, bg) >= contrast(black, bg) {
        white
    } else {
        black
    }
}

/// `c` darkened (light theme) or lightened (dark theme) in small steps until
/// it reaches `min` contrast against `bg`. Keeps the hue.
pub fn with_contrast(c: Hsla, bg: Hsla, min: f32) -> Hsla {
    let mut c = Hsla { a: 1., ..c };
    let darken = luminance(bg) > 0.18;
    for _ in 0..40 {
        if contrast(c, bg) >= min {
            break;
        }
        c.l = if darken {
            (c.l - 0.02).max(0.)
        } else {
            (c.l + 0.02).min(1.)
        };
    }
    c
}

/// Opaque window color the UI's text and borders sit on (Mica's Windows 11
/// base: #F3F3F3 light, #202020 dark), for contrast math.
pub fn window_bg(dark: bool) -> Hsla {
    if dark {
        gpui::rgb(0x202020).into()
    } else {
        gpui::rgb(0xf3f3f3).into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn contrast_matches_wcag() {
        let (w, b): (Hsla, Hsla) = (gpui::white(), gpui::black());
        assert!((contrast(w, b) - 21.).abs() < 0.1);
        let grey: Hsla = gpui::rgb(0x767676).into();
        assert!((contrast(grey, w) - 4.54).abs() < 0.05);
    }

    #[test]
    fn text_on_accents_is_readable() {
        for hex in [
            0x8344ff, 0x3b82f6, 0x14b8a6, 0x22c55e, 0xf97316, 0xec4899, 0xef4444, 0xffff00,
        ] {
            let bg: Hsla = gpui::rgb(hex).into();
            assert!(contrast(text_on(bg), bg) >= 4.5, "{hex:06x}");
        }
    }

    #[test]
    fn with_contrast_reaches_target() {
        let bg = window_bg(false);
        let c = with_contrast(gpui::rgb(0x22c55e).into(), bg, 3.);
        assert!(contrast(c, bg) >= 3.);
        let bg = window_bg(true);
        let c = with_contrast(gpui::rgb(0x1e3a8a).into(), bg, 3.);
        assert!(contrast(c, bg) >= 3.);
    }
}

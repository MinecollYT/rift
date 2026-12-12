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

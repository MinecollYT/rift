//! Number fields in the UI language: "1,2" and "10.000" in German, both
//! separators accepted when typing. gpui-component's own stepping parses
//! with a dot only, so the steppers here are driven by Rift.

use gpui::{App, AppContext as _, Entity, Window};
use gpui_component::input::{InputEvent, InputState, NumberInputEvent, StepAction};

use crate::i18n;

/// Range and step of a number field.
#[derive(Clone, Copy)]
pub struct Spec {
    pub min: f64,
    pub max: f64,
    pub step: f64,
}

impl Spec {
    pub const fn new(min: f64, max: f64, step: f64) -> Self {
        Self { min, max, step }
    }

    /// Decimals shown (from the step: 0.1 -> 1).
    pub fn places(&self) -> usize {
        i18n::places_for_step(self.step)
    }

    /// `v` as the field shows it. A whole number has no decimals ("13", "12,5").
    pub fn format(&self, v: f64) -> String {
        let places = if v.fract() == 0. { 0 } else { self.places() };
        i18n::number(v, places)
    }

    /// What the user typed, clamped to the range. `None` if it is no number.
    pub fn parse(&self, text: &str) -> Option<f64> {
        i18n::parse_number(text, self.places()).map(|v| v.clamp(self.min, self.max))
    }
}

/// Terminal font size, in the settings and on the welcome page. The step also
/// gives the decimals: with whole steps "12,5" would be read as 125.
pub const FONT_SIZE: Spec = Spec::new(6., 72., 0.5);

/// A number field state showing `value`. The stepper buttons and arrow keys
/// step in `spec` and emit [`InputEvent::Change`] like typing does; on blur
/// the text is clamped and reformatted.
pub fn state(value: f64, spec: Spec, window: &mut Window, cx: &mut App) -> Entity<InputState> {
    let text = spec.format(value);
    let state = cx.new(|cx| {
        let mut s = InputState::new(window, cx).default_value(text);
        // No built-in stepping: it would parse "1,2" as nothing.
        s.set_step(None, window, cx);
        s
    });
    window
        .subscribe(
            &state,
            cx,
            move |state, ev: &NumberInputEvent, window, cx| {
                let NumberInputEvent::Step(action) = ev;
                let cur = spec.parse(&state.read(cx).value()).unwrap_or(spec.min);
                let next = match action {
                    StepAction::Increment => cur + spec.step,
                    StepAction::Decrement => cur - spec.step,
                };
                // Snap to the step grid so 1.25 + 0.1 does not drift.
                let places = spec.places() as i32;
                let next = ((next * 10f64.powi(places)).round() / 10f64.powi(places))
                    .clamp(spec.min, spec.max);
                if next != cur {
                    let text = spec.format(next);
                    state.update(cx, |s, cx| s.replace_all(text, window, cx));
                }
            },
        )
        .detach();
    window
        .subscribe(&state, cx, move |state, ev: &InputEvent, window, cx| {
            if matches!(ev, InputEvent::Blur) {
                let raw = state.read(cx).value().to_string();
                if let Some(v) = spec.parse(&raw) {
                    let text = spec.format(v);
                    if text != raw {
                        state.update(cx, |s, cx| s.set_value(text, window, cx));
                    }
                }
            }
        })
        .detach();
    state
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn font_size_takes_both_separators_and_stays_in_range() {
        assert_eq!(FONT_SIZE.parse("12,5"), Some(12.5));
        assert_eq!(FONT_SIZE.parse("12.5"), Some(12.5));
        assert_eq!(FONT_SIZE.parse("13"), Some(13.));
        assert_eq!(FONT_SIZE.parse("2"), Some(6.));
        assert_eq!(FONT_SIZE.parse("100"), Some(72.));
        assert_eq!(FONT_SIZE.parse("x"), None);
    }

    /// What a field shows is read back as the same number, and a whole one has
    /// no ",0" behind it.
    #[test]
    fn whole_numbers_have_no_decimals() {
        assert_eq!(FONT_SIZE.format(13.), "13");
        assert_eq!(FONT_SIZE.parse(&FONT_SIZE.format(13.)), Some(13.));
        assert_eq!(FONT_SIZE.parse(&FONT_SIZE.format(12.5)), Some(12.5));
    }
}

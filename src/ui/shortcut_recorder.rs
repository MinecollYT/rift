//! Shortcut field used wherever a shortcut is set (Settings > Keyboard, the
//! macro editor): the text input plus a Record button. While recording, the
//! next key press (a second one within [`SEQUENCE_WINDOW`] makes a sequence
//! like `ctrl-b c`) is written into the input in Rift's binding syntax.
//! Escape cancels, Backspace as the first key clears the field.
//!
//! Recording takes the keys from a keystroke interceptor: GPUI runs those
//! before it matches key bindings, so neither Rift's shortcuts nor the
//! terminal see the keys while recording. Focus sits on the recorder's own
//! element meanwhile, which has no text input handler, so no character is
//! typed anywhere either.

use std::time::{Duration, Instant};

use gpui::{
    App, ClickEvent, Context, ElementId, Entity, EventEmitter, FocusHandle,
    InteractiveElement as _, IntoElement, Keystroke, ParentElement as _, RenderOnce, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Window, div,
    prelude::FluentBuilder as _,
};
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::input::{Input, InputState};
use gpui_component::{
    ActiveTheme as _, Icon, IconName, Selectable as _, Sizable as _, StyledExt as _,
};
use rust_i18n::t;

use super::icons::RiftIcon;
use crate::keymap;

/// How long after a key the recorder waits for a second key of a sequence.
pub const SEQUENCE_WINDOW: Duration = Duration::from_millis(1000);

/// What a key press did to a recording.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    /// A lone modifier: keep waiting.
    Ignore,
    /// First key of a possible sequence; wait up to [`SEQUENCE_WINDOW`].
    Wait,
    /// Recording finished: the new value (`None` clears the field).
    Done(Option<String>),
    /// Escape: keep the old value.
    Cancel,
}

/// The keys recorded so far, without any UI (unit tested).
#[derive(Debug, Default)]
pub struct Capture {
    strokes: Vec<String>,
    last: Option<Instant>,
}

impl Capture {
    /// Feeds one key press at `now`.
    pub fn key(&mut self, k: &Keystroke, now: Instant) -> Step {
        let Some(stroke) = keymap::binding_from_keystroke(k) else {
            return Step::Ignore;
        };
        if let Some(step) = self.expired(now) {
            // The second key came too late; it is not part of the shortcut.
            return step;
        }
        let plain = !k.modifiers.modified();
        if plain && k.key == "escape" {
            return Step::Cancel;
        }
        if plain && k.key == "backspace" && self.strokes.is_empty() {
            return Step::Done(None);
        }
        self.strokes.push(stroke);
        self.last = Some(now);
        if self.strokes.len() >= 2 {
            Step::Done(Some(self.value()))
        } else {
            Step::Wait
        }
    }

    /// The finished recording once [`SEQUENCE_WINDOW`] has passed since the
    /// last key, `None` while still waiting or before the first key.
    pub fn expired(&self, now: Instant) -> Option<Step> {
        let last = self.last?;
        (now.duration_since(last) >= SEQUENCE_WINDOW).then(|| Step::Done(Some(self.value())))
    }

    /// The keys so far, e.g. `ctrl-b` while waiting for a second key.
    pub fn value(&self) -> String {
        self.strokes.join(" ")
    }
}

/// Emitted after a recording wrote a new value into the input.
pub struct Recorded;

/// State of one shortcut field: the caller's input and the recording.
pub struct ShortcutRecorder {
    input: Entity<InputState>,
    /// Focused while recording (no text input handler behind it).
    focus: FocusHandle,
    /// The Record button's focus; it gets focus back after a recording.
    button_focus: FocusHandle,
    capture: Option<Capture>,
    /// Bumped per recording, so a stale sequence timer does nothing.
    generation: u64,
    intercept: Option<Subscription>,
    _blur: Subscription,
}

impl EventEmitter<Recorded> for ShortcutRecorder {}

impl ShortcutRecorder {
    /// Wraps `input`; typing into it keeps working as before.
    pub fn new(input: Entity<InputState>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        // Clicking elsewhere or switching windows ends the recording.
        let blur = cx.on_blur(&focus, window, |this, _, cx| this.stop(cx));
        Self {
            input,
            focus,
            button_focus: cx.focus_handle(),
            capture: None,
            generation: 0,
            intercept: None,
            _blur: blur,
        }
    }

    pub fn input(&self) -> &Entity<InputState> {
        &self.input
    }

    /// Starts recording as the Record button does (screenshot tour).
    #[cfg(feature = "audit-tour")]
    pub fn tour_start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.start(window, cx);
    }

    pub fn is_recording(&self) -> bool {
        self.capture.is_some()
    }

    fn toggle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_recording() {
            self.finish(Step::Cancel, window, cx);
        } else {
            self.start(window, cx);
        }
    }

    fn start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.generation += 1;
        self.capture = Some(Capture::default());
        let this = cx.entity().downgrade();
        let handle = window.window_handle();
        self.intercept = Some(cx.intercept_keystrokes(move |ev, window, cx| {
            if window.window_handle() != handle {
                return;
            }
            let Some(this) = this.upgrade() else { return };
            if !this.read(cx).is_recording() {
                return;
            }
            cx.stop_propagation();
            let keystroke = ev.keystroke.clone();
            this.update(cx, |r, cx| r.key(&keystroke, window, cx));
        }));
        window.focus(&self.focus, cx);
        cx.notify();
    }

    fn key(&mut self, k: &Keystroke, window: &mut Window, cx: &mut Context<Self>) {
        let Some(capture) = self.capture.as_mut() else {
            return;
        };
        match capture.key(k, Instant::now()) {
            Step::Ignore => {}
            Step::Wait => {
                let generation = self.generation;
                cx.spawn_in(window, async move |this, cx| {
                    cx.background_executor().timer(SEQUENCE_WINDOW).await;
                    this.update_in(cx, |r, window, cx| {
                        let step = r
                            .capture
                            .as_ref()
                            .filter(|_| r.generation == generation)
                            .and_then(|c| c.expired(Instant::now()));
                        if let Some(step) = step {
                            r.finish(step, window, cx);
                        }
                    })
                    .ok();
                })
                .detach();
                cx.notify();
            }
            step => self.finish(step, window, cx),
        }
    }

    /// Ends the recording; `Done` writes the value and tells the owner.
    fn finish(&mut self, step: Step, window: &mut Window, cx: &mut Context<Self>) {
        self.stop(cx);
        if let Step::Done(value) = step {
            let value = value.unwrap_or_default();
            self.input
                .update(cx, |s, cx| s.set_value(value, window, cx));
            cx.emit(Recorded);
        }
        window.focus(&self.button_focus, cx);
    }

    fn stop(&mut self, cx: &mut Context<Self>) {
        if self.capture.take().is_some() {
            self.generation += 1;
            self.intercept = None;
            cx.notify();
        }
    }
}

/// Renders a [`ShortcutRecorder`]: the input, or "Press keys..." while
/// recording, and the Record button.
#[derive(IntoElement)]
pub struct ShortcutField {
    recorder: Entity<ShortcutRecorder>,
    label: SharedString,
    small: bool,
}

impl ShortcutField {
    /// `label` names the field for screen readers (the action or "Shortcut").
    pub fn new(recorder: &Entity<ShortcutRecorder>, label: impl Into<SharedString>) -> Self {
        Self {
            recorder: recorder.clone(),
            label: label.into(),
            small: false,
        }
    }

    pub fn small(mut self) -> Self {
        self.small = true;
        self
    }
}

impl RenderOnce for ShortcutField {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let r = self.recorder.read(cx);
        let id = self.recorder.entity_id().as_u64();
        let recording = r.capture.as_ref().map(Capture::value);
        let (input, focus, button_focus) =
            (r.input.clone(), r.focus.clone(), r.button_focus.clone());
        let theme = cx.theme();
        let field = match &recording {
            Some(sofar) => {
                let text = if sofar.is_empty() {
                    t!("shortcut.press_keys").to_string()
                } else {
                    format!("{sofar} ...")
                };
                div()
                    .id(ElementId::NamedInteger("shortcut-recording".into(), id))
                    .track_focus(&focus)
                    .aria_label(format!("{}: {}", self.label, t!("shortcut.press_keys")))
                    .h_flex()
                    .w_full()
                    .map(|d| if self.small { d.h_6() } else { d.h_8() })
                    .px_2()
                    .rounded(theme.radius)
                    .border_1()
                    .border_color(theme.ring)
                    .bg(theme.background)
                    .text_sm()
                    .text_color(if sofar.is_empty() {
                        theme.muted_foreground
                    } else {
                        theme.foreground
                    })
                    .child(text)
                    .into_any_element()
            }
            None => Input::new(&input)
                .when(self.small, |i| i.small())
                .cleanable(true)
                .aria_label(self.label.clone())
                .into_any_element(),
        };
        let (tip, icon) = if recording.is_some() {
            (t!("shortcut.stop"), Icon::new(IconName::Close))
        } else {
            (t!("shortcut.record"), Icon::new(RiftIcon::Keyboard))
        };
        let tip = tip.to_string();
        let recorder = self.recorder.clone();
        div()
            .h_flex()
            .gap_1()
            .w_full()
            .child(div().flex_1().min_w_0().child(field))
            .child(
                Button::new(ElementId::NamedInteger("shortcut-record".into(), id))
                    .ghost()
                    .when(self.small, |b| b.small())
                    .icon(icon)
                    .track_focus(&button_focus)
                    .selected(recording.is_some())
                    .tooltip(tip.clone())
                    .accessibility_label(format!("{}: {tip}", self.label))
                    .on_click(move |_: &ClickEvent, window, cx| {
                        recorder.update(cx, |r, cx| r.toggle(window, cx));
                    }),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ks(s: &str) -> Keystroke {
        Keystroke::parse_with_os(s, gpui::OperatingSystem::Windows).unwrap()
    }

    #[test]
    fn single_key_waits_then_finishes_after_the_window() {
        let t0 = Instant::now();
        let mut c = Capture::default();
        assert_eq!(c.key(&ks("ctrl-alt-d"), t0), Step::Wait);
        assert_eq!(c.expired(t0 + Duration::from_millis(500)), None);
        assert_eq!(
            c.expired(t0 + SEQUENCE_WINDOW),
            Some(Step::Done(Some("ctrl-alt-d".into())))
        );
    }

    #[test]
    fn second_key_in_time_makes_a_sequence() {
        let t0 = Instant::now();
        let mut c = Capture::default();
        assert_eq!(c.key(&ks("ctrl-b"), t0), Step::Wait);
        assert_eq!(
            c.key(&ks("c"), t0 + Duration::from_millis(400)),
            Step::Done(Some("ctrl-b c".into()))
        );
    }

    #[test]
    fn late_second_key_is_dropped() {
        let t0 = Instant::now();
        let mut c = Capture::default();
        c.key(&ks("ctrl-b"), t0);
        assert_eq!(
            c.key(&ks("c"), t0 + Duration::from_millis(1500)),
            Step::Done(Some("ctrl-b".into()))
        );
    }

    #[test]
    fn modifiers_alone_are_ignored() {
        let t0 = Instant::now();
        let mut c = Capture::default();
        assert_eq!(c.key(&ks("control"), t0), Step::Ignore);
        assert_eq!(c.key(&ks("shift"), t0), Step::Ignore);
        assert_eq!(c.value(), "");
        assert_eq!(c.expired(t0 + SEQUENCE_WINDOW), None);
    }

    #[test]
    fn escape_cancels_and_backspace_clears() {
        let t0 = Instant::now();
        assert_eq!(Capture::default().key(&ks("escape"), t0), Step::Cancel);
        assert_eq!(
            Capture::default().key(&ks("backspace"), t0),
            Step::Done(None)
        );
        // With a modifier they are ordinary shortcuts.
        assert_eq!(
            Capture::default().key(&ks("ctrl-backspace"), t0),
            Step::Wait
        );
        // Escape after the first key still cancels.
        let mut c = Capture::default();
        c.key(&ks("ctrl-b"), t0);
        assert_eq!(c.key(&ks("escape"), t0), Step::Cancel);
        // Backspace as the second key is part of the sequence.
        let mut c = Capture::default();
        c.key(&ks("ctrl-b"), t0);
        assert_eq!(
            c.key(&ks("backspace"), t0),
            Step::Done(Some("ctrl-b backspace".into()))
        );
    }

    #[test]
    fn recorded_value_passes_the_typed_input_check() {
        let t0 = Instant::now();
        for s in [
            "ctrl-alt-d",
            "ctrl-shift-t",
            "alt-left",
            "f11",
            "ctrl--",
            "ctrl-!",
        ] {
            let mut c = Capture::default();
            c.key(&ks(s), t0);
            let Some(Step::Done(Some(v))) = c.expired(t0 + SEQUENCE_WINDOW) else {
                panic!("{s}");
            };
            assert_eq!(v, s);
            assert_eq!(
                crate::ui::settings::parse_binding_input(&v),
                Ok(Some(s.to_string()))
            );
        }
    }
}

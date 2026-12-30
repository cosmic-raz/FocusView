//! Event-time keyboard intent. No clipboard, filesystem or GUI side effects.
//! egui-winit emits semantic Copy/Cut/Paste instead of their key-down events.
use eframe::egui::{Event, InputState, Key, Modifiers, Vec2, vec2};

pub fn pressed(events: &[Event], wanted: Key, expected: Modifiers) -> bool {
    events.iter().any(|event| {
        matches!(event, Event::Key {
        key, pressed: true, repeat: false, modifiers, ..
    } if *key == wanted && modifiers.matches_exact(expected))
    })
}
pub fn zoom_factor(events: &[Event]) -> Option<f32> {
    let steps = events
        .iter()
        .map(|event| {
            let Event::Key {
                key,
                pressed: true,
                modifiers,
                ..
            } = event
            else {
                return 0;
            };
            match key {
                Key::ArrowUp | Key::Equals | Key::Plus
                    if modifiers.matches_exact(Modifiers::NONE) =>
                {
                    1
                }
                Key::Plus | Key::Equals if modifiers.matches_exact(Modifiers::SHIFT) => 1,
                Key::Minus if modifiers.matches_exact(Modifiers::SHIFT) => -1,
                Key::ArrowDown | Key::Minus if modifiers.matches_exact(Modifiers::NONE) => -1,
                _ => 0,
            }
        })
        .sum::<i32>();
    (steps != 0).then(|| 1.25_f32.powi(steps.clamp(-32, 32)))
}

pub struct PanNudge {
    pub delta: Vec2,
    pub smooth: bool,
}
pub fn pan_nudge(input: &InputState) -> Option<PanNudge> {
    // Reconstruct Space at the start of the frame. Its release and an arrow
    // press can arrive together, and the snapshot only stores the final state.
    let mut space = input
        .events
        .iter()
        .find_map(|event| match event {
            Event::Key {
                key: Key::Space,
                pressed,
                repeat: false,
                ..
            } => Some(!pressed),
            _ => None,
        })
        .unwrap_or_else(|| input.key_down(Key::Space));
    let mut nudge = None;
    let mut smooth = false;
    for event in &input.events {
        let Event::Key {
            key,
            pressed,
            modifiers,
            ..
        } = event
        else {
            continue;
        };
        if *key == Key::Space {
            space = *pressed;
        }
        if !pressed {
            continue;
        }
        let distance = if modifiers.matches_exact(Modifiers::SHIFT) {
            120.0
        } else if space && modifiers.matches_exact(Modifiers::NONE) {
            60.0
        } else {
            continue;
        };
        let direction = match key {
            Key::ArrowLeft => vec2(1., 0.),
            Key::ArrowRight => vec2(-1., 0.),
            Key::ArrowUp => vec2(0., 1.),
            Key::ArrowDown => vec2(0., -1.),
            _ => continue,
        };
        smooth = modifiers.matches_exact(Modifiers::SHIFT);
        *nudge.get_or_insert(Vec2::ZERO) += direction * distance;
    }
    nudge.map(|delta| PanNudge { delta, smooth })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Clipboard {
    Copy,
    CopyPath,
    Cut,
    ShiftDelete,
    Paste,
}
fn copy(modifiers: Modifiers) -> Option<Clipboard> {
    if modifiers.matches_exact(Modifiers::CTRL | Modifiers::SHIFT) {
        Some(Clipboard::CopyPath)
    } else if modifiers.matches_exact(Modifiers::CTRL) || !modifiers.any() {
        Some(Clipboard::Copy)
    } else {
        None
    }
}
#[derive(Default)]
pub struct State {
    modifiers: Modifiers,
    paste_modifiers: Modifiers,
    paste_armed: bool,
    shift_delete_armed: bool,
    saw_v_down: bool,
    paste_seen: bool,
}
impl State {
    /// Observe even while input is unavailable, so text/modal/focus ownership
    /// cannot leave a deferred clipboard action armed for the viewer.
    pub fn observe(&mut self, events: &[Event], available: bool) -> Option<Clipboard> {
        if !available {
            self.shift_delete_armed = false;
            self.paste_armed = false;
        }
        let mut command = None;
        for event in events {
            let intent = match event {
                Event::WindowFocused(_) => {
                    *self = Self::default();
                    None
                }
                Event::ModifiersChanged(modifiers) => {
                    if modifiers.ctrl && !self.modifiers.ctrl {
                        self.paste_seen = false;
                    }
                    self.modifiers = *modifiers;
                    if modifiers.ctrl {
                        self.paste_modifiers = *modifiers;
                        self.paste_armed = available;
                    }
                    None
                }
                Event::Copy => {
                    self.paste_armed = false;
                    copy(self.modifiers)
                }
                Event::Cut => {
                    // Windows maps Shift+Delete and the dedicated Cut key to Cut.
                    // Only a subsequent Delete release identifies the viewer shortcut.
                    self.shift_delete_armed =
                        available && self.modifiers.matches_exact(Modifiers::SHIFT);
                    self.paste_armed = false;
                    (self.modifiers.matches_exact(Modifiers::CTRL) || !self.modifiers.any())
                        .then_some(Clipboard::Cut)
                }
                Event::Key {
                    key: Key::Delete | Key::Cut,
                    pressed: false,
                    ..
                } => {
                    let armed = std::mem::take(&mut self.shift_delete_armed);
                    (armed
                        && matches!(
                            event,
                            Event::Key {
                                key: Key::Delete,
                                ..
                            }
                        ))
                    .then_some(Clipboard::ShiftDelete)
                }
                Event::Paste(_) => {
                    self.paste_seen = true;
                    (self.modifiers.matches_exact(Modifiers::CTRL)
                        || self.modifiers.matches_exact(Modifiers::SHIFT)
                        || !self.modifiers.any())
                    .then_some(Clipboard::Paste)
                }
                Event::Key {
                    key: Key::V,
                    pressed: true,
                    modifiers,
                    repeat: false,
                    ..
                } => {
                    self.saw_v_down = true;
                    let intent = modifiers
                        .matches_exact(Modifiers::CTRL)
                        .then_some(Clipboard::Paste);
                    self.paste_seen |= intent.is_some();
                    intent
                }
                Event::Key {
                    key: Key::V,
                    pressed: false,
                    ..
                } => {
                    // A file-only Windows clipboard has no text, so winit emits
                    // neither Paste nor V-down. Its V-up remains observable.
                    // Remember the initiating Ctrl across frames/release order;
                    // a real plain V-down or semantic Paste suppresses fallback.
                    let paste = self.paste_armed
                        && !self.saw_v_down
                        && !self.paste_seen
                        && self.paste_modifiers.matches_exact(Modifiers::CTRL);
                    self.paste_armed = false;
                    self.saw_v_down = false;
                    self.paste_seen = false;
                    paste.then_some(Clipboard::Paste)
                }
                Event::Key {
                    key: Key::C,
                    pressed: true,
                    modifiers,
                    repeat: false,
                    ..
                } if modifiers.any() => copy(*modifiers),
                Event::Key {
                    key: Key::X,
                    pressed: true,
                    modifiers,
                    repeat: false,
                    ..
                } if modifiers.matches_exact(Modifiers::CTRL) => Some(Clipboard::Cut),
                Event::Key {
                    key:
                        Key::ControlLeft
                        | Key::ControlRight
                        | Key::ShiftLeft
                        | Key::ShiftRight
                        | Key::AltLeft
                        | Key::AltRight
                        | Key::SuperLeft
                        | Key::SuperRight,
                    ..
                } => None,
                Event::Key { pressed: true, .. } => {
                    self.shift_delete_armed = false;
                    self.paste_armed = false;
                    None
                }
                _ => None,
            };
            if available && command.is_none() {
                command = intent;
            }
        }
        command
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn key(key: Key, down: bool, modifiers: Modifiers) -> Event {
        Event::Key {
            key,
            physical_key: None,
            pressed: down,
            repeat: false,
            modifiers,
        }
    }
    #[test]
    fn fast_chords_use_their_own_modifiers_and_never_fall_through_to_plain_commands() {
        let events = [
            Event::ModifiersChanged(Modifiers::CTRL),
            key(Key::E, true, Modifiers::CTRL),
            key(Key::E, false, Modifiers::CTRL),
            Event::ModifiersChanged(Modifiers::NONE),
        ];
        assert!(pressed(&events, Key::E, Modifiers::CTRL));
        assert!(!pressed(&events, Key::E, Modifiers::NONE));
        assert!(!pressed(
            &events,
            Key::E,
            Modifiers::CTRL | Modifiers::SHIFT
        ));
        assert!(!pressed(
            &[key(Key::E, false, Modifiers::CTRL)],
            Key::E,
            Modifiers::CTRL
        ));
        let repeated = Event::Key {
            key: Key::E,
            physical_key: None,
            pressed: true,
            repeat: true,
            modifiers: Modifiers::CTRL,
        };
        assert!(!pressed(&[repeated], Key::E, Modifiers::CTRL));
    }
    #[test]
    fn native_semantic_clipboard_events_keep_modifier_order_across_frames_and_text_scope() {
        for (mods, expected) in [
            (Modifiers::CTRL, Clipboard::Copy),
            (Modifiers::CTRL | Modifiers::SHIFT, Clipboard::CopyPath),
        ] {
            let mut state = State::default();
            assert_eq!(state.observe(&[Event::ModifiersChanged(mods)], true), None);
            assert_eq!(
                state.observe(
                    &[Event::Copy, Event::ModifiersChanged(Modifiers::NONE)],
                    true
                ),
                Some(expected)
            );
            assert_eq!(state.observe(&[Event::Copy], false), None);
        }
        let mut state = State::default();
        assert_eq!(
            state.observe(
                &[
                    Event::ModifiersChanged(Modifiers::CTRL),
                    Event::Cut,
                    Event::ModifiersChanged(Modifiers::NONE)
                ],
                true
            ),
            Some(Clipboard::Cut)
        );
        assert_eq!(
            state.observe(
                &[
                    Event::ModifiersChanged(Modifiers::CTRL | Modifiers::ALT | Modifiers::SHIFT),
                    Event::Copy
                ],
                true
            ),
            None
        );
    }
    #[test]
    fn windows_shift_delete_requires_the_delete_release_and_uninterrupted_ownership() {
        let mut state = State::default();
        let cut = [Event::ModifiersChanged(Modifiers::SHIFT), Event::Cut];
        let release = [
            Event::ModifiersChanged(Modifiers::NONE),
            key(Key::Delete, false, Modifiers::NONE),
        ];
        assert_eq!(state.observe(&cut, true), None);
        assert_eq!(state.observe(&release, true), Some(Clipboard::ShiftDelete));
        assert_eq!(state.observe(&release, true), None);
        state.observe(&cut, true);
        state.observe(&[], false);
        assert_eq!(state.observe(&release, true), None);
        state.observe(&cut, true);
        assert_eq!(
            state.observe(&[key(Key::Cut, false, Modifiers::SHIFT)], true),
            None
        );
        assert_eq!(state.observe(&release, true), None);
    }
    #[test]
    fn file_only_paste_works_without_text_even_when_ctrl_is_released_first_and_never_replays() {
        for release_ctrl_first in [false, true] {
            let mut state = State::default();
            state.observe(
                &[
                    Event::ModifiersChanged(Modifiers::CTRL),
                    key(Key::ControlLeft, true, Modifiers::CTRL),
                ],
                true,
            );
            if release_ctrl_first {
                state.observe(&[Event::ModifiersChanged(Modifiers::NONE)], true);
            }
            let modifiers = if release_ctrl_first {
                Modifiers::NONE
            } else {
                Modifiers::CTRL
            };
            assert_eq!(
                state.observe(&[key(Key::V, false, modifiers)], true),
                Some(Clipboard::Paste)
            );
            assert_eq!(state.observe(&[key(Key::V, false, modifiers)], true), None);
        }
        let mut state = State::default();
        state.observe(&[Event::ModifiersChanged(Modifiers::CTRL)], true);
        assert_eq!(
            state.observe(&[Event::Paste("owned text".into())], true),
            Some(Clipboard::Paste)
        );
        assert_eq!(
            state.observe(&[key(Key::V, false, Modifiers::CTRL)], true),
            None
        );
    }
    #[test]
    fn plain_v_text_focus_and_focus_loss_cannot_trigger_a_delayed_file_paste() {
        let mut state = State::default();
        state.observe(
            &[
                Event::ModifiersChanged(Modifiers::CTRL),
                Event::ModifiersChanged(Modifiers::NONE),
            ],
            true,
        );
        assert_eq!(
            state.observe(
                &[
                    key(Key::V, true, Modifiers::NONE),
                    key(Key::V, false, Modifiers::NONE)
                ],
                true
            ),
            None
        );
        state.observe(&[Event::ModifiersChanged(Modifiers::CTRL)], true);
        state.observe(&[], false);
        assert_eq!(
            state.observe(&[key(Key::V, false, Modifiers::CTRL)], true),
            None
        );
        state.observe(
            &[
                Event::ModifiersChanged(Modifiers::CTRL),
                Event::WindowFocused(false),
            ],
            true,
        );
        assert_eq!(
            state.observe(&[key(Key::V, false, Modifiers::CTRL)], true),
            None
        );
    }
}

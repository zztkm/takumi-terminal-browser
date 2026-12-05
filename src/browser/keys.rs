//! Key-down reducer after Win32 decoding. Effects are interpreted by the UI.
use crate::console::KeyPress;

pub(super) const ADDRESS_LIMIT: usize = 4096;
pub(super) const TEXT_BURST: usize = 1024;
const KEY_BURST: u16 = 64;

#[derive(Debug, PartialEq, Eq)]
pub(super) enum State {
    Normal,
    Address(String),
    Editing,
    Stopped,
}
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Effect {
    Ignore,
    Quit,
    Dismiss,
    ShowAddress,
    Open(String),
    BeginText,
    EndText,
    Text(u8, u16),
    EditKey { code: u16, repeat: u16, shift: bool },
    Focus(bool),
    Command(&'static str),
    Redraw,
}

// Prefer the native code for zero-character keys; Rex can also deliver BS/DEL
// as character-only events. Distinguish native Delete from the latter.
fn edit_code(k: KeyPress) -> Option<u16> {
    match k.virtual_key {
        8 | 9 | 13 | 35..=40 | 46 => Some(k.virtual_key),
        _ => match k.unit {
            8 | 127 => Some(8),
            9 | 13 => Some(k.unit),
            _ => None,
        },
    }
}

pub(super) fn text_byte(k: KeyPress) -> Option<u8> {
    (k.repeat != 0
        && k.modifiers & 0x0f == 0
        && edit_code(k).is_none()
        && (32..=126).contains(&k.unit))
    .then_some(k.unit as u8)
}

impl State {
    // The host confirms editable focus after a click, Tab, or explicit Vim i.
    pub(super) fn edit_reply(&mut self, active: bool) {
        if matches!(self, Self::Normal | Self::Editing) {
            *self = if active { Self::Editing } else { Self::Normal };
        }
    }

    pub(super) fn press(&mut self, vim: bool, key: KeyPress) -> Effect {
        use Effect::*;
        let KeyPress {
            unit,
            repeat,
            virtual_key,
            modifiers,
        } = key;
        if *self == Self::Stopped || repeat == 0 {
            return Ignore;
        }
        if unit == 3 {
            *self = Self::Stopped;
            return Quit;
        }
        let escape = unit == 27 || virtual_key == 27;
        let shift = modifiers & 16 != 0;
        if *self == Self::Editing {
            if escape {
                *self = Self::Normal;
                return EndText;
            }
            if modifiers & 0x0f != 0 {
                // Ctrl/Alt combinations aren't forwarded.
                return Ignore;
            }
            if let Some(code) = edit_code(key) {
                let repeat = if matches!(code, 9 | 13) {
                    1
                } else {
                    repeat.min(KEY_BURST)
                };
                return EditKey {
                    code,
                    repeat,
                    shift,
                };
            }
            return text_byte(key).map_or(Ignore, |ch| Text(ch, repeat.min(TEXT_BURST as u16)));
        }
        // The console can report these editing keys with UnicodeChar=0.
        // Normalize only that case so character-only input retains its meaning.
        let unit = match (unit, virtual_key) {
            (0, 8 | 13) => virtual_key,
            _ => unit,
        };
        if let Self::Address(s) = self {
            if escape {
                *self = Self::Normal;
                return Dismiss;
            }
            return match unit {
                13 => {
                    let effect = Open(std::mem::take(s));
                    *self = Self::Normal;
                    effect
                }
                8 | 127 => {
                    s.truncate(s.len().saturating_sub(usize::from(repeat)));
                    ShowAddress
                }
                33..=126 => {
                    let n = usize::from(repeat).min(ADDRESS_LIMIT - s.len());
                    s.extend(std::iter::repeat_n(char::from(unit as u8), n));
                    ShowAddress
                }
                _ => Ignore,
            };
        }
        if escape {
            return Dismiss;
        }
        if unit == 9 || virtual_key == 9 {
            return Focus(shift);
        }
        match unit {
            13 => Command("follow"),
            _ if !vim => Ignore,
            113 => {
                *self = Self::Stopped;
                Quit
            }
            106 => Command("down"),
            107 => Command("up"),
            110 => Command("next"),
            98 => Command("back"),
            102 => Command("forward"),
            114 => Command("reload"),
            118 => Redraw,
            105 => BeginText,
            111 => {
                *self = Self::Address(String::new());
                ShowAddress
            }
            _ => Ignore,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn key(unit: u16, repeat: u16) -> KeyPress {
        KeyPress {
            unit,
            repeat,
            ..KeyPress::default()
        }
    }
    #[test]
    fn plain_dispatch_all_code_units() {
        for unit in 0..=u16::MAX {
            let mut state = State::Normal;
            let (effect, next) = match unit {
                3 => (Effect::Quit, State::Stopped),
                9 => (Effect::Focus(false), State::Normal),
                13 => (Effect::Command("follow"), State::Normal),
                27 => (Effect::Dismiss, State::Normal),
                _ => (Effect::Ignore, State::Normal),
            };
            assert_eq!(state.press(false, key(unit, 1)), effect, "unit {unit}");
            assert_eq!(state, next);
        }
    }

    #[test]
    fn mouse_focus_enables_plain_text_and_native_edit_keys() {
        let mut state = State::Normal;
        state.edit_reply(false);
        assert_eq!(state.press(false, key(105, 1)), Effect::Ignore);
        state.edit_reply(true);
        for &c in b"ijq 7" {
            assert_eq!(state.press(false, key(u16::from(c), 2)), Effect::Text(c, 2));
            assert_eq!(state, State::Editing);
        }
        assert_eq!(
            state.press(false, key(127, 3)),
            Effect::EditKey {
                code: 8,
                repeat: 3,
                shift: false
            }
        );
        let delete = KeyPress {
            virtual_key: 46,
            modifiers: 16,
            ..key(0, 3)
        };
        assert_eq!(
            state.press(false, delete),
            Effect::EditKey {
                code: 46,
                repeat: 3,
                shift: true
            }
        );
        assert_eq!(state.press(false, key(27, 1)), Effect::EndText);
        assert_eq!(state, State::Normal);
    }

    #[test]
    fn printable_burst_ignores_zero_repeat_and_modified_keys() {
        assert_eq!(text_byte(key(u16::from(b'x'), 1)), Some(b'x'));
        assert_eq!(text_byte(key(u16::from(b'x'), 0)), None);
        assert_eq!(
            text_byte(KeyPress {
                modifiers: 0x08,
                ..key(u16::from(b'x'), 1)
            }),
            None
        );
    }

    #[test]
    fn native_enter_and_backspace_without_a_code_unit() {
        let native = |virtual_key, repeat| KeyPress {
            virtual_key,
            ..key(0, repeat)
        };
        let mut state = State::Normal;
        assert_eq!(state.press(false, native(13, 1)), Effect::Command("follow"));
        assert_eq!(
            state.press(true, key(u16::from(b'o'), 1)),
            Effect::ShowAddress
        );
        assert_eq!(
            state.press(true, key(u16::from(b'x'), 4)),
            Effect::ShowAddress
        );
        assert_eq!(state.press(true, native(8, 2)), Effect::ShowAddress);
        assert_eq!(state.press(true, native(13, 1)), Effect::Open("xx".into()));
        assert_eq!(state, State::Normal);
    }

    proptest::proptest! {
        #[test]
        fn draft_matches_bounded_byte_model(
            ops in proptest::collection::vec((33u8..=126, proptest::prop_oneof![0..32u16, 4094..4098u16, proptest::prelude::Just(u16::MAX)], 0..5u8), 0..80),
        ) {
            use proptest::{prop_assert, prop_assert_eq};
            let mut state = State::Normal;
            assert_eq!(state.press(true, key(111, 1)), Effect::ShowAddress);
            let mut model = Vec::new();
            for (byte, count, action) in ops {
                let mut input = key(u16::from(byte), count);
                match action {
                    0 => (), // printable ASCII
                    1 => input.unit = 8,
                    2 => input.unit = 127,
                    3 => { input.unit = 0; input.virtual_key = 8; }
                    _ => input.unit = 0x3042, // not ASCII
                }
                let effect = state.press(true, input);
                if count == 0 || action == 4 {
                    prop_assert_eq!(effect, Effect::Ignore);
                } else {
                    prop_assert_eq!(effect, Effect::ShowAddress);
                    if action == 0 {
                        model.resize((model.len() + usize::from(count)).min(4096), byte);
                    } else {
                        for _ in 0..count {
                            if model.pop().is_none() { break; }
                        }
                    }
                }
                prop_assert!(matches!(&state, State::Address(s) if s.as_bytes() == model));
            }
            prop_assert_eq!(state.press(true, key(13, 1)), Effect::Open(String::from_utf8(model).unwrap()));
            prop_assert_eq!(state, State::Normal);
        }
    }

    // Same event stream and expected observations are consumed by formal/Keys.lean.
    #[test]
    fn shared_keyboard_traces() {
        let mut state = State::Normal;
        let mut vim = false;
        for (i, line) in include_str!("../../formal/key-traces.txt")
            .lines()
            .enumerate()
        {
            let fields: Vec<_> = line.split_whitespace().collect();
            match fields.as_slice() {
                [] | ["#", ..] => continue,
                ["reset", mode @ ("plain" | "vim")] => {
                    vim = *mode == "vim";
                    state = State::Normal;
                }
                [u, n, ready, want, phase, len] => {
                    let ready: u8 = ready.parse().unwrap();
                    assert!(ready <= 1);
                    let effect = state.press(vim, key(u.parse().unwrap(), n.parse().unwrap()));
                    let name = match effect {
                        Effect::Ignore => "ignore".into(),
                        Effect::Quit => "quit".into(),
                        Effect::Dismiss => "dismiss".into(),
                        Effect::ShowAddress => "draft".into(),
                        Effect::Command(cmd) => cmd.into(),
                        Effect::Redraw => "redraw".into(),
                        Effect::BeginText => {
                            state.edit_reply(ready != 0);
                            "begin-text".into()
                        }
                        Effect::Open(s) => format!("open:{s}"),
                        Effect::EndText => "end-text".into(),
                        Effect::Text(code, repeat) => format!("text:{code}:{repeat}"),
                        Effect::EditKey { code, repeat, .. } => format!("key:{code}:{repeat}"),
                        Effect::Focus(_) => "tab".into(),
                    };
                    let (mode, size) = match &state {
                        State::Normal => ("normal", 0),
                        State::Stopped => ("stopped", 0),
                        State::Editing => ("text", 0),
                        State::Address(s) => ("address", s.len()),
                    };
                    assert_eq!(
                        (name.as_str(), mode, size),
                        (*want, *phase, len.parse().unwrap()),
                        "trace line {}",
                        i + 1
                    );
                }
                _ => panic!("malformed trace line {}", i + 1),
            }
        }
    }
}

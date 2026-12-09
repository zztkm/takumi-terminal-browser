//! Key-down reducer after Win32 decoding. Effects are interpreted by the UI.
use super::{address::Draft, chrome::TabAction};
use crate::console::KeyPress;

pub(super) const ADDRESS_LIMIT: usize = 4096;
pub(super) const TEXT_BURST: usize = 1024;
const KEY_BURST: u16 = 64;
const ALT: u32 = 0x03;
const CTRL: u32 = 0x0c;
const SHIFT: u32 = 0x10;

#[derive(Debug, PartialEq, Eq)]
pub(super) enum State {
    Normal,
    Address(Draft),
    Editing,
    Stopped,
}
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Effect {
    Ignore,
    Quit,
    Dismiss,
    ShowAddress { blur: bool },
    Open(String),
    BeginText,
    EndText,
    Text(u8, u16),
    EditKey { code: u16, repeat: u16, shift: bool },
    Focus(bool),
    Tab(TabAction),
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
        && k.modifiers & (ALT | CTRL) == 0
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

    pub fn address(&mut self, source: &str) -> Effect {
        let blur = *self == Self::Editing;
        *self = Self::Address(Draft::selected(source));
        Effect::ShowAddress { blur }
    }
    #[cfg(test)]
    fn press(&mut self, vim: bool, key: KeyPress) -> Effect {
        self.press_at(vim, key, "")
    }
    pub(super) fn press_at(&mut self, vim: bool, key: KeyPress, source: &str) -> Effect {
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
        // Ignore lock and enhanced-key flags when matching shortcut chords.
        let mods = modifiers & (ALT | CTRL | SHIFT);
        let shift = mods & SHIFT != 0;
        let ctrl_only = mods != 0 && mods & !CTRL == 0;
        // A Ctrl chord can arrive with a native key code or only a C0 character.
        let ctrl = |letter: u8| {
            let control = u16::from(letter & 0x1f);
            (unit == control && mods == 0)
                || (ctrl_only && (unit == control || virtual_key == u16::from(letter)))
        };
        if ctrl(b'T') {
            return Tab(TabAction::New);
        }
        if ctrl(b'W') {
            return Tab(TabAction::Close);
        }
        if mods & CTRL != 0 && mods & ALT == 0 && (virtual_key == 9 || unit == 9) {
            return Tab(if shift {
                TabAction::Prev
            } else {
                TabAction::Next
            });
        }
        if !matches!(self, Self::Address(_)) {
            let alt_only = mods != 0 && mods & !ALT == 0;
            let alt_d = alt_only && virtual_key == u16::from(b'D');
            let f6 = mods == 0 && virtual_key == 0x75;
            if ctrl(b'L') || alt_d || f6 {
                return self.address(source);
            }
            if alt_only && virtual_key == 0x25 {
                return Command("back");
            }
            if alt_only && virtual_key == 0x27 {
                return Command("forward");
            }
            if ctrl(b'R') || (mods == 0 && virtual_key == 0x74) {
                return Command("reload");
            }
        }
        if *self == Self::Editing {
            if escape {
                *self = Self::Normal;
                return EndText;
            }
            if mods & (ALT | CTRL) != 0 {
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
            if ctrl(b'A') {
                s.selected = !s.text.is_empty();
                return ShowAddress { blur: false };
            }
            if mods & (ALT | CTRL) != 0 {
                return Ignore;
            }
            return match unit {
                13 => {
                    let effect = Open(std::mem::take(&mut s.text));
                    *self = Self::Normal;
                    effect
                }
                _ if s.edit(unit, virtual_key, repeat) => ShowAddress { blur: false },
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
            _ if !vim || mods & (ALT | CTRL) != 0 => Ignore,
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
                *self = Self::Address(Draft::default());
                ShowAddress { blur: false }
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
    fn address_is_a_selected_copy_not_a_live_url_or_a_page_input() {
        let url = "https://example.org/path";
        let mut state = State::Editing;
        assert_eq!(
            state.press_at(false, key(12, 1), url),
            Effect::ShowAddress { blur: true }
        );
        state.edit_reply(false);
        assert_eq!(
            state.press_at(false, key(13, 1), "redirect"),
            Effect::Open(url.into())
        );
        state.address(url);
        assert_eq!(
            state.press(false, key(b'x'.into(), 2)),
            Effect::ShowAddress { blur: false }
        );
        let left = KeyPress {
            virtual_key: 37,
            ..key(0, 1)
        };
        state.press(false, left);
        state.press(false, key(b'y'.into(), 1));
        assert_eq!(state.press(false, key(13, 1)), Effect::Open("xyx".into()));
        state.address(url);
        assert_eq!(state.press(false, key(27, 1)), Effect::Dismiss);
        for (mods, op) in [(8, TabAction::Next), (8 | 16, TabAction::Prev)] {
            assert_eq!(
                state.press(
                    false,
                    KeyPress {
                        virtual_key: 9,
                        modifiers: mods,
                        ..key(0, 1)
                    }
                ),
                Effect::Tab(op)
            );
        }
    }

    #[test]
    fn plain_dispatch_all_code_units() {
        for unit in 0..=u16::MAX {
            let mut state = State::Normal;
            let (effect, next) = match unit {
                3 => (Effect::Quit, State::Stopped),
                9 => (Effect::Focus(false), State::Normal),
                12 => (
                    Effect::ShowAddress { blur: false },
                    State::Address(Draft::default()),
                ),
                13 => (Effect::Command("follow"), State::Normal),
                18 => (Effect::Command("reload"), State::Normal),
                20 => (Effect::Tab(TabAction::New), State::Normal),
                23 => (Effect::Tab(TabAction::Close), State::Normal),
                27 => (Effect::Dismiss, State::Normal),
                _ => (Effect::Ignore, State::Normal),
            };
            assert_eq!(state.press(false, key(unit, 1)), effect, "unit {unit}");
            assert_eq!(state, next);
        }
    }

    #[test]
    fn browser_shortcuts_work_in_both_modes_and_leave_the_url_draft_alone() {
        let native = |virtual_key, modifiers| KeyPress {
            virtual_key,
            modifiers,
            ..key(0, u16::MAX)
        };
        let ctrl_l = native(b'L'.into(), 0x08 | 0x80); // Left Ctrl and Caps Lock
        let address_keys = [
            ctrl_l,
            native(b'D'.into(), 0x02),
            KeyPress {
                unit: b'd'.into(),
                ..native(b'D'.into(), 0x02)
            },
            native(0x75, 0),
        ];
        let commands = [
            (native(0x25, 0x02 | 0x100), "back"), // Left Alt and enhanced key
            (native(0x27, 0x01), "forward"),
            (native(b'R'.into(), 0x04), "reload"),
            (native(0x74, 0x20), "reload"), // Num Lock does not count as a modifier
        ];
        for vim in [false, true] {
            let mut state = State::Normal;
            for (shortcut, cmd) in commands {
                assert_eq!(state.press(vim, shortcut), Effect::Command(cmd));
                assert_eq!(state, State::Normal);
                state.edit_reply(true);
                assert_eq!(state.press(vim, shortcut), Effect::Command(cmd));
                assert_eq!(state, State::Editing); // The host reports whether focus survived.
                state.edit_reply(false);
            }
            for shortcut in address_keys {
                assert_eq!(
                    state.press(vim, shortcut),
                    Effect::ShowAddress { blur: false }
                );
                assert_eq!(state.press(vim, key(27, 1)), Effect::Dismiss);
                state.edit_reply(true);
                assert_eq!(
                    state.press(vim, shortcut),
                    Effect::ShowAddress { blur: true }
                );
                assert_eq!(state.press(vim, key(27, 1)), Effect::Dismiss);
            }
            state.edit_reply(true);
            assert_eq!(state.press(vim, ctrl_l), Effect::ShowAddress { blur: true });
            state.edit_reply(true); // A refresh reply must not switch focus out of the draft.
            assert_eq!(
                state.press(vim, key(b'x'.into(), 1)),
                Effect::ShowAddress { blur: false }
            );
            for shortcut in address_keys.into_iter().chain(commands.map(|(k, _)| k)) {
                assert_eq!(state.press(vim, shortcut), Effect::Ignore);
            }
            assert_eq!(state, State::Address("x".into()));
            assert_eq!(state.press(vim, key(27, 1)), Effect::Dismiss);
            assert_eq!(
                state.press(vim, ctrl_l),
                Effect::ShowAddress { blur: false }
            );
            for b in b"https://example.org/" {
                assert_eq!(
                    state.press(vim, key((*b).into(), 1)),
                    Effect::ShowAddress { blur: false }
                );
            }
            assert_eq!(
                state.press(vim, key(13, 1)),
                Effect::Open("https://example.org/".into())
            );
        }
    }

    #[test]
    fn unrelated_chords_do_not_trigger_navigation() {
        let native = |virtual_key, modifiers| KeyPress {
            virtual_key,
            modifiers,
            ..key(0, 1)
        };
        for vim in [false, true] {
            let mut state = State::Normal;
            for other in [
                native(0x4c, 0),
                native(0x4c, 0x09),        // AltGr
                native(0x4c, 0x18),        // Ctrl+Shift
                native(0x25, 0x08),        // Ctrl+Left
                native(0x27, 0x12),        // Alt+Shift+Right
                native(0x74, 0x08),        // Ctrl+F5 is not a normal reload
                native(0x75, 0x10),        // Shift+F6
                native(b'R'.into(), 0x18), // Ctrl+Shift+R is not a normal reload
                key(2, 1),                 // No Ctrl+B or Ctrl+F history bindings
                key(6, 1),
                KeyPress {
                    unit: b'b'.into(),
                    ..native(b'B'.into(), 0x08)
                },
                KeyPress {
                    unit: b'f'.into(),
                    ..native(b'F'.into(), 0x08)
                },
                KeyPress {
                    repeat: 0,
                    ..native(0x74, 0)
                },
            ] {
                assert_eq!(state.press(vim, other), Effect::Ignore);
                assert_eq!(state, State::Normal);
            }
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
            Effect::ShowAddress { blur: false }
        );
        assert_eq!(
            state.press(true, key(u16::from(b'x'), 4)),
            Effect::ShowAddress { blur: false }
        );
        assert_eq!(
            state.press(true, native(8, 2)),
            Effect::ShowAddress { blur: false }
        );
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
            assert_eq!(state.press(true, key(111, 1)), Effect::ShowAddress { blur: false });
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
                    prop_assert_eq!(effect, Effect::ShowAddress { blur: false });
                    if action == 0 {
                        model.resize((model.len() + usize::from(count)).min(4096), byte);
                    } else {
                        for _ in 0..count {
                            if model.pop().is_none() { break; }
                        }
                    }
                }
                prop_assert!(matches!(&state, State::Address(s) if s.text.as_bytes() == model));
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
                        Effect::ShowAddress { blur: false } => "draft".into(),
                        Effect::ShowAddress { blur: true } => "blur+draft".into(),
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
                        Effect::Tab(TabAction::New) => "tab-new".into(),
                        Effect::Tab(TabAction::Close) => "tab-close".into(),
                        Effect::Tab(_) => unreachable!("not a character-only event"),
                    };
                    let (mode, size) = match &state {
                        State::Normal => ("normal", 0),
                        State::Stopped => ("stopped", 0),
                        State::Editing => ("text", 0),
                        State::Address(s) => ("address", s.text.len()),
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

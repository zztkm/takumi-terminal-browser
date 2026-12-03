//! Key-down reducer after Win32 decoding. Effects are interpreted by the UI.
use super::Prompt;

#[derive(Debug, PartialEq, Eq)]
pub(super) enum State {
    Normal,
    Draft(Prompt, String),
    Stopped,
}
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Effect {
    Ignore,
    Quit,
    Dismiss,
    ShowDraft,
    BeginText,
    Submit(Prompt, String),
    Command(&'static str),
    Redraw,
}

impl State {
    // Called only in response to BeginText, after the WebView2 focus check.
    pub(super) fn text_reply(&mut self, ready: bool) {
        if ready {
            *self = Self::Draft(Prompt::Text, String::new());
        }
    }

    pub(super) fn press(&mut self, vim: bool, unit: u16, repeat: u16) -> Effect {
        use Effect::*;
        if *self == Self::Stopped || repeat == 0 {
            return Ignore;
        }
        if unit == 3 {
            *self = Self::Stopped;
            return Quit;
        }
        let Ok(b) = u8::try_from(unit) else {
            return Ignore;
        };
        if let Self::Draft(prompt, s) = self {
            return match b {
                27 => {
                    *self = Self::Normal;
                    Dismiss
                }
                b'\r' => {
                    let effect = Submit(*prompt, std::mem::take(s));
                    *self = Self::Normal;
                    effect
                }
                8 | 127 => {
                    // Drafts contain only single-byte ASCII. Win32 may coalesce deletions.
                    s.truncate(s.len().saturating_sub(usize::from(repeat)));
                    ShowDraft
                }
                32..=126 if b != 32 || *prompt == Prompt::Text => {
                    let n = usize::from(repeat).min(prompt.limit() - s.len());
                    s.extend(std::iter::repeat_n(char::from(b), n));
                    ShowDraft
                }
                _ => Ignore,
            };
        }
        match b {
            27 => Dismiss,
            b'\t' => Command("tab"),
            b'\r' => Command("follow"),
            _ if !vim => Ignore,
            b'q' => {
                *self = Self::Stopped;
                Quit
            }
            b'j' => Command("down"),
            b'k' => Command("up"),
            b'n' => Command("next"),
            b'b' => Command("back"),
            b'f' => Command("forward"),
            b'r' => Command("reload"),
            b'v' => Redraw,
            b'i' => BeginText,
            b'o' => {
                *self = Self::Draft(Prompt::Address, String::new());
                ShowDraft
            }
            _ => Ignore,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn plain_dispatch_all_code_units() {
        for unit in 0..=u16::MAX {
            let mut state = State::Normal;
            let (effect, next) = match unit {
                3 => (Effect::Quit, State::Stopped),
                9 => (Effect::Command("tab"), State::Normal),
                13 => (Effect::Command("follow"), State::Normal),
                27 => (Effect::Dismiss, State::Normal),
                _ => (Effect::Ignore, State::Normal),
            };
            assert_eq!(state.press(false, unit, 1), effect, "unit {unit}");
            assert_eq!(state, next, "unit {unit}");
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
                    let effect = state.press(vim, u.parse().unwrap(), n.parse().unwrap());
                    let name = match effect {
                        Effect::Ignore => "ignore".into(),
                        Effect::Quit => "quit".into(),
                        Effect::Dismiss => "dismiss".into(),
                        Effect::ShowDraft => "draft".into(),
                        Effect::Command(cmd) => cmd.into(),
                        Effect::Redraw => "redraw".into(),
                        Effect::BeginText => {
                            state.text_reply(ready != 0);
                            "begin-text".into()
                        }
                        Effect::Submit(p, s) => format!(
                            "{}:{}",
                            if p == Prompt::Text { "insert" } else { "open" },
                            s.replace(' ', "%20")
                        ),
                    };
                    let (mode, size) = match &state {
                        State::Normal => ("normal", 0),
                        State::Stopped => ("stopped", 0),
                        State::Draft(p, s) => (
                            if *p == Prompt::Text {
                                "text"
                            } else {
                                "address"
                            },
                            s.len(),
                        ),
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

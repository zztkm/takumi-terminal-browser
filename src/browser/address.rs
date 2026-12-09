//! ASCII-only URL editor. The committed WebView2 source is owned by Engine;
//! this copy is never overwritten by a paint or a same-document navigation.
use super::keys::ADDRESS_LIMIT;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Draft {
    pub text: String,
    pub caret: usize,
    pub selected: bool,
}
impl From<&str> for Draft {
    fn from(s: &str) -> Self {
        debug_assert!(s.len() <= ADDRESS_LIMIT && s.is_ascii());
        Self {
            text: s.into(),
            caret: s.len(),
            selected: false,
        }
    }
}
impl Draft {
    pub fn selected(url: &str) -> Self {
        if url.is_empty() || url.len() > ADDRESS_LIMIT || !url.bytes().all(|b| b.is_ascii_graphic())
        {
            return Self::default();
        }
        Self {
            selected: true,
            ..Self::from(url)
        }
    }
    pub fn edit(&mut self, unit: u16, vk: u16, repeat: u16) -> bool {
        let n = usize::from(repeat);
        let end = self.text.len();
        match vk {
            35..=37 | 39 => {
                self.caret = match vk {
                    35 => end,
                    36 => 0,
                    37 if self.selected => 0,
                    39 if self.selected => end,
                    37 => self.caret.saturating_sub(n),
                    _ => (self.caret + n).min(end),
                };
                self.selected = false;
            }
            _ if vk == 46 || matches!(unit, 8 | 127) || (33..=126).contains(&unit) => {
                if self.selected {
                    self.text.clear();
                    self.caret = 0;
                    self.selected = false;
                }
                if vk == 46 {
                    self.text
                        .drain(self.caret..(self.caret + n).min(self.text.len()));
                } else if matches!(unit, 8 | 127) {
                    let start = self.caret.saturating_sub(n);
                    self.text.drain(start..self.caret);
                    self.caret = start;
                } else {
                    let n = n.min(ADDRESS_LIMIT - self.text.len());
                    let insert: String = std::iter::repeat_n(char::from(unit as u8), n).collect();
                    self.text.insert_str(self.caret, &insert);
                    self.caret += n;
                }
            }
            _ => return false,
        }
        true
    }
}

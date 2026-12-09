//! One pixel-rendered strip. Cell-aligned slot boundaries are shared by the
//! host painter and the mouse dispatcher. Its height never grows with tab count.
use super::{Pair, address::Draft};
use std::fmt::Write;

pub(super) const HEADER_ROWS: u32 = 2;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum TabAction {
    New,
    Close,
    Select(u32),
    Prev,
    Next,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Hit {
    Reload,
    Address,
    Tab(TabAction),
    Page(Pair),
}

pub(super) struct Tabs {
    entries: Vec<u32>,
    active: usize,
    last_id: u32,
}
impl Default for Tabs {
    fn default() -> Self {
        Self {
            entries: vec![1],
            active: 0,
            last_id: 1,
        }
    }
}
impl Tabs {
    pub fn len(&self) -> usize {
        self.entries.len()
    }
    pub fn target(&self, op: TabAction) -> Option<(u32, &'static str)> {
        let len = self.len();
        let target = match op {
            TabAction::New if len < 32 => (self.last_id.checked_add(1)?, "new"),
            TabAction::Close if len > 1 => (
                self.entries[if self.active + 1 < len {
                    self.active + 1
                } else {
                    self.active - 1
                }],
                "close",
            ),
            TabAction::Next | TabAction::Prev if len > 1 => (
                self.entries[(self.active + if op == TabAction::Next { 1 } else { len - 1 }) % len],
                "switch",
            ),
            TabAction::Select(id)
                if id != self.entries[self.active] && self.entries.contains(&id) =>
            {
                (id, "switch")
            }
            _ => return None,
        };
        Some(target)
    }
    pub fn commit(&mut self, id: u32, verb: &str) {
        match verb {
            "new" => {
                self.entries.push(id);
                self.last_id = id;
            }
            "close" => {
                self.entries.remove(self.active);
            }
            _ => (),
        }
        self.active = self
            .entries
            .iter()
            .position(|t| *t == id)
            .expect("confirmed tab");
    }

    pub fn strip(&self, cols: u32, (cw, ch): Pair) -> Strip {
        let mut strip = Strip::default();
        // ~1.5 rem square buttons plus a little surrounding space, snapped
        // horizontally to cells so every visible action is reachable by mouse.
        let button = ((3 * ch + cw) / (2 * cw)).clamp(2, 6).min((cols - 2) / 4);
        strip.add(button, Hit::Reload);
        let room = cols - 2 * button;
        if self.len() == 1 {
            strip.add(room, Hit::Address);
        } else if room >= 6 * self.len() as u32 + button {
            let labels = room - button;
            for (i, id) in self.entries.iter().enumerate() {
                let w = (i as u32 + 1) * labels / self.len() as u32
                    - i as u32 * labels / self.len() as u32;
                if i == self.active {
                    strip.add(w, Hit::Address);
                    strip.add(button, Hit::Tab(TabAction::Close));
                } else {
                    strip.add(w, Hit::Tab(TabAction::Select(*id)));
                }
            }
        } else {
            let small = button.min((room - 1) / 3);
            strip.add(small, Hit::Tab(TabAction::Prev));
            strip.add(room - 3 * small, Hit::Address);
            strip.add(small, Hit::Tab(TabAction::Close));
            strip.add(small, Hit::Tab(TabAction::Next));
        }
        strip.add(button, Hit::Tab(TabAction::New));
        debug_assert_eq!(strip.slots.last().unwrap().0, cols);
        strip
    }
}

#[derive(Default)]
pub(super) struct Strip {
    slots: Vec<(u32, Hit)>,
}
impl Strip {
    fn add(&mut self, width: u32, action: Hit) {
        debug_assert!(width > 0);
        self.slots
            .push((self.slots.last().map_or(width, |s| s.0 + width), action));
    }
    pub fn hit(&self, col: u32) -> Option<Hit> {
        self.slots.iter().find(|s| col < s.0).map(|s| s.1)
    }
    pub fn command(&self, (w, h): Pair, draft: Option<&Draft>) -> String {
        let cols = self.slots.last().unwrap().0;
        let mut s = format!("toolbar {w}x{h} {cols} ");
        for (i, (end, hit)) in self.slots.iter().enumerate() {
            if i > 0 {
                s.push(',');
            }
            match hit {
                Hit::Tab(TabAction::Select(id)) => write!(s, "s{id}").unwrap(),
                hit => s.push(match hit {
                    Hit::Address => 'a',
                    Hit::Reload => 'r',
                    Hit::Tab(TabAction::New) => 'n',
                    Hit::Tab(TabAction::Close) => 'x',
                    Hit::Tab(TabAction::Prev) => 'p',
                    Hit::Tab(TabAction::Next) => 'f',
                    _ => unreachable!(),
                }),
            }
            write!(s, ":{end}").unwrap();
        }
        if let Some(d) = draft {
            write!(s, " {} {} {}", d.caret, u8::from(d.selected), d.text).unwrap();
        } else {
            s.push_str(" -1 0 ");
        }
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn one_strip_shares_hit_and_paint_bounds_at_every_width() {
        let mut tabs = Tabs::default();
        for count in 1..=32 {
            if count > 1 {
                tabs.commit(count, "new");
            }
            for cols in 10..=128 {
                let strip = tabs.strip(cols, (11, 22));
                assert_eq!(strip.hit(0), Some(Hit::Reload));
                assert_eq!(strip.hit(cols - 1), Some(Hit::Tab(TabAction::New)));
                assert_eq!(strip.hit(cols), None);
                assert!(strip.slots.iter().any(|s| s.1 == Hit::Address));
                assert!(strip.slots.windows(2).all(|s| s[0].0 < s[1].0));
                if count > 1 {
                    assert!(
                        strip
                            .slots
                            .iter()
                            .any(|s| s.1 == Hit::Tab(TabAction::Close))
                    );
                    assert!(
                        strip.slots.iter().any(|s| matches!(
                            s.1,
                            Hit::Tab(TabAction::Select(_) | TabAction::Next)
                        ))
                    );
                }
            }
        }
        let strip = Tabs::default().strip(128, (11, 22));
        assert_eq!(
            strip.command((1408, 44), None),
            "toolbar 1408x44 128 r:3,a:125,n:128 -1 0 "
        );
        assert_eq!(strip.hit(64), Some(Hit::Address));
        let d = Draft::selected("https://example.org/");
        assert!(
            strip
                .command((1408, 44), Some(&d))
                .ends_with(" 20 1 https://example.org/")
        );
    }
    #[test]
    fn closed_tab_ids_are_not_recycled() {
        let mut tabs = Tabs::default();
        for op in [
            TabAction::New,
            TabAction::New,
            TabAction::Prev,
            TabAction::Close,
            TabAction::New,
        ] {
            let (id, verb) = tabs.target(op).unwrap();
            tabs.commit(id, verb);
        }
        assert_eq!(tabs.entries[tabs.active], 4);
        assert!(tabs.target(TabAction::Select(2)).is_none());
    }
}

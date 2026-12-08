//! One outstanding refresh at a time. Timings control requests, not presentation.
use super::Graphics;
use std::time::{Duration, Instant};

const KITTY_IDLE: Duration = Duration::from_millis(100);
const KITTY_ACTIVE: Duration = Duration::from_millis(33);
const KITTY_GRACE: Duration = Duration::from_millis(200);
const KITTY_INPUT_BURST: Duration = Duration::from_millis(16);
const KITTY_SCROLL_TAIL: Duration = Duration::from_millis(120);
const INPUT_WINDOW: Duration = Duration::from_millis(3);
const SIXEL_IDLE: Duration = Duration::from_millis(200);
const SIXEL_EDIT: Duration = Duration::from_millis(50);
pub(super) const REFRESH: &str = "refresh";
pub(super) const REFRESH_SCROLL: &str = "refresh-scroll";

pub(super) struct RefreshClock {
    graphics: Graphics,
    pub next: Instant,
    active_until: Instant,
    scroll_until: Option<Instant>,
}
impl RefreshClock {
    pub fn new(graphics: Graphics, now: Instant) -> Self {
        let idle = match graphics {
            Graphics::Kitty => KITTY_IDLE,
            Graphics::Sixel => SIXEL_IDLE,
        };
        Self {
            graphics,
            next: now + idle,
            active_until: now,
            scroll_until: None,
        }
    }

    pub fn edited(&mut self, now: Instant) {
        let wait = match self.graphics {
            Graphics::Kitty => KITTY_INPUT_BURST,
            Graphics::Sixel => SIXEL_EDIT,
        };
        self.next = self.next.min(now + wait);
    }

    pub fn focused(&mut self, now: Instant) {
        debug_assert!(self.graphics == Graphics::Kitty);
        // Unlike subsequent edits, a click lets the first keys run before an
        // already scheduled capture can block the input loop again.
        self.next = now + KITTY_INPUT_BURST;
    }

    pub fn navigated(&mut self, now: Instant) {
        debug_assert_eq!(self.graphics, Graphics::Kitty);
        self.next = self.next.min(now + KITTY_INPUT_BURST);
        self.active_until = now + KITTY_GRACE;
        self.scroll_until = None;
    }

    pub fn scrolled(&mut self, now: Instant) {
        if self.graphics != Graphics::Kitty {
            return;
        }
        if self.scroll_until.is_none() {
            self.next = self.next.min(now + KITTY_INPUT_BURST);
        }
        // Extend the tail on input, without requesting a capture per wheel event.
        self.scroll_until = Some(now + KITTY_SCROLL_TAIL);
        self.active_until = self.active_until.max(now + KITTY_GRACE);
    }

    pub fn poll_command(&mut self, now: Instant) -> &'static str {
        if let Some(until) = self.scroll_until {
            // Take one last sample at or after the deadline. Compositor scroll
            // can move without a LayerTree paint event, so don't rely on dirty.
            if now >= until {
                self.scroll_until = None;
            }
            REFRESH_SCROLL
        } else {
            REFRESH
        }
    }

    pub fn redrawn(&mut self, now: Instant, editing: bool) {
        if self.graphics == Graphics::Kitty {
            // A full redraw is already fresh. Re-evaluate the next animation
            // on its own merits instead of keeping an overdue tick.
            self.active_until = now;
            self.scroll_until = None;
            self.next = now + if editing { KITTY_ACTIVE } else { KITTY_IDLE };
        }
    }

    pub fn polled(&mut self, start: Instant, done: Instant, editing: bool, painted: bool) {
        self.next = match self.graphics {
            Graphics::Kitty => {
                if painted {
                    self.active_until = done + KITTY_GRACE;
                }
                let period = if editing || done < self.active_until {
                    KITTY_ACTIVE
                } else {
                    KITTY_IDLE
                };
                // Count capture/send time in the period. When a frame overruns,
                // skip missed ticks and allow another turn for console input.
                (start + period).max(done + INPUT_WINDOW)
            }
            Graphics::Sixel => done + if editing { SIXEL_EDIT } else { SIXEL_IDLE },
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    #[test]
    fn kitty_paces_from_start_and_leaves_input_time_on_overrun() {
        let t = Instant::now();
        let mut c = RefreshClock::new(Graphics::Kitty, t);
        assert_eq!(c.next, t + ms(100));
        c.polled(t + ms(100), t + ms(111), false, true);
        assert_eq!(c.next, t + ms(133));
        c.polled(t + ms(133), t + ms(189), false, true);
        assert_eq!(c.next, t + ms(192));
        c.polled(t + ms(192), t + ms(193), false, false);
        assert_eq!(c.next, t + ms(225)); // One empty reply doesn't stop an animation burst.
        c.polled(t + ms(400), t + ms(402), false, false);
        assert_eq!(c.next, t + ms(500));
    }

    #[test]
    fn kitty_form_edits_coalesce_without_delaying_an_earlier_poll() {
        let t = Instant::now();
        let mut c = RefreshClock::new(Graphics::Kitty, t);
        c.redrawn(t, true);
        assert_eq!(c.next, t + ms(33));
        c.edited(t + ms(2));
        c.edited(t + ms(11));
        assert_eq!(c.next, t + ms(18));
        c.polled(c.next, t + ms(21), true, false);
        assert_eq!(c.next, t + ms(51));
    }

    #[test]
    fn kitty_grace_expires_at_deadline_and_full_redraw_resets_it() {
        let t = Instant::now();
        let mut c = RefreshClock::new(Graphics::Kitty, t);
        c.polled(t, t + ms(10), false, true);
        c.polled(t + ms(200), t + ms(210), false, false);
        assert_eq!(c.next, t + ms(300));

        c.polled(t + ms(300), t + ms(310), false, true);
        c.redrawn(t + ms(320), false);
        assert_eq!(c.next, t + ms(420));
        c.polled(c.next, c.next, false, false);
        assert_eq!(c.next, t + ms(520));
    }

    #[test]
    fn kitty_focus_allows_the_first_edit_before_an_earlier_poll() {
        let t = Instant::now();
        let mut c = RefreshClock::new(Graphics::Kitty, t);
        c.scrolled(t);
        assert_eq!(c.next, t + ms(16));
        c.focused(t + ms(12));
        assert_eq!(c.next, t + ms(28));
        c.edited(t + ms(13));
        assert_eq!(c.next, t + ms(28)); // Typing doesn't postpone the focus sample.
        assert_eq!(c.poll_command(c.next), REFRESH_SCROLL);
    }

    #[test]
    fn kitty_scroll_samples_early_and_after_the_last_input_even_without_paint() {
        let t = Instant::now();
        let mut c = RefreshClock::new(Graphics::Kitty, t);
        c.scrolled(t + ms(1));
        assert_eq!(c.next, t + ms(17));
        assert_eq!(c.poll_command(c.next), REFRESH_SCROLL);
        c.polled(c.next, t + ms(22), false, false);
        c.scrolled(t + ms(23));
        assert_eq!(c.next, t + ms(50)); // Keep the already scheduled tick during a burst.
        assert_eq!(c.poll_command(c.next), REFRESH_SCROLL);
        c.polled(c.next, t + ms(145), false, false); // Slow capture; do not queue missed ticks.
        assert_eq!(c.next, t + ms(148));
        assert_eq!(c.poll_command(c.next), REFRESH_SCROLL); // Final sample after 23 + 120.
        c.polled(c.next, t + ms(150), false, false);
        assert_eq!(c.poll_command(c.next), REFRESH);
    }

    #[test]
    fn kitty_navigation_samples_early_then_polls_while_waiting_for_the_page() {
        let t = Instant::now();
        let mut c = RefreshClock::new(Graphics::Kitty, t);
        c.scrolled(t);
        c.navigated(t + ms(1));
        assert_eq!(c.next, t + ms(16));
        assert_eq!(c.poll_command(c.next), REFRESH);
        c.polled(c.next, t + ms(17), false, false);
        assert_eq!(c.next, t + ms(49));
        c.polled(c.next, t + ms(202), false, false);
        assert_eq!(c.next, t + ms(205));
    }

    #[test]
    fn redraw_cancels_a_pending_scroll_sample() {
        let t = Instant::now();
        let mut c = RefreshClock::new(Graphics::Kitty, t);
        c.scrolled(t);
        c.redrawn(t + ms(10), false);
        assert_eq!(c.next, t + ms(110));
        assert_eq!(c.poll_command(c.next), REFRESH);
    }

    #[test]
    fn sixel_keeps_its_post_capture_wait() {
        let t = Instant::now();
        let mut c = RefreshClock::new(Graphics::Sixel, t);
        assert_eq!(c.next, t + ms(200));
        c.scrolled(t + ms(5));
        assert_eq!(c.next, t + ms(200));
        assert_eq!(c.poll_command(c.next), REFRESH);
        c.polled(t + ms(200), t + ms(250), false, true);
        assert_eq!(c.next, t + ms(450));
        c.edited(t + ms(260));
        assert_eq!(c.next, t + ms(310));
        c.polled(c.next, t + ms(350), true, true);
        assert_eq!(c.next, t + ms(400));
    }
}

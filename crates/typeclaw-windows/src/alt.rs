// The hook thread owns this state. Any intervening key or click cancels the tap,
// even if that key is released before Alt.
#[derive(Default)]
pub struct AltTap {
    down: bool,
    duplicate: bool,
    focus: Option<(usize, usize)>,
}

impl AltTap {
    pub fn press(&mut self, focus: Option<(usize, usize)>, duplicate: bool) -> bool {
        if self.down {
            return false;
        }
        self.down = true;
        self.focus = focus;
        self.duplicate = duplicate;
        true
    }

    pub fn duplicate(&self) -> bool {
        self.duplicate
    }

    pub fn cancel(&mut self) {
        self.focus = None;
    }

    pub fn release(&mut self, focus: Option<(usize, usize)>) -> bool {
        self.down = false;
        let Some(start) = self.focus.take() else {
            return false;
        };
        // A coalesced tap can span the previous switch. It can only
        // mask the menu on a verified layout, never enqueue another edit.
        if self.duplicate {
            return focus.is_some_and(|end| end.0 == start.0);
        }
        if focus.is_some() && focus != Some(start) {
            crate::diagnostics::record(crate::diagnostics::Reason::FocusChanged);
        }
        focus == Some(start)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_switch_per_standalone_release() {
        let mut tap = AltTap::default();
        tap.press(Some((1, 10)), false);
        tap.press(Some((1, 10)), false);
        assert!(tap.release(Some((1, 10))));
        assert!(!tap.release(Some((1, 10))));
    }

    #[test]
    fn chord_or_click_cannot_rearm_until_release() {
        let mut tap = AltTap::default();
        tap.press(Some((1, 10)), false);
        tap.cancel();
        tap.press(Some((1, 10)), false);
        assert!(!tap.release(Some((1, 10))));
        tap.press(Some((1, 10)), false);
        assert!(tap.release(Some((1, 10))));
    }

    #[test]
    fn repeat_and_pending_tap_do_not_rearm_or_eat_chords() {
        let mut tap = AltTap::default();
        let id = Some((1, 10));
        assert!(tap.press(id, true));
        assert!(!tap.press(id, false));
        assert!(tap.duplicate() && tap.release(id));
        assert!(tap.press(id, true));
        tap.cancel();
        assert!(!tap.release(id));
        assert!(tap.press(id, true));
        assert!(!tap.release(Some((2, 20))));
        assert!(tap.press(id, false));
        assert!(!tap.duplicate() && tap.release(id));
    }

    #[test]
    fn modifiers_and_focus_changes_cancel() {
        let mut tap = AltTap::default();
        for (start, end) in [
            (None, Some((1, 10))),
            (Some((1, 10)), None),
            (Some((1, 10)), Some((2, 10))),
            (Some((1, 10)), Some((1, 20))),
            (None, None),
        ] {
            tap.press(start, false);
            assert!(!tap.release(end));
        }
    }
}

// The hook thread owns this state. Any intervening key or click cancels the tap,
// even if that key is released before Alt.
#[derive(Default)]
pub struct AltTap {
    down: bool,
    focus: Option<(usize, usize)>,
}

impl AltTap {
    pub fn press(&mut self, focus: Option<(usize, usize)>) {
        if !self.down {
            self.down = true;
            self.focus = focus;
        }
    }

    pub fn cancel(&mut self) {
        self.focus = None;
    }

    pub fn release(&mut self, focus: Option<(usize, usize)>) -> bool {
        self.down = false;
        let Some(start) = self.focus.take() else {
            return false;
        };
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
        tap.press(Some((1, 10)));
        tap.press(Some((1, 10)));
        assert!(tap.release(Some((1, 10))));
        assert!(!tap.release(Some((1, 10))));
    }

    #[test]
    fn chord_or_click_cannot_rearm_until_release() {
        let mut tap = AltTap::default();
        tap.press(Some((1, 10)));
        tap.cancel();
        tap.press(Some((1, 10)));
        assert!(!tap.release(Some((1, 10))));
        tap.press(Some((1, 10)));
        assert!(tap.release(Some((1, 10))));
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
            tap.press(start);
            assert!(!tap.release(end));
        }
    }
}

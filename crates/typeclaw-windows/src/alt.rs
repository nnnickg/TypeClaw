// The hook thread owns this state. Any intervening key or click cancels the tap,
// even if that key is released before Alt.
#[derive(Default)]
pub struct AltTap {
    down: bool,
    focus: Option<usize>,
}

impl AltTap {
    pub fn press(&mut self, focus: Option<usize>) {
        if !self.down {
            self.down = true;
            self.focus = focus;
        }
    }

    pub fn cancel(&mut self) {
        self.focus = None;
    }

    pub fn release(&mut self, focus: Option<usize>) -> bool {
        self.down = false;
        self.focus.take().is_some_and(|start| Some(start) == focus)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_switch_per_standalone_release() {
        let mut tap = AltTap::default();
        tap.press(Some(1));
        tap.press(Some(1));
        assert!(tap.release(Some(1)));
        assert!(!tap.release(Some(1)));
    }

    #[test]
    fn chord_or_click_cannot_rearm_until_release() {
        let mut tap = AltTap::default();
        tap.press(Some(1));
        tap.cancel();
        tap.press(Some(1));
        assert!(!tap.release(Some(1)));
        tap.press(Some(1));
        assert!(tap.release(Some(1)));
    }

    #[test]
    fn modifiers_and_focus_changes_cancel() {
        let mut tap = AltTap::default();
        for (start, end) in [
            (None, Some(1)),
            (Some(1), None),
            (Some(1), Some(2)),
            (None, None),
        ] {
            tap.press(start);
            assert!(!tap.release(end));
        }
    }
}

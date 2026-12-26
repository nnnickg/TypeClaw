// The hook sees presses immediately. The thread's toggle snapshot can
// lag, so an unchanged sample must not undo an observed press.
pub struct CapsLock {
    enabled: bool,
    down: bool,
    sampled: bool,
    context: Option<(usize, u64)>,
}

impl CapsLock {
    pub fn new(enabled: bool, down: bool) -> Self {
        Self {
            enabled,
            down,
            sampled: enabled,
            context: None,
        }
    }

    pub fn update(&mut self, down: bool) {
        if down && !self.down {
            self.enabled = !self.enabled;
        }
        self.down = down;
    }

    pub fn invalidate(&mut self) {
        self.context = None;
    }

    pub fn for_context(
        &mut self,
        hwnd: usize,
        boundary: u64,
        sample: impl FnOnce() -> (bool, bool),
    ) -> bool {
        let context = (hwnd, boundary);
        if self.context != Some(context) {
            let (toggle, down) = sample();
            if toggle != self.sampled {
                self.enabled = toggle;
                self.sampled = toggle;
            }
            self.down = down;
            self.context = Some(context);
        }
        self.enabled
    }
}

#[test]
fn refreshes_missed_transitions_without_overriding_a_fresh_press() {
    let mut caps = CapsLock::new(false, false);
    assert!(!caps.for_context(1, 0, || (false, false)));
    caps.update(true);
    caps.update(true);
    assert!(caps.for_context(1, 1, || (false, true)));
    caps.update(false);
    let mut sampled = false;
    assert!(caps.for_context(1, 1, || {
        sampled = true;
        (false, false)
    }));
    assert!(!sampled);
    assert!(caps.for_context(2, 1, || (true, false)));
    caps.invalidate();
    assert!(!caps.for_context(2, 1, || (false, false)));
    caps.update(true);
    assert!(caps.for_context(2, 2, || (true, false)));
    caps.update(true);
    assert!(!caps.for_context(2, 2, || (true, false)));
}

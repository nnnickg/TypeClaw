// The hook sees presses immediately. The thread's toggle snapshot can
// lag, so an unchanged sample must not undo an observed press.
pub struct CapsLock {
    enabled: bool,
    down: bool,
    sampled: Option<bool>,
    context: Option<(usize, u64)>,
}

impl CapsLock {
    pub fn new(enabled: bool, down: bool) -> Self {
        Self {
            enabled,
            down,
            sampled: Some(enabled),
            context: None,
        }
    }

    pub fn update(&mut self, down: bool) {
        if down && !self.down {
            // A press observed after invalidation can precede its queue update.
            self.sampled.get_or_insert(self.enabled);
            self.enabled = !self.enabled;
        }
        self.down = down;
    }

    pub fn invalidate(&mut self) {
        self.context = None;
        self.sampled = None;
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
            if self.sampled != Some(toggle) && (self.sampled.is_some() || !down) {
                self.enabled = toggle;
                self.sampled = Some(toggle);
            }
            self.down = down;
            self.context = self.sampled.map(|_| context);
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

#[test]
fn regression_missed_toggle_can_return_to_the_last_sample() {
    for initial in [false, true] {
        let mut caps = CapsLock::new(initial, false);
        caps.for_context(1, 0, || (initial, false));
        caps.update(true);
        caps.update(false);
        assert_eq!(caps.for_context(1, 1, || (initial, false)), !initial);
        caps.invalidate();
        assert_eq!(caps.for_context(1, 1, || (initial, false)), initial);
        caps.invalidate();
        caps.update(true);
        caps.update(false);
        assert_eq!(caps.for_context(1, 2, || (initial, false)), !initial);
    }
}

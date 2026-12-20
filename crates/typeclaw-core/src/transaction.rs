//! One transaction per verified replacement. Hosts own live range handles,
//! generation checks and scheduling. Only observations may be retried.
use crate::edit::{READBACK_TIMEOUT_MS, readback_delay_ms};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Operation {
    Select,
    CheckSelection,
    Write,
    CheckWrite,
    Restore,
    CheckRestore,
    Verified,
    Invalid,
    Timeout,
    Cancelled,
}

impl Operation {
    pub fn code(self) -> &'static std::ffi::CStr {
        match self {
            Self::Select => c"select",
            Self::CheckSelection => c"check_selection",
            Self::Write => c"write",
            Self::CheckWrite => c"check_write",
            Self::Restore => c"restore",
            Self::CheckRestore => c"check_restore",
            Self::Verified => c"edit_verified",
            Self::Invalid => c"unverified_range",
            Self::Timeout => c"readback_timeout",
            Self::Cancelled => c"stale_request",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Observation {
    Pending,
    Confirmed,
    Invalid,
}

/// The provider can publish the destination between two reads. A fresh
/// position check can confirm only the exact expected content.
pub fn classify(
    prior: bool,
    expected: bool,
    old: bool,
    new: bool,
    rechecked: impl FnOnce() -> bool,
) -> Observation {
    if expected && new {
        Observation::Confirmed
    } else if !expected && prior && old {
        Observation::Pending
    } else if !expected && prior && new && rechecked() {
        Observation::Confirmed
    } else {
        Observation::Invalid
    }
}

pub struct Transaction {
    operation: Operation,
    started: Instant,
    attempt: u32,
}

impl Transaction {
    pub fn new(select: bool) -> Self {
        Self {
            operation: if select {
                Operation::Select
            } else {
                Operation::Write
            },
            started: Instant::now(),
            attempt: 0,
        }
    }

    pub fn operation(&self) -> Operation {
        self.operation
    }
    pub fn started(&self) -> Instant {
        self.started
    }

    pub fn cancel(&mut self) {
        self.operation = Operation::Cancelled;
    }

    pub fn active(&mut self) -> bool {
        use Operation::*;
        if matches!(self.operation, Invalid | Timeout | Cancelled | Verified) {
            return false;
        }
        if self.started.elapsed() >= Duration::from_millis(READBACK_TIMEOUT_MS.into()) {
            self.operation = Timeout;
            return false;
        }
        true
    }

    /// Consume permission *before* entering an OS call. An error from the OS
    /// is terminal, even when it may have performed the requested write.
    pub fn dispatch(&mut self, op: Operation) -> bool {
        use Operation::*;
        if !self.active() {
            return false;
        }
        self.operation = match (self.operation, op) {
            (Select, Select) => CheckSelection,
            (Write, Write) => CheckWrite,
            (Restore, Restore) => CheckRestore,
            _ => Invalid,
        };
        self.operation != Invalid
    }

    /// Return a scheduling delay only for a pending observation. Zero means
    /// the read itself consumed the interval, not that the operation failed.
    pub fn observe(&mut self, state: Observation, restore: bool, read_ms: u32) -> Option<u32> {
        use Operation::*;
        if !self.active() {
            return None;
        }
        if !matches!(self.operation, CheckSelection | CheckWrite | CheckRestore)
            || state == Observation::Invalid
        {
            self.operation = Invalid;
        } else if state == Observation::Pending {
            let delay = readback_delay_ms(self.attempt);
            if delay == 0 {
                self.operation = Timeout;
            } else {
                self.attempt += 1;
                return Some(delay.saturating_sub(read_ms));
            }
        } else {
            self.attempt = 0;
            self.operation = match self.operation {
                CheckSelection => Write,
                CheckWrite if restore => Restore,
                CheckWrite | CheckRestore => Verified,
                _ => Invalid,
            };
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Operation::*;

    #[test]
    fn both_routes_share_readback_and_never_repeat_side_effects() {
        for select in [true, false] {
            for restore in [true, false] {
                let mut t = Transaction::new(select);
                for (op, read) in [
                    (Select, CheckSelection),
                    (Write, CheckWrite),
                    (Restore, CheckRestore),
                ] {
                    if (op == Select && !select) || (op == Restore && !restore) {
                        continue;
                    }
                    assert!(t.dispatch(op));
                    assert_eq!(t.observe(Observation::Pending, false, 5), Some(0));
                    assert_eq!(t.observe(Observation::Pending, false, 0), Some(2));
                    assert_eq!(t.operation(), read);
                    assert_eq!(t.observe(Observation::Confirmed, restore, 0), None);
                }
                assert_eq!(t.operation(), Verified);
                assert!(!t.dispatch(Write));
            }
        }
    }
    #[test]
    fn failed_or_cancelled_work_cannot_resume() {
        for kind in 0..6 {
            let mut t = Transaction::new(false);
            assert!(t.dispatch(Write));
            match kind {
                0 => t.cancel(),
                1 => assert!(!t.dispatch(Write)),
                2 => assert_eq!(t.observe(Observation::Invalid, false, 0), None),
                3 => {
                    for _ in 0..7 {
                        let _ = t.observe(Observation::Pending, false, 0);
                    }
                }
                4 => {
                    t.started -= Duration::from_millis(151);
                    assert!(!t.active());
                }
                _ => {
                    let _ = t.observe(Observation::Confirmed, true, 0);
                    assert!(!t.dispatch(Write));
                }
            }
            let terminal = t.operation();
            assert!(matches!(terminal, Invalid | Timeout | Cancelled));
            assert_eq!(t.observe(Observation::Confirmed, false, 0), None);
            assert_eq!(t.operation(), terminal);
            assert!(!t.dispatch(Write));
        }
    }
    #[test]
    fn readback_requires_matching_range_and_text() {
        use Observation::{Confirmed, Invalid as Mismatch, Pending};
        for (prior, expected, old, new, again, result) in [
            (true, false, true, false, false, Pending),
            (false, true, false, true, false, Confirmed),
            (true, false, false, true, true, Confirmed),
            (true, false, false, true, false, Mismatch),
            (false, false, true, true, true, Mismatch),
            (false, true, true, false, true, Mismatch),
            (true, false, false, false, true, Mismatch),
        ] {
            assert_eq!(classify(prior, expected, old, new, || again), result);
        }
    }
}

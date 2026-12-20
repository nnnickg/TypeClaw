// The worker must not expose an intermediate selection to the next physical
// key. The hook never reads a range, swallows a letter or replays a key.
use crate::diagnostics::Reason;
use std::sync::atomic::{AtomicU8, Ordering::SeqCst};
use std::time::{Duration, Instant};
use windows::Win32::System::Threading::{WaitOnAddress, WakeByAddressAll};

const IDLE: u8 = 0;
const KEY: u8 = 1;
const SELECTING: u8 = 2;
const CANCELLED: u8 = 3;
const WRITING: u8 = 4;

pub static EDIT: Coordination = Coordination(AtomicU8::new(IDLE));

pub struct Coordination(AtomicU8);
pub struct Selection<'a>(&'a Coordination);
pub struct Key<'a>(&'a Coordination);

impl Coordination {
    pub fn begin(&self) -> Result<Selection<'_>, Reason> {
        self.0
            .compare_exchange(IDLE, SELECTING, SeqCst, SeqCst)
            .map(|_| Selection(self))
            .map_err(|_| Reason::StaleRequest)
    }

    pub fn cancelled(&self) -> bool {
        self.0.load(SeqCst) == CANCELLED
    }

    pub fn incoming(&self) -> Option<Key<'_>> {
        match self.0.compare_exchange(IDLE, KEY, SeqCst, SeqCst) {
            Ok(_) => return Some(Key(self)),
            Err(KEY) => return None,
            Err(_) => {}
        }
        // Only a collision with an actual selection enters this path. If a
        // write has begun, let it finish. Otherwise cancel and let the worker
        // collapse its range. Never wait indefinitely for a stalled editor.
        let deadline = Instant::now() + Duration::from_millis(32);
        loop {
            let state = match self
                .0
                .compare_exchange(SELECTING, CANCELLED, SeqCst, SeqCst)
            {
                Ok(_) => CANCELLED,
                Err(IDLE) => {
                    if self.0.compare_exchange(IDLE, KEY, SeqCst, SeqCst).is_ok() {
                        return Some(Key(self));
                    }
                    continue;
                }
                Err(KEY) => return None,
                Err(other) => other,
            };
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                crate::diagnostics::record(Reason::SelectionTimeout);
                return None;
            }
            unsafe {
                let _ = WaitOnAddress(
                    self.0.as_ptr().cast(),
                    (&raw const state).cast(),
                    1,
                    Some(remaining.as_micros().div_ceil(1000) as u32),
                );
            }
        }
    }
}

impl Selection<'_> {
    pub fn commit(&self) -> Result<(), Reason> {
        self.0
            .0
            .compare_exchange(SELECTING, WRITING, SeqCst, SeqCst)
            .map(|_| ())
            .map_err(|_| Reason::StaleRequest)
    }
}

impl Drop for Selection<'_> {
    fn drop(&mut self) {
        self.0.0.store(IDLE, SeqCst);
        unsafe { WakeByAddressAll(self.0.0.as_ptr().cast()) }
    }
}

impl Drop for Key<'_> {
    fn drop(&mut self) {
        self.0.0.store(IDLE, SeqCst);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_input_cancels_before_commit_and_waits_for_cleanup() -> Result<(), Reason> {
        let gate = Coordination(AtomicU8::new(IDLE));
        let selected = gate.begin()?;
        std::thread::scope(|scope| {
            let key = scope.spawn(|| gate.incoming().is_some());
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(1);
            while !gate.cancelled() && std::time::Instant::now() < deadline {
                std::thread::yield_now();
            }
            assert_eq!(selected.commit(), Err(Reason::StaleRequest));
            drop(selected);
            assert!(key.join().is_ok_and(|ready| ready));
        });
        let key = gate.incoming();
        assert!(gate.begin().is_err());
        drop(key);
        gate.begin()?.commit()
    }
}

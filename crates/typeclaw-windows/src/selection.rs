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
const SETTING_VALUE: u8 = 5;
const BATCH: u8 = 6;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Collision {
    None,
    Cancelled,
    InFlight,
    SelectionTimeout,
    WriteTimeout,
    ValueTimeout,
}

pub static EDIT: Coordination = Coordination::new();

pub struct Coordination(AtomicU8, AtomicU8);
pub struct Selection<'a>(&'a Coordination);
pub struct Key<'a>(&'a Coordination);

impl Coordination {
    const fn new() -> Self {
        Self(AtomicU8::new(IDLE), AtomicU8::new(0))
    }

    pub fn reset_collision(&self) {
        self.1.store(0, std::sync::atomic::Ordering::Relaxed);
    }

    pub fn collision(&self) -> Collision {
        match self.1.load(SeqCst) {
            1 => Collision::Cancelled,
            2 => Collision::InFlight,
            3 => Collision::SelectionTimeout,
            4 => Collision::WriteTimeout,
            5 => Collision::ValueTimeout,
            _ => Collision::None,
        }
    }

    pub fn begin(&self) -> Result<Selection<'_>, Reason> {
        self.0
            .compare_exchange(IDLE, SELECTING, SeqCst, SeqCst)
            .map(|_| Selection(self))
            .map_err(|_| Reason::StaleRequest)
    }

    pub fn committed(&self) -> bool {
        matches!(self.0.load(SeqCst), WRITING | SETTING_VALUE | BATCH)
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
        self.colliding(Instant::now())
    }

    fn colliding(&self, start: Instant) -> Option<Key<'_>> {
        // Cancellation is possible up to the commit point. A single UIA
        // setter can already be in flight, so allow its transaction budget.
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
            let (collision, timeout, limit) = match state {
                CANCELLED => (Collision::Cancelled, Collision::SelectionTimeout, 32),
                // The entire batch is already queued. Let the worker verify
                // delivery and confirm the source before admitting a key.
                // This is a ceiling on collisions, never a fixed delay.
                BATCH => (
                    Collision::InFlight,
                    Collision::WriteTimeout,
                    u64::from(typeclaw_core::edit::READBACK_TIMEOUT_MS),
                ),
                SETTING_VALUE => (Collision::InFlight, Collision::ValueTimeout, 150),
                _ => (Collision::InFlight, Collision::WriteTimeout, 32),
            };
            self.1.fetch_max(collision as u8, SeqCst);
            let remaining = Duration::from_millis(limit).saturating_sub(start.elapsed());
            if remaining.is_zero() {
                self.1.fetch_max(timeout as u8, SeqCst);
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
    pub fn set_value(&self, set: impl FnOnce() -> Result<(), Reason>) -> Result<(), Reason> {
        self.0
            .0
            .compare_exchange(SELECTING, SETTING_VALUE, SeqCst, SeqCst)
            .map_err(|_| Reason::StaleRequest)?;
        let result = set();
        self.0.0.store(WRITING, SeqCst);
        unsafe { WakeByAddressAll(self.0.0.as_ptr().cast()) }
        result
    }

    pub fn commit(&self) -> Result<(), Reason> {
        self.admit(WRITING)
    }

    #[cfg(test)]
    pub fn commit_batch(&self) -> Result<(), Reason> {
        self.admit(BATCH)
    }

    fn admit(&self, state: u8) -> Result<(), Reason> {
        self.0
            .0
            .compare_exchange(SELECTING, state, SeqCst, SeqCst)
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
        let gate = Coordination::new();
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
        let edit = gate.begin()?;
        assert!(!gate.committed());
        edit.commit()?;
        assert!(gate.committed());
        drop(edit);
        assert!(!gate.committed());
        Ok(())
    }
}

#[test]
fn delayed_provider_past_deadline_cannot_select_or_replace_a_prefix() -> Result<(), Reason> {
    // Advance the collision clock deterministically while the worker is
    // paused immediately before dispatch. Use a real edit control for input.
    use windows::{
        Win32::{
            Foundation::*,
            UI::{
                Controls::{EM_GETSEL, EM_SETSEL},
                WindowsAndMessaging::*,
            },
        },
        core::w,
    };
    unsafe {
        let hwnd = CreateWindowExW(
            Default::default(),
            w!("EDIT"),
            w!("ghsd"),
            WS_POPUP,
            0,
            0,
            200,
            24,
            None,
            None,
            None,
            None,
        )
        .map_err(|_| Reason::EditorRejected)?;
        let select = |a, b| {
            SendMessageW(hwnd, EM_SETSEL, Some(WPARAM(a)), Some(LPARAM(b)));
        };
        let selected = || SendMessageW(hwnd, EM_GETSEL, None, None).0;
        select(4, 4);
        let gate = Coordination::new();
        let pending = gate.begin()?;
        assert!(
            gate.colliding(Instant::now() - Duration::from_millis(65))
                .is_none()
        );
        assert_eq!(gate.collision(), Collision::SelectionTimeout);
        for ch in b"bn" {
            SendMessageW(hwnd, WM_CHAR, Some(WPARAM(*ch as usize)), Some(LPARAM(1)));
        }
        let stale_write = || SetWindowTextW(hwnd, w!("test")).map_err(|_| Reason::EditFailed(0));
        assert_eq!(pending.set_value(stale_write), Err(Reason::StaleRequest));
        drop(pending);
        assert_eq!(selected(), (6 << 16) | 6);
        let mut buf = [0; 16];
        let n = GetWindowTextW(hwnd, &mut buf);
        assert_eq!(String::from_utf16_lossy(&buf[..n as usize]), "ghsdbn");
        // A changed user selection must survive the same late completion.
        let pending = gate.begin()?;
        select(1, 3);
        assert!(
            gate.colliding(Instant::now() - Duration::from_millis(65))
                .is_none()
        );
        assert_eq!(pending.set_value(stale_write), Err(Reason::StaleRequest));
        assert_eq!(selected(), (3 << 16) | 1);
        DestroyWindow(hwnd).map_err(|_| Reason::EditorRejected)?;
    }
    Ok(())
}

#[test]
fn dispatched_value_is_never_replayed_after_a_provider_error() -> Result<(), Reason> {
    let gate = Coordination::new();
    let edit = gate.begin()?;
    let mut writes = 0;
    let result = edit.set_value(|| {
        writes += 1;
        assert!(
            gate.colliding(Instant::now() - Duration::from_millis(200))
                .is_none()
        );
        Err(Reason::EditFailed(5))
    });
    assert_eq!(result, Err(Reason::EditFailed(5)));
    assert_eq!(gate.collision(), Collision::ValueTimeout);
    assert_eq!(
        edit.set_value(|| {
            writes += 1;
            Ok(())
        }),
        Err(Reason::StaleRequest)
    );
    assert_eq!(writes, 1);
    Ok(())
}

#[test]
fn committed_batch_holds_the_next_key_until_layout_confirmation() -> Result<(), Reason> {
    let gate = Coordination::new();
    let batch = gate.begin()?;
    batch.commit_batch()?;
    assert!(gate.committed());
    std::thread::scope(|s| {
        let key = s.spawn(|| {
            // Simulate a provider still acknowledging a visible edit after
            // the old native selection deadline. No physical input here.
            gate.colliding(Instant::now() - Duration::from_millis(40))
                .is_some()
        });
        let deadline = Instant::now() + Duration::from_secs(1);
        while gate.collision() == Collision::None && Instant::now() < deadline {
            std::thread::yield_now();
        }
        drop(batch);
        assert!(key.join().is_ok_and(|held| held));
        assert_eq!(gate.collision(), Collision::InFlight);
    });
    Ok(())
}

#[test]
fn stalled_batch_still_releases_physical_input_at_the_deadline() -> Result<(), Reason> {
    let gate = Coordination::new();
    let batch = gate.begin()?;
    batch.commit_batch()?;
    assert!(
        gate.colliding(Instant::now() - Duration::from_millis(151))
            .is_none()
    );
    assert_eq!(gate.collision(), Collision::WriteTimeout);
    drop(batch);
    assert!(gate.incoming().is_some());
    Ok(())
}

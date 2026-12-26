//! Keyboard fallback for providers without a range writer. Never leave a
//! UIA selection pending while waiting on a cross-process provider.
use crate::{
    diagnostics::Reason,
    host::Request,
    selection::{EDIT, Selection},
};
use std::sync::{
    Mutex,
    atomic::{AtomicBool, AtomicUsize, Ordering},
    mpsc,
};
use windows::Win32::{Foundation::*, UI::Input::KeyboardAndMouse::*};

pub fn enabled() -> bool {
    range_enabled(std::env::var_os("TYPECLAW_RANGE_BATCH").as_deref())
}

fn range_enabled(setting: Option<&std::ffi::OsStr>) -> bool {
    setting.is_none_or(|value| value == "1")
}

#[test]
fn range_default_matches_the_candidate_and_respects_opt_out() {
    assert!(range_enabled(None));
    assert!(range_enabled(Some("1".as_ref())));
    assert!(!range_enabled(Some("0".as_ref())));
    assert!(!range_enabled(Some("invalid".as_ref())));
}

type Permit = Result<Selection<'static>, Reason>;
struct Pending {
    marker: usize,
    request: Request,
    remaining: usize,
    decision: Option<Permit>,
    done: mpsc::SyncSender<Permit>,
}
static PHYSICAL_SHIFT: AtomicBool = AtomicBool::new(false);

pub fn physical_shift(down: bool) {
    PHYSICAL_SHIFT.store(down, Ordering::Release);
}

static PENDING: Mutex<Option<Pending>> = Mutex::new(None);
static ADMITTED: AtomicUsize = AtomicUsize::new(0);
static NEXT: AtomicUsize = AtomicUsize::new(1);

fn authorize(request: &Request) -> Permit {
    let gate = EDIT.begin()?;
    request.current()?;
    if [
        VK_SHIFT, VK_CONTROL, VK_MENU, VK_LWIN, VK_RWIN, VK_LBUTTON, VK_RBUTTON, VK_MBUTTON,
    ]
    .iter()
    .any(|key| unsafe { GetAsyncKeyState(key.0.into()) < 0 })
    {
        return Err(Reason::StaleRequest);
    }
    // The hook just verified that Shift is up, before our first injected
    // event. Discard any missed physical release from a previous desktop.
    physical_shift(false);
    gate.commit_batch()?;
    // Capture a physical continuation even during the first UIA readback.
    crate::stages::watch(request.generation);
    Ok(gate)
}

impl Pending {
    fn event(&mut self, check: impl FnOnce(&Request) -> Permit) -> bool {
        // Decide once, before even the first arrow. No per-character
        // cancellation that could leave a selection or a held Shift.
        let decision = self.decision.get_or_insert_with(|| check(&self.request));
        self.remaining -= 1;
        decision.is_err()
    }
}

// Only our tagged injected events reach this path. No UIA or waits here.
pub fn filter(marker: usize) -> Option<bool> {
    if marker >> 16 != prefix() {
        return None;
    }
    let Ok(mut slot) = PENDING.lock() else {
        return Some(true);
    };
    let Some(pending) = slot.as_mut().filter(|p| p.marker == marker) else {
        return Some(ADMITTED.load(Ordering::Acquire) != marker);
    };
    let block = pending.event(authorize);
    if pending.remaining == 0
        && let Some(mut finished) = slot.take()
        && let Some(result) = finished.decision.take()
    {
        let _ = finished.done.try_send(result);
    }
    Some(block)
}

fn event(marker: usize, vk: VIRTUAL_KEY, scan: u16, flags: KEYBD_EVENT_FLAGS) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                wScan: scan,
                dwFlags: flags,
                dwExtraInfo: marker,
                ..Default::default()
            },
        },
    }
}

pub fn supports(old: &str, new: &str, trailing: usize) -> bool {
    // Arrow distances are not UTF-16 offsets for combining marks, bidi
    // runs or surrogate pairs. Limit this experiment to simple LTR words.
    let simple = |c: char| {
        c.is_ascii_graphic()
            || matches!(c,' '|'\u{a0}'|'\u{c0}'..='\u{2af}'|'\u{370}'..='\u{482}'|'\u{48a}'..='\u{52f}')
    };
    let len = old.chars().count();
    (1..=64).contains(&len)
        && new.chars().count() == len
        && trailing <= len
        && old.chars().chain(new.chars()).all(simple)
        && old != new
}

fn build(old: &str, new: &str, trailing: usize, marker: usize) -> Result<Vec<INPUT>, Reason> {
    if !supports(old, new, trailing) {
        return Err(Reason::NoRange);
    }
    let len = old.chars().count();
    let pair = |vk, scan, flags| {
        [
            event(marker, vk, scan, flags),
            event(marker, vk, scan, flags | KEYEVENTF_KEYUP),
        ]
    };
    let mut batch = Vec::with_capacity(4 * (len + trailing) + 2);
    for _ in 0..trailing {
        batch.extend(pair(VK_RIGHT, 0, KEYEVENTF_EXTENDEDKEY));
    }
    batch.push(event(marker, VK_LSHIFT, 0, KEYBD_EVENT_FLAGS(0)));
    for _ in 0..len {
        batch.extend(pair(VK_LEFT, 0, KEYEVENTF_EXTENDEDKEY));
    }
    batch.push(event(marker, VK_LSHIFT, 0, KEYEVENTF_KEYUP));
    for unit in new.encode_utf16() {
        batch.extend(pair(VIRTUAL_KEY(0), unit, KEYEVENTF_UNICODE));
    }
    for _ in 0..trailing {
        batch.extend(pair(VK_LEFT, 0, KEYEVENTF_EXTENDEDKEY));
    }
    Ok(batch)
}

fn prefix() -> usize {
    let pid = std::process::id() as usize;
    if usize::BITS == 32 {
        0x5400 | (pid & 0xff)
    } else {
        0x5443_0000 | (pid & 0xffff)
    }
}

pub fn post(request: &Request, old: &str, new: &str, trailing: usize) -> Permit {
    dispatch(request, |marker| build(old, new, trailing, marker))
}

// Real scan codes exercise the target's keyboard layout. The scratch
// hook still marks these injected and never treats them as user input.
#[cfg(test)]
pub fn scratch_letters(request: &Request, letters: &str) -> Permit {
    if letters.is_empty() || letters.len() > 18 || !letters.bytes().all(|c| c.is_ascii_lowercase())
    {
        return Err(Reason::NoRange);
    }
    dispatch(request, |marker| {
        let mut batch = Vec::new();
        for ch in letters.chars() {
            let scan = typeclaw_core::PhysicalKey::from_char(ch)
                .and_then(crate::layouts::scratch_scan)
                .ok_or(Reason::NoRange)?;
            for flags in [KEYEVENTF_SCANCODE, KEYEVENTF_SCANCODE | KEYEVENTF_KEYUP] {
                batch.push(event(marker, VIRTUAL_KEY(0), scan, flags));
            }
        }
        Ok(batch)
    })
}

#[cfg(test)]
pub fn scratch_continue(request: &Request) -> Permit {
    dispatch(request, |marker| {
        let mut batch = Vec::new();
        for unit in " port".encode_utf16() {
            for flags in [KEYEVENTF_UNICODE, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP] {
                batch.push(event(marker, VIRTUAL_KEY(0), unit, flags));
            }
        }
        Ok(batch)
    })
}

fn unfinished_shift(prefix: &[INPUT]) -> bool {
    prefix
        .iter()
        .rev()
        .find_map(|event| {
            // build() and the test fixtures only construct keyboard events.
            let key = unsafe { event.Anonymous.ki };
            (key.wVk == VK_LSHIFT).then(|| !key.dwFlags.contains(KEYEVENTF_KEYUP))
        })
        .unwrap_or(false)
}

#[test]
fn partial_insertion_only_balances_a_down_without_its_up() -> Result<(), Reason> {
    let batch = build("abcd", "wxyz", 1, 1)?;
    for sent in 0..=batch.len() {
        assert_eq!(unfinished_shift(&batch[..sent]), (3..12).contains(&sent));
    }
    assert_ne!(prefix(), 0);
    assert_eq!(filter(0), None);
    Ok(())
}

fn dispatch(request: &Request, make: impl FnOnce(usize) -> Result<Vec<INPUT>, Reason>) -> Permit {
    let marker = (prefix() << 16) | (NEXT.fetch_add(1, Ordering::Relaxed) & 0xffff);
    let batch = make(marker)?;
    let (done, rx) = mpsc::sync_channel(1);
    {
        let mut slot = PENDING.lock().map_err(|_| Reason::StaleRequest)?;
        if slot.is_some() {
            return Err(Reason::StaleRequest);
        }
        request.current()?;
        *slot = Some(Pending {
            marker,
            request: request.clone(),
            remaining: batch.len(),
            decision: None,
            done,
        });
    }
    // Never hold the pending lock or an edit gate across SendInput. A
    // physical key already queued ahead of us must invalidate the batch.
    let sent = unsafe { SendInput(&batch, size_of::<INPUT>() as i32) };
    let result = if sent as usize != batch.len() {
        Err(Reason::EditFailed(unsafe { GetLastError().0 }))
    } else {
        rx.recv_timeout(std::time::Duration::from_millis(150))
            .unwrap_or(Err(Reason::EditFailed(0)))
    };
    let mut release_shift = false;
    if result.is_err()
        && let Ok(mut slot) = PENDING.lock()
        && slot.as_ref().is_some_and(|p| p.marker == marker)
    {
        // Never suppress the tail of an admitted batch on a delayed hook.
        // Release the edit gate on failure and allow late key-ups through.
        if slot
            .as_ref()
            .is_some_and(|p| matches!(p.decision, Some(Ok(_))))
        {
            ADMITTED.store(marker, Ordering::Release);
            release_shift =
                (sent as usize) < batch.len() && unfinished_shift(&batch[..sent as usize]);
        }
        slot.take();
    }
    // Never replay the write. Release only our admitted modifier, after
    // dropping the slot lock so the hook can process its tagged key-up.
    if release_shift && !PHYSICAL_SHIFT.load(Ordering::Acquire) {
        let up = event(marker, VK_LSHIFT, 0, KEYEVENTF_KEYUP);
        unsafe { SendInput(&[up], size_of::<INPUT>() as i32) };
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn after_admission_the_full_batch_including_key_ups_is_permitted() {
        let mut pending = Pending {
            marker: 1,
            request: Request::fixture(HWND::default()),
            remaining: 18,
            decision: None,
            done: mpsc::sync_channel(1).0,
        };
        let mut checks = 0;
        for _ in 0..18 {
            assert!(!pending.event(|_| {
                checks += 1;
                EDIT.begin()
            }));
        }
        assert_eq!(checks, 1);
    }

    #[test]
    fn queued_key_before_delivery_cancels_every_event() {
        let mut pending = Pending {
            marker: 1,
            request: Request::fixture(HWND::default()),
            remaining: 18,
            decision: None,
            done: mpsc::sync_channel(1).0,
        };
        let mut checks = 0;
        for _ in 0..18 {
            assert!(pending.event(|_| {
                checks += 1;
                Err(Reason::StaleRequest)
            }));
        }
        assert_eq!(checks, 1);
    }
    #[test]
    fn batch_is_balanced_and_rejects_ambiguous_movement() -> Result<(), Reason> {
        for old in ["a\u{301}", "a\u{202e}", "a\n", "a\u{5d0}", "a😀"] {
            assert!(build(old, "ab", 0, 1).is_err());
        }
        for trailing in 0..=4 {
            let input = build("port", "test", trailing, 42)?;
            let keys: Vec<_> = input.iter().map(|v| unsafe { v.Anonymous.ki }).collect();
            assert_eq!(keys.len(), 18 + 4 * trailing);
            assert!(keys.iter().all(|k| k.dwExtraInfo == 42));
            let i = 2 * trailing;
            assert_eq!(keys[i].wVk, VK_LSHIFT);
            assert_eq!(keys[i + 9].wVk, VK_LSHIFT);
            assert!(keys[i + 9].dwFlags.contains(KEYEVENTF_KEYUP));
            assert_eq!(
                keys.iter()
                    .filter(|k| k.dwFlags == KEYEVENTF_UNICODE)
                    .map(|k| k.wScan)
                    .collect::<Vec<_>>(),
                "test".encode_utf16().collect::<Vec<_>>()
            );
        }
        Ok(())
    }
}

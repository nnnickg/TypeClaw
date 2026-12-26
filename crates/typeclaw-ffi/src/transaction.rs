use super::{ffi_guard, ffi_guard_void};
use std::ffi::c_char;
use typeclaw_core::transaction::{Observation, Operation, Transaction, classify};

pub struct TcEditFlow(Transaction);

pub const TC_EDIT_STOP: u8 = 0;
pub const TC_EDIT_SELECT: u8 = 1;
pub const TC_EDIT_CHECK_SELECTION: u8 = 2;
pub const TC_EDIT_WRITE: u8 = 3;
pub const TC_EDIT_CHECK_WRITE: u8 = 4;
pub const TC_EDIT_RESTORE: u8 = 5;
pub const TC_EDIT_CHECK_RESTORE: u8 = 6;
pub const TC_EDIT_VERIFIED: u8 = 7;

pub const TC_READ_INVALID: u8 = 0;
pub const TC_READ_PENDING: u8 = 1;
pub const TC_READ_CONFIRMED: u8 = 2;

/// One owned flow per selection-based edit. Release with typeclaw_edit_free.
#[unsafe(no_mangle)]
pub extern "C" fn typeclaw_edit_begin() -> *mut TcEditFlow {
    ffi_guard(std::ptr::null_mut(), || {
        Box::into_raw(Box::new(TcEditFlow(Transaction::new(true))))
    })
}

/// A provider-bound range edit starts at Write without a live selection.
#[unsafe(no_mangle)]
pub extern "C" fn typeclaw_edit_begin_range() -> *mut TcEditFlow {
    ffi_guard(std::ptr::null_mut(), || {
        Box::into_raw(Box::new(TcEditFlow(Transaction::new(false))))
    })
}

/// # Safety
/// Pass null or one owned, not previously freed flow with no active calls.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn typeclaw_edit_free(flow: *mut TcEditFlow) {
    ffi_guard_void(|| {
        if !flow.is_null() {
            drop(unsafe { Box::from_raw(flow) });
        }
    })
}

/// Consume each setter exactly once. A failed setter must terminate the flow.
/// # Safety
/// The flow must be live and exclusively borrowed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn typeclaw_edit_take(flow: *mut TcEditFlow) -> u8 {
    ffi_guard(TC_EDIT_STOP, || {
        let Some(TcEditFlow(tx)) = (unsafe { flow.as_mut() }) else {
            return TC_EDIT_STOP;
        };
        let op = tx.operation();
        if op == Operation::Verified {
            return TC_EDIT_VERIFIED;
        }
        if !tx.active() {
            return TC_EDIT_STOP;
        }
        match op {
            Operation::Select if tx.dispatch(op) => TC_EDIT_SELECT,
            Operation::Write if tx.dispatch(op) => TC_EDIT_WRITE,
            Operation::Restore if tx.dispatch(op) => TC_EDIT_RESTORE,
            Operation::CheckSelection => TC_EDIT_CHECK_SELECTION,
            Operation::CheckWrite => TC_EDIT_CHECK_WRITE,
            Operation::CheckRestore => TC_EDIT_CHECK_RESTORE,
            _ => TC_EDIT_STOP,
        }
    })
}

/// Returns a delay for another read, or -1 to take the next operation.
/// # Safety
/// The flow must be live and exclusively borrowed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn typeclaw_edit_observe(
    flow: *mut TcEditFlow,
    state: u8,
    restore: u8,
    read_ms: u32,
) -> i32 {
    ffi_guard(-1, || {
        let Some(TcEditFlow(tx)) = (unsafe { flow.as_mut() }) else {
            return -1;
        };
        let state = match state {
            TC_READ_PENDING => Observation::Pending,
            TC_READ_CONFIRMED => Observation::Confirmed,
            _ => Observation::Invalid,
        };
        tx.observe(state, restore != 0, read_ms)
            .map_or(-1, |d| d as i32)
    })
}

/// # Safety
/// The flow must be live. The returned static code is never freed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn typeclaw_edit_status(flow: *const TcEditFlow) -> *const c_char {
    ffi_guard(Operation::Invalid.code().as_ptr(), || {
        unsafe { flow.as_ref() }
            .map_or(Operation::Invalid, |t| t.0.operation())
            .code()
            .as_ptr()
    })
}

/// Verify a newly selected suffix only after a same-length edit at field end.
/// # Safety
/// Each pointer must address its specified number of readable UTF-16 units.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn typeclaw_edit_confirms_completion(
    before: *const u16,
    before_len: usize,
    replacement: *const u16,
    replacement_len: usize,
    observed: *const u16,
    observed_len: usize,
    selected_units: usize,
) -> u8 {
    ffi_guard(0, || {
        let limit = typeclaw_core::MAX_CONFIG_TOKEN_LEN;
        if before.is_null()
            || replacement.is_null()
            || observed.is_null()
            || before_len > limit + 1
            || replacement_len > limit
            || observed_len > 2 * limit + 1
        {
            return 0;
        }
        let (before, replacement, observed) = unsafe {
            (
                std::slice::from_raw_parts(before, before_len),
                std::slice::from_raw_parts(replacement, replacement_len),
                std::slice::from_raw_parts(observed, observed_len),
            )
        };
        let (Ok(before), Ok(replacement), Ok(observed)) = (
            String::from_utf16(before),
            String::from_utf16(replacement),
            String::from_utf16(observed),
        ) else {
            return 0;
        };
        u8::from(
            typeclaw_core::edit::Snapshot::new(before, "").confirms_completion(
                &replacement,
                &observed,
                selected_units,
            ),
        )
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn typeclaw_edit_classify(
    prior: u8,
    expected: u8,
    old: u8,
    new: u8,
    rechecked: u8,
) -> u8 {
    ffi_guard(TC_READ_INVALID, || {
        match classify(prior != 0, expected != 0, old != 0, new != 0, || {
            rechecked != 0
        }) {
            Observation::Confirmed => TC_READ_CONFIRMED,
            Observation::Pending => TC_READ_PENDING,
            Observation::Invalid => TC_READ_INVALID,
        }
    })
}

#[test]
fn bridge_cannot_reissue_a_write_or_confirm_an_invalid_range() {
    unsafe {
        for invalid in [true, false] {
            let f = typeclaw_edit_begin();
            assert_eq!(typeclaw_edit_take(f), TC_EDIT_SELECT);
            assert_eq!(typeclaw_edit_take(f), TC_EDIT_CHECK_SELECTION);
            assert_eq!(typeclaw_edit_observe(f, TC_READ_PENDING, 0, 0), 1);
            assert_eq!(typeclaw_edit_take(f), TC_EDIT_CHECK_SELECTION);
            assert_eq!(typeclaw_edit_observe(f, TC_READ_CONFIRMED, 0, 0), -1);
            assert_eq!(typeclaw_edit_take(f), TC_EDIT_WRITE);
            assert_eq!(typeclaw_edit_take(f), TC_EDIT_CHECK_WRITE);
            assert_eq!(typeclaw_edit_observe(f, TC_READ_CONFIRMED, 1, 0), -1);
            assert_eq!(typeclaw_edit_take(f), TC_EDIT_RESTORE);
            assert_eq!(typeclaw_edit_take(f), TC_EDIT_CHECK_RESTORE);
            assert_eq!(
                typeclaw_edit_observe(f, if invalid { 255 } else { TC_READ_CONFIRMED }, 0, 0),
                -1
            );
            assert_eq!(
                typeclaw_edit_take(f),
                if invalid {
                    TC_EDIT_STOP
                } else {
                    TC_EDIT_VERIFIED
                }
            );
            typeclaw_edit_free(f);
        }
        assert_eq!(typeclaw_edit_take(std::ptr::null_mut()), TC_EDIT_STOP);
    }
}

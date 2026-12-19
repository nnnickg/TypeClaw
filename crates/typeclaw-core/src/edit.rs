//! Editor timing shared by the native hosts. Delays apply to queued work only.
pub const READBACK_TIMEOUT_MS: u32 = 150;

/// Give a burst time to finish before selecting what may be a word prefix.
/// A missing previous key is represented by a long interval.
pub fn correction_delay_ms(manual: bool, interval_us: u64) -> u32 {
    if !manual && interval_us < 60_000 {
        80
    } else {
        15
    }
}

/// Only the unchanged, verified previous state permits another read. A zero
/// delay ends polling. Hosts invalidate outstanding work on new input.
pub fn readback_delay_ms(attempt: u32) -> u32 {
    [1, 2, 4, 8, 12, 12]
        .get(attempt as usize)
        .copied()
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_rapid_automatic_edits_wait_for_a_pause() {
        for (gap, delay) in [(0, 80), (59_999, 80), (60_000, 15), (u64::MAX, 15)] {
            assert_eq!(correction_delay_ms(false, gap), delay);
            assert_eq!(correction_delay_ms(true, gap), 15);
        }
    }

    #[test]
    fn retries_are_bounded_even_for_an_unresponsive_provider() {
        assert_eq!(
            (0..8).map(readback_delay_ms).collect::<Vec<_>>(),
            [1, 2, 4, 8, 12, 12, 0, 0]
        );
        assert_eq!(readback_delay_ms(u32::MAX), 0);
    }
}

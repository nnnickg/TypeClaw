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

#[derive(Debug, PartialEq, Eq)]
pub struct Word<'a> {
    prefix: &'a str,
    limit: usize,
    suffix: &'a str,
    pub text: &'a str,
    pub trailing: usize,
}

// Both samples include one extra character to distinguish a complete word
// from the tail of a token longer than the configured maximum.
#[derive(Debug, PartialEq, Eq)]
pub struct Snapshot {
    text: String,
    caret: usize,
}

impl Snapshot {
    pub fn new(mut left: String, right: &str) -> Self {
        let caret = left.len();
        left.push_str(right);
        Self { text: left, caret }
    }
    pub fn word(&self, limit: usize) -> Option<Word<'_>> {
        let (left, right) = self.text.split_at(self.caret);
        let head = left.rsplit(char::is_whitespace).next()?;
        let tail = right.split(char::is_whitespace).next()?;
        let text = &self.text[self.caret - head.len()..self.caret + tail.len()];
        (text.encode_utf16().count() <= limit).then_some(Word {
            limit: limit + 1,
            prefix: &left[..left.len() - head.len()],
            suffix: &right[tail.len()..],
            text,
            trailing: tail.encode_utf16().count(),
        })
    }

    // Compare the surrounding text too. As the caret moves the bounded
    // samples can include more context on one side and less on the other.
    pub fn confirms(&self, old: &Word, inserted: &str) -> bool {
        let (left, right) = self.text.split_at(self.caret);
        let Some(prefix) = left.strip_suffix(inserted) else {
            return false;
        };
        let old_head = old.text.encode_utf16().count() - old.trailing;
        let old_left = old.prefix.encode_utf16().count() + old_head;
        let old_right = old.suffix.encode_utf16().count() + old.trailing;
        let left_ok = prefix == old.prefix
            || (old_left == old.limit && prefix.ends_with(old.prefix))
            || (left.encode_utf16().count() == old.limit && old.prefix.ends_with(prefix));
        left_ok
            && (right == old.suffix || (old_right == old.limit && right.starts_with(old.suffix)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn readback_only_allows_context_to_change_at_a_clipped_edge() -> Result<(), &'static str> {
        let s = Snapshot::new("a por".into(), "t end");
        let w = s.word(4).ok_or("word")?;
        assert!(Snapshot::new("xxa з".into(), " end!").confirms(&w, "з"));
        assert!(Snapshot::new(" зщке".into(), " end!").confirms(&w, "зщке"));
        assert!(!Snapshot::new("xxb з".into(), " end!").confirms(&w, "з"));
        assert!(!Snapshot::new(" зщке".into(), " end").confirms(
            &Snapshot::new("por".into(), "t").word(12).ok_or("word")?,
            "зщке"
        ));
        Ok(())
    }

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

//! Bounded editor snapshots and timing shared by both native hosts.
pub const READBACK_TIMEOUT_MS: u32 = 150;
const BURST_DELAY_MS: u32 = 80;
pub(crate) const EDIT_DELAY_MS: u32 = 15;

// The prefix sum includes the exact word. Coalesce partial words even
// after a slow key, and avoid selecting a completed word during the next
// one. A tie (including no dictionary evidence) uses typing cadence.
pub(crate) fn word_delay_ms(score: crate::LayoutScore) -> Option<u32> {
    use std::cmp::Ordering;
    match score
        .exact_count
        .cmp(&score.prefix_sum.saturating_sub(score.exact_count))
    {
        Ordering::Less => Some(BURST_DELAY_MS),
        Ordering::Greater => Some(EDIT_DELAY_MS),
        Ordering::Equal => None,
    }
}

/// Give a burst time to finish before selecting what may be a word prefix.
/// A missing previous key is represented by a long interval.
pub fn correction_delay_ms(manual: bool, interval_us: u64) -> u32 {
    if !manual && interval_us < 60_000 {
        BURST_DELAY_MS
    } else {
        EDIT_DELAY_MS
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
    pub(crate) prefix: &'a str,
    limit: usize,
    suffix: &'a str,
    pub text: &'a str,
    pub trailing: usize,
}

impl Word<'_> {
    // All mapped strokes occupy one UTF-16 unit. Align the entire observed
    // token at the caret before narrowing a manual edit to this word.
    pub(crate) fn covered_by(&self, token: &str, trailing: usize) -> bool {
        let Some(extra) = trailing.checked_sub(self.trailing) else {
            return false;
        };
        let Some((offset, ch)) = token.char_indices().rev().nth(extra) else {
            return false;
        };
        let (head, tail) = token.split_at(offset + ch.len_utf8());
        head.strip_suffix(self.text)
            .is_some_and(|before| self.prefix.ends_with(before))
            && self.suffix.starts_with(tail)
    }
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

    pub fn from_utf16(sample: &[u16], caret: usize) -> Option<Self> {
        let (left, right) = sample.split_at_checked(caret)?;
        Some(Self::new(
            String::from_utf16(left).ok()?,
            &String::from_utf16(right).ok()?,
        ))
    }

    /// Include the verified space in the same edit. Otherwise the next
    /// physical key could land between the replacement and its delimiter.
    pub(crate) fn through_space(&self, limit: usize) -> Option<Word<'_>> {
        let (left, right) = self.text.split_at(self.caret);
        let prior = left.strip_suffix([' ', '\u{a0}'])?;
        let head = prior.rsplit(char::is_whitespace).next()?;
        if head.is_empty() || head.encode_utf16().count() > limit {
            return None;
        }
        let start = prior.len() - head.len();
        Some(Word {
            prefix: &left[..start],
            text: &left[start..],
            suffix: right,
            trailing: 0,
            limit: limit + 2,
        })
    }

    /// A whole-value setter can reset the caret to either boundary.
    pub fn whole_trailing(&self, expected: &str) -> Option<usize> {
        (self.text == expected).then(|| self.text[self.caret..].encode_utf16().count())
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

    // Keep both neighbors in the readback proof when a verified word
    // occupies only part of the whitespace-delimited sample.
    pub(crate) fn focused_word<'a>(
        &'a self,
        word: Word<'a>,
        engine: &crate::Engine,
        pair: &crate::sources::Pair,
    ) -> Option<Word<'a>> {
        let range =
            engine.word_range(pair, word.text, self.caret.checked_sub(word.prefix.len())?)?;
        if range.len() == word.text.len() {
            return Some(word);
        }
        let start = word.prefix.len() + range.start;
        let end = word.prefix.len() + range.end;
        Some(Word {
            prefix: self.text.get(..start)?,
            text: self.text.get(start..end)?,
            suffix: self.text.get(end..)?,
            trailing: self.text.get(self.caret..end)?.encode_utf16().count(),
            limit: word.limit,
        })
    }

    /// A full left window could be a clipped tail of a longer field.
    pub fn at_unclipped_end(&self, radius: usize) -> bool {
        self.caret == self.text.len() && self.text.encode_utf16().count() < radius
    }

    /// Only after a write. The provider must prove that the selection reaches
    /// the field end and is stable. This never authorizes selecting or writing.
    pub fn confirms_completion(
        &self,
        replacement: &str,
        observed: &str,
        selected_units: usize,
    ) -> bool {
        if self.caret != self.text.len() || selected_units == 0 {
            return false;
        }
        let Some(word) = self.word(crate::MAX_CONFIG_TOKEN_LEN) else {
            return false;
        };
        let Some(extra) = observed
            .strip_prefix(word.prefix)
            .and_then(|rest| rest.strip_prefix(replacement))
        else {
            return false;
        };
        !replacement.is_empty()
            && replacement != word.text
            && replacement.encode_utf16().count() == word.text.encode_utf16().count()
            && extra.encode_utf16().count() == selected_units
            && selected_units <= crate::MAX_CONFIG_TOKEN_LEN
            && extra != word.text
            && extra != replacement
            && !extra.chars().any(char::is_control)
    }

    /// When the editor also restored the caret, the bounded context must
    /// match on both sides without allowing any clipping adjustment.
    pub fn confirms_restored(&self, old: &Word, replacement: &str) -> bool {
        let (left, right) = self.text.split_at(self.caret);
        let Some(head) = left.strip_prefix(old.prefix) else {
            return false;
        };
        let Some(tail) = right.strip_suffix(old.suffix) else {
            return false;
        };
        tail.encode_utf16().count() == old.trailing && replacement.strip_prefix(head) == Some(tail)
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
    fn selected_completion_must_be_new_and_follow_the_exact_edit() {
        let before = Snapshot::new("before port".into(), "");
        assert!(before.at_unclipped_end(12));
        assert!(!before.at_unclipped_end(11));
        assert!(before.confirms_completion("зщке", "before зщкеx", 1));
        assert!(before.confirms_completion("зщке", "before зщке😀", 2));
        for (observed, selected) in [
            ("before зщке", 0),
            ("before зщкеx", 0),
            ("before зщкеx", 2),
            ("before зщкеxy", 1),
            ("before зщкx", 1),
            ("before portx", 1),
            ("other зщкеx", 1),
            ("before зщкеport", 4),
            ("before зщкезщке", 4),
            ("before зщке\n", 1),
        ] {
            assert!(!before.confirms_completion("зщке", observed, selected));
        }
        for after in ["t", " after"] {
            assert!(
                !Snapshot::new("before por".into(), after).confirms_completion(
                    "зщке",
                    "before зщкеx",
                    1
                )
            );
        }
    }

    #[test]
    fn restored_word_requires_exact_context_and_caret() -> Result<(), &'static str> {
        let before = Snapshot::new("before por".into(), "t after");
        let word = before.word(32).ok_or("word")?;
        assert!(Snapshot::new("before tes".into(), "t after").confirms_restored(&word, "test"));
        for (left, right) in [
            ("before test", " after"),
            ("before tes", "t other"),
            ("other tes", "t after"),
            ("before tes", "ttext after"),
        ] {
            assert!(!Snapshot::new(left.into(), right).confirms_restored(&word, "test"));
        }
        Ok(())
    }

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

    #[test]
    fn utf16_editor_samples_preserve_both_sides_without_splitting_a_scalar()
    -> Result<(), &'static str> {
        let units: Vec<_> = "💡 pot end".encode_utf16().collect();
        for position in 3..=6 {
            let s = Snapshot::from_utf16(&units, position).ok_or("sample")?;
            let word = s.word(3).ok_or("word")?;
            assert_eq!((word.text, word.trailing), ("pot", 6 - position));
            assert!(s.word(2).is_none());
        }
        assert!(Snapshot::from_utf16(&units, 1).is_none());
        assert!(Snapshot::from_utf16(&units, units.len() + 1).is_none());
        assert_eq!(
            Snapshot::new("port ".into(), "")
                .word(4)
                .ok_or("empty")?
                .text,
            ""
        );
        assert_eq!(
            Snapshot::new(String::new(), "word ").whole_trailing("word "),
            Some(5)
        );
        Ok(())
    }
}

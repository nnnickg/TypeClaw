//! A final symbol can be a letter on the other keyboard or literal punctuation.
//! Keep the physical candidates intact: the next key may make it an interior letter.
use crate::{Engine, Layout, LayoutScore, ScoreAnalysis, has_dictionary_evidence, sources::Pair};
use std::ops::Range;
use unicode_general_category::{GeneralCategory, get_general_category};
use unicode_segmentation::UnicodeSegmentation;

#[derive(Clone, Copy, Debug, Default)]
pub(crate) enum Ending {
    #[default]
    Mapped,
    Literal {
        source: usize,
        target: usize,
    },
    Ambiguous,
}

impl Ending {
    pub fn render(self, source_word: &str, mapped: &str) -> String {
        match self {
            Self::Literal { source, target } => {
                let mut result = mapped[..target].to_owned();
                result.push_str(&source_word[source..]);
                result
            }
            _ => mapped.to_owned(),
        }
    }
}

impl Engine {
    /// Compare the entire mapping with each possible word ending in a
    /// trailing run of symbols. Only a complete word can displace another
    /// plausible reading. A dictionary prefix alone can still grow.
    pub(crate) fn classify_ending(&self, source: &str, mapped: &str, full: LayoutScore) -> Ending {
        let stem = source.trim_end_matches(is_symbol);
        if stem.is_empty() || stem.len() == source.len() {
            return Ending::Mapped;
        }
        let stem_len = stem.chars().count();
        let mut letters = mapped.char_indices().enumerate().skip(stem_len);
        let minimum = self.config().min_token_len;
        let mut eligible = full.exact_count > 0 && source.chars().count() >= minimum;
        // Compare completed readings using exact frequency and n-grams.
        // Descendants of a dictionary entry are not evidence for a final word.
        let baseline = (
            Ending::Mapped,
            full.total - full.dict_prefix_bonus,
            f32::NEG_INFINITY,
        );
        let (mut winner, mut best, mut runner_up) = baseline;
        for (offset, _) in source[stem.len()..].char_indices() {
            let Some((length, (target, _))) = letters.next() else {
                return Ending::Ambiguous;
            };
            if eligible && length < minimum {
                continue;
            }
            let score = self.score_text(Layout::Secondary, &mapped[..target]);
            if !has_dictionary_evidence(score) {
                break;
            }
            if score.exact_count == 0 {
                continue;
            }
            // Short readings are a fallback only. Discard them once a
            // complete word meets the minimum, even with more symbols ahead.
            if !eligible && length >= minimum {
                (winner, best, runner_up) = baseline;
                eligible = true;
            }
            let finished = score.total - score.dict_prefix_bonus;
            if finished > best {
                runner_up = best;
                best = finished;
                winner = Ending::Literal {
                    source: stem.len() + offset,
                    target,
                };
            } else {
                runner_up = runner_up.max(finished);
            }
        }
        if best - runner_up <= self.config().confidence_margin {
            Ending::Ambiguous
        } else {
            winner
        }
    }

    pub(crate) fn ending_score(&self, ending: Ending, score: ScoreAnalysis) -> ScoreAnalysis {
        let Ending::Literal { source, target } = ending else {
            return score;
        };
        let words = self.token_candidates();
        ScoreAnalysis {
            english: self.score_text(Layout::English, &words.english[..source]),
            secondary: self.score_text(Layout::Secondary, &words.secondary[..target]),
        }
    }
}

pub(crate) fn is_symbol(ch: char) -> bool {
    ch.is_ascii_punctuation() || (!ch.is_ascii() && prose(ch))
}

fn delimiter(ch: char) -> bool {
    use GeneralCategory::{
        ClosePunctuation, FinalPunctuation, InitialPunctuation, OpenPunctuation,
    };
    matches!(
        get_general_category(ch),
        OpenPunctuation | ClosePunctuation | InitialPunctuation | FinalPunctuation
    )
}

// A trailing closing mark behind the caret must travel with the edit.
// Otherwise the caret can stay inside the word and the mark stays untouched.
fn enclosed(text: &str, caret: usize, separates: impl Fn(char) -> bool) -> Range<usize> {
    let (left, right) = text.split_at(caret);
    let head = left.trim_end_matches(prose);
    let start = head
        .rsplit_once(&separates)
        .map_or(0, |(_, tail)| head.len() - tail.len());
    let end = caret + right.find(separates).unwrap_or(right.len());
    start..end
}

// Keep address, path and operator characters out of prose even though
// Unicode groups some of them with sentence punctuation.
fn prose(ch: char) -> bool {
    use GeneralCategory::{ClosePunctuation, FinalPunctuation, OtherPunctuation};
    !matches!(ch, '@' | '#' | '%' | '&' | '*' | '/' | '\\')
        && ch.len_utf16() == 1
        && matches!(
            get_general_category(ch),
            OtherPunctuation | ClosePunctuation | FinalPunctuation
        )
}

// After the first literal, another punctuation key cannot restart the word.
// The native path knows the stroke, a snapshot has to consider every stroke.
pub(crate) fn literal_ending(
    ch: char,
    started: bool,
    maps_to_letter: impl FnOnce() -> bool,
) -> bool {
    prose(ch) && (started || !maps_to_letter())
}

pub(crate) fn literal_suffix(original: &str, converted: &str) -> bool {
    original.chars().all(prose) && converted.ends_with(original)
}

// A title has one initial capital. Mixed case provides no Caps Lock evidence.
pub(crate) fn word_caps(text: &str) -> Option<bool> {
    let mut letters = text
        .chars()
        .filter(|c| c.is_lowercase() || c.is_uppercase());
    let first = letters.next()?;
    let mut upper = first.is_uppercase();
    let mut lower = true;
    for ch in letters {
        upper &= ch.is_uppercase();
        lower &= ch.is_lowercase();
    }
    if upper {
        Some(true)
    } else if lower {
        Some(false)
    } else {
        None
    }
}

impl Engine {
    // The editor may return to the new map before the end of the word.
    // Accept one contiguous run from the old map and one exact reading.
    pub(crate) fn repair_split_word(&self, pair: &Pair, text: &str) -> Option<(Layout, String)> {
        let reverse = pair.reversed();
        let (first, other) = if pair.exclusive_letter(text.chars().next()?) {
            (pair, &reverse)
        } else {
            (&reverse, pair)
        };
        let split = text.find(|ch| !first.exclusive_letter(ch))?;
        let (prefix, suffix) = text.split_at(split);
        let end = suffix
            .find(|ch| !other.exclusive_letter(ch))
            .unwrap_or(suffix.len());
        let (foreign, tail) = suffix.split_at(end);
        if prefix.chars().count() < self.config().min_token_len
            || foreign.is_empty()
            || !tail.chars().all(|ch| first.exclusive_letter(ch))
        {
            return None;
        }
        let map = |pair: &Pair, part: &str| {
            part.chars()
                .map(|ch| pair.convert_edited_char(ch).filter(|c| c.is_alphabetic()))
                .collect::<Option<String>>()
        };
        let repaired = prefix.to_owned() + &map(other, foreign)? + tail;
        let alternative = map(first, prefix)? + foreign + &map(first, tail)?;
        let layout = first.active.layout;
        (self.score_text(layout, &repaired).exact_count > 0
            && self
                .score_text(other.active.layout, &alternative)
                .exact_count
                == 0)
            .then_some((layout, repaired))
    }

    pub(crate) fn edited_word(&self, pair: &Pair, text: &str) -> Option<String> {
        let caps = word_caps(text);
        if caps.is_none() && text.contains(is_symbol) {
            // A snapshot has no Caps Lock history. Only the final spelling
            // must agree: a literal comma has no case on either reading.
            let plain = self.map_word(pair, text, Some(false))?;
            let locked = self.map_word(pair, text, Some(true))?;
            return (plain == locked).then_some(plain);
        }
        self.map_word(pair, text, caps)
    }

    fn map_word(&self, pair: &Pair, text: &str, caps: Option<bool>) -> Option<String> {
        let mut mapped = String::with_capacity(text.len());
        let mut end = text.len();
        for (offset, ch) in text.char_indices() {
            if let Some(stroke) = pair.stroke_in_word(ch, caps) {
                mapped.push(pair.target.output(stroke)?);
            } else if offset > 0
                && text[offset..]
                    .chars()
                    .enumerate()
                    .all(|(i, c)| literal_ending(c, i > 0, || pair.maps_to_letter(c)))
            {
                // Literal trailing punctuation may be outside the letter map.
                end = offset;
                break;
            } else {
                return None;
            }
        }
        let word = &text[..end];
        if pair.active.layout == Layout::English && word.ends_with(is_symbol) {
            let full = self.score_text(Layout::Secondary, &mapped);
            let ending = self.classify_ending(word, &mapped, full);
            if matches!(ending, Ending::Mapped) && !has_dictionary_evidence(full) {
                let stem = word.trim_end_matches(is_symbol);
                if stem.is_empty() {
                    return None;
                }
                mapped.truncate(mapped.char_indices().nth(stem.chars().count())?.0);
                mapped.push_str(&word[stem.len()..]);
            } else {
                mapped = ending.render(word, &mapped);
            }
        }
        mapped.push_str(&text[end..]);
        Some(mapped)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Evidence {
    Missing,
    Plausible,
    Complete,
}

impl Engine {
    // A mapped symbol can complete a known stem even when the longer
    // spelling is absent. Score the letters on each side independently:
    // the English punctuation penalty must not decide either comparison.
    pub(crate) fn mapped_extension(&self, source: &str, mapped: &str) -> bool {
        let Some((head, tail)) = source.split_once(prose) else {
            return false;
        };
        let len = head.chars().count();
        if len < self.config().min_token_len.max(2)
            || tail.chars().nth(1).is_none()
            || !head.chars().chain(tail.chars()).all(char::is_alphabetic)
            || !mapped.chars().all(char::is_alphabetic)
        {
            return false;
        }
        let Some((offset, letter)) = mapped.char_indices().nth(len) else {
            return false;
        };
        let end = offset + letter.len_utf8();
        let favors_mapping = |plain: &str, converted: &str| {
            let score = self.score_text(Layout::Secondary, converted);
            has_dictionary_evidence(score)
                && score.total - self.score_text(Layout::English, plain).total
                    >= self.config().confidence_margin
        };
        self.score_text(Layout::Secondary, &mapped[..end])
            .exact_count
            > 0
            && favors_mapping(head, &mapped[..offset])
            && favors_mapping(tail, &mapped[end..])
            && self.supports_continuation(mapped, end)
    }

    // Two plausible fragments need not form one word. Require every new
    // trigram, including those across the join, to be at least as common
    // as the weakest trigram in the known stem.
    fn supports_continuation(&self, mapped: &str, end: usize) -> bool {
        let model = &self.bundle().pack(Layout::Secondary).model;
        let lower = mapped.chars().flat_map(char::to_lowercase);
        let mut trigrams = lower
            .clone()
            .zip(lower.clone().skip(1))
            .zip(lower.skip(2))
            .map(|((a, b), c)| model.trigram_log_prob_for_chars(a, b, c));
        let count = mapped[..end].chars().flat_map(char::to_lowercase).count();
        let weakest = trigrams
            .by_ref()
            .take(count - 2)
            .fold(f32::INFINITY, f32::min);
        weakest > model.trigram_floor && trigrams.all(|p| p >= weakest)
    }

    // Retain a possible whole word even when the dictionary only knows a
    // longer form. Splitting requires complete words on both sides.
    fn evidence(&self, pair: &Pair, text: &str) -> Evidence {
        let reversed = pair.reversed_for_word(text, true);
        let pair = reversed.as_ref().unwrap_or(pair);
        let classify = |layout, word: &str| {
            let stem = word.trim_end_matches(prose);
            let score = self.score_text(layout, stem);
            if score.exact_count > 0 && stem.chars().count() >= self.config().min_token_len {
                Evidence::Complete
            } else if has_dictionary_evidence(score) {
                Evidence::Plausible
            } else {
                Evidence::Missing
            }
        };
        let source = classify(pair.active.layout, text);
        if source == Evidence::Complete {
            return source;
        }
        self.edited_word(pair, text).map_or(source, |mapped| {
            let evidence = source.max(classify(pair.target.layout, &mapped));
            if evidence == Evidence::Missing
                && pair.active.layout == Layout::English
                && self.mapped_extension(text, &mapped)
            {
                Evidence::Plausible
            } else {
                evidence
            }
        })
    }

    pub(crate) fn word_range(&self, pair: &Pair, text: &str, caret: usize) -> Option<Range<usize>> {
        // Only mixed runs need splitting. A symbol alone requires the
        // original physical stroke, which the caller verifies separately.
        if text.chars().all(char::is_alphabetic) || !text.contains(char::is_alphabetic) {
            return Some(0..text.len());
        }
        // Remove structural boundaries first. Only punctuation that can
        // represent a letter needs dictionary evidence to stay in the word.
        let mut scope = enclosed(text, caret, |ch| delimiter(ch) && !pair.letter_key(ch));
        let inner = &text[scope.clone()];
        if inner.contains(delimiter) && self.evidence(pair, inner) == Evidence::Missing {
            let range = enclosed(inner, caret - scope.start, delimiter);
            scope = scope.start + range.start..scope.start + range.end;
        }
        if scope.is_empty() || (scope.start == caret && caret != 0) {
            return None;
        }
        let range = self.prose_range(pair, &text[scope.clone()], caret - scope.start)?;
        let start = scope.start + range.start;
        let mut end = scope.start + range.end;

        // Keep unchanged punctuation outside the edit whenever the caret
        // permits it. It remains part of the surrounding-text verification.
        let word = &text[start..end];
        if caret < end && word.ends_with(prose) {
            let reversed = pair.reversed_for_word(word, true);
            let mapped = self.edited_word(reversed.as_ref().unwrap_or(pair), word)?;
            for (ch, other) in word.chars().rev().zip(mapped.chars().rev()) {
                if end <= caret || !prose(ch) || ch != other {
                    break;
                }
                end -= ch.len_utf8();
            }
        }
        Some(start..end)
    }

    fn prose_range(&self, pair: &Pair, text: &str, caret: usize) -> Option<Range<usize>> {
        let stem = text.trim_end_matches(is_symbol);
        if !stem.trim_start_matches(is_symbol).contains(prose)
            || self.evidence(pair, text) != Evidence::Missing
        {
            return Some(0..text.len());
        }
        // Unicode word boundaries keep embedded punctuation in addresses
        // and contractions. A separator inside a mapped word may itself be
        // a letter, so wait for a complete reading before cutting there.
        let mut start = 0;
        let mut selected = None;
        for (end, separator) in stem
            .split_word_bound_indices()
            .filter(|(_, part)| part.chars().all(prose))
        {
            if start >= end {
                continue;
            }
            match self.evidence(pair, &text[start..end]) {
                Evidence::Missing => return None,
                Evidence::Plausible => continue,
                Evidence::Complete => {}
            }
            if start < caret && caret <= end {
                selected = Some(start..end);
            }
            start = end + separator.len();
            start += text[start..].len() - text[start..].trim_start_matches(prose).len();
        }
        if start == 0 || self.evidence(pair, &text[start..]) != Evidence::Complete {
            return None;
        }
        if start < caret {
            Some(start..text.len())
        } else {
            selected
        }
    }
}

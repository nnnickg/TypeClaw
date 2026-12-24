//! A final symbol can be a letter on the other keyboard or literal punctuation.
//! Keep the physical candidates intact: the next key may make it an interior letter.
use crate::{Engine, Layout, LayoutScore, ScoreAnalysis, has_dictionary_evidence, sources::Pair};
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
    pub(crate) fn edited_word(&self, pair: &Pair, text: &str) -> Option<String> {
        let caps = word_caps(text);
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
            source.max(classify(pair.target.layout, &mapped))
        })
    }

    pub(crate) fn word_range(
        &self,
        pair: &Pair,
        text: &str,
        caret: usize,
    ) -> Option<std::ops::Range<usize>> {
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

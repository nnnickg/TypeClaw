use std::sync::Arc;

use crate::data::{LanguageBundle, LanguageModel};
use crate::ending::Ending;
use crate::score::{NgramTotals, has_dictionary_evidence, score_layout, score_layout_with_ngrams};
use crate::sources::{Pair, Stroke};
use crate::{
    Decision, EngineConfig, EngineConfigError, HostContext, InputEvent, Layout, LayoutCandidates,
    LetterEvent, MAX_CONFIG_TOKEN_LEN, ObservationAction, ObservationOutput, ScoreAnalysis,
};

pub struct Engine {
    config: EngineConfig,
    bundle: Arc<LanguageBundle>,
    token: Vec<LetterEvent>,
    candidates: LayoutCandidates,
    ngrams: LayoutNgrams,
    english_punctuation_letter_key_count: usize,
    score_cache: Option<ScoreAnalysis>,
    ending: Ending,
    layout: Layout,
    token_start_layout: Layout,
    bypass_until_boundary: bool,
    host_context: HostContext,
}

#[derive(Clone, Debug, Default)]
struct LayoutNgrams {
    english: RollingNgrams,
    secondary: RollingNgrams,
}

impl LayoutNgrams {
    fn clear(&mut self) {
        self.english.clear();
        self.secondary.clear();
    }

    fn pop(&mut self) {
        self.english.pop();
        self.secondary.pop();
    }
}

#[derive(Clone, Debug, Default)]
struct RollingNgrams {
    raw_bigram: f32,
    raw_trigram: f32,
    normalized: Vec<char>,
    chunk_lens: Vec<usize>,
    bigram_contribs: Vec<f32>,
    trigram_contribs: Vec<f32>,
}

impl RollingNgrams {
    fn clear(&mut self) {
        *self = Self::default();
    }

    fn push(&mut self, model: &LanguageModel, character: char) {
        let start_len = self.normalized.len();
        for normalized in character.to_lowercase() {
            self.push_normalized(model, normalized);
        }
        self.chunk_lens.push(self.normalized.len() - start_len);
    }

    fn push_normalized(&mut self, model: &LanguageModel, current: char) {
        let len = self.normalized.len();
        let bigram = if len >= 1 {
            model.bigram_log_prob_for_chars(self.normalized[len - 1], current)
        } else {
            0.0
        };
        let trigram = if len >= 2 {
            model.trigram_log_prob_for_chars(
                self.normalized[len - 2],
                self.normalized[len - 1],
                current,
            )
        } else {
            0.0
        };

        self.raw_bigram += bigram;
        self.raw_trigram += trigram;
        self.normalized.push(current);
        self.bigram_contribs.push(bigram);
        self.trigram_contribs.push(trigram);
    }

    fn pop(&mut self) {
        let Some(count) = self.chunk_lens.pop() else {
            return;
        };
        for _ in 0..count {
            self.normalized.pop();
            if let Some(score) = self.bigram_contribs.pop() {
                self.raw_bigram -= score;
            }
            if let Some(score) = self.trigram_contribs.pop() {
                self.raw_trigram -= score;
            }
        }
    }

    fn totals(&self) -> NgramTotals {
        NgramTotals {
            raw_bigram: self.raw_bigram,
            raw_trigram: self.raw_trigram,
            char_count: self.normalized.len(),
        }
    }
}

impl Engine {
    pub fn new(config: EngineConfig, bundle: LanguageBundle) -> Result<Self, EngineConfigError> {
        Self::with_shared_bundle(config, Arc::new(bundle))
    }

    pub fn with_shared_bundle(
        config: EngineConfig,
        bundle: Arc<LanguageBundle>,
    ) -> Result<Self, EngineConfigError> {
        config.validate()?;
        let token_capacity = config.max_token_len.min(MAX_CONFIG_TOKEN_LEN);
        Ok(Self {
            config,
            bundle,
            token: Vec::with_capacity(token_capacity),
            candidates: LayoutCandidates {
                english: String::with_capacity(token_capacity),
                secondary: String::with_capacity(token_capacity * 4),
            },
            ngrams: LayoutNgrams::default(),
            english_punctuation_letter_key_count: 0,
            score_cache: None,
            ending: Ending::Mapped,
            layout: Layout::English,
            token_start_layout: Layout::English,
            bypass_until_boundary: false,
            host_context: HostContext::default(),
        })
    }

    pub fn current_layout(&self) -> Layout {
        self.layout
    }

    pub fn config(&self) -> &EngineConfig {
        &self.config
    }

    pub fn bundle(&self) -> &LanguageBundle {
        self.bundle.as_ref()
    }

    pub fn token_len(&self) -> usize {
        self.token.len()
    }

    pub fn token_candidates(&self) -> &LayoutCandidates {
        &self.candidates
    }

    /// Render for delivery without changing the rolling candidates.
    pub fn rendered(&self, layout: Layout) -> String {
        match layout {
            Layout::Secondary => self
                .ending
                .render(&self.candidates.english, &self.candidates.secondary),
            Layout::English => self.candidates.english.clone(),
        }
    }

    pub fn token_score(&mut self) -> ScoreAnalysis {
        self.score_current()
    }

    pub fn token_decision(&mut self) -> Decision {
        let score = self.score_current();
        self.decide(&score)
    }

    pub fn reset_token(&mut self) {
        self.token.clear();
        self.candidates.english.clear();
        self.candidates.secondary.clear();
        self.ngrams.clear();
        self.english_punctuation_letter_key_count = 0;
        self.ending = Ending::Mapped;
        self.score_cache = None;
        self.bypass_until_boundary = false;
        self.token_start_layout = self.layout;
    }

    /// More input arrived before the host started the edit. Keep scoring the
    /// same token on its original map until the editor actually changes.
    pub fn resume_uncommitted_token(&mut self, active: Layout) -> bool {
        if self.token.is_empty() || self.token_start_layout != active || self.layout == active {
            return false;
        }
        self.layout = active;
        true
    }

    pub fn reset_layout(&mut self, layout: Layout) {
        self.layout = layout;
        self.reset_token();
    }

    pub fn letter_event_from_char(&self, value: char) -> Option<LetterEvent> {
        self.bundle.letter_event_from_char(value)
    }

    /// Converts a character into the appropriate `InputEvent` for this engine's
    /// loaded language bundle. Characters that don't map to any physical key
    /// position (digits, most ASCII symbols) become `InputEvent::Literal`.
    ///
    /// This is the correct entry point when driving the engine from text input
    /// (CLI, tests, pipes) rather than from physical keycodes (macOS/FFI).
    pub fn input_event_from_char(&self, character: char) -> InputEvent {
        if is_literal_bypass_char(character) {
            return InputEvent::Literal(character);
        }
        self.letter_event_from_char(character)
            .map(InputEvent::Letter)
            .unwrap_or(InputEvent::Literal(character))
    }

    pub fn host_context(&self) -> HostContext {
        self.host_context
    }

    pub fn set_host_context(&mut self, context: HostContext) {
        if self.host_context == context {
            if context.bypasses_engine() {
                self.reset_token();
            }
            return;
        }

        self.host_context = context;
        self.reset_token();
    }

    pub fn observe(&mut self, event: InputEvent) -> ObservationOutput<'_> {
        let (action, decision) = self.step(event);
        self.snapshot(action, decision)
    }

    /// Use native output on both sides of the same physical stroke. An unsafe
    /// slot breaks the token instead of looking up a default US character.
    pub fn observe_stroke(&mut self, pair: &Pair, stroke: Stroke) -> ObservationOutput<'_> {
        let Some((english, secondary)) = pair.render(stroke) else {
            return self.observe(InputEvent::HostBypass);
        };
        if self.host_context.bypasses_engine() || self.layout != pair.active.layout {
            return self.observe(InputEvent::HostBypass);
        }
        let event = LetterEvent {
            physical_key: stroke.key,
            shift: secondary.is_uppercase(),
        };
        let (action, decision) = self.step_letter(event, english, secondary);
        self.snapshot(action, decision)
    }

    pub fn force_switch_layout(&mut self) -> ObservationOutput<'_> {
        if self.host_context.bypasses_engine() {
            let action = self.reset_action();
            self.reset_token();
            return self.snapshot(action, Decision::Bypass);
        }

        let target = match self.layout {
            Layout::English => Layout::Secondary,
            Layout::Secondary => Layout::English,
        };
        self.layout = target;
        self.reset_token();
        self.snapshot(
            ObservationAction::SwitchFutureLayout(target),
            Decision::Use(target),
        )
    }

    fn step(&mut self, event: InputEvent) -> (ObservationAction, Decision) {
        if self.host_context.bypasses_engine() {
            let action = self.reset_action();
            self.reset_token();
            return (action, Decision::Bypass);
        }

        match event {
            InputEvent::Letter(letter) => self.step_letter(
                letter,
                self.bundle.render(letter, Layout::English),
                self.bundle.render(letter, Layout::Secondary),
            ),
            InputEvent::Literal(character) => self.step_literal(character),
            InputEvent::Backspace => self.step_backspace(),
            InputEvent::EndToken => self.step_end_token(),
            InputEvent::HostBypass => {
                let action = self.reset_action();
                self.reset_token();
                (action, Decision::Bypass)
            }
        }
    }

    fn step_letter(
        &mut self,
        event: LetterEvent,
        english: char,
        secondary: char,
    ) -> (ObservationAction, Decision) {
        let punctuation = !english.is_ascii_alphabetic() && secondary.is_alphabetic();
        if self.bypass_until_boundary {
            if punctuation {
                let action = self.reset_action();
                self.reset_token();
                return (action, Decision::Bypass);
            }
            return (ObservationAction::None, Decision::Bypass);
        }

        if self.token.is_empty() {
            self.token_start_layout = self.layout;
        }

        if self.token.len() >= self.config.max_token_len {
            let action = self.reset_action();
            self.reset_token();
            self.bypass_until_boundary = true;
            return (action, Decision::Bypass);
        }

        let had_token_before_event = !self.token.is_empty();
        self.token.push(event);
        self.push_candidate_chars(english, secondary, punctuation);

        self.resolve_ending(punctuation);
        if self.should_reset_on_separator(punctuation) {
            self.reset_token();
            let action = if had_token_before_event {
                ObservationAction::ResetToken
            } else {
                ObservationAction::None
            };
            return (action, Decision::Keep);
        }

        if self.host_context.automatic_switching_disabled {
            return (ObservationAction::None, Decision::Bypass);
        }

        if self.token.len() < self.config.min_token_len {
            return (ObservationAction::None, Decision::Keep);
        }
        if self.should_bypass_token() {
            return (ObservationAction::None, Decision::Bypass);
        }

        let score = self.score_current();
        let decision = self.decide(&score);
        let previous_layout = self.layout;
        match decision {
            Decision::Keep | Decision::Bypass => {}
            Decision::Use(layout) if layout == self.layout => {}
            Decision::Use(layout) => {
                self.layout = layout;
            }
        }
        (self.switch_action(previous_layout), decision)
    }

    fn step_literal(&mut self, _character: char) -> (ObservationAction, Decision) {
        let action = self.reset_action();
        self.reset_token();
        (action, Decision::Keep)
    }

    fn step_backspace(&mut self) -> (ObservationAction, Decision) {
        if self.bypass_until_boundary || self.token.is_empty() {
            return (ObservationAction::None, Decision::Bypass);
        }

        let Some(_) = self.token.pop() else {
            return (ObservationAction::None, Decision::Bypass);
        };
        if self
            .candidates
            .english
            .ends_with(|c: char| !c.is_ascii_alphabetic())
            && self.candidates.secondary.ends_with(char::is_alphabetic)
        {
            self.english_punctuation_letter_key_count =
                self.english_punctuation_letter_key_count.saturating_sub(1);
        }
        self.candidates.english.pop();
        self.candidates.secondary.pop();
        self.ngrams.pop();
        self.score_cache = None;
        self.resolve_ending(self.candidates.english.ends_with(crate::ending::is_symbol));
        if self.token.is_empty() {
            let previous_layout = self.layout;
            self.layout = self.token_start_layout;
            self.reset_token();
            if self.layout != previous_layout {
                return (
                    ObservationAction::SwitchFutureLayout(self.layout),
                    Decision::Keep,
                );
            }
            return (ObservationAction::ResetToken, Decision::Keep);
        }
        if self.host_context.automatic_switching_disabled {
            return (ObservationAction::None, Decision::Bypass);
        }
        let previous_layout = self.layout;
        let decision = self.reconcile_layout_after_token_change();
        (self.switch_action(previous_layout), decision)
    }

    fn step_end_token(&mut self) -> (ObservationAction, Decision) {
        let action = self.reset_action();
        self.reset_token();
        (action, Decision::Keep)
    }

    /// Scores arbitrary candidates against this engine's language bundle and config.
    ///
    /// This does **not** use or populate the internal score cache — the cache
    /// only applies to `self.candidates` via `score_current()`. Use this method
    /// for one-off comparisons; use `token_score()` for the cached hot path.
    pub fn score(&self, candidates: &LayoutCandidates) -> ScoreAnalysis {
        ScoreAnalysis {
            english: self.score_text(Layout::English, &candidates.english),
            secondary: self.score_text(Layout::Secondary, &candidates.secondary),
        }
    }

    pub(crate) fn score_text(&self, layout: Layout, text: &str) -> crate::LayoutScore {
        let pack = self.bundle.pack(layout);
        score_layout(
            layout,
            text,
            &pack.model,
            &pack.dict,
            &pack.dict_index,
            &self.config,
        )
    }

    fn resolve_ending(&mut self, punctuation: bool) {
        self.ending = Ending::Mapped;
        if punctuation && self.token_start_layout == Layout::English {
            let score = self.score_current();
            self.ending = self.classify_ending(
                &self.candidates.english,
                &self.candidates.secondary,
                score.secondary,
            );
            self.score_cache = Some(self.ending_score(self.ending, score));
        }
    }

    fn decide(&self, score: &ScoreAnalysis) -> Decision {
        let word_len = match self.ending {
            Ending::Ambiguous => return Decision::Keep,
            Ending::Literal { source, .. } => self.candidates.english[..source].chars().count(),
            Ending::Mapped => self.token.len(),
        };
        if word_len < self.config.min_token_len {
            return Decision::Keep;
        }

        if self.should_bypass_token() {
            return Decision::Bypass;
        }

        if self.can_switch_to(Layout::English, score) {
            Decision::Use(Layout::English)
        } else if self.can_switch_to(Layout::Secondary, score) {
            Decision::Use(Layout::Secondary)
        } else {
            Decision::Keep
        }
    }

    fn can_switch_to(&self, layout: Layout, score: &ScoreAnalysis) -> bool {
        let layout_score = match layout {
            Layout::English => score.english,
            Layout::Secondary => score.secondary,
        };
        let margin = score.margin_for(layout);
        let dictionary_evidence = has_dictionary_evidence(layout_score);
        // Primary-side punctuation-position keys make n-gram-only comparison
        // asymmetric: English scores punctuation while the secondary side scores
        // a letter on the same physical key. Require current-token dictionary
        // evidence before crossing into secondary from that ambiguous state.
        if layout == Layout::Secondary
            && self.english_punctuation_letter_key_count > 0
            && !dictionary_evidence
        {
            return false;
        }

        let threshold = if dictionary_evidence {
            self.config.confidence_margin
        } else {
            self.config.ngram_only_confidence_margin
        };

        margin >= threshold
    }

    fn reconcile_layout_after_token_change(&mut self) -> Decision {
        if self.token.is_empty() {
            self.layout = self.token_start_layout;
            return Decision::Keep;
        }

        let score = self.score_current();
        let decision = self.decide(&score);

        match decision {
            Decision::Use(layout) => self.layout = layout,
            Decision::Keep | Decision::Bypass => self.layout = self.token_start_layout,
        }

        decision
    }

    fn should_bypass_token(&self) -> bool {
        (self.config.disable_on_internal_caps && has_internal_caps(&self.token))
            || is_acronym_like(&self.token)
    }

    fn should_reset_on_separator(&mut self, punctuation: bool) -> bool {
        if self.layout != Layout::English || !punctuation || !matches!(self.ending, Ending::Mapped)
        {
            return false;
        }

        !has_dictionary_evidence(self.score_current().secondary)
    }

    fn reset_action(&self) -> ObservationAction {
        if self.token.is_empty() {
            ObservationAction::None
        } else {
            ObservationAction::ResetToken
        }
    }

    fn switch_action(&self, previous_layout: Layout) -> ObservationAction {
        if self.layout == previous_layout {
            ObservationAction::None
        } else {
            ObservationAction::SwitchFutureLayout(self.layout)
        }
    }

    fn snapshot(&mut self, action: ObservationAction, decision: Decision) -> ObservationOutput<'_> {
        let score = self.score_current();

        ObservationOutput {
            candidates: &self.candidates,
            score,
            decision,
            action,
        }
    }

    fn push_candidate_chars(&mut self, english: char, secondary: char, punctuation: bool) {
        if punctuation {
            self.english_punctuation_letter_key_count += 1;
        }
        self.ngrams
            .english
            .push(&self.bundle.pack(Layout::English).model, english);
        self.ngrams
            .secondary
            .push(&self.bundle.pack(Layout::Secondary).model, secondary);
        self.candidates.english.push(english);
        self.candidates.secondary.push(secondary);
        self.score_cache = None;
    }

    fn score_current(&mut self) -> ScoreAnalysis {
        if let Some(score) = self.score_cache {
            return score;
        }

        let english = self.bundle.pack(Layout::English);
        let secondary = self.bundle.pack(Layout::Secondary);
        let score = ScoreAnalysis {
            english: score_layout_with_ngrams(
                Layout::English,
                &self.candidates.english,
                self.ngrams.english.totals(),
                &english.dict,
                &english.dict_index,
                &self.config,
            ),
            secondary: score_layout_with_ngrams(
                Layout::Secondary,
                &self.candidates.secondary,
                self.ngrams.secondary.totals(),
                &secondary.dict,
                &secondary.dict_index,
                &self.config,
            ),
        };
        self.score_cache = Some(score);
        score
    }
}

/// Returns true when the token contains a Shift-modified letter at any position
/// other than the first — i.e., camelCase / PascalCase / acronym-style writing.
/// Capitalized first-letter words like "Hello" return false.
fn has_internal_caps(token: &[LetterEvent]) -> bool {
    token.iter().skip(1).any(|event| event.shift)
}

fn is_acronym_like(token: &[LetterEvent]) -> bool {
    token.len() >= 2 && token.iter().all(|event| event.shift)
}

/// True for characters that are NOT mapped to any physical key position in
/// either keyboard layout — digits and ASCII symbols that don't have a
/// Cyrillic letter on the same key.
///
/// Keyboard-position chars like `,` `.` `;` `'` `[` `]` `\` `` ` `` and their
/// shifted forms `<` `>` `:` `"` `{` `}` `|` `~` are intentionally NOT in this
/// list: in Cyrillic layouts the same physical keys can produce letters. The
/// engine must see them as Letter events so it can score words typed through
/// punctuation-position keys and pick the right side.
pub fn is_literal_bypass_char(character: char) -> bool {
    character.is_ascii_digit()
        || matches!(
            character,
            '!' | '@'
                | '#'
                | '$'
                | '%'
                | '^'
                | '&'
                | '*'
                | '('
                | ')'
                | '_'
                | '-'
                | '+'
                | '='
                | '/'
                | '?'
        )
}

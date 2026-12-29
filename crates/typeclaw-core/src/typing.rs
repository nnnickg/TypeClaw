//! Shared native typing state. Hosts own focus checks, editor I/O and OS switches.
use crate::{
    Engine, InputEvent, Layout, ObservationAction,
    edit::{Snapshot, Word, correction_delay_ms},
    sources::{Pair, Stroke},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Letter(Stroke),
    ExtraPosition(usize),
    Backspace,
    Delete,
    Left,
    Right,
    Arm,
    Manual,
    Space,
    Boundary,
    Bypass,
}

impl Action {
    /// Native maps include punctuation on positions outside the pack alphabet.
    pub fn from_position(position: u8, shift: bool, caps: bool) -> Self {
        use crate::sources::WIDTH;
        if let Some(key) = crate::PhysicalKey::from_index(position) {
            Self::Letter(Stroke { key, shift, caps })
        } else if (position as usize) < WIDTH {
            Self::ExtraPosition(position as usize + WIDTH * (shift as usize + 2 * caps as usize))
        } else {
            Self::Bypass
        }
    }

    fn literal(self, pair: &Pair, started: bool) -> Option<char> {
        let (ch, other) = match self {
            Self::ExtraPosition(i) => (pair.active.output_at(i)?, pair.target.output_at(i)?),
            Self::Letter(stroke) => (pair.active.output(stroke)?, pair.target.output(stroke)?),
            _ => return None,
        };
        crate::ending::literal_ending(ch, started, || other.is_alphabetic()).then_some(ch)
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct Replacement {
    pub target: Layout,
    pub delete: usize,
    pub text: String,
    pub inverse_text: String,
    pub trailing: usize,
}

impl Replacement {
    fn can_continue(&self) -> bool {
        self.trailing == 0
            && self.text != self.inverse_text
            && self.text.chars().all(char::is_alphabetic)
    }

    // Both candidates share the verified prefix. The editor may have
    // switched between strokes, but never back to the old map.
    fn matches_transition(text: &str, old: &str, new: &str) -> bool {
        let mut switched = false;
        text != new
            && text
                .chars()
                .zip(old.chars().zip(new.chars()))
                .all(|(actual, (old, new))| {
                    switched |= actual != old;
                    !switched || actual == new
                })
    }

    pub fn capture(engine: &Engine, target: Layout) -> Self {
        let source = match target {
            Layout::English => Layout::Secondary,
            Layout::Secondary => Layout::English,
        };
        let candidates = engine.token_candidates();
        Self {
            target,
            delete: engine.token_len(),
            text: engine.rendered(target),
            inverse_text: candidates.get(source).to_owned(),
            trailing: 0,
        }
    }
}

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum Trigger {
    #[default]
    Automatic,
    AfterSpace,
    Manual,
    Reverse,
    Repair,
}

impl Trigger {
    fn manual(self) -> bool {
        matches!(self, Self::Manual | Self::Reverse | Self::Repair)
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Check {
    /// A provider still shows the exact token before the last key.
    Wait(u32),
    Reject,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlanError {
    Wait(u32),
    NoToken,
    Snapshot,
    TokenMismatch,
    CaretMismatch,
    Ambiguous,
}

#[derive(Default)]
enum Plan {
    #[default]
    None,
    // A first key after a confirmed space is ordinary input until a
    // snapshot proves that the editor still used the old map.
    Probe(String),
    Pending(Replacement),
    Submitted(Replacement, Deferred),
    Confirmed(Replacement),
    // An automatic edit which cannot be reversed from cached text.
    Completed(Replacement),
}

// New input can overtake either the editor readback or the OS switch.
// Keep evidence for the next snapshot, never permission to repeat a write.
#[derive(Default)]
enum Continuation {
    #[default]
    None,
    BeforeSwitch(String),
    AfterSwitch {
        previous: String,
    },
}

// Deferred input belongs to exactly one submitted write.
#[derive(Default)]
struct Deferred {
    space: Option<usize>,
    letters: Vec<Stroke>,
}

impl Deferred {
    fn is_empty(&self) -> bool {
        self.space.is_none() && self.letters.is_empty()
    }
}

#[derive(Default)]
pub struct Typing {
    binding: Option<(u64, Pair)>,
    plan: Plan,
    trigger: Trigger,
    edited: bool,
    trailing: usize,
    disallow_empty: bool,
    continuation: Continuation,
    automatic_delay: Option<u32>,
}

fn follows_space(prefix: &str, previous: &str) -> bool {
    prefix
        .strip_suffix(previous)
        .is_some_and(|before| before.is_empty() || before.ends_with(char::is_whitespace))
}

impl Typing {
    pub fn pair(&self) -> Option<&Pair> {
        self.binding.as_ref().map(|(_, pair)| pair)
    }

    pub fn bind(&mut self, engine: &mut Engine, context: u64, pair: Option<Pair>) -> u64 {
        let binding = pair.map(|p| (context, p));
        if self.binding != binding || binding.is_none() {
            self.binding = binding;
            self.reset(engine);
        }
        self.pair().map_or(0, |p| p.target.id)
    }

    pub fn reset(&mut self, engine: &mut Engine) {
        if let Some(pair) = self.pair() {
            engine.reset_layout(pair.active.layout);
        } else {
            engine.reset_token();
        }
        self.continuation = Continuation::None;
        self.edited = false;
        self.disallow_empty = false;
        self.trailing = 0;
        self.plan = Plan::None;
    }

    pub fn forget_toggle(&mut self) {
        if matches!(
            self.plan,
            Plan::Confirmed(_) | Plan::Completed(_) | Plan::Probe(_)
        ) {
            self.plan = Plan::None;
            self.continuation = Continuation::None;
            self.trailing = 0;
        }
    }

    /// A focus notification cancels every plan. Only an ordinary, unedited
    /// prefix can be compared with a fresh sample of the same editor.
    pub fn active_prefix<'a>(&self, engine: &'a Engine) -> Option<&'a str> {
        let pair = self.pair()?;
        let policy = engine.host_context();
        if policy.bypasses_engine()
            || policy.automatic_switching_disabled
            || !matches!(self.plan, Plan::None)
            || !matches!(self.continuation, Continuation::None)
            || self.needs_word()
            || engine.token_len() == 0
            || engine.current_layout() != pair.active.layout
        {
            return None;
        }
        let text = engine.token_candidates().get(pair.active.layout);
        (text.encode_utf16().count() == engine.token_len()).then_some(text)
    }

    /// Seed only a complete, unambiguous prefix after the host verifies a
    /// newly focused field. Never emit an edit or change the active source.
    pub fn recover_prefix(
        &mut self,
        engine: &mut Engine,
        sample: &Snapshot,
        missed: usize,
    ) -> bool {
        let policy = engine.host_context();
        if policy.bypasses_engine()
            || policy.automatic_switching_disabled
            || missed == 0
            || missed > engine.config().max_token_len
            || engine.token_len() != 0
            || !matches!(self.plan, Plan::None)
            || self.edited
            || self.trailing != 0
        {
            return false;
        }
        let Some(pair) = self.pair() else {
            return false;
        };
        let Some(word) = sample.word(missed) else {
            return false;
        };
        if word.trailing != 0
            || word.text.encode_utf16().count() != missed
            || engine.current_layout() != pair.active.layout
        {
            return false;
        }
        let caps = crate::ending::word_caps(word.text);
        for (i, ch) in word.text.chars().enumerate() {
            let Some(stroke) = pair.stroke_in_word(ch, caps) else {
                engine.reset_layout(pair.active.layout);
                return false;
            };
            engine.observe_stroke(pair, stroke);
            if engine.token_len() != i + 1 {
                engine.reset_layout(pair.active.layout);
                return false;
            }
            // A prefix can already score highly. Wait for a verified new key.
            engine.resume_uncommitted_token(pair.active.layout);
        }
        true
    }

    // Include a boundary character beyond the longest token and any
    // already typed delimiter. Both editor reads use this same radius.
    pub fn sample_radius(&self, engine: &Engine) -> usize {
        let previous = match (&self.plan, &self.continuation) {
            (Plan::Probe(previous), _) | (_, Continuation::AfterSwitch { previous }) => {
                previous.encode_utf16().count()
            }
            _ => 0,
        };
        engine.config().max_token_len
            + previous
            + 1
            + usize::from(self.pending().is_some() && self.trigger == Trigger::AfterSpace)
    }

    pub fn delay_ms(&self, interval_us: u64) -> u32 {
        match self.trigger {
            Trigger::AfterSpace => 2,
            Trigger::Automatic if !matches!(self.continuation, Continuation::None) => {
                crate::edit::EDIT_DELAY_MS
            }
            Trigger::Manual | Trigger::Reverse | Trigger::Repair => {
                correction_delay_ms(true, interval_us)
            }
            Trigger::Automatic => self
                .automatic_delay
                .unwrap_or_else(|| correction_delay_ms(false, interval_us)),
        }
    }

    pub fn probing(&self) -> bool {
        matches!(self.plan, Plan::Probe(_))
    }

    pub fn queued_automatic(&self) -> bool {
        self.probing() || (self.trigger == Trigger::Automatic && self.pending().is_some())
    }

    pub fn resume(&mut self, engine: &mut Engine) -> bool {
        if !self.queued_automatic()
            || self
                .pending()
                .is_some_and(|p| p.delete != engine.token_len())
        {
            return false;
        }
        if let Some(pair) = self.pair()
            && engine.resume_uncommitted_token(pair.active.layout)
        {
            self.plan = Plan::None;
            return true;
        }
        false
    }

    /// Called when the host observed new input during an automatic edit.
    pub fn interrupt_automatic(&mut self, engine: &mut Engine) -> bool {
        if engine.host_context().automatic_switching_disabled
            || engine.host_context().bypasses_engine()
        {
            return false;
        }
        // Before dispatch the original token is still pending. The next
        // action can extend it, subject to fresh range verification.
        if self.queued_automatic() {
            return true;
        }
        match &mut self.plan {
            Plan::Submitted(plan, deferred)
                if deferred.is_empty()
                    && self.trigger == Trigger::Automatic
                    && plan.delete == engine.token_len()
                    && plan.can_continue() =>
            {
                let Some((_, pair)) = &self.binding else {
                    return false;
                };
                if !engine.resume_uncommitted_token(pair.active.layout) {
                    return false;
                }
                self.continuation = Continuation::BeforeSwitch(std::mem::take(&mut plan.text));
                self.plan = Plan::None;
            }
            Plan::Confirmed(plan) | Plan::Completed(plan)
                if self.trigger == Trigger::Automatic
                    && self.trailing == 0
                    && plan.can_continue() =>
            {
                plan.inverse_text.clone_from(&plan.text);
                self.continuation = Continuation::AfterSwitch {
                    previous: String::new(),
                };
            }
            Plan::Completed(plan) if self.trigger == Trigger::AfterSpace => {
                let previous = std::mem::take(&mut plan.text);
                plan.inverse_text.clear();
                plan.delete = 0;
                self.trigger = Trigger::Automatic;
                self.continuation = Continuation::AfterSwitch { previous };
            }
            _ => return false,
        }
        true
    }

    fn extend_switched(&mut self, stroke: Stroke, limit: usize) -> Option<Layout> {
        let (_, pair) = self.binding.as_ref()?;
        let (old, new) = pair.continuation(stroke, pair.active.layout)?;
        if self.trigger != Trigger::Automatic {
            return None;
        }
        let (Plan::Confirmed(mut plan) | Plan::Completed(mut plan) | Plan::Pending(mut plan)) =
            std::mem::take(&mut self.plan)
        else {
            return None;
        };
        if plan.delete >= limit {
            return None;
        }
        plan.inverse_text.push(old);
        plan.text.push(new);
        plan.delete += 1;
        self.plan = Plan::Pending(plan);
        Some(pair.active.layout)
    }

    pub fn observe(&mut self, engine: &mut Engine, action: Action) -> ObservationAction {
        use ObservationAction::{None, ResetToken, SwitchFutureLayout};
        if self.binding.is_none() || engine.host_context().bypasses_engine() {
            self.reset(engine);
            return ResetToken;
        }
        // A non-deferred action cancels a submission. Restore the observed
        // layout before processing it, even when the host omitted reset.
        if matches!(self.plan, Plan::Submitted(..)) {
            self.reset(engine);
        }
        if let Plan::Probe(previous) = &mut self.plan
            && !matches!(action, Action::Letter(_))
        {
            if action == Action::Space && !engine.host_context().automatic_switching_disabled {
                let target = engine.current_layout();
                self.continuation = Continuation::AfterSwitch {
                    previous: std::mem::take(previous),
                };
                self.plan = Plan::Pending(Replacement::capture(engine, target));
                self.trigger = Trigger::AfterSpace;
                engine.reset_token();
                return SwitchFutureLayout(target);
            }
            self.plan = Plan::None;
        }
        // Source confirmation can precede the editor using the new map.
        // Keep the reversible edit intact until another physical letter arrives.
        if matches!(action, Action::Letter(_))
            && self.trigger == Trigger::Automatic
            && matches!(self.plan, Plan::Confirmed(_) | Plan::Completed(_))
            && matches!(self.continuation, Continuation::None)
        {
            self.interrupt_automatic(engine);
        }
        if matches!(self.continuation, Continuation::AfterSwitch { .. })
            && let Action::Letter(stroke) = action
        {
            if !engine.host_context().automatic_switching_disabled
                && let Some(target) = self.extend_switched(stroke, engine.config().max_token_len)
            {
                return SwitchFutureLayout(target);
            }
            self.reset(engine);
            self.edited = true;
        }
        if !matches!(self.continuation, Continuation::None)
            && !matches!(action, Action::Letter(_))
            && !(action == Action::Space && self.queued_automatic())
        {
            self.reset(engine);
            self.edited = matches!(action, Action::Arm | Action::Manual);
        }
        // A literal can finish an existing proposal, never initiate one.
        // Include it in both sides so the snapshot must match it exactly.
        if self.trigger == Trigger::Automatic
            && let Plan::Pending(plan) = &mut self.plan
            && plan.delete < engine.config().max_token_len
            && let Some((_, pair)) = &self.binding
            && let Some(ch) = action.literal(pair, plan.delete > engine.token_len())
        {
            plan.inverse_text.push(ch);
            plan.text.push(ch);
            plan.delete += 1;
            return SwitchFutureLayout(plan.target);
        }
        if let Some(plan) = self.pending() {
            if action == Action::Space && self.trigger == Trigger::Automatic {
                let target = plan.target;
                self.trigger = Trigger::AfterSpace;
                return SwitchFutureLayout(target);
            }
            if !self.resume(engine) {
                self.reset(engine);
            }
        }
        if action == Action::Arm {
            self.trigger = Trigger::Manual;
            return None;
        }
        if action == Action::Manual {
            let Some((_, pair)) = &self.binding else {
                return None;
            };
            let target = pair.target.layout;
            self.trigger = Trigger::Manual;
            let mut plan = match std::mem::take(&mut self.plan) {
                Plan::Confirmed(mut last) => {
                    self.trigger = Trigger::Reverse;
                    std::mem::swap(&mut last.text, &mut last.inverse_text);
                    last.target = target;
                    last
                }
                _ => Replacement::capture(engine, target),
            };
            // A symbol has no visible case. Use the same native letter case
            // as a snapshot of the all-caps word, without changing its spelling.
            if self.trigger == Trigger::Manual
                && plan.inverse_text.contains(crate::ending::is_symbol)
                && crate::ending::word_caps(&plan.inverse_text) == Some(true)
                && let Some(mapped) = engine.edited_word(pair, &plan.inverse_text)
                && mapped.to_lowercase() == plan.text.to_lowercase()
            {
                plan.text = mapped;
            }
            plan.trailing = self.trailing;
            self.plan = Plan::Pending(plan);
            return engine.force_switch_layout().action.clone();
        }

        if matches!(action, Action::Left | Action::Right) {
            let len = match &self.plan {
                Plan::Confirmed(last) => last.delete,
                _ => engine.token_len(),
            };
            match action {
                Action::Left if self.trailing < len => self.trailing += 1,
                Action::Right if self.trailing != 0 => self.trailing -= 1,
                _ => self.reset(engine),
            }
            self.disallow_empty = true;
            return None;
        }

        if self.trailing != 0 || matches!(self.plan, Plan::Confirmed(_)) {
            // The new token only contains a suffix after an edit or a switch
            // inside a word. A manual toggle must verify the complete word.
            self.reset(engine);
            self.edited = matches!(action, Action::Letter(_));
        }
        if let Action::Letter(stroke) = action
            && !engine.host_context().automatic_switching_disabled
            && (self.probing()
                || self.trigger == Trigger::AfterSpace && matches!(self.plan, Plan::Completed(_)))
            && let Some((_, pair)) = &self.binding
            && pair.continuation(stroke, pair.active.layout).is_some()
        {
            if let Plan::Completed(plan) = &mut self.plan {
                self.trigger = Trigger::Automatic;
                self.plan = Plan::Probe(std::mem::take(&mut plan.text));
            }
        } else {
            self.plan = Plan::None;
        }
        self.disallow_empty = matches!(action, Action::Letter(_) | Action::Bypass);
        let output = match action {
            Action::Letter(stroke) => {
                let Some(pair) = self.pair() else {
                    return ResetToken;
                };
                engine.observe_stroke(pair, stroke)
            }
            Action::Backspace => {
                self.edited = true;
                engine.observe(InputEvent::Backspace)
            }
            Action::Delete => {
                self.edited = true;
                engine.reset_token();
                return ResetToken;
            }
            Action::Space | Action::Boundary | Action::ExtraPosition(_) | Action::Bypass => {
                self.edited = false;
                engine.observe(if action != Action::Bypass {
                    InputEvent::EndToken
                } else {
                    InputEvent::HostBypass
                })
            }
            _ => return None,
        };
        let action = output.action.clone();
        if let SwitchFutureLayout(target) = action {
            self.automatic_delay = crate::edit::word_delay_ms(match target {
                Layout::English => output.score.english,
                Layout::Secondary => output.score.secondary,
            });
            self.trigger = Trigger::Automatic;
            let mut plan = Replacement::capture(engine, target);
            if let Continuation::BeforeSwitch(prefix) = &self.continuation {
                let Some((end, _)) = plan
                    .inverse_text
                    .char_indices()
                    .nth(prefix.chars().count())
                    .filter(|_| plan.text.starts_with(prefix))
                else {
                    self.reset(engine);
                    return ResetToken;
                };
                plan.inverse_text.replace_range(..end, prefix);
            }
            self.plan = Plan::Pending(plan);
        } else if engine.token_len() == 0 {
            self.plan = Plan::None;
            self.continuation = Continuation::None;
        }
        action
    }

    pub fn needs_word(&self) -> bool {
        self.edited || self.trailing != 0
    }

    pub fn pending(&self) -> Option<&Replacement> {
        if let Plan::Pending(plan) = &self.plan {
            Some(plan)
        } else {
            None
        }
    }

    /// The adapter must validate the same bounded snapshot before dispatch.
    /// The caller proves field identity and one UTF-16 unit of caret movement
    /// on the optional second read. No read retries are allowed after submit.
    pub fn prepare<'a>(
        &mut self,
        engine: &Engine,
        sample: &'a Snapshot,
        retry: bool,
    ) -> Result<Word<'a>, Check> {
        self.prepare_detailed(engine, sample, retry)
            .map_err(|reason| match reason {
                PlanError::Wait(ms) => Check::Wait(ms),
                _ => Check::Reject,
            })
    }

    pub fn prepare_detailed<'a>(
        &mut self,
        engine: &Engine,
        sample: &'a Snapshot,
        retry: bool,
    ) -> Result<Word<'a>, PlanError> {
        let limit = engine.config().max_token_len;
        if engine.host_context().bypasses_engine() {
            return Err(PlanError::Snapshot);
        }
        if let Plan::Probe(previous) = &mut self.plan {
            let previous = std::mem::take(previous);
            self.plan = Plan::None;
            let word = sample.word(limit).ok_or(PlanError::Snapshot)?;
            if engine.host_context().automatic_switching_disabled
                || word.trailing != 0
                || !follows_space(word.prefix, &previous)
            {
                return Err(PlanError::TokenMismatch);
            }
            let count = engine.token_len();
            if !retry && count == 1 && word.text.is_empty() {
                self.plan = Plan::Probe(previous);
                return Err(PlanError::Wait(5));
            }
            let pair = self.pair().ok_or(PlanError::NoToken)?;
            let candidates = engine.token_candidates();
            let new = candidates.get(pair.active.layout);
            if count != word.text.encode_utf16().count()
                || !Replacement::matches_transition(
                    word.text,
                    candidates.get(pair.target.layout),
                    new,
                )
            {
                return Err(PlanError::TokenMismatch);
            }
            self.plan = Plan::Pending(Replacement {
                target: pair.active.layout,
                delete: count,
                text: new.to_owned(),
                inverse_text: word.text.to_owned(),
                trailing: 0,
            });
            self.continuation = Continuation::AfterSwitch { previous };
            return Ok(word);
        }
        let plan = self.pending().ok_or(PlanError::NoToken)?;
        if !retry && !self.trigger.manual() {
            let original = plan.inverse_text.as_str();
            let prior = match self.trigger {
                Trigger::AfterSpace => Some(original),
                _ => original
                    .char_indices()
                    .next_back()
                    .filter(|(n, c)| *n != 0 && c.len_utf16() == 1)
                    .map(|(n, _)| &original[..n]),
            };
            if let Some(prior) = prior
                && !prior.is_empty()
                && sample
                    .word(limit)
                    .is_some_and(|w| w.trailing == 0 && w.text == prior)
            {
                return Err(PlanError::Wait(5));
            }
        }
        let mut word = if self.trigger == Trigger::AfterSpace {
            sample.through_space(limit)
        } else if self.trigger.manual() {
            // Structural delimiters can enclose a short word in a longer
            // run. Resolve the caret's range before applying the token limit.
            Some(sample.whitespace_word(limit))
        } else {
            sample.word(limit)
        }
        .ok_or(PlanError::Snapshot)?;
        if let Continuation::AfterSwitch { previous } = &self.continuation {
            if !previous.is_empty() && !follows_space(word.prefix, previous) {
                return Err(PlanError::TokenMismatch);
            }
            if !retry
                && !previous.is_empty()
                && self.trigger == Trigger::Automatic
                && plan.delete == 1
                && word.text.is_empty()
            {
                return Err(PlanError::Wait(5));
            }
        }
        if self.trigger == Trigger::AfterSpace {
            let (offset, delimiter) = word
                .text
                .char_indices()
                .next_back()
                .ok_or(PlanError::Snapshot)?;
            self.check_word(engine, &word.text[..offset], 0, false, true)?;
            let Plan::Pending(plan) = &mut self.plan else {
                return Err(PlanError::Snapshot);
            };
            plan.text.push(delimiter);
            plan.inverse_text.push(delimiter);
            plan.delete += 1;
            return Ok(word);
        }
        if self.trigger.manual() {
            let pair = self.pair().ok_or(PlanError::NoToken)?;
            let original = word.text;
            word = sample
                .focused_word(word, engine, pair)
                .ok_or(PlanError::Ambiguous)?;
            let units = word.text.encode_utf16().count();
            if units > limit {
                return Err(PlanError::Snapshot);
            }
            if self.trigger == Trigger::Manual && word.text != original && plan.delete > units {
                if !word.covered_by(&plan.inverse_text, plan.trailing) {
                    return Err(PlanError::CaretMismatch);
                }
                self.reconstruct(engine, word.text, word.trailing, true, false)?;
                return Ok(word);
            }
        }
        self.check_word(
            engine,
            word.text,
            word.trailing,
            self.trigger.manual(),
            true,
        )?;
        Ok(word)
    }

    /// A suffix may be stale after deletion. Only a manual request may
    /// reconstruct the complete verified word using unambiguous map entries.
    pub fn verify_word(
        &mut self,
        engine: &Engine,
        text: &str,
        trailing: usize,
        manual: bool,
    ) -> bool {
        self.check_word(engine, text, trailing, manual, false)
            .is_ok()
    }

    fn check_word(
        &mut self,
        engine: &Engine,
        text: &str,
        trailing: usize,
        manual: bool,
        snapshot: bool,
    ) -> Result<(), PlanError> {
        let plan = self.pending().ok_or(PlanError::NoToken)?;
        let units = text.encode_utf16().count();
        if engine.host_context().bypasses_engine()
            || units > engine.config().max_token_len
            || trailing > units
            || text.chars().any(char::is_whitespace)
        {
            return Err(PlanError::Snapshot);
        }
        if text.is_empty() {
            return (manual && !self.disallow_empty && plan.delete == 0)
                .then_some(())
                .ok_or(PlanError::Snapshot);
        }
        if matches!(self.continuation, Continuation::AfterSwitch { .. }) {
            if !snapshot
                || trailing != 0
                || units != plan.delete
                || !Replacement::matches_transition(text, &plan.inverse_text, &plan.text)
            {
                return Err(PlanError::TokenMismatch);
            }
            if let Plan::Pending(plan) = &mut self.plan {
                text.clone_into(&mut plan.inverse_text);
            }
            return Ok(());
        }
        if plan.inverse_text == text && plan.trailing == trailing {
            return (units == plan.delete && plan.text.encode_utf16().count() == units)
                .then_some(())
                .ok_or(PlanError::Ambiguous);
        }
        // After a cold provider start the hook may only have observed a
        // suffix. It must agree on both maps and end at the same caret.
        // Never extend a previous conversion, or an automatic proposal.
        let suffix = manual
            && self.trigger == Trigger::Manual
            && !self.edited
            && plan.delete > 0
            && plan.delete < units
            && plan.delete == plan.inverse_text.encode_utf16().count()
            && trailing == plan.trailing
            && trailing < plan.delete
            && text.ends_with(&plan.inverse_text);
        // Only a complete host snapshot proves both word boundaries.
        let recover =
            snapshot && self.trigger == Trigger::Manual && plan.delete == 0 && trailing < units;
        if !manual || !(self.edited || recover || suffix) {
            return Err(if plan.delete == 0 {
                PlanError::NoToken
            } else if plan.inverse_text != text {
                PlanError::TokenMismatch
            } else {
                PlanError::CaretMismatch
            });
        }
        self.reconstruct(engine, text, trailing, snapshot, suffix)
    }

    fn reconstruct(
        &mut self,
        engine: &Engine,
        text: &str,
        trailing: usize,
        snapshot: bool,
        suffix: bool,
    ) -> Result<(), PlanError> {
        let plan = self.pending().ok_or(PlanError::NoToken)?;
        let units = text.encode_utf16().count();
        let pair = self.pair().ok_or(PlanError::NoToken)?;
        let reversed = if plan.delete == 0 {
            pair.reversed_for_word(text, snapshot)
        } else {
            None
        };
        let pair = reversed.as_ref().unwrap_or(pair);
        let converted = if snapshot {
            engine.edited_word(pair, text)
        } else {
            text.chars()
                .map(|ch| pair.convert_edited_char(ch))
                .collect()
        };
        let repair = converted.is_none();
        let (target, converted) = if let Some(converted) = converted {
            (pair.target.layout, converted)
        } else if snapshot && self.trigger == Trigger::Manual {
            engine
                .repair_split_word(pair, text)
                .ok_or(PlanError::Ambiguous)?
        } else {
            return Err(PlanError::Ambiguous);
        };
        // A repair can keep the active map. In that case the observed
        // suffix must survive exactly as typed.
        let expected_suffix = if target == pair.active.layout {
            &plan.inverse_text
        } else {
            &plan.text
        };
        if suffix
            && !converted.ends_with(expected_suffix)
            && !crate::ending::literal_suffix(&plan.inverse_text, &converted)
        {
            return Err(PlanError::Ambiguous);
        }
        if repair {
            self.trigger = Trigger::Repair;
        }
        self.plan = Plan::Pending(Replacement {
            target,
            delete: units,
            text: converted,
            inverse_text: text.to_owned(),
            trailing,
        });
        self.trailing = trailing;
        Ok(())
    }

    /// A verified edit can already be in its destination input source.
    pub fn destination(&self) -> Option<u64> {
        let (Plan::Pending(plan) | Plan::Submitted(plan, _)) = &self.plan else {
            return None;
        };
        let pair = self.pair()?;
        [&pair.active, &pair.target]
            .into_iter()
            .find(|source| source.layout == plan.target)
            .map(|source| source.id)
    }

    pub fn submit(&mut self) -> Option<&Replacement> {
        if !matches!(self.plan, Plan::Pending(_)) {
            return None;
        }
        let Plan::Pending(plan) = std::mem::take(&mut self.plan) else {
            return None;
        };
        self.plan = Plan::Submitted(plan, Deferred::default());
        if let Plan::Submitted(plan, _) = &self.plan {
            Some(plan)
        } else {
            None
        }
    }

    /// The write is verified and the OS request is in flight. Keep only
    /// mapped letters, never a second write permit or a synthetic event.
    pub fn defer_letter(&mut self, engine: &Engine, action: Action) -> bool {
        let (Plan::Submitted(plan, deferred), Action::Letter(stroke), Some((_, pair))) =
            (&mut self.plan, action, &self.binding)
        else {
            return false;
        };
        if engine.host_context().bypasses_engine()
            || engine.host_context().automatic_switching_disabled
            || self.trigger.manual()
            || plan.target == pair.active.layout
            || (self.trigger == Trigger::Automatic && !plan.can_continue())
            || deferred.letters.len() + plan.delete >= engine.config().max_token_len
            || pair.continuation(stroke, plan.target).is_none()
        {
            return false;
        }
        deferred.letters.push(stroke);
        true
    }

    /// Keep polling an issued switch across a plain space. A following
    /// word needs its own evidence, including the exact preceding text.
    pub fn defer_space(&mut self, engine: &Engine) -> bool {
        let (Plan::Submitted(plan, deferred), Some((_, pair))) = (&mut self.plan, &self.binding)
        else {
            return false;
        };
        if engine.host_context().bypasses_engine()
            || engine.host_context().automatic_switching_disabled
            || self.trigger != Trigger::Automatic
            || plan.target == pair.active.layout
            || deferred.space.is_some()
        {
            return false;
        }
        deferred.space = Some(deferred.letters.len());
        true
    }

    /// The OS may acknowledge a switch before publishing the new source.
    /// Poll only the unchanged original source. A third source wins immediately.
    pub fn check_source(
        &mut self,
        engine: &mut Engine,
        active: u64,
        elapsed_ms: u64,
    ) -> Result<(), Check> {
        if matches!(&self.plan, Plan::Submitted(_, deferred) if !deferred.is_empty())
            && (elapsed_ms >= 250
                || engine.host_context().bypasses_engine()
                || engine.host_context().automatic_switching_disabled)
        {
            self.reset(engine);
            return Err(Check::Reject);
        }
        if matches!(self.plan, Plan::Submitted(..))
            && self.destination() != Some(active)
            && self.pair().is_some_and(|p| p.active.id == active)
            && elapsed_ms < 250
        {
            return Err(Check::Wait(2));
        }
        self.confirm(engine, active)
            .then_some(())
            .ok_or(Check::Reject)
    }

    /// Called only after the host has verified both the edit and OS source.
    pub fn confirm(&mut self, engine: &mut Engine, active: u64) -> bool {
        if !matches!(self.plan, Plan::Submitted(..)) {
            return false;
        }
        if self.destination() != Some(active) || engine.host_context().bypasses_engine() {
            self.reset(engine);
            return false;
        }
        let Plan::Submitted(mut plan, deferred) = std::mem::take(&mut self.plan) else {
            return false;
        };
        let Some((_, pair)) = &mut self.binding else {
            return false;
        };
        let switched = pair.active.id != active;
        if switched {
            std::mem::swap(&mut pair.active, &mut pair.target);
        }
        engine.reset_layout(plan.target);
        self.edited = false;
        self.trailing = plan.trailing;
        self.disallow_empty = false;
        // A mixed snapshot must never become the next toggle's destination.
        let continuation = std::mem::take(&mut self.continuation);
        let mut letters = deferred.letters.into_iter();
        let ends_with_space = deferred.space == Some(letters.len());
        if ends_with_space && letters.len() == 0 {
            return true;
        }
        if let Some(split) = deferred.space
            && !ends_with_space
        {
            // The caret has reached the next word. The previous word can
            // only serve as a prefix check, never as a write target.
            for stroke in letters.by_ref().take(split) {
                // A later stroke can need repair only if every earlier
                // deferred stroke still used the original layout.
                let Some(ch) = pair.target.output(stroke) else {
                    return false;
                };
                plan.text.push(ch);
            }
            plan.text.push(' ');
            self.trigger = Trigger::AfterSpace;
        }
        if switched
            && (self.trigger == Trigger::AfterSpace
                || matches!(continuation, Continuation::BeforeSwitch(_)))
        {
            self.plan = Plan::Completed(plan);
        } else if !matches!(continuation, Continuation::None) || self.trigger == Trigger::Repair {
            self.trailing = 0;
        } else if plan.delete != 0 && self.trigger != Trigger::AfterSpace {
            self.plan = Plan::Confirmed(plan);
        }
        if letters.len() != 0 {
            if !self.interrupt_automatic(engine) {
                self.reset(engine);
                return false;
            }
            for stroke in letters {
                if self
                    .extend_switched(stroke, engine.config().max_token_len)
                    .is_none()
                {
                    self.reset(engine);
                    return false;
                }
            }
            if ends_with_space {
                self.trigger = Trigger::AfterSpace;
            }
        }
        true
    }
}

#[cfg(test)]
mod tests;

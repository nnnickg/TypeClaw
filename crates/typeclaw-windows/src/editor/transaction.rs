use super::flow::Flow;
use super::range::{Observation, Position, confirm_selection};
use super::*;
use crate::{
    selection::{EDIT, Selection},
    stages::{FocusComparison, ValueMatch, ValueObservation},
};
use typeclaw_core::edit::Word;
use typeclaw_core::transaction::Operation;

/// A transaction stays bound to one focused element, not just the browser HWND.
pub(super) struct Edit<'a> {
    pub request: &'a mut Request,
    pub config: &'a ResolvedHostConfig,
    pub field: &'a mut Field,
    pub layouts: &'a Layouts,
    pub limit: i32,
}

impl Edit<'_> {
    pub fn current(&self) -> Result<(), Reason> {
        if !self.layouts.unchanged() {
            return Err(Reason::StaleRequest);
        }
        self.field.validate(self.request)
    }

    pub fn capture(&self) -> Result<Position, Reason> {
        self.current()?;
        let position = Position::capture(self.field, self.limit)?;
        self.request.current()?;
        Ok(position)
    }

    fn wait<T>(
        &self,
        flow: &mut Flow,
        mut read: impl FnMut() -> Result<Option<T>, Reason>,
    ) -> Result<T, Reason> {
        flow.poll(
            Reason::EditFailed(0),
            |_| {
                self.current()?;
                let value = read()?;
                self.request.current()?;
                Ok(value)
            },
            std::thread::sleep,
        )
    }

    pub fn revalidate(
        &self,
        before: &Position,
        word: &Word,
        plan: &Replacement,
        trace: &mut Progress,
    ) -> Result<Option<(Position, IUIAutomationTextRange)>, Reason> {
        let fresh = self.capture()?;
        if !fresh.matches(before) {
            return Err(Reason::StaleRequest);
        }
        if plan.delete == 0 {
            return Ok(None);
        }
        if plan.delete != word.text.encode_utf16().count()
            || plan.text.encode_utf16().count() != plan.delete
        {
            return Err(Reason::NoRange);
        }
        if plan
            .text
            .chars()
            .any(|c| c.len_utf16() != 1 || c.is_control())
        {
            return Err(Reason::NoRange);
        }
        trace.stage = Stage::Range;
        let selection = fresh.word_range(word, self.field)?;
        self.current()?;
        fresh.check_caret(self.field)?;
        self.request.current()?;
        Ok(Some((fresh, selection)))
    }

    pub fn apply(
        &mut self,
        verified: Option<(Position, IUIAutomationTextRange)>,
        word: &Word,
        plan: &Replacement,
        trace: &mut Progress,
    ) -> Result<Option<Selection<'static>>, Reason> {
        let Some((fresh, selection)) = verified else {
            return if plan.delete == 0 {
                Ok(None)
            } else {
                Err(Reason::NoRange)
            };
        };
        let mut flow = Flow::new(!self.field.native && self.field.office.is_some());
        let result = self
            .perform(&fresh, &selection, word, plan, trace, &mut flow)
            .and_then(|gate| {
                flow.confirmed(Operation::Verified)?;
                Ok(Some(gate))
            });
        if let Err(error) = &result {
            flow.end(*error);
        }
        trace.edit_state = Some(flow.operation());
        if result.is_ok()
            && let Some(t) = crate::timing::METRICS.get()
        {
            t.replaced.elapsed(self.request.created);
        }
        result
    }

    fn perform(
        &mut self,
        fresh: &Position,
        selection: &IUIAutomationTextRange,
        word: &Word,
        plan: &Replacement,
        trace: &mut Progress,
        flow: &mut Flow,
    ) -> Result<Selection<'static>, Reason> {
        if !self.field.native && self.field.office.is_none() {
            // Decide before dispatch. A failed write must never fall through
            // to another adapter, even if the provider reports an RPC error.
            if !range::plain_word(self.field, selection, word.text)? {
                return self.replace_range(fresh, word, &plan.text, trace, flow);
            }
            // Some search boxes apply suggestions or reselect their value on
            // SetValue. Prefer the same verified range operation as later
            // words when enabled. A dispatched edit never falls back.
            if crate::batch::enabled()
                && crate::batch::supports(word.text, &plan.text, word.trailing)
            {
                return self.replace_batch(fresh, word, &plan.text, trace, flow);
            }
            return self.replace_value(fresh, selection, word, &plan.text, trace, flow);
        }
        let gate = EDIT.begin()?;
        self.request.current()?;
        if let Some(pos) = fresh.native {
            trace.stage = Stage::NativeEdit;
            flow.dispatch(Operation::Write)?;
            // EM_GETSEL is synchronous on the exact HWND. No UIA round trip
            // between selecting a native word and EM_REPLACESEL.
            replace(
                self.field.hwnd,
                pos,
                word.trailing as u32,
                plan,
                |selected| {
                    self.request.current()?;
                    if selected {
                        gate.commit()?;
                    }
                    Ok(())
                },
                || {
                    self.request.same_context() == Ok(self.field.hwnd)
                        && editable(self.field.hwnd).is_some()
                        && self.request.same_context() == Ok(self.field.hwnd)
                },
            )?;
        } else {
            let window = self.field.office.as_ref().ok_or(Reason::NoRange)?;
            trace.stage = Stage::OfficeSelect;
            let mut dispatched = false;
            let result = (|| {
                flow.dispatch(Operation::Select)?;
                unsafe {
                    selection
                        .Select()
                        .map_err(|e| Reason::EditFailed(e.code().0 as u32))?;
                }
                self.wait(flow, || {
                    fresh.selection_ready(self.field, selection, word.text)
                })?;
                flow.confirmed(Operation::Write)?;
                window.replace(
                    word.text,
                    &plan.text,
                    || {
                        self.current()?;
                        confirm_selection(self.field, selection, word.text)?;
                        self.request.current()?;
                        flow.dispatch(Operation::Write)?;
                        gate.commit()?;
                        dispatched = true;
                        trace.stage = Stage::OfficeWrite;
                        Ok(())
                    },
                    || self.current(),
                )
            })();
            if let Err(reason) = result {
                if !dispatched {
                    let _ = self.cancel_selection(fresh, selection, word.text);
                }
                return Err(reason);
            }
        }
        trace.stage = Stage::VerifyEdit;
        let after = self.inserted(selection, word, &plan.text, flow)?;
        self.current()?;
        after.check_caret(self.field)?;
        self.request.current()?;
        if word.trailing != 0 {
            trace.stage = Stage::RestoreCaret;
            flow.confirmed(Operation::Restore)?;
            flow.dispatch(Operation::Restore)?;
            let target = after.restore(self.field, word.trailing)?;
            self.wait(flow, || {
                let restored = Position::capture(self.field, self.limit)?;
                if restored.same_ui_position(&after) {
                    return Ok(None);
                }
                if !restored.at(&target) || !restored.snapshot.confirms_restored(word, &plan.text) {
                    return Err(Reason::EditFailed(0));
                }
                Ok(Some(()))
            })?;
        }
        Ok(gate)
    }

    fn follow_value_focus(
        &mut self,
        root: HWND,
        trace: &mut Progress,
        flow: &mut Flow,
    ) -> Result<(), Reason> {
        let next = crate::host::focus().ok_or(Reason::FocusUnavailable)?;
        if next == self.field.hwnd {
            return Ok(());
        }
        trace.stage = Stage::ValueIdentity;
        let candidate = self.request.value_candidate(next)?;
        let facts = self.field.compare_window(next, root);
        trace.transition = Some(facts);
        verify_transition(facts, EDIT.collision())?;
        wait_for_value_focus(
            flow,
            || {
                if !self.layouts.unchanged()
                    || EDIT.collision() != crate::selection::Collision::None
                {
                    return Err(Reason::StaleRequest);
                }
                candidate.current()?;
                self.field.validate_focused_element()
            },
            trace,
            std::thread::sleep,
        )?;
        self.field.verify_window(next, &candidate, self.config)?;
        if EDIT.collision() != crate::selection::Collision::None {
            return Err(Reason::StaleRequest);
        }
        // These are transaction-local. The session only remembers the change
        // after exact value, caret and layout confirmation.
        *self.request = candidate;
        self.field.hwnd = next;
        Ok(())
    }

    fn replace_batch(
        &self,
        before: &Position,
        word: &Word,
        replacement: &str,
        trace: &mut Progress,
        flow: &mut Flow,
    ) -> Result<Selection<'static>, Reason> {
        trace.stage = Stage::BatchPrepare;
        let current = self.capture()?;
        if !current.matches(before)
            || unsafe { self.field.element.CurrentControlType() }.ok()
                != Some(UIA_EditControlTypeId)
        {
            return Err(Reason::StaleRequest);
        }
        let target = current.word_range(word, self.field)?;
        if unsafe { target.GetChildren().and_then(|children| children.Length()) }.ok() != Some(0) {
            return Err(Reason::NoRange);
        }
        self.current()?;
        current.check_caret(self.field)?;
        trace.stage = Stage::BatchDispatch;
        flow.dispatch(Operation::Write)?;
        let gate = crate::batch::post(self.request, word.text, replacement, word.trailing)?;
        trace.stage = Stage::BatchReadback;
        // Only read after dispatch. UIA can expose a transient selection
        // or a partial sequence before the target drains its input queue.
        self.wait(flow, || {
            match Position::capture(self.field, self.limit) {
                Ok(pos) if pos.snapshot.confirms_restored(word, replacement) => {
                    trace.stage = Stage::BatchCaret;
                    self.current()?;
                    pos.check_caret(self.field)?;
                }
                Err(Reason::SelectedRange) if word.trailing == 0 => {
                    if !range::selected_completion(
                        self.field,
                        &before.snapshot,
                        replacement,
                        self.limit,
                    )? {
                        return Ok(None);
                    }
                    trace.stage = Stage::BatchCaret;
                    self.current()?;
                }
                Ok(_) | Err(Reason::SelectedRange | Reason::NoRange) => return Ok(None),
                Err(reason) => return Err(reason),
            }
            Ok(Some(()))
        })?;
        Ok(gate)
    }

    fn replace_range(
        &mut self,
        before: &Position,
        word: &Word,
        replacement: &str,
        trace: &mut Progress,
        flow: &mut Flow,
    ) -> Result<Selection<'static>, Reason> {
        let editor = match ia2::Editor::focused(self.field, trace) {
            Ok(editor) => editor,
            Err(Reason::RangeEditUnavailable)
                if crate::batch::enabled()
                    && matches!(
                        trace.stage,
                        Stage::RangeBridge
                            | Stage::RangeBridgeIdentity
                            | Stage::RangeText
                            | Stage::RangeEditable
                            | Stage::RangeClient
                            | Stage::RangeFocus
                    ) =>
            {
                return self.replace_batch(before, word, replacement, trace, flow);
            }
            Err(reason) => return Err(reason),
        };
        trace.stage = Stage::RangeCommit;
        let span = editor.span(&before.snapshot, word, self.limit)?;
        let current = self.capture()?;
        if !current.matches(before) {
            return Err(Reason::StaleRequest);
        }
        current.word_range(word, self.field)?;
        self.current()?;
        current.check_caret(self.field)?;
        if editor.span(&current.snapshot, word, self.limit)? != span {
            return Err(Reason::StaleRequest);
        }
        self.current()?;
        let root = unsafe { GetAncestor(self.field.hwnd, GA_ROOT) };
        let gate = EDIT.begin()?;
        self.request.current()?;
        gate.set_value(|| {
            trace.stage = Stage::RangeWrite;
            flow.dispatch(Operation::Write)?;
            editor.replace(span, replacement)
        })?;

        trace.stage = Stage::RangeReadback;
        self.follow_value_focus(root, trace, flow)?;
        trace.stage = Stage::RangeReadback;
        wait_for_value_focus(flow, || self.current(), trace, std::thread::sleep)?;
        let (state, caret) = self.wait(flow, || {
            let state = Position::capture(self.field, self.limit)?;
            if state.matches(before) {
                return Ok(None);
            }
            let caret = editor.confirm(&state.snapshot, span, word, replacement, self.limit)?;
            Ok(Some((state, caret)))
        })?;
        let verified = if caret == span.caret {
            state
        } else {
            trace.stage = Stage::RestoreCaret;
            self.current()?;
            if editor.confirm(&state.snapshot, span, word, replacement, self.limit)? != caret
                || EDIT.collision() != crate::selection::Collision::None
            {
                return Err(Reason::StaleRequest);
            }
            state.check_caret(self.field)?;
            self.request.current()?;
            flow.confirmed(Operation::Restore)?;
            flow.dispatch(Operation::Restore)?;
            editor.restore(span)?;
            self.wait(flow, || {
                let pos = Position::capture(self.field, self.limit)?;
                if pos.matches(&state) {
                    return Ok(None);
                }
                if editor.confirm(&pos.snapshot, span, word, replacement, self.limit)? != span.caret
                {
                    return Err(Reason::StaleRequest);
                }
                Ok(Some(pos))
            })?
        };
        trace.stage = Stage::VerifyEdit;
        self.current()?;
        verified.check_caret(self.field)?;
        self.request.current()?;
        Ok(gate)
    }

    // UIA TextPattern has no range setter. Never select a prefix and then
    // stream WM_CHAR messages into a shared host window. Require one writable
    // element whose complete value and document are the exact target word.
    fn replace_value(
        &mut self,
        before: &Position,
        range: &IUIAutomationTextRange,
        word: &Word,
        replacement: &str,
        trace: &mut Progress,
        flow: &mut Flow,
    ) -> Result<Selection<'static>, Reason> {
        trace.stage = Stage::ValuePattern;
        let pattern: IUIAutomationValuePattern =
            unsafe { self.field.element.GetCurrentPatternAs(UIA_ValuePatternId) }
                .map_err(|_| Reason::NoRange)?;
        trace.stage = Stage::ValueExtent;
        range::entire_word(self.field, range, word.text)?;
        let read = || unsafe { pattern.CurrentValue() }.map_err(|_| Reason::NoRange);
        let old = windows::core::BSTR::from(word.text);
        let text = windows::core::BSTR::from(replacement);
        trace.stage = Stage::ValueCompare;
        self.current()?;
        if read()? != old {
            return Err(Reason::StaleRequest);
        }
        trace.stage = Stage::ValueCommit;
        self.current()?;
        before.check_caret(self.field)?;
        let root = unsafe { GetAncestor(self.field.hwnd, GA_ROOT) };
        let gate = EDIT.begin()?;
        self.request.current()?;
        let sent = gate.set_value(|| {
            trace.stage = Stage::ValueWrite;
            flow.dispatch(Operation::Write)?;
            unsafe { pattern.SetValue(&text) }.map_err(|e| Reason::EditFailed(e.code().0 as u32))
        });
        let observe = |field: &Field, trace: &mut Progress| -> Result<ValueMatch, Reason> {
            let actual = read()?;
            let value = classify_value(&actual, &old, &text);
            trace.value = Some(ValueObservation {
                value,
                units: actual.len(),
                collapsed: if value != ValueMatch::New || trace.stage == Stage::ValueWrite {
                    range::selection_collapsed(field).ok()
                } else {
                    None
                },
            });
            if value == ValueMatch::Other {
                trace.stage = value_mismatch(&actual, &text);
            }
            Ok(value)
        };
        if let Err(error) = sent {
            // A failed RPC may have delivered the write. Observe once only.
            if trace.stage == Stage::ValueWrite
                && self.current().is_ok()
                && observe(self.field, trace) == Ok(ValueMatch::New)
            {
                trace.stage = Stage::ValueAppliedAfterError;
            }
            return Err(error);
        }
        flow.poll(
            Reason::EditFailed(0),
            |flow| {
                trace.stage = Stage::ValueReadback;
                // Allow at most one proven handoff, including on a delayed read.
                if trace.transition.is_none() {
                    self.follow_value_focus(root, trace, flow)?;
                }
                trace.stage = Stage::ValueReadback;
                wait_for_value_focus(flow, || self.current(), trace, std::thread::sleep)?;
                let value = observe(self.field, trace)?;
                self.request.current()?;
                match value {
                    ValueMatch::New => Ok(Some(())),
                    ValueMatch::Old => Ok(None),
                    ValueMatch::Other => Err(Reason::EditFailed(0)),
                }
            },
            std::thread::sleep,
        )?;
        trace.stage = Stage::ValueDocument;
        let state = self.wait(flow, || {
            let capture = Position::capture_value(self.field, text.len() as i32);
            if let Some(obs) = &mut trace.value {
                obs.collapsed = match &capture {
                    Ok(_) => Some(true),
                    Err(Reason::SelectedRange) => Some(false),
                    _ => None,
                };
            }
            let pos = capture?;
            if pos.snapshot == before.snapshot {
                return Ok(None);
            }
            let trailing = pos
                .snapshot
                .whole_trailing(replacement)
                .ok_or(Reason::EditFailed(0))?;
            Ok(Some((pos, trailing)))
        })?;
        let (state, actual) = state;
        let verified = if needs_restore(actual, word.trailing, text.len())? {
            trace.stage = Stage::RestoreCaret;
            flow.confirmed(Operation::Restore)?;
            Position::restore_value(self.field, replacement, word.trailing, || {
                self.current()?;
                if read()? != text {
                    return Err(Reason::StaleRequest);
                }
                self.current()?;
                state.check_caret(self.field)?;
                if EDIT.collision() != crate::selection::Collision::None {
                    return Err(Reason::StaleRequest);
                }
                self.request.current()?;
                flow.dispatch(Operation::Restore)
            })?;
            self.wait(flow, || {
                // Select can complete between the two caret reads in capture_value.
                // Wait on the exact reset point before taking a stable snapshot.
                if state.still_at_point(self.field)? {
                    return (read()? == text)
                        .then_some(None)
                        .ok_or(Reason::StaleRequest);
                }
                let pos = Position::capture_value(self.field, text.len() as i32)?;
                if pos.snapshot.whole_trailing(replacement) != Some(word.trailing) {
                    return Err(Reason::EditFailed(0));
                }
                Ok(Some(pos))
            })?
        } else {
            state
        };
        self.current()?;
        trace.stage = Stage::ValueFinal;
        if observe(self.field, trace)? != ValueMatch::New {
            return Err(Reason::EditFailed(0));
        }
        verified.check_caret(self.field)?;
        self.request.current()?;
        Ok(gate)
    }

    fn cancel_selection(
        &self,
        before: &Position,
        selection: &IUIAutomationTextRange,
        text: &str,
    ) -> Result<(), Reason> {
        // A new letter invalidates a write, not ownership of an unchanged
        // selection. Focus, boundary, source and user selection still win.
        let identity = || self.field.validate_identity(self.request);
        crate::readback::wait(
            Reason::NoRange,
            || {
                identity()?;
                before.selection_ready(self.field, selection, text)
            },
            std::thread::sleep,
        )?;
        identity()?;
        confirm_selection(self.field, selection, text)?;
        self.request.same_context()?;
        before.restore_original(self.field)?;
        crate::readback::wait(
            Reason::NoRange,
            || {
                identity()?;
                if before.check_caret(self.field).is_ok() {
                    return Ok(Some(()));
                }
                confirm_selection(self.field, selection, text)?;
                Ok(None)
            },
            std::thread::sleep,
        )
    }

    fn inserted(
        &self,
        selection: &IUIAutomationTextRange,
        word: &Word,
        expected: &str,
        flow: &mut Flow,
    ) -> Result<Position, Reason> {
        let observe = || range::observe(self.field, self.limit, selection);
        let state = self.wait(flow, || {
            let observed = observe()?;
            match &observed {
                Observation::Selected(old) if old == word.text => Ok(None),
                Observation::Selected(new) if self.field.office.is_some() && new == expected => {
                    Ok(Some(observed))
                }
                Observation::Caret(pos) if pos.snapshot.confirms(word, expected) => {
                    Ok(Some(observed))
                }
                _ => Err(Reason::EditFailed(0)),
            }
        })?;
        if let Observation::Caret(after) = state {
            return Ok(after);
        }
        // Word may retain the new selection. Collapse it once, then only read.
        self.current()?;
        range::collapse_replaced(self.field, selection, expected)?;
        self.wait(flow, || match observe()? {
            Observation::Selected(new) if new == expected => Ok(None),
            Observation::Caret(pos) if pos.snapshot.confirms(word, expected) => Ok(Some(pos)),
            _ => Err(Reason::EditFailed(0)),
        })
    }
}

fn verify_transition(
    facts: FocusComparison,
    collision: crate::selection::Collision,
) -> Result<(), Reason> {
    if collision != crate::selection::Collision::None {
        return Err(Reason::StaleRequest);
    }
    if !facts.same_root || !facts.same_process || !facts.same_thread || !facts.nested {
        return Err(Reason::WindowChanged);
    }
    match (facts.same_element, facts.same_owner) {
        (Some(true), Some(true)) => Ok(()),
        (Some(false), _) | (_, Some(false)) => Err(Reason::ElementChanged),
        _ => Err(Reason::ElementUnavailable),
    }
}

// Never wait for a different element or HWND to change back.
fn wait_for_value_focus(
    flow: &mut Flow,
    mut current: impl FnMut() -> Result<(), Reason>,
    trace: &mut Progress,
    sleep: impl FnMut(std::time::Duration),
) -> Result<(), Reason> {
    flow.poll(
        Reason::KeyboardFocusMissing,
        |_| match current() {
            Ok(()) => Ok(Some(())),
            Err(Reason::KeyboardFocusMissing) => {
                trace.waited_for_focus = true;
                Ok(None)
            }
            Err(error) => Err(error),
        },
        sleep,
    )
}

fn classify_value(actual: &[u16], old: &[u16], new: &[u16]) -> ValueMatch {
    if actual == new {
        ValueMatch::New
    } else if actual == old {
        ValueMatch::Old
    } else {
        ValueMatch::Other
    }
}

// Only repair a provider reset to a boundary. An unexpected interior
// position may be an independent caret move.
fn needs_restore(actual: usize, desired: usize, units: usize) -> Result<bool, Reason> {
    if desired > units {
        return Err(Reason::NoRange);
    }
    if actual == desired {
        Ok(false)
    } else if actual == 0 || actual == units {
        Ok(true)
    } else {
        Err(Reason::StaleRequest)
    }
}

fn value_mismatch(actual: &[u16], expected: &[u16]) -> Stage {
    if !actual.is_empty() && actual.len() < expected.len() && expected.starts_with(actual) {
        Stage::ValuePartial
    } else {
        Stage::ValueUnexpected
    }
}

#[test]
fn partial_delivery_is_distinct_from_an_unexpected_value() {
    assert_eq!(value_mismatch(&[1], &[1, 2, 3]), Stage::ValuePartial);
    assert_eq!(value_mismatch(&[1, 2], &[1, 2, 3]), Stage::ValuePartial);
    for unexpected in [&[][..], &[1, 1], &[1, 2, 3, 4]] {
        assert_eq!(
            value_mismatch(unexpected, &[1, 2, 3]),
            Stage::ValueUnexpected
        );
    }
}

#[test]
fn post_write_wait_only_accepts_the_original_focused_element() {
    let flow = || {
        let mut f = Flow::new(false);
        assert!(f.dispatch(Operation::Write).is_ok());
        f
    };
    let mut trace = Progress::default();
    let mut states = [Err(Reason::KeyboardFocusMissing), Ok(())].into_iter();
    let mut sleeps = 0;
    assert_eq!(
        wait_for_value_focus(
            &mut flow(),
            || states.next().ok_or(Reason::NoRange)?,
            &mut trace,
            |_| sleeps += 1
        ),
        Ok(())
    );
    assert!(trace.waited_for_focus);
    assert_eq!(sleeps, 1);
    for reason in [
        Reason::WindowChanged,
        Reason::FocusUnavailable,
        Reason::ElementChanged,
        Reason::ElementUnavailable,
        Reason::KeyboardFocusUnknown,
        Reason::StaleRequest,
        Reason::Protected,
        Reason::Composition,
        Reason::SelectedRange,
    ] {
        let mut states = [Err(Reason::KeyboardFocusMissing), Err(reason), Ok(())].into_iter();
        assert_eq!(
            wait_for_value_focus(
                &mut flow(),
                || states.next().ok_or(Reason::NoRange)?,
                &mut trace,
                |_| {}
            ),
            Err(reason)
        );
        assert_eq!(states.len(), 1);
    }
    assert_eq!(
        wait_for_value_focus(
            &mut flow(),
            || Err(Reason::KeyboardFocusMissing),
            &mut trace,
            |_| {}
        ),
        Err(Reason::KeyboardFocusMissing)
    );
}

#[test]
fn same_length_does_not_prove_delivery() {
    let old = [1, 2, 3, 4];
    let new = [5, 6, 7, 8];
    assert_eq!(classify_value(&old, &old, &new), ValueMatch::Old);
    assert_eq!(classify_value(&new, &old, &new), ValueMatch::New);
    for actual in [&[][..], &[5, 6], &[8, 8, 8, 8], &[5, 6, 7, 8, 9]] {
        assert_eq!(classify_value(actual, &old, &new), ValueMatch::Other);
    }
}

#[test]
fn only_restore_provider_resets_to_end_or_middle() {
    for target in [0, 1, 2, 3, 4] {
        assert_eq!(needs_restore(target, target, 4), Ok(false));
        assert_eq!(needs_restore(4, target, 4), Ok(target != 4));
        assert_eq!(needs_restore(0, target, 4), Ok(target != 0));
    }
    assert_eq!(needs_restore(1, 2, 4), Err(Reason::StaleRequest));
    assert_eq!(needs_restore(0, 5, 4), Err(Reason::NoRange));
}

#[test]
fn value_handoff_requires_every_identity_check_and_no_intervening_input() {
    use crate::selection::Collision;
    let same = FocusComparison {
        same_process: true,
        same_thread: true,
        same_root: true,
        nested: true,
        same_owner: Some(true),
        same_element: Some(true),
    };
    assert_eq!(verify_transition(same, Collision::None), Ok(()));
    for different in [
        FocusComparison {
            same_root: false,
            ..same
        },
        FocusComparison {
            same_thread: false,
            ..same
        },
        FocusComparison {
            same_process: false,
            ..same
        },
        FocusComparison {
            nested: false,
            ..same
        },
        FocusComparison {
            same_owner: Some(false),
            ..same
        },
        FocusComparison {
            same_owner: None,
            ..same
        },
        FocusComparison {
            same_element: Some(false),
            ..same
        },
        FocusComparison {
            same_element: None,
            ..same
        },
    ] {
        assert!(verify_transition(different, Collision::None).is_err());
    }
    for collision in [
        Collision::InFlight,
        Collision::WriteTimeout,
        Collision::ValueTimeout,
        Collision::Cancelled,
        Collision::SelectionTimeout,
    ] {
        assert_eq!(
            verify_transition(same, collision),
            Err(Reason::StaleRequest)
        );
    }
}

#[test]
fn eight_units_are_neither_an_exact_replacement_nor_a_partial_write() {
    let other = [8u16; 8];
    let expected = [5, 6, 7, 8];
    assert_eq!(
        classify_value(&other, &[1, 2, 3, 4], &expected),
        ValueMatch::Other
    );
    assert_eq!(value_mismatch(&other, &expected), Stage::ValueUnexpected);
}

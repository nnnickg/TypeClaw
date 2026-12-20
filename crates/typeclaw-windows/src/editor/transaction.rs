use super::range::{Observation, Position, confirm_selection};
use super::*;
use crate::{
    selection::{EDIT, Selection},
    word::Word,
};

/// A transaction stays bound to one focused element, not just the browser HWND.
pub(super) struct Edit<'a> {
    pub ui: &'a IUIAutomation,
    pub request: &'a Request,
    pub field: &'a Field,
    pub layouts: &'a Layouts,
    pub limit: i32,
}

impl Edit<'_> {
    pub fn current(&self) -> Result<(), Reason> {
        if !self.layouts.unchanged() {
            return Err(Reason::StaleRequest);
        }
        self.field.validate(self.ui, self.request)
    }

    pub fn capture(&self) -> Result<Position, Reason> {
        self.current()?;
        let position = Position::capture(self.field, self.limit)?;
        self.request.current()?;
        Ok(position)
    }

    fn wait<T>(&self, mut read: impl FnMut() -> Result<Option<T>, Reason>) -> Result<T, Reason> {
        crate::readback::wait(
            Reason::EditFailed(0),
            || {
                self.current()?;
                let value = read()?;
                self.request.current()?;
                Ok(value)
            },
            std::thread::sleep,
        )
    }

    pub fn apply(
        &self,
        before: &Position,
        word: &Word,
        plan: &Correction,
        trace: &mut Progress,
    ) -> Result<Option<Selection<'static>>, Reason> {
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
        if !self.field.native && self.field.office.is_none() {
            return self
                .replace_value(&fresh, &selection, word, &plan.text, trace)
                .map(Some);
        }
        let gate = EDIT.begin()?;
        self.request.current()?;
        if let Some(pos) = fresh.native {
            trace.stage = Stage::NativeEdit;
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
                unsafe {
                    selection
                        .Select()
                        .map_err(|e| Reason::EditFailed(e.code().0 as u32))?;
                }
                self.wait(|| fresh.selection_ready(self.field, &selection, word.text))?;
                window.replace(
                    word.text,
                    &plan.text,
                    || {
                        self.current()?;
                        confirm_selection(self.field, &selection, word.text)?;
                        self.request.current()?;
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
                    let _ = self.cancel_selection(&fresh, &selection, word.text);
                }
                return Err(reason);
            }
        }
        trace.stage = Stage::VerifyEdit;
        let after = self.inserted(&selection, word, &plan.text)?;
        self.current()?;
        after.check_caret(self.field)?;
        self.request.current()?;
        if word.trailing != 0 {
            trace.stage = Stage::RestoreCaret;
            let target = after.restore(self.field, word.trailing)?;
            self.wait(|| {
                let restored = Position::capture(self.field, self.limit)?;
                if restored.same_ui_position(&after) {
                    return Ok(None);
                }
                let verified = restored
                    .snapshot
                    .word((self.limit - 1) as usize)
                    .ok_or(Reason::NoRange)?;
                if !restored.at(&target)
                    || verified.text != plan.text
                    || verified.trailing != word.trailing
                {
                    return Err(Reason::EditFailed(0));
                }
                Ok(Some(()))
            })?;
        }
        if let Some(t) = crate::timing::METRICS.get() {
            t.replaced.elapsed(self.request.created);
        }
        Ok(Some(gate))
    }

    // UIA TextPattern has no range setter. Never select a prefix and then
    // stream WM_CHAR messages into a shared host window. Require one writable
    // element whose complete value and document are the exact target word.
    fn replace_value(
        &self,
        before: &Position,
        range: &IUIAutomationTextRange,
        word: &Word,
        replacement: &str,
        trace: &mut Progress,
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
        before.check_caret(self.field)?;
        if read()? != old {
            return Err(Reason::StaleRequest);
        }
        trace.stage = Stage::ValueCommit;
        self.current()?;
        before.check_caret(self.field)?;
        let gate = EDIT.begin()?;
        self.request.current()?;
        let sent = gate.set_value(|| {
            trace.stage = Stage::ValueWrite;
            unsafe { pattern.SetValue(&text) }.map_err(|e| Reason::EditFailed(e.code().0 as u32))
        });
        if let Err(error) = sent {
            // An RPC failure does not prove the provider left the value intact.
            // Observe once while still focused. Never send another write.
            if trace.stage == Stage::ValueWrite
                && self.current().is_ok()
                && let Ok(actual) = read()
            {
                if actual == text {
                    trace.stage = Stage::ValueAppliedAfterError;
                } else if actual != old {
                    trace.stage = value_mismatch(&actual, &text);
                }
            }
            return Err(error);
        }
        trace.stage = Stage::ValueReadback;
        self.wait(|| {
            let actual = read()?;
            if actual == text {
                return Ok(Some(()));
            }
            if actual == old {
                return Ok(None);
            }
            trace.stage = value_mismatch(&actual, &text);
            Err(Reason::EditFailed(0))
        })?;
        trace.stage = Stage::VerifyEdit;
        let state = self.wait(|| {
            let pos = Position::capture(self.field, self.limit)?;
            if pos.snapshot == before.snapshot {
                return Ok(None);
            }
            let actual = pos
                .snapshot
                .word((self.limit - 1) as usize)
                .ok_or(Reason::NoRange)?;
            if actual.text != replacement {
                return Err(Reason::EditFailed(0));
            }
            Ok(Some(pos))
        })?;
        self.current()?;
        state.check_caret(self.field)?;
        let actual = state
            .snapshot
            .word((self.limit - 1) as usize)
            .ok_or(Reason::NoRange)?;
        if actual.trailing != word.trailing {
            trace.stage = Stage::RestoreCaret;
            Position::restore_value(self.field, replacement, word.trailing, || {
                self.current()?;
                state.check_caret(self.field)?;
                self.request.current().map(|_| ())
            })?;
            self.wait(|| {
                let pos = Position::capture(self.field, self.limit)?;
                let current = pos
                    .snapshot
                    .word((self.limit - 1) as usize)
                    .ok_or(Reason::NoRange)?;
                if current.text == replacement && current.trailing == word.trailing {
                    return Ok(Some(()));
                }
                if pos.matches(&state) {
                    return Ok(None);
                }
                Err(Reason::EditFailed(0))
            })?;
        }
        self.current()?;
        if read()? != text {
            return Err(Reason::EditFailed(0));
        }
        self.request.current()?;
        if let Some(t) = crate::timing::METRICS.get() {
            t.replaced.elapsed(self.request.created);
        }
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
        let identity = || self.field.validate_identity(self.ui, self.request);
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
    ) -> Result<Position, Reason> {
        let observe = || range::observe(self.field, self.limit, selection);
        let state = self.wait(|| {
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
        self.wait(|| match observe()? {
            Observation::Selected(new) if new == expected => Ok(None),
            Observation::Caret(pos) if pos.snapshot.confirms(word, expected) => Ok(Some(pos)),
            _ => Err(Reason::EditFailed(0)),
        })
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

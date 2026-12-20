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
        let selection = fresh.word_range(word, self.field)?;
        self.current()?;
        fresh.check_caret(self.field)?;
        let gate = EDIT.begin()?;
        self.request.current()?;
        if let Some(pos) = fresh.native {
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
            let mut dispatched = false;
            let mut commit = || {
                self.current()?;
                confirm_selection(self.field, &selection, word.text)?;
                self.request.current()?;
                gate.commit()?;
                dispatched = true;
                Ok(())
            };
            let result = (|| {
                unsafe {
                    selection
                        .Select()
                        .map_err(|e| Reason::EditFailed(e.code().0 as u32))?;
                }
                self.wait(|| fresh.selection_ready(self.field, &selection, word.text))?;
                if let Some(window) = &self.field.office {
                    window.replace(word.text, &plan.text, commit, || self.current())
                } else {
                    dispatch(
                        &plan.text,
                        |first| {
                            if first {
                                commit()
                            } else {
                                self.field.validate(self.ui, self.request)
                            }
                        },
                        |ch| unsafe {
                            edit_message(self.field.hwnd, WM_CHAR, WPARAM(ch as usize), LPARAM(1))
                        },
                    )
                }
            })();
            if let Err(reason) = result {
                if !dispatched {
                    let _ = self.cancel_selection(&fresh, &selection, word.text);
                }
                return Err(reason);
            }
        }
        let after = self.inserted(&selection, word, &plan.text)?;
        self.current()?;
        after.check_caret(self.field)?;
        self.request.current()?;
        if word.trailing != 0 {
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
                Observation::Caret(pos)
                    if !self.field.native
                        && self.field.office.is_none()
                        && pos.snapshot.confirms_prefix(word, expected) =>
                {
                    Ok(None)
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

// Each verified BMP character is sent once to the focused window. A delayed
// UIA prefix is a readback state, never permission to send the character again.
fn dispatch(
    text: &str,
    mut check: impl FnMut(bool) -> Result<(), Reason>,
    mut send: impl FnMut(char) -> Result<(), Reason>,
) -> Result<(), Reason> {
    for (index, ch) in text.chars().enumerate() {
        check(index == 0)?;
        send(ch)?;
    }
    Ok(())
}

#[test]
fn ordered_dispatch_stops_on_focus_change_or_failed_delivery() {
    let mut sent = String::new();
    assert_eq!(
        dispatch(
            "привіт",
            |_| Ok(()),
            |ch| {
                sent.push(ch);
                Ok(())
            }
        ),
        Ok(())
    );
    assert_eq!(sent, "привіт");
    for error in [
        Reason::FocusChanged,
        Reason::StaleRequest,
        Reason::EditFailed(5),
    ] {
        sent.clear();
        let mut count = 0;
        let result = dispatch(
            "привіт",
            |_| {
                count += 1;
                if count == 2 && error != Reason::EditFailed(5) {
                    return Err(error);
                }
                Ok(())
            },
            |ch| {
                if error == Reason::EditFailed(5) && !sent.is_empty() {
                    return Err(error);
                }
                sent.push(ch);
                Ok(())
            },
        );
        assert_eq!(sent, "п");
        assert_eq!(result, Err(error));
    }
}

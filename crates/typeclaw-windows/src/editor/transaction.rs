use super::range::{Observation, Position, confirm_selection};
use super::*;
use crate::word::Word;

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

    pub fn apply(&self, before: &Position, word: &Word, plan: &Correction) -> Result<(), Reason> {
        let fresh = self.capture()?;
        if !fresh.matches(before) {
            return Err(Reason::StaleRequest);
        }
        if plan.delete == 0 {
            return Ok(());
        }
        if plan.delete != word.text.encode_utf16().count()
            || plan.text.encode_utf16().count() != plan.delete
        {
            return Err(Reason::NoRange);
        }
        let selection = fresh.word_range(word, self.field)?;
        let wait_selected = || {
            self.wait(|| fresh.selection_ready(self.field, &selection, word.text))?;
            self.current()?;
            confirm_selection(self.field, &selection, word.text)?;
            self.request.current().map(|_| ())
        };
        self.current()?;
        fresh.check_caret(self.field)?;
        self.request.current()?;
        let after = if let Some(pos) = fresh.native {
            replace(
                self.field.hwnd,
                pos,
                word.trailing as u32,
                plan,
                |selected| {
                    if selected {
                        wait_selected()
                    } else {
                        self.current()
                    }
                },
            )?;
            self.inserted(&selection, word, &plan.text, None)?
        } else {
            unsafe {
                selection
                    .Select()
                    .map_err(|e| Reason::EditFailed(e.code().0 as u32))?;
            }
            wait_selected()?;
            if let Some(window) = &self.field.office {
                window.replace(
                    word.text,
                    &plan.text,
                    || {
                        self.current()?;
                        confirm_selection(self.field, &selection, word.text)?;
                        self.request.current().map(|_| ())
                    },
                    || self.current(),
                )?;
                self.inserted(&selection, word, &plan.text, None)?
            } else {
                self.write_selected(&selection, word, &plan.text)?
            }
        };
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
        Ok(())
    }

    fn inserted(
        &self,
        selection: &IUIAutomationTextRange,
        word: &Word,
        expected: &str,
        previous: Option<&Position>,
    ) -> Result<Position, Reason> {
        let observe = || range::observe(self.field, self.limit, selection);
        let state = self.wait(|| {
            let observed = observe()?;
            match &observed {
                Observation::Selected(old) if previous.is_none() && old == word.text => Ok(None),
                Observation::Selected(new) if self.field.office.is_some() && new == expected => {
                    Ok(Some(observed))
                }
                Observation::Caret(pos) if previous.is_some_and(|last| pos.matches(last)) => {
                    Ok(None)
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

    // UIA TextPattern can select but cannot replace a range. Deliver each
    // printable BMP unit once to the verified window, never to global focus.
    fn write_selected(
        &self,
        selection: &IUIAutomationTextRange,
        word: &Word,
        text: &str,
    ) -> Result<Position, Reason> {
        let mut previous: Option<Position> = None;
        for (offset, ch) in text.char_indices() {
            if let Some(last) = previous.as_ref() {
                if !self.capture()?.matches(last) {
                    return Err(Reason::StaleRequest);
                }
                self.current()?;
                last.check_caret(self.field)?;
                self.request.current()?;
            }
            unsafe {
                edit_message(self.field.hwnd, WM_CHAR, WPARAM(ch as usize), LPARAM(1))?;
            }
            let expected = &text[..offset + ch.len_utf8()];
            previous = Some(self.inserted(selection, word, expected, previous.as_ref())?);
        }
        previous.ok_or(Reason::NoRange)
    }
}

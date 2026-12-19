use super::range::{Position, confirm_selection};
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
        self.current()?;
        fresh.check_caret(self.field)?;
        self.request.current()?;
        if let Some(pos) = fresh.native {
            replace(
                self.field.hwnd,
                pos,
                word.trailing as u32,
                plan,
                |selected| {
                    self.current()?;
                    if selected {
                        confirm_selection(self.field, &selection, word.text)?
                    }
                    self.request.current().map(|_| ())
                },
            )?;
        } else {
            unsafe {
                selection
                    .Select()
                    .map_err(|e| Reason::EditFailed(e.code().0 as u32))?;
            }
            self.current()?;
            if let Some(window) = &self.field.office {
                window.replace(word.text, &plan.text, || {
                    self.current()?;
                    confirm_selection(self.field, &selection, word.text)?;
                    self.request.current().map(|_| ())
                })?;
                self.current()?;
                range::collapse_replaced(self.field, &selection, &plan.text)?;
            } else {
                self.write_selected(&selection, word, &plan.text)?;
            }
        }
        let after = self.capture()?;
        if !after.snapshot.confirms(word, &plan.text) {
            return Err(Reason::EditFailed(0));
        }
        self.current()?;
        after.check_caret(self.field)?;
        self.request.current()?;
        after.restore(self.field, word.trailing)?;
        if word.trailing != 0 {
            let restored = self.capture()?;
            let verified = restored
                .snapshot
                .word((self.limit - 1) as usize)
                .ok_or(Reason::NoRange)?;
            if verified.text != plan.text || verified.trailing != word.trailing {
                return Err(Reason::EditFailed(0));
            }
        }
        Ok(())
    }

    // UIA TextPattern can select but cannot replace a range. Deliver each
    // printable BMP unit once to the verified window, never to global focus.
    // A delayed provider may be read again. A write is never repeated.
    fn write_selected(
        &self,
        selection: &IUIAutomationTextRange,
        word: &Word,
        text: &str,
    ) -> Result<(), Reason> {
        let mut previous: Option<Position> = None;
        for (offset, ch) in text.char_indices() {
            self.current()?;
            if let Some(last) = previous.as_ref() {
                if !Position::capture(self.field, self.limit)?.matches(last) {
                    return Err(Reason::StaleRequest);
                }
            } else {
                confirm_selection(self.field, selection, word.text)?;
            }
            self.current()?;
            unsafe {
                edit_message(self.field.hwnd, WM_CHAR, WPARAM(ch as usize), LPARAM(1))?;
            }
            let expected = &text[..offset + ch.len_utf8()];
            let sent = std::time::Instant::now();
            loop {
                self.current()?;
                match Position::capture(self.field, self.limit) {
                    Ok(position) if position.snapshot.confirms(word, expected) => {
                        previous = Some(position);
                        break;
                    }
                    Err(Reason::NoRange) | Ok(_)
                        if sent.elapsed() < std::time::Duration::from_millis(60) =>
                    {
                        std::thread::sleep(std::time::Duration::from_millis(3))
                    }
                    _ => return Err(Reason::EditFailed(0)),
                }
            }
        }
        Ok(())
    }
}

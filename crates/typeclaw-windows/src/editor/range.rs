use super::*;
use crate::word::{Snapshot, Word};
use windows::Win32::UI::Accessibility::{
    TextPatternRangeEndpoint_End as END, TextPatternRangeEndpoint_Start as START,
};

fn selected(pattern: &IUIAutomationTextPattern) -> Result<IUIAutomationTextRange, Reason> {
    unsafe {
        let ranges = pattern.GetSelection().map_err(|_| Reason::NoRange)?;
        if ranges.Length().ok() != Some(1) {
            return Err(Reason::NoRange);
        }
        ranges.GetElement(0).map_err(|_| Reason::NoRange)
    }
}

fn read(range: &IUIAutomationTextRange, limit: i32) -> Result<String, Reason> {
    let text = unsafe { range.GetText(limit + 1) }.map_err(|_| Reason::NoRange)?;
    if text.len() > limit as usize {
        return Err(Reason::NoRange);
    }
    String::from_utf16(&text).map_err(|_| Reason::NoRange)
}

fn moved(
    range: &IUIAutomationTextRange,
    left: i32,
    right: i32,
) -> Result<IUIAutomationTextRange, Reason> {
    unsafe {
        let copy = range.Clone().map_err(|_| Reason::NoRange)?;
        for (endpoint, distance) in [(START, -left), (END, right)] {
            if distance != 0
                && copy
                    .MoveEndpointByUnit(endpoint, TextUnit_Character, distance)
                    .ok()
                    != Some(distance)
            {
                return Err(Reason::NoRange);
            }
        }
        Ok(copy)
    }
}

fn same_range(first: &IUIAutomationTextRange, second: &IUIAutomationTextRange) -> bool {
    unsafe {
        [START, END]
            .into_iter()
            .all(|end| first.CompareEndpoints(end, second, end).ok() == Some(0))
    }
}

pub(super) struct Position {
    pub snapshot: Snapshot,
    pub native: Option<u32>,
    point: IUIAutomationTextRange,
}

impl Position {
    pub fn capture(field: &Field, limit: i32) -> Result<Self, Reason> {
        let point = selected(&field.pattern)?;
        unsafe {
            if point.CompareEndpoints(START, &point, END).ok() != Some(0) {
                return Err(Reason::NoRange);
            }
            field.writable(&point)?;
            if let Ok(pattern) = field
                .element
                .GetCurrentPatternAs::<IUIAutomationTextPattern2>(UIA_TextPattern2Id)
            {
                let mut active = Default::default();
                let caret = pattern
                    .GetCaretRange(&mut active)
                    .map_err(|_| Reason::NoRange)?;
                if !active.as_bool() || !same_range(&caret, &point) {
                    return Err(Reason::NoRange);
                }
            }
            let side = |endpoint, distance| {
                let part = point.Clone().map_err(|_| Reason::NoRange)?;
                let n = part
                    .MoveEndpointByUnit(endpoint, TextUnit_Character, distance)
                    .map_err(|_| Reason::NoRange)?;
                if n != distance {
                    let doc = field.pattern.DocumentRange().map_err(|_| Reason::NoRange)?;
                    if part.CompareEndpoints(endpoint, &doc, endpoint).ok() != Some(0) {
                        return Err(Reason::NoRange);
                    }
                }
                read(&part, limit)
            };
            let snapshot = Snapshot::new(side(START, -limit)?, &side(END, limit)?);
            let native = if field.native {
                let (start, end) = selection(field.hwnd)?;
                if start != end {
                    return Err(Reason::NoRange);
                }
                Some(start)
            } else {
                None
            };
            Ok(Self {
                snapshot,
                native,
                point,
            })
        }
    }

    pub fn check_caret(&self, field: &Field) -> Result<(), Reason> {
        if !same_range(&self.point, &selected(&field.pattern)?)
            || self
                .native
                .is_some_and(|pos| selection(field.hwnd) != Ok((pos, pos)))
        {
            return Err(Reason::StaleRequest);
        }
        Ok(())
    }

    pub fn matches(&self, other: &Self) -> bool {
        self.native == other.native
            && self.snapshot == other.snapshot
            && same_range(&self.point, &other.point)
    }

    pub fn word_range(&self, word: &Word, field: &Field) -> Result<IUIAutomationTextRange, Reason> {
        let count = word.text.encode_utf16().count();
        let range = moved(
            &self.point,
            (count - word.trailing) as i32,
            word.trailing as i32,
        )?;
        field.writable(&range)?;
        if read(&range, count as i32)? != word.text {
            return Err(Reason::StaleRequest);
        }
        Ok(range)
    }

    pub fn restore(&self, field: &Field, trailing: usize) -> Result<(), Reason> {
        if trailing == 0 {
            return Ok(());
        }
        let point = moved(&self.point, trailing as i32, 0)?;
        unsafe {
            point
                .MoveEndpointByRange(END, &point, START)
                .map_err(|_| Reason::NoRange)?;
        }
        if let Some(end) = self.native {
            let caret = end.checked_sub(trailing as u32).ok_or(Reason::NoRange)?;
            select(field.hwnd, caret, caret)?;
            if selection(field.hwnd)? != (caret, caret) {
                return Err(Reason::EditFailed(0));
            }
        } else {
            unsafe {
                point
                    .Select()
                    .map_err(|e| Reason::EditFailed(e.code().0 as u32))?;
            }
        }
        if !same_range(&point, &selected(&field.pattern)?) {
            return Err(Reason::EditFailed(0));
        }
        Ok(())
    }
}

// Some Word versions keep the replacement selected. Only collapse it
// when both endpoints and the new contents can still be confirmed.
pub(super) fn collapse_replaced(
    field: &Field,
    expected: &IUIAutomationTextRange,
    text: &str,
) -> Result<(), Reason> {
    let point = selected(&field.pattern)?;
    unsafe {
        if point.CompareEndpoints(START, &point, END).ok() != Some(0) {
            confirm_selection(field, expected, text)?;
            point
                .MoveEndpointByRange(START, &point, END)
                .map_err(|_| Reason::NoRange)?;
            point.Select().map_err(|_| Reason::EditFailed(0))?;
        }
    }
    Ok(())
}

pub(super) fn confirm_selection(
    field: &Field,
    expected: &IUIAutomationTextRange,
    original: &str,
) -> Result<(), Reason> {
    let actual = selected(&field.pattern)?;
    field.writable(&actual)?;
    if !same_range(expected, &actual)
        || read(&actual, original.encode_utf16().count() as i32)? != original
    {
        return Err(Reason::StaleRequest);
    }
    Ok(())
}

#[cfg(test)]
pub(super) fn scratch_text(ui: &IUIAutomation, hwnd: HWND, limit: i32) -> Option<String> {
    unsafe {
        let field = ui.GetFocusedElement().ok()?;
        check_scratch(&field, hwnd)?;
        let pattern: IUIAutomationTextPattern =
            field.GetCurrentPatternAs(UIA_TextPatternId).ok()?;
        read(&pattern.DocumentRange().ok()?, limit).ok()
    }
}

#[cfg(test)]
fn check_scratch(element: &IUIAutomationElement, hwnd: HWND) -> Option<()> {
    unsafe {
        (element.CurrentNativeWindowHandle().ok()? == hwnd
            && element.CurrentHasKeyboardFocus().ok()?.as_bool()
            && !element.CurrentIsPassword().ok()?.as_bool())
        .then_some(())
    }
}

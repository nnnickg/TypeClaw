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

// A ValuePattern setter replaces the entire value. Only use it when
// both document endpoints are exactly the already verified word.
pub(super) fn entire_word(
    field: &Field,
    word: &IUIAutomationTextRange,
    original: &str,
) -> Result<(), Reason> {
    let doc = unsafe { field.pattern.DocumentRange() }.map_err(|_| Reason::NoRange)?;
    if !same_range(&doc, word) || read(&doc, original.encode_utf16().count() as i32)? != original {
        return Err(Reason::NoRange);
    }
    field.writable(&doc)
}

pub(super) enum Observation {
    Caret(Position),
    Selected(String),
}

// Read one selection snapshot. A non-collapsed range is allowed only
// during the edit and only if it is the exact range we requested.
pub(super) fn observe(
    field: &Field,
    limit: i32,
    expected: &IUIAutomationTextRange,
) -> Result<Observation, Reason> {
    let point = selected(&field.pattern)?;
    if !collapsed(&point)? {
        if !same_range(expected, &point) {
            return Err(Reason::StaleRequest);
        }
        field.writable(&point)?;
        return Ok(Observation::Selected(read(&point, limit)?));
    }
    Position::from_point(field, limit, point).map(Observation::Caret)
}

fn collapsed(point: &IUIAutomationTextRange) -> Result<bool, Reason> {
    unsafe { point.CompareEndpoints(START, point, END) }
        .map(|n| n == 0)
        .map_err(|_| Reason::NoRange)
}

pub(super) struct Position {
    pub snapshot: Snapshot,
    pub native: Option<u32>,
    point: IUIAutomationTextRange,
}

impl Position {
    pub fn capture(field: &Field, limit: i32) -> Result<Self, Reason> {
        Self::from_point(field, limit, selected(&field.pattern)?)
    }

    fn from_point(
        field: &Field,
        limit: i32,
        point: IUIAutomationTextRange,
    ) -> Result<Self, Reason> {
        unsafe {
            if !collapsed(&point)? {
                return Err(Reason::NoRange);
            }
            field.writable(&point)?;
            if !field.native
                && let Ok(pattern) = field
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
        self.native == other.native && self.same_ui_position(other)
    }

    pub fn same_ui_position(&self, other: &Self) -> bool {
        self.snapshot == other.snapshot && self.at(&other.point)
    }

    pub fn at(&self, expected: &IUIAutomationTextRange) -> bool {
        same_range(&self.point, expected)
    }

    pub fn selection_ready(
        &self,
        field: &Field,
        expected: &IUIAutomationTextRange,
        original: &str,
    ) -> Result<Option<()>, Reason> {
        let actual = selected(&field.pattern)?;
        field.writable(&actual)?;
        if read(expected, original.encode_utf16().count() as i32)? != original {
            return Err(Reason::StaleRequest);
        }
        if same_range(expected, &actual) {
            return Ok(Some(()));
        }
        if self.at(&actual) && collapsed(&actual)? {
            return Ok(None);
        }
        Err(Reason::StaleRequest)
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

    pub fn restore_value(
        field: &Field,
        expected: &str,
        trailing: usize,
        current: impl FnOnce() -> Result<(), Reason>,
    ) -> Result<(), Reason> {
        let doc = unsafe { field.pattern.DocumentRange() }.map_err(|_| Reason::NoRange)?;
        field.writable(&doc)?;
        if read(&doc, expected.encode_utf16().count() as i32)? != expected {
            return Err(Reason::StaleRequest);
        }
        unsafe {
            doc.MoveEndpointByRange(START, &doc, END)
                .map_err(|_| Reason::NoRange)?;
            if trailing != 0 {
                if doc
                    .MoveEndpointByUnit(START, TextUnit_Character, -(trailing as i32))
                    .ok()
                    != Some(-(trailing as i32))
                {
                    return Err(Reason::NoRange);
                }
                doc.MoveEndpointByRange(END, &doc, START)
                    .map_err(|_| Reason::NoRange)?;
            }
            if !collapsed(&doc)? {
                return Err(Reason::NoRange);
            }
            current()?;
            doc.Select()
                .map_err(|e| Reason::EditFailed(e.code().0 as u32))
        }
    }

    pub fn restore_original(&self, field: &Field) -> Result<(), Reason> {
        field.writable(&self.point)?;
        if !collapsed(&self.point)? {
            return Err(Reason::StaleRequest);
        }
        unsafe { self.point.Select().map_err(|_| Reason::EditFailed(0)) }
    }

    pub fn restore(
        &self,
        field: &Field,
        trailing: usize,
    ) -> Result<IUIAutomationTextRange, Reason> {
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
        Ok(point)
    }
}

// Some Word versions keep the replacement selected. Only collapse it
// when both endpoints and the new contents can still be confirmed.
pub(super) fn collapse_replaced(
    field: &Field,
    expected: &IUIAutomationTextRange,
    text: &str,
) -> Result<(), Reason> {
    let point = confirm_selection(field, expected, text)?;
    unsafe {
        point
            .MoveEndpointByRange(START, &point, END)
            .map_err(|_| Reason::NoRange)?;
        point.Select().map_err(|_| Reason::EditFailed(0))
    }
}

pub(super) fn confirm_selection(
    field: &Field,
    expected: &IUIAutomationTextRange,
    original: &str,
) -> Result<IUIAutomationTextRange, Reason> {
    let actual = selected(&field.pattern)?;
    field.writable(&actual)?;
    if !same_range(expected, &actual)
        || read(&actual, original.encode_utf16().count() as i32)? != original
    {
        return Err(Reason::StaleRequest);
    }
    Ok(actual)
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

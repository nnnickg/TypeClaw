use super::*;
use typeclaw_core::edit::{Snapshot, Word};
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

fn compare(
    a: &IUIAutomationTextRange,
    left: TextPatternRangeEndpoint,
    b: &IUIAutomationTextRange,
    right: TextPatternRangeEndpoint,
) -> Result<i32, Reason> {
    unsafe { a.CompareEndpoints(left, b, right) }.map_err(|_| Reason::NoRange)
}

// Chromium may use two coordinates for the end of one editable block.
// Prove the exact intervening span is empty, including embedded objects.
fn verify_ends(
    field: &Field,
    first: &IUIAutomationTextRange,
    second: &IUIAutomationTextRange,
) -> Result<(), Reason> {
    let (earlier, later) = match compare(first, END, second, END)? {
        0 => return Ok(()),
        n if n < 0 => (first, second),
        _ => (second, first),
    };
    unsafe {
        let a = earlier.GetEnclosingElement().map_err(|_| Reason::NoRange)?;
        let b = later.GetEnclosingElement().map_err(|_| Reason::NoRange)?;
        let same_owner = field
            .ui
            .CompareElements(&a, &b)
            .map_err(|_| Reason::NoRange)?
            .as_bool();
        if !same_owner {
            return Err(Reason::NoRange);
        }
        let gap = earlier.Clone().map_err(|_| Reason::NoRange)?;
        gap.MoveEndpointByRange(START, earlier, END)
            .map_err(|_| Reason::NoRange)?;
        gap.MoveEndpointByRange(END, later, END)
            .map_err(|_| Reason::NoRange)?;
        if compare(&gap, START, earlier, END)? != 0 || compare(&gap, END, later, END)? != 0 {
            return Err(Reason::NoRange);
        }
        let children = gap
            .GetChildren()
            .and_then(|items| items.Length())
            .map_err(|_| Reason::NoRange)?;
        if children != 0 || !gap.GetText(1).map_err(|_| Reason::NoRange)?.is_empty() {
            return Err(Reason::NoRange);
        }
    }
    Ok(())
}

// A full move can still land in the next accessible block. Moving an
// endpoint may also move the other one, so verify both after clipping.
fn constrain_right(
    moved: i32,
    limit: i32,
    end: impl Fn() -> Result<i32, Reason>,
    clip: impl FnOnce() -> Result<(), Reason>,
    start: impl FnOnce() -> Result<i32, Reason>,
) -> Result<(), Reason> {
    let offset = end()?;
    if offset > 0 {
        clip()?;
        if end()? != 0 {
            return Err(Reason::NoRange);
        }
    } else if offset < 0 && moved != limit {
        return Err(Reason::NoRange);
    }
    (start()? == 0).then_some(()).ok_or(Reason::NoRange)
}

fn right_context(
    field: &Field,
    point: &IUIAutomationTextRange,
    limit: i32,
) -> Result<String, Reason> {
    unsafe {
        let doc = field.pattern.DocumentRange().map_err(|_| Reason::NoRange)?;
        match compare(point, END, &doc, END)? {
            0 => return Ok(String::new()),
            n if n > 0 => {
                verify_ends(field, point, &doc)?;
                return Ok(String::new());
            }
            _ => {}
        }
        let part = point.Clone().map_err(|_| Reason::NoRange)?;
        let moved = part
            .MoveEndpointByUnit(END, TextUnit_Character, limit)
            .map_err(|_| Reason::NoRange)?;
        constrain_right(
            moved,
            limit,
            || compare(&part, END, &doc, END),
            || {
                part.MoveEndpointByRange(END, &doc, END)
                    .map_err(|_| Reason::NoRange)
            },
            || compare(&part, START, point, START),
        )?;
        if compare(&part, END, point, END)? < 0 {
            return Err(Reason::NoRange);
        }
        read(&part, limit)
    }
}

// A ValuePattern on a document is not permission to flatten it. Only
// retain the plain textbox path for a single, childless formatting run.
pub(super) fn plain_word(
    field: &Field,
    word: &IUIAutomationTextRange,
    original: &str,
) -> Result<bool, Reason> {
    unsafe {
        if !field.value_writable
            || field.element.CurrentControlType().ok() != Some(UIA_EditControlTypeId)
        {
            return Ok(false);
        }
        match entire_word(field, word, original) {
            Err(Reason::NoRange) => return Ok(false),
            result => result?,
        }
        if word.GetChildren().and_then(|c| c.Length()).ok() != Some(0) {
            return Ok(false);
        }
        let run = word.Clone().map_err(|_| Reason::NoRange)?;
        Ok(run.ExpandToEnclosingUnit(TextUnit_Format).is_ok()
            && compare(&run, START, word, START)? <= 0
            && (compare(&run, END, word, END)? >= 0 || verify_ends(field, &run, word).is_ok()))
    }
}

pub(super) fn entire_word(
    field: &Field,
    word: &IUIAutomationTextRange,
    original: &str,
) -> Result<(), Reason> {
    let doc = unsafe { field.pattern.DocumentRange() }.map_err(|_| Reason::NoRange)?;
    let limit = original.encode_utf16().count() as i32;
    if compare(&doc, START, word, START)? != 0 {
        return Err(Reason::NoRange);
    }
    verify_ends(field, &doc, word)?;
    if read(&doc, limit)? != original || read(word, limit)? != original {
        return Err(Reason::NoRange);
    }
    field.writable(&doc)
}

// Only for post-write readback. Leave the provider's new selection alone.
pub(super) fn selected_completion(
    field: &Field,
    before: &Snapshot,
    replacement: &str,
    limit: i32,
) -> Result<bool, Reason> {
    if !before.at_unclipped_end(limit as usize) {
        return Ok(false);
    }
    let suffix = selected(&field.pattern)?;
    if collapsed(&suffix)? {
        return Ok(false);
    }
    let doc = unsafe { field.pattern.DocumentRange() }.map_err(|_| Reason::NoRange)?;
    if compare(&suffix, END, &doc, END)? != 0
        || compare(&suffix, START, &doc, START)? <= 0
        || unsafe { doc.GetChildren().and_then(|c| c.Length()) }.ok() != Some(0)
    {
        return Ok(false);
    }
    field.writable(&doc)?;
    if let Ok(pattern) = unsafe {
        field
            .element
            .GetCurrentPatternAs::<IUIAutomationTextPattern2>(UIA_TextPattern2Id)
    } {
        let mut active = Default::default();
        let caret = unsafe { pattern.GetCaretRange(&mut active) }.map_err(|_| Reason::NoRange)?;
        if !active.as_bool() || !collapsed(&caret)? || compare(&caret, START, &suffix, START)? != 0
        {
            return Ok(false);
        }
    }
    let extra = read(&suffix, limit - 1)?;
    let value = read(&doc, 2 * limit)?;
    if !value.ends_with(&extra)
        || !before.confirms_completion(replacement, &value, extra.encode_utf16().count())
    {
        return Ok(false);
    }
    let current = selected(&field.pattern)?;
    let fresh = unsafe { field.pattern.DocumentRange() }.map_err(|_| Reason::NoRange)?;
    if !same_range(&current, &suffix)
        || compare(&current, END, &fresh, END)? != 0
        || read(&current, limit - 1)? != extra
        || read(&fresh, 2 * limit)? != value
    {
        return Err(Reason::StaleRequest);
    }
    Ok(true)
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

pub(super) fn selection_collapsed(field: &Field) -> Result<bool, Reason> {
    collapsed(&selected(&field.pattern)?)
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

    fn validate_point(field: &Field, point: &IUIAutomationTextRange) -> Result<(), Reason> {
        unsafe {
            if !collapsed(point)? {
                return Err(Reason::SelectedRange);
            }
            field.writable(point)?;
            if !field.native
                && let Ok(pattern) = field
                    .element
                    .GetCurrentPatternAs::<IUIAutomationTextPattern2>(UIA_TextPattern2Id)
            {
                let mut active = Default::default();
                let caret = pattern
                    .GetCaretRange(&mut active)
                    .map_err(|_| Reason::NoRange)?;
                if !active.as_bool() || !same_range(&caret, point) {
                    return Err(Reason::NoRange);
                }
            }
        }
        Ok(())
    }

    // Once a plain field has been proven to contain just one word, use
    // document endpoints. A character move from a reset caret can reach
    // the preceding or following accessible block.
    pub fn capture_value(field: &Field, units: i32) -> Result<Self, Reason> {
        let point = selected(&field.pattern)?;
        Self::validate_point(field, &point)?;
        unsafe {
            let doc = field.pattern.DocumentRange().map_err(|_| Reason::NoRange)?;
            field.writable(&doc)?;
            let value = read(&doc, units)?;
            let caret = if compare(&point, START, &doc, START)? == 0 {
                0
            } else if compare(&point, END, &doc, END)? >= 0 {
                verify_ends(field, &point, &doc)?;
                value.len()
            } else {
                let prefix = doc.Clone().map_err(|_| Reason::NoRange)?;
                prefix
                    .MoveEndpointByRange(END, &point, START)
                    .map_err(|_| Reason::NoRange)?;
                if compare(&prefix, START, &doc, START)? != 0
                    || compare(&prefix, END, &point, START)? != 0
                {
                    return Err(Reason::NoRange);
                }
                let left = read(&prefix, units)?;
                if !value.starts_with(&left) {
                    return Err(Reason::NoRange);
                }
                left.len()
            };
            let pos = Self {
                snapshot: Snapshot::new(value[..caret].into(), &value[caret..]),
                native: None,
                point,
            };
            pos.check_caret(field)?;
            Ok(pos)
        }
    }

    fn from_point(
        field: &Field,
        limit: i32,
        point: IUIAutomationTextRange,
    ) -> Result<Self, Reason> {
        Self::validate_point(field, &point)?;
        unsafe {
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
            let right = if field.native || field.office.is_some() {
                side(END, limit)?
            } else {
                right_context(field, &point, limit)?
            };
            let snapshot = Snapshot::new(side(START, -limit)?, &right);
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

    pub fn still_at_point(&self, field: &Field) -> Result<bool, Reason> {
        Ok(same_range(&self.point, &selected(&field.pattern)?))
    }

    pub fn check_caret(&self, field: &Field) -> Result<(), Reason> {
        if !self.still_at_point(field)?
            || self
                .native
                .is_some_and(|pos| selection(field.hwnd) != Ok((pos, pos)))
        {
            return Err(Reason::StaleRequest);
        }
        Ok(())
    }

    pub fn follows(&self, previous: &Self) -> bool {
        if let Some(old) = previous.native {
            return self.native == old.checked_add(1);
        }
        moved(&previous.point, 0, 1)
            .is_ok_and(|range| compare(&range, END, &self.point, END) == Ok(0))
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
        use typeclaw_core::transaction::{Observation as State, classify};
        let at_target = same_range(expected, &actual);
        let prior = !at_target && self.at(&actual) && collapsed(&actual)?;
        // Both ranges contain the original word, as verified above.
        match classify(prior, at_target, true, true, || false) {
            State::Confirmed => Ok(Some(())),
            State::Pending => Ok(None),
            State::Invalid => Err(Reason::StaleRequest),
        }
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
        let units = expected.encode_utf16().count();
        if read(&doc, units as i32)? != expected {
            return Err(Reason::StaleRequest);
        }
        // Use the exact document start for interior offsets. A provider
        // may have two coordinates for the end of the same editable block.
        unsafe {
            if trailing != 0 {
                let offset = units.checked_sub(trailing).ok_or(Reason::NoRange)? as i32;
                let start = doc.Clone().map_err(|_| Reason::NoRange)?;
                doc.MoveEndpointByRange(END, &start, START)
                    .map_err(|_| Reason::NoRange)?;
                if offset != 0
                    && doc.MoveEndpointByUnit(END, TextUnit_Character, offset).ok() != Some(offset)
                {
                    return Err(Reason::NoRange);
                }
                if compare(&doc, START, &start, START)? != 0
                    || compare(&doc, END, &start, END)? >= 0
                    || !read(&doc, offset)?
                        .encode_utf16()
                        .eq(expected.encode_utf16().take(offset as usize))
                {
                    return Err(Reason::NoRange);
                }
            }
            doc.MoveEndpointByRange(START, &doc, END)
                .map_err(|_| Reason::NoRange)?;
            if !collapsed(&doc)? {
                return Err(Reason::NoRange);
            }
            current()?;
            doc.Select()
                .map_err(|e| Reason::EditFailed(e.code().0 as u32))
        }
    }

    pub fn restore_original(
        &self,
        field: &Field,
        check: impl FnOnce() -> Result<(), Reason>,
    ) -> Result<(), Reason> {
        field.writable(&self.point)?;
        if !collapsed(&self.point)? {
            return Err(Reason::StaleRequest);
        }
        check()?;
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

#[test]
fn successful_character_move_can_cross_the_document_end() {
    use std::cell::Cell;
    let check = |moved, initial, clipped, start| {
        let end = Cell::new(initial);
        let result = constrain_right(
            moved,
            8,
            || Ok(end.get()),
            || {
                end.set(clipped);
                Ok(())
            },
            || Ok(start),
        );
        (result, end.get())
    };
    assert_eq!(check(8, 4, 0, 0), (Ok(()), 0));
    assert_eq!(check(2, 1, 0, 0), (Ok(()), 0));
    assert_eq!(check(8, -2, 0, 0), (Ok(()), -2));
    assert_eq!(check(2, 0, 5, 0), (Ok(()), 0));
    for invalid in [
        check(8, 3, -1, 0),
        check(8, 3, 1, 0),
        check(8, 3, 0, 1),
        check(2, -2, 0, 0),
    ] {
        assert_eq!(invalid.0, Err(Reason::NoRange));
    }
}

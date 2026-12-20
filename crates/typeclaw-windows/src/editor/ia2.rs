//! Optional IAccessible2 range editing on the focused UIA element.
//! ABI slots through the last used method, in LinuxA11y/IAccessible2
//! api/AccessibleText.idl and api/AccessibleEditableText.idl order.
use super::*;
use std::ffi::c_void;
use typeclaw_core::edit::{Snapshot, Word};
use windows::{
    Win32::System::Com::IServiceProvider,
    core::{BSTR, GUID, HRESULT, IUnknown, IUnknown_Vtbl, Interface},
};

type Getter = unsafe extern "system" fn(*mut c_void, *mut i32) -> HRESULT;

#[repr(C)]
struct TextVtbl {
    base: IUnknown_Vtbl,
    add_selection_and_attributes: [usize; 2],
    caret: Getter,
    character_extents: usize,
    selections: Getter,
    point_and_selection: [usize; 2],
    text: unsafe extern "system" fn(*mut c_void, i32, i32, *mut BSTR) -> HRESULT,
    before_after_at_remove: [usize; 4],
    set_caret: unsafe extern "system" fn(*mut c_void, i32) -> HRESULT,
    set_selection: usize,
    count: Getter,
}

#[repr(C)]
struct EditableVtbl {
    base: IUnknown_Vtbl,
    copy_delete_insert_cut_paste: [usize; 5],
    replace: unsafe extern "system" fn(*mut c_void, i32, i32, *const BSTR) -> HRESULT,
}

#[repr(transparent)]
#[derive(Clone)]
struct Text(IUnknown);
unsafe impl Interface for Text {
    type Vtable = TextVtbl;
    const IID: GUID = GUID::from_u128(0x24fd2ffb_3aad_4a08_8335_a3ad89c0fb4b);
}

#[repr(transparent)]
#[derive(Clone)]
struct Editable(IUnknown);
unsafe impl Interface for Editable {
    type Vtable = EditableVtbl;
    const IID: GUID = GUID::from_u128(0xa59aa09a_7011_4b65_939d_32b1fb5547e3);
}

pub(super) struct Editor {
    text: Text,
    edit: Editable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Span {
    start: i32,
    end: i32,
    pub caret: i32,
    total: i32,
}

impl Span {
    fn new(caret: i32, total: i32, word: &Word) -> Result<Self, Reason> {
        let end = caret
            .checked_add(word.trailing as i32)
            .ok_or(Reason::NoRange)?;
        let width = word.text.encode_utf16().count() as i32;
        if caret < 0 || end > total || end < width || width == 0 {
            return Err(Reason::NoRange);
        }
        Ok(Self {
            start: end - width,
            end,
            caret,
            total,
        })
    }

    fn verify_delivery(
        self,
        caret: i32,
        total: i32,
        at_end: &Snapshot,
        old: &Word,
        new: &str,
    ) -> Result<i32, Reason> {
        if caret != self.start && caret != self.end && caret != self.caret {
            return Err(Reason::StaleRequest);
        }
        if total != self.total || !at_end.confirms(old, new) {
            return Err(Reason::EditFailed(0));
        }
        Ok(caret)
    }
}

// IA2 providers may expose their interfaces through IServiceProvider
// instead of direct QueryInterface on the MSAA proxy.
fn service<T: Interface>(acc: &IAccessible) -> Option<T> {
    const IA2: GUID = GUID::from_u128(0xe89f726e_c4f4_4c19_bb19_b647d7fa8478);
    if let Ok(value) = acc.cast() {
        return Some(value);
    }
    let provider: IServiceProvider = acc.cast().ok()?;
    unsafe {
        provider
            .QueryService(&IAccessible::IID)
            .or_else(|_| provider.QueryService(&IA2))
            .ok()
    }
}

// Native UIA providers may expose a Legacy pattern but no GetIAccessible.
// Resolve the focused MSAA object independently and prove it round-trips
// to this exact UIA element. Never authorize a window or simple child.
fn focused_accessible(field: &Field, trace: &mut Progress) -> Option<IAccessible> {
    use windows::Win32::System::Variant::{VT_DISPATCH, VT_I4};
    unsafe {
        trace.stage = Stage::RangeClient;
        let mut raw = std::ptr::null_mut();
        AccessibleObjectFromWindow(
            field.hwnd,
            OBJID_CLIENT.0 as u32,
            &IAccessible::IID,
            &mut raw,
        )
        .ok()?;
        if raw.is_null() {
            return None;
        }
        let client = IAccessible::from_raw(raw);
        trace.stage = Stage::RangeFocus;
        let focus = client.accFocus().ok()?;
        let data = &focus.Anonymous.Anonymous;
        let acc: IAccessible = match data.vt {
            VT_DISPATCH => data.Anonymous.pdispVal.as_ref()?.cast().ok()?,
            VT_I4 if data.Anonymous.lVal == 0 => client,
            _ => return None,
        };
        trace.stage = Stage::RangeBridge;
        // Query interface availability only. Do not call the provider's text
        // methods unless both identity checks below succeed.
        trace.ia2 = Some((
            service::<Text>(&acc).is_some(),
            service::<Editable>(&acc).is_some(),
        ));
        let element = field.ui.ElementFromIAccessible(&acc, 0).ok()?;
        trace.stage = Stage::RangeBridgeIdentity;
        field
            .ui
            .CompareElements(&field.element, &element)
            .ok()?
            .as_bool()
            .then_some(acc)
    }
}

impl Editor {
    pub fn focused(field: &Field, trace: &mut Progress) -> Result<Self, Reason> {
        unsafe {
            let legacy = field
                .element
                .GetCurrentPatternAs::<IUIAutomationLegacyIAccessiblePattern>(
                    UIA_LegacyIAccessiblePatternId,
                );
            let acc = if let Ok(legacy) = legacy {
                trace.stage = Stage::RangeSimpleChild;
                if legacy.CurrentChildId().ok() != Some(0) {
                    return Err(Reason::RangeEditUnavailable);
                }
                trace.bridge = Some("legacy_unavailable");
                legacy.GetIAccessible().ok()
            } else {
                trace.bridge = Some("no_legacy_pattern");
                None
            };
            let acc = if let Some(acc) = acc {
                trace.bridge = Some("legacy");
                acc
            } else {
                focused_accessible(field, trace).ok_or(Reason::RangeEditUnavailable)?
            };
            trace.stage = Stage::RangeText;
            let text: Text = service(&acc).ok_or(Reason::RangeEditUnavailable)?;
            trace.stage = Stage::RangeEditable;
            let edit: Editable = text
                .cast()
                .ok()
                .or_else(|| service(&acc))
                .ok_or(Reason::RangeEditUnavailable)?;
            // A service may return a related object. Never apply offsets from
            // the text object to an editable parent or another service.
            trace.stage = Stage::RangeIdentity;
            let owner = text
                .cast::<IUnknown>()
                .map_err(|_| Reason::ElementUnavailable)?;
            if owner
                != edit
                    .cast::<IUnknown>()
                    .map_err(|_| Reason::ElementUnavailable)?
                || owner
                    != acc
                        .cast::<IUnknown>()
                        .map_err(|_| Reason::ElementUnavailable)?
            {
                return Err(Reason::ElementChanged);
            }
            Ok(Self { text, edit })
        }
    }

    fn get(&self, getter: Getter) -> Result<i32, Reason> {
        let mut value = -1;
        let result = unsafe { getter(self.text.as_raw(), &mut value) };
        (result == S_OK && value >= 0)
            .then_some(value)
            .ok_or(Reason::NoRange)
    }

    fn read(&self, start: i32, end: i32) -> Result<String, Reason> {
        if start == end {
            return Ok(String::new());
        }
        let mut text = BSTR::new();
        let result =
            unsafe { (self.text.vtable().text)(self.text.as_raw(), start, end, &mut text) };
        if result != S_OK || text.len() != (end - start) as usize {
            return Err(Reason::NoRange);
        }
        String::from_utf16(&text).map_err(|_| Reason::NoRange)
    }

    fn sample(&self, caret: i32, total: i32, limit: i32) -> Result<Snapshot, Reason> {
        if caret > total {
            return Err(Reason::NoRange);
        }
        let left = self.read((caret - limit).max(0), caret)?;
        let right = self.read(caret, caret.saturating_add(limit).min(total))?;
        Ok(Snapshot::new(left, &right))
    }

    // Never infer absolute offsets from the length of a clipped UIA range.
    fn verify(&self, ui: &Snapshot, limit: i32) -> Result<(i32, i32), Reason> {
        let v = self.text.vtable();
        let caret = self.get(v.caret)?;
        let total = self.get(v.count)?;
        if &self.sample(caret, total, limit)? != ui || self.get(v.caret)? != caret {
            return Err(Reason::StaleRequest);
        }
        if self.get(v.selections)? != 0 {
            return Err(Reason::SelectedRange);
        }
        Ok((caret, total))
    }

    pub fn span(&self, ui: &Snapshot, word: &Word, limit: i32) -> Result<Span, Reason> {
        let (caret, total) = self.verify(ui, limit)?;
        let span = Span::new(caret, total, word)?;
        if self.read(span.start, span.end)? != word.text {
            return Err(Reason::StaleRequest);
        }
        Ok(span)
    }

    pub fn replace(&self, span: Span, replacement: &str) -> Result<(), Reason> {
        let text = BSTR::from(replacement);
        let status = unsafe {
            (self.edit.vtable().replace)(self.edit.as_raw(), span.start, span.end, &text)
        };
        (status == S_OK)
            .then_some(())
            .ok_or(Reason::EditFailed(status.0 as u32))
    }

    pub fn confirm(
        &self,
        ui: &Snapshot,
        span: Span,
        old: &Word,
        new: &str,
        limit: i32,
    ) -> Result<i32, Reason> {
        let (caret, total) = self.verify(ui, limit)?;
        let at_end = self.sample(span.end, total, limit)?;
        span.verify_delivery(caret, total, &at_end, old, new)
    }

    pub fn restore(&self, span: Span) -> Result<(), Reason> {
        let status = unsafe { (self.text.vtable().set_caret)(self.text.as_raw(), span.caret) };
        (status == S_OK)
            .then_some(())
            .ok_or(Reason::EditFailed(status.0 as u32))
    }
}

#[test]
fn mid_word_range_uses_provider_offsets_even_with_clipped_context() -> Result<(), Reason> {
    let sample = Snapshot::new("before por".into(), "t after");
    let word = sample.word(32).ok_or(Reason::NoRange)?;
    let span = Span::new(10, 17, &word)?;
    assert_eq!((span.start, span.end, span.caret), (7, 11, 10));
    let clipped = Span::new(110, 117, &word)?;
    assert_eq!((clipped.start, clipped.end), (107, 111));
    assert_eq!(Span::new(2, 17, &word), Err(Reason::NoRange));
    assert_eq!(Span::new(10, 10, &word), Err(Reason::NoRange));
    assert_eq!(Span::new(i32::MAX, i32::MAX, &word), Err(Reason::NoRange));
    Ok(())
}

#[test]
fn only_the_verified_word_may_change_before_restoring_the_caret() -> Result<(), Reason> {
    let sample = Snapshot::new("before por".into(), "t after");
    let word = sample.word(32).ok_or(Reason::NoRange)?;
    let span = Span::new(10, 17, &word)?;
    let new = "зщке";
    let after = Snapshot::new("before зщке".into(), " after");
    for caret in [7, 10, 11] {
        assert_eq!(
            span.verify_delivery(caret, 17, &after, &word, new),
            Ok(caret)
        );
    }
    for caret in [0, 8, 9, 12, 17] {
        assert_eq!(
            span.verify_delivery(caret, 17, &after, &word, new),
            Err(Reason::StaleRequest)
        );
    }
    for (total, other) in [
        (21, after),
        (17, Snapshot::new("before port".into(), " after")),
        (17, Snapshot::new("before зщке".into(), " other")),
        (17, Snapshot::new("BEFORE зщке".into(), " after")),
        (17, Snapshot::new("before ееее".into(), " after")),
    ] {
        assert_eq!(
            span.verify_delivery(11, total, &other, &word, new),
            Err(Reason::EditFailed(0))
        );
    }
    Ok(())
}

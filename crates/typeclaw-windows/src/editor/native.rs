//! A live EM_SETSEL is visible to the next physical key if the worker stalls.
//! Use an independent Text Object Model range, or leave the control untouched.
use super::*;
use typeclaw_core::edit::Word;
use windows::{
    Win32::UI::Controls::RichEdit::{ITextDocument, ITextRange},
    core::{BSTR, Interface},
};

pub(super) struct Range {
    range: ITextRange,
    start: i32,
    end: i32,
}

impl Range {
    pub fn open(hwnd: HWND, caret: u32, word: &Word) -> Result<Self, Reason> {
        let caret = i32::try_from(caret).map_err(|_| Reason::NoRange)?;
        let end = caret
            .checked_add(i32::try_from(word.trailing).map_err(|_| Reason::NoRange)?)
            .ok_or(Reason::NoRange)?;
        let width = i32::try_from(word.text.encode_utf16().count()).map_err(|_| Reason::NoRange)?;
        if end < width || width == 0 || word.trailing > width as usize {
            return Err(Reason::NoRange);
        }
        let start = end - width;
        let mut raw = std::ptr::null_mut();
        unsafe {
            AccessibleObjectFromWindow(
                hwnd,
                OBJID_NATIVEOM.0 as u32,
                &ITextDocument::IID,
                &mut raw,
            )
            .map_err(|_| Reason::RangeEditUnavailable)?;
            if raw.is_null() {
                return Err(Reason::RangeEditUnavailable);
            }
            let doc = ITextDocument::from_raw(raw);
            let range = doc
                .Range(start, end)
                .map_err(|_| Reason::RangeEditUnavailable)?;
            Ok(Self { range, start, end })
        }
    }

    // TOM can clamp endpoints. A moving range must still name exactly the
    // verified span, including when another copy of the word is adjacent.
    pub fn verify(&self, expected: &str) -> Result<(), Reason> {
        unsafe {
            if self.range.GetStart().ok() != Some(self.start)
                || self.range.GetEnd().ok() != Some(self.end)
                || !self.range.GetText().is_ok_and(|text| text == expected)
            {
                return Err(Reason::StaleRequest);
            }
        }
        Ok(())
    }

    pub fn at_boundary(&self, pos: u32) -> bool {
        pos == self.start as u32 || pos == self.end as u32
    }

    pub fn write(&self, text: &BSTR) -> Result<(), Reason> {
        unsafe { self.range.SetText(text) }.map_err(|e| Reason::EditFailed(e.code().0 as u32))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use typeclaw_core::edit::Snapshot;
    use windows::{
        Win32::{
            System::{Com::*, LibraryLoader::LoadLibraryW},
            UI::Controls::EM_UNDO,
        },
        core::{PCWSTR, w},
    };

    fn control(
        class: PCWSTR,
        test: impl FnOnce(HWND) -> windows::core::Result<()>,
    ) -> windows::core::Result<()> {
        unsafe {
            CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
            let hwnd = CreateWindowExW(
                Default::default(),
                class,
                w!("port"),
                WS_POPUP,
                0,
                0,
                240,
                25,
                None,
                None,
                None,
                None,
            )?;
            let result = test(hwnd);
            DestroyWindow(hwnd)?;
            CoUninitialize();
            result
        }
    }

    fn text(hwnd: HWND) -> String {
        let mut buf = [0; 64];
        let n = unsafe { GetWindowTextW(hwnd, &mut buf) };
        String::from_utf16_lossy(&buf[..n as usize])
    }

    #[test]
    fn unsupported_edit_never_exposes_a_selection_to_the_next_key() -> windows::core::Result<()> {
        control(w!("EDIT"), |hwnd| {
            assert_eq!(set_caret(hwnd, 4), Ok(()));
            let snapshot = Snapshot::new("port".into(), "");
            let word = snapshot.word(32).ok_or(E_FAIL)?;
            assert!(matches!(
                Range::open(hwnd, 4, &word),
                Err(Reason::RangeEditUnavailable)
            ));
            assert_eq!(selection(hwnd), Ok((4, 4)));
            unsafe { SendMessageW(hwnd, WM_CHAR, Some(WPARAM(b'x' as usize)), Some(LPARAM(1))) };
            assert_eq!(text(hwnd), "portx");
            assert_eq!(selection(hwnd), Ok((5, 5)));
            Ok(())
        })
    }

    #[test]
    fn independent_rich_edit_range_preserves_input_and_undo() -> windows::core::Result<()> {
        let _library = unsafe { LoadLibraryW(w!("Msftedit.dll"))? };
        control(w!("RICHEDIT50W"), |hwnd| unsafe {
            assert_eq!(set_caret(hwnd, 4), Ok(()));
            let snapshot = Snapshot::new("port".into(), "");
            let word = snapshot.word(32).ok_or(E_FAIL)?;
            let pending = Range::open(hwnd, 4, &word).map_err(|_| E_FAIL)?;
            assert_eq!(pending.verify("port"), Ok(()));
            assert_eq!(selection(hwnd), Ok((4, 4)));
            SendMessageW(hwnd, WM_CHAR, Some(WPARAM(b'x' as usize)), Some(LPARAM(1)));
            drop(pending);
            assert_eq!(text(hwnd), "portx");
            assert_eq!(selection(hwnd), Ok((5, 5)));
            for (left, right, expected) in [
                ("prefix port", " suffix", "prefix зщке suffix"),
                ("prefix po", "rt suffix", "prefix зщке suffix"),
                ("port po", "rt", "port зщке"),
            ] {
                let before = format!("{left}{right}");
                assert!(SetWindowTextW(hwnd, &windows::core::HSTRING::from(&before)).is_ok());
                let caret = left.len() as u32;
                assert_eq!(set_caret(hwnd, caret), Ok(()));
                let sample = Snapshot::new(left.into(), right);
                let word = sample.word(32).ok_or(E_FAIL)?;
                let range = Range::open(hwnd, caret, &word).map_err(|_| E_FAIL)?;
                assert_eq!(range.verify("wrong"), Err(Reason::StaleRequest));
                assert_eq!(range.verify("port"), Ok(()));
                assert_eq!(selection(hwnd), Ok((caret, caret)));
                assert_eq!(range.write(&BSTR::from("зщке")), Ok(()));
                assert_eq!(text(hwnd), expected);
                SendMessageW(hwnd, EM_UNDO, None, None);
                assert_eq!(text(hwnd), before);
            }

            // Preserve manual narrowing at punctuation and inside identifiers.
            let (mut engine, pair) = super::super::tests::fixture().map_err(|_| E_FAIL)?;
            for (before, caret, original, expected) in [
                ("ghsdbn,ghsdbn", 11, "ghsdbn", "ghsdbn,привіт"),
                (
                    "#[derive(Debug, PartialEq, Eq)]",
                    20,
                    "PartialEq",
                    "#[derive(Debug, ЗфкешфдУй, Eq)]",
                ),
            ] {
                SetWindowTextW(hwnd, &windows::core::HSTRING::from(before))?;
                assert_eq!(set_caret(hwnd, caret), Ok(()));
                let mut typing = Typing::default();
                typing.bind(&mut engine, 1, Some(pair.clone()));
                typing.observe(&mut engine, Action::Arm);
                typing.observe(&mut engine, Action::Manual);
                let (left, right) = before.split_at(caret as usize);
                let sample = Snapshot::new(left.into(), right);
                let word = typing
                    .prepare(&engine, &sample, false)
                    .map_err(|_| E_FAIL)?;
                assert_eq!(word.text, original);
                let plan = typing.submit().ok_or(E_FAIL)?;
                let range = Range::open(hwnd, caret, &word).map_err(|_| E_FAIL)?;
                assert_eq!(range.verify(word.text), Ok(()));
                assert_eq!(selection(hwnd), Ok((caret, caret)));
                assert_eq!(range.write(&BSTR::from(plan.text.as_str())), Ok(()));
                assert_eq!(text(hwnd), expected);
                SendMessageW(hwnd, EM_UNDO, None, None);
                assert_eq!(text(hwnd), before);
            }
            Ok(())
        })
    }
}

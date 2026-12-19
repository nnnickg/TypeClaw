use crate::{
    correction::{Correction, correction},
    diagnostics::Reason,
    host::Request,
    layouts::Layouts,
};
use std::path::Path;
use typeclaw_core::Engine;
use typeclaw_host_config::{HostSurfaceFactsView, ResolvedHostConfig};
use windows::{
    Win32::{
        Foundation::*,
        System::Threading::*,
        UI::{
            Accessibility::*,
            Controls::{EM_GETPASSWORDCHAR, EM_GETSEL, EM_REPLACESEL, EM_SETSEL},
            Input::KeyboardAndMouse::GetKeyboardLayout,
            WindowsAndMessaging::*,
        },
    },
    core::PWSTR,
};

fn executable(pid: u32) -> Option<String> {
    let mut path = [0; 1024];
    let mut len = path.len() as u32;
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let result = QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_WIN32,
            PWSTR(path.as_mut_ptr()),
            &mut len,
        );
        let _ = CloseHandle(handle);
        result.ok()?;
    }
    let path = String::from_utf16(&path[..len as usize]).ok()?;
    Some(Path::new(&path).file_name()?.to_str()?.to_ascii_lowercase())
}

pub fn check_native(hwnd: HWND) -> Option<()> {
    let mut name = [0; 64];
    unsafe {
        let n = GetClassNameW(hwnd, &mut name);
        let mut ascii = [0; 64];
        for (dest, &unit) in ascii.iter_mut().zip(&name[..n as usize]) {
            *dest = u8::try_from(unit).ok()?.to_ascii_lowercase();
        }
        let class = std::str::from_utf8(&ascii[..n as usize]).ok()?;
        if !matches!(
            class,
            "edit" | "richedit20w" | "richedit50w" | "richeditd2dpt" | "richeditd2d"
        ) {
            return None;
        }
        let style = GetWindowLongW(hwnd, GWL_STYLE);
        if style == 0
            || style & (ES_PASSWORD | ES_READONLY) != 0
            || !IsWindowUnicode(hwnd).as_bool()
        {
            return None;
        }
    }
    Some(())
}

fn editable(hwnd: HWND) -> Option<()> {
    check_native(hwnd)?;
    unsafe {
        let mut password = 0;
        let result = SendMessageTimeoutW(
            hwnd,
            EM_GETPASSWORDCHAR,
            WPARAM(0),
            LPARAM(0),
            SMTO_ABORTIFHUNG,
            50,
            Some(&mut password),
        );
        (result.0 != 0 && password == 0).then_some(())
    }
}

pub fn verified_field(ui: &IUIAutomation, hwnd: HWND) -> Option<IUIAutomationElement> {
    editable(hwnd)?;
    unsafe {
        let field = ui.GetFocusedElement().ok()?;
        if field.CurrentNativeWindowHandle().ok()? != hwnd
            || !field.CurrentHasKeyboardFocus().ok()?.as_bool()
            || field.CurrentIsPassword().ok()?.as_bool()
            || !field.CurrentIsEnabled().ok()?.as_bool()
            || ![UIA_EditControlTypeId, UIA_DocumentControlTypeId]
                .contains(&field.CurrentControlType().ok()?)
        {
            return None;
        }
        Some(field)
    }
}

fn caret(ui: &IUIAutomation, hwnd: HWND, limit: i32) -> Option<String> {
    let field = verified_field(ui, hwnd)?;
    unsafe {
        let pattern: IUIAutomationTextPattern =
            field.GetCurrentPatternAs(UIA_TextPatternId).ok()?;
        let ranges = pattern.GetSelection().ok()?;
        if ranges.Length().ok()? != 1 {
            return None;
        }
        let range = ranges.GetElement(0).ok()?;
        let start = TextPatternRangeEndpoint_Start;
        let end = TextPatternRangeEndpoint_End;
        if range.CompareEndpoints(start, &range, end).ok()? != 0 {
            return None;
        }
        // Do not rewrite the prefix of an existing word when editing mid-token.
        let following = range.Clone().ok()?;
        if following
            .MoveEndpointByUnit(end, TextUnit_Character, 1)
            .ok()?
            > 0
        {
            let next = following.GetText(2).ok()?;
            if !String::from_utf16(&next)
                .ok()?
                .starts_with(char::is_whitespace)
            {
                return None;
            }
        }
        range
            .MoveEndpointByUnit(start, TextUnit_Character, -limit)
            .ok()?;
        let text = range.GetText(limit + 1).ok()?;
        if text.len() > limit as usize {
            return None;
        }
        String::from_utf16(&text).ok()
    }
}

// These edit messages are below WM_USER. Windows marshals the buffers to the
// target process. A timeout is ambiguous, so never retry a write.
unsafe fn edit_message(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> Result<(), Reason> {
    unsafe { SetLastError(ERROR_SUCCESS) };
    let sent =
        unsafe { SendMessageTimeoutW(hwnd, msg, w, l, SMTO_ABORTIFHUNG | SMTO_BLOCK, 100, None) };
    if sent.0 == 0 {
        return Err(Reason::EditFailed(unsafe { GetLastError().0 }));
    }
    Ok(())
}

fn selection(hwnd: HWND) -> Result<(u32, u32), Reason> {
    // The packed return value truncates positions in documents over 64K.
    let mut start = u32::MAX;
    let mut end = u32::MAX;
    unsafe {
        edit_message(
            hwnd,
            EM_GETSEL,
            WPARAM(&raw mut start as usize),
            LPARAM(&raw mut end as isize),
        )?;
    }
    (start <= end && end <= i32::MAX as u32)
        .then_some((start, end))
        .ok_or(Reason::EditFailed(0))
}

fn select(hwnd: HWND, start: u32, end: u32) -> Result<(), Reason> {
    unsafe {
        edit_message(
            hwnd,
            EM_SETSEL,
            WPARAM(start as usize),
            LPARAM(end as isize),
        )
    }
}

fn replace(
    hwnd: HWND,
    end: u32,
    plan: &Correction,
    mut current: impl FnMut() -> Result<(), Reason>,
) -> Result<(), Reason> {
    let start = u32::try_from(plan.delete)
        .ok()
        .and_then(|n| end.checked_sub(n))
        .ok_or(Reason::EditFailed(0))?;
    let text: Vec<u16> = plan.text.encode_utf16().chain([0]).collect();
    if text.len() != plan.delete + 1 || text[..plan.delete].contains(&0) {
        return Err(Reason::EditFailed(0));
    }
    editable(hwnd).ok_or(Reason::EditorRejected)?;
    if selection(hwnd)? != (end, end) {
        return Err(Reason::StaleRequest);
    }
    current()?;
    select(hwnd, start, end)?;
    if selection(hwnd)? != (start, end) {
        return Err(Reason::EditFailed(0));
    }
    if let Err(reason) = current() {
        select(hwnd, end, end)?;
        return Err(reason);
    }
    // One undoable edit, addressed to the verified control. No VK_PACKET queue.
    unsafe {
        edit_message(
            hwnd,
            EM_REPLACESEL,
            WPARAM(1),
            LPARAM(text.as_ptr() as isize),
        )?;
    }
    (selection(hwnd)? == (end, end))
        .then_some(())
        .ok_or(Reason::EditFailed(0))
}

pub fn apply(
    request: &Request,
    ui: &IUIAutomation,
    config: &ResolvedHostConfig,
    layouts: &mut Layouts,
    engine: &mut Engine,
    strokes: &[typeclaw_core::sources::Stroke],
) -> Result<usize, Reason> {
    let hwnd = request.current()?;
    let mut pid = 0;
    let thread = unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    if thread == 0 {
        return Err(Reason::EditorRejected);
    }
    let active = || unsafe { GetKeyboardLayout(thread).0 as usize };
    let initial = active();
    if initial != request.hkl {
        return Err(Reason::StaleRequest);
    }
    if !layouts
        .sources
        .installed
        .iter()
        .any(|s| s.id == initial as u64)
    {
        return Err(Reason::UnsupportedHkl(initial));
    }
    let exe = executable(pid).ok_or(Reason::EditorRejected)?;
    if matches!(
        exe.as_str(),
        "windowsterminal.exe"
            | "conhost.exe"
            | "openconsole.exe"
            | "mintty.exe"
            | "wezterm-gui.exe"
            | "alacritty.exe"
            | "putty.exe"
    ) {
        return Err(Reason::EditorRejected);
    }
    let policy = config.resolve_input_policy_view(&HostSurfaceFactsView {
        bundle_id: Some(&exe),
        ..Default::default()
    });
    if policy.disable_manual_switch
        || (request.typed.is_some() && policy.disable_automatic_processing)
    {
        return Err(Reason::EditorRejected);
    }
    let limit = config.engine.max_token_len as i32 + 1;
    let before = caret(ui, hwnd, limit).ok_or(Reason::EditorRejected)?;
    let context = ((pid as u64) << 32) | hwnd.0 as u32 as u64;
    let pair = layouts
        .sources
        .resolve(context, initial as u64, [0, 0])
        .ok_or(Reason::NoCorrectionPlan(initial))?;
    let result = correction(engine, &pair, &before, strokes, request.typed.is_some());
    engine.reset_layout(pair.active.layout);
    let plan = result.ok_or(Reason::NoCorrectionPlan(initial))?;
    let (start, end) = selection(hwnd)?;
    if start != end {
        return Err(Reason::EditorRejected);
    }
    let current = || {
        request.current()?;
        if !layouts.unchanged() {
            return Err(Reason::StaleRequest);
        }
        Ok(())
    };
    if caret(ui, request.current()?, limit).ok_or(Reason::EditorRejected)? != before {
        return Err(Reason::StaleRequest);
    }
    current()?;
    if plan.delete != 0 {
        replace(hwnd, end, &plan, current)?;
        let after = caret(ui, request.current()?, limit).ok_or(Reason::EditorRejected)?;
        let prefix = after
            .strip_suffix(&plan.text)
            .ok_or(Reason::EditFailed(0))?;
        if before
            .strip_prefix(prefix)
            .ok_or(Reason::EditFailed(0))?
            .encode_utf16()
            .count()
            != plan.delete
        {
            return Err(Reason::EditFailed(0));
        }
    }
    current()?;
    debug_assert_eq!(plan.target, pair.target.layout);
    let target = pair.target.id as usize;
    unsafe {
        PostMessageW(
            Some(hwnd),
            WM_INPUTLANGCHANGEREQUEST,
            WPARAM(0),
            LPARAM(target as isize),
        )
        .map_err(|e| Reason::LayoutRequestFailed(target, e.code().0 as u32))?;
    }
    Ok(target)
}

#[cfg(test)]
mod tests {
    use super::*;
    use typeclaw_core::Layout;
    use windows::core::w;

    #[test]
    fn native_control_policy() -> windows::core::Result<()> {
        for (class, style, allowed) in [
            (w!("EDIT"), 0, true),
            (w!("EDIT"), ES_PASSWORD, false),
            (w!("EDIT"), ES_READONLY, false),
            (w!("STATIC"), 0, false),
        ] {
            unsafe {
                let hwnd = CreateWindowExW(
                    Default::default(),
                    class,
                    w!(""),
                    WS_POPUP | WINDOW_STYLE(style as u32),
                    0,
                    0,
                    100,
                    25,
                    None,
                    None,
                    None,
                    None,
                )?;
                let accepted = editable(hwnd).is_some();
                DestroyWindow(hwnd)?;
                assert_eq!(accepted, allowed);
            }
        }
        Ok(())
    }

    #[test]
    fn replaces_only_the_verified_range_and_supports_undo() -> windows::core::Result<()> {
        use windows::Win32::UI::Controls::EM_UNDO;
        unsafe {
            let hwnd = CreateWindowExW(
                Default::default(),
                w!("EDIT"),
                w!("prefix port suffix"),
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
            let plan = Correction {
                target: Layout::Secondary,
                delete: 4,
                text: "зщке".into(),
            };
            assert!(select(hwnd, 11, 11).is_ok());
            assert_eq!(
                replace(hwnd, 3, &plan, || Ok(())),
                Err(Reason::EditFailed(0))
            );
            assert_eq!(
                replace(hwnd, 10, &plan, || Ok(())),
                Err(Reason::StaleRequest)
            );
            let mut checks = 0;
            assert_eq!(
                replace(hwnd, 11, &plan, || {
                    checks += 1;
                    (checks == 1).then_some(()).ok_or(Reason::FocusChanged)
                }),
                Err(Reason::FocusChanged)
            );
            assert_eq!(selection(hwnd), Ok((11, 11)));
            assert!(replace(hwnd, 11, &plan, || Ok(())).is_ok());
            let read = || {
                let mut buf = [0; 64];
                let len = GetWindowTextW(hwnd, &mut buf);
                String::from_utf16_lossy(&buf[..len as usize])
            };
            assert_eq!(read(), "prefix зщке suffix");
            SendMessageW(hwnd, EM_UNDO, None, None);
            assert_eq!(read(), "prefix port suffix");
            DestroyWindow(hwnd)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod physical;

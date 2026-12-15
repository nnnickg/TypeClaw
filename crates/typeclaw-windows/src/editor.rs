use crate::{
    correction::{Correction, correction},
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
            Accessibility::*, Controls::EM_GETPASSWORDCHAR, Input::KeyboardAndMouse::*,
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

fn caret(ui: &IUIAutomation, hwnd: HWND, limit: i32) -> Option<String> {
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

fn replacement(plan: &Correction) -> Vec<INPUT> {
    let mut inputs = Vec::with_capacity(plan.delete * 4);
    let mut pair = |vk, scan, flags| {
        for extra in [KEYBD_EVENT_FLAGS(0), KEYEVENTF_KEYUP] {
            inputs.push(INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: vk,
                        wScan: scan,
                        dwFlags: flags | extra,
                        ..Default::default()
                    },
                },
            });
        }
    };
    for _ in 0..plan.delete {
        pair(VK_BACK, 0, KEYBD_EVENT_FLAGS(0));
    }
    for unit in plan.text.encode_utf16() {
        pair(VIRTUAL_KEY(0), unit, KEYEVENTF_UNICODE);
    }
    inputs
}

pub fn apply(
    request: &Request,
    ui: &IUIAutomation,
    config: &ResolvedHostConfig,
    layouts: &Layouts,
    engine: &mut Engine,
) -> Option<()> {
    let hwnd = request.current()?;
    let mut pid = 0;
    let thread = unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    if thread == 0 {
        return None;
    }
    let layout = layouts.active(thread)?;
    let exe = executable(pid)?;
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
        return None;
    }
    let policy = config.resolve_input_policy_view(&HostSurfaceFactsView {
        bundle_id: Some(&exe),
        ..Default::default()
    });
    if policy.disable_manual_switch
        || (request.typed.is_some() && policy.disable_automatic_processing)
    {
        return None;
    }
    let limit = config.engine.max_token_len as i32 + 1;
    let before = caret(ui, hwnd, limit)?;
    let result = correction(engine, layout, &before, request.typed);
    engine.reset_layout(layout);
    let plan = result?;
    let inputs = replacement(&plan);
    if caret(ui, request.current()?, limit)? != before || layouts.active(thread)? != layout {
        return None;
    }
    request.current()?;
    unsafe {
        if !inputs.is_empty()
            && SendInput(&inputs, size_of::<INPUT>() as i32) != inputs.len() as u32
        {
            return None;
        }
        PostMessageW(
            Some(hwnd),
            WM_INPUTLANGCHANGEREQUEST,
            WPARAM(0),
            LPARAM(layouts.handle(plan.target).0 as isize),
        )
        .ok()?;
    }
    Some(())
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
    fn input_batch_has_balanced_backspaces_and_unicode() {
        let inputs = replacement(&Correction {
            target: Layout::Secondary,
            delete: 2,
            text: "яі".into(),
        });
        assert_eq!(inputs.len(), 8);
        for (i, pair) in inputs.as_chunks::<2>().0.iter().enumerate() {
            let (down, up) = unsafe { (pair[0].Anonymous.ki, pair[1].Anonymous.ki) };
            assert_eq!(up.dwFlags, down.dwFlags | KEYEVENTF_KEYUP);
            assert_eq!(down.wScan, up.wScan);
            assert_eq!(down.wVk, up.wVk);
            if i < 2 {
                assert_eq!(down.wVk, VK_BACK);
            } else {
                assert_eq!(down.dwFlags, KEYEVENTF_UNICODE);
                assert_eq!(down.wScan, ['я', 'і'][i - 2] as u16);
            }
        }
    }
}

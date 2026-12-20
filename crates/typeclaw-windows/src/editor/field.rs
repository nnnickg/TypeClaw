use super::*;
use windows::{
    Win32::{
        Security::{GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation},
        System::Variant::{VARIANT, VT_BOOL},
        UI::Input::{
            Ime::{ImmGetIMEFileNameW, ImmIsIME},
            KeyboardAndMouse::HKL,
        },
    },
    core::{Interface, Owned},
};

// Some plain keyboard profiles return TRUE from ImmIsIME. Only the
// exact handles confirmed without an IMM module qualify for this exception.
fn reject_imm(id: usize, flagged: bool, has_module: bool) -> bool {
    flagged && (has_module || !matches!(id, 0x0409_0409 | 0x0409_1009 | 0x0419_0419))
}

#[test]
fn only_confirmed_module_free_handles_can_override_an_imm_flag() {
    for id in [0x0409_0409, 0x0409_1009, 0x0419_0419] {
        assert!(!reject_imm(id, true, false));
        assert!(reject_imm(id, true, true));
    }
    for id in [0, 0x0409_0809, 0xe001_0409, 0x1_0409_0409] {
        assert!(reject_imm(id, true, false));
        assert!(reject_imm(id, true, true));
        assert!(!reject_imm(id, false, false));
    }
}

pub(super) fn executable(pid: u32) -> Option<String> {
    unsafe {
        let process = Owned::new(OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?);
        let mut protection = PROCESS_PROTECTION_LEVEL_INFORMATION::default();
        GetProcessInformation(
            *process,
            ProcessProtectionLevelInfo,
            (&raw mut protection).cast(),
            size_of_val(&protection) as u32,
        )
        .ok()?;
        if protection.ProtectionLevel != PROTECTION_LEVEL_NONE {
            return None;
        }
        let mut token = HANDLE::default();
        OpenProcessToken(*process, TOKEN_QUERY, &mut token).ok()?;
        let token = Owned::new(token);
        let mut elevation = TOKEN_ELEVATION::default();
        let mut bytes = 0;
        GetTokenInformation(
            *token,
            TokenElevation,
            Some((&raw mut elevation).cast()),
            size_of_val(&elevation) as u32,
            &mut bytes,
        )
        .ok()?;
        if elevation.TokenIsElevated != 0 {
            return None;
        }
        let mut path = [0; 1024];
        let mut len = path.len() as u32;
        QueryFullProcessImageNameW(
            *process,
            PROCESS_NAME_WIN32,
            PWSTR(path.as_mut_ptr()),
            &mut len,
        )
        .ok()?;
        let path = String::from_utf16(&path[..len as usize]).ok()?;
        Some(Path::new(&path).file_name()?.to_str()?.to_ascii_lowercase())
    }
}

pub(super) fn boolean(value: VARIANT) -> Option<bool> {
    // VariantToBoolean would also coerce a missing attribute to false.
    if unsafe { value.Anonymous.Anonymous.vt } != VT_BOOL {
        return None;
    }
    bool::try_from(&value).ok()
}

fn composing(element: &IUIAutomationElement) -> Option<bool> {
    unsafe {
        if !boolean(
            element
                .GetCurrentPropertyValue(UIA_IsTextEditPatternAvailablePropertyId)
                .ok()?,
        )? {
            return Some(false);
        }
        let edit: IUIAutomationTextEditPattern =
            element.GetCurrentPatternAs(UIA_TextEditPatternId).ok()?;
        // S_OK + null is a successful "no composition". The generated method
        // collapses that case and a failed RPC into the same Result variant.
        let mut raw = std::ptr::null_mut();
        let result = (edit.vtable().GetActiveComposition)(edit.as_raw(), &mut raw);
        result.ok().ok()?;
        if raw.is_null() {
            return Some(false);
        }
        drop(IUIAutomationTextRange::from_raw(raw));
        Some(true)
    }
}

// Some accessibility providers expose focus before publishing text ranges.
// Ask UIA for the window provider, but never edit the window or an ancestor
// as a substitute for the original focused element.
fn delayed_pattern(
    ui: &IUIAutomation,
    hwnd: HWND,
    element: &IUIAutomationElement,
    request: &Request,
) -> Result<IUIAutomationTextPattern, Reason> {
    unsafe {
        let role = element.CurrentControlType().map_err(|_| Reason::NoRange)?;
        if ![UIA_EditControlTypeId, UIA_DocumentControlTypeId].contains(&role) {
            return Err(Reason::NoRange);
        }
        // A newer letter in this field can supersede the write, but
        // discovery still needs to account for the start of the word.
        request.same_context()?;
        let _provider = ui.ElementFromHandle(hwnd).map_err(|_| Reason::NoRange)?;
        crate::readback::wait(
            Reason::NoRange,
            || {
                request.same_context()?;
                let now = ui.GetFocusedElement().map_err(|_| Reason::FocusChanged)?;
                if !ui
                    .CompareElements(element, &now)
                    .map_err(|_| Reason::FocusChanged)?
                    .as_bool()
                {
                    return Err(Reason::FocusChanged);
                }
                check_focus(&now)?;
                let available = now
                    .GetCurrentPropertyValue(UIA_IsTextPatternAvailablePropertyId)
                    .ok()
                    .and_then(boolean)
                    .ok_or(Reason::NoRange)?;
                if !available {
                    return Ok(None);
                }
                now.GetCurrentPatternAs(UIA_TextPatternId)
                    .map(Some)
                    .map_err(|_| Reason::NoRange)
            },
            std::thread::sleep,
        )
    }
}

pub(super) struct Field {
    pub element: IUIAutomationElement,
    pub hwnd: HWND,
    pub thread: u32,
    pub native: bool,
    pub office: Option<office::Window>,
    pub automatic: bool,
    pub pattern: IUIAutomationTextPattern,
    value_writable: bool,
}

impl Field {
    pub fn discover(
        ui: &IUIAutomation,
        hwnd: HWND,
        request: &Request,
        config: &ResolvedHostConfig,
        contexts: &mut Contexts,
        trace: &mut Progress,
    ) -> Result<Self, Reason> {
        unsafe {
            let mut pid = 0;
            let thread = GetWindowThreadProcessId(hwnd, Some(&mut pid));
            if thread == 0 {
                return Err(Reason::FocusChanged);
            }
            trace.stage = Stage::InputMethod;
            let hkl = HKL(request.hkl as *mut _);
            let flagged = ImmIsIME(hkl).as_bool();
            if reject_imm(
                request.hkl,
                flagged,
                flagged && ImmGetIMEFileNameW(hkl, None) != 0,
            ) {
                return Err(Reason::Composition);
            }
            trace.stage = Stage::ProcessPolicy;
            let exe = executable(pid).ok_or(Reason::Protected)?;
            if matches!(
                exe.as_str(),
                "windowsterminal.exe"
                    | "conhost.exe"
                    | "openconsole.exe"
                    | "mintty.exe"
                    | "wezterm-gui.exe"
                    | "alacritty.exe"
                    | "putty.exe"
                    | "cmd.exe"
                    | "pwsh.exe"
                    | "powershell.exe"
                    | "conemu64.exe"
                    | "wt.exe"
                    | "wezterm.exe"
                    | "hyper.exe"
                    | "tabby.exe"
                    | "wsl.exe"
                    | "rio.exe"
            ) {
                return Err(Reason::Excluded);
            }
            let mut policy = config.resolve_input_policy_view(&HostSurfaceFactsView {
                bundle_id: Some(&exe),
                ..Default::default()
            });
            if policy.disable_manual_switch {
                return Err(Reason::Excluded);
            }
            if !IsWindowUnicode(hwnd).as_bool() {
                return Err(Reason::EditorRejected);
            }
            let native = native_class(hwnd).ok_or(Reason::EditorRejected)?;
            if native {
                editable(hwnd).ok_or(Reason::Protected)?;
            }
            trace.stage = Stage::FocusedElement;
            trace.route = if native { Route::Native } else { Route::Uia };
            let element = ui.GetFocusedElement().map_err(|_| Reason::FocusChanged)?;
            trace.stage = Stage::FieldSafety;
            check_focus(&element)?;
            trace.stage = Stage::OwnerPolicy;
            let owner = element.CurrentProcessId().map_err(|_| Reason::Protected)? as u32;
            if owner != pid {
                let child = executable(owner).ok_or(Reason::Protected)?;
                let child_policy = config.resolve_input_policy_view(&HostSurfaceFactsView {
                    bundle_id: Some(&child),
                    ..Default::default()
                });
                policy.disable_automatic_processing |= child_policy.disable_automatic_processing;
                if child_policy.disable_manual_switch {
                    return Err(Reason::Excluded);
                }
            }
            if native && element.CurrentNativeWindowHandle().ok() != Some(hwnd) {
                return Err(Reason::FocusChanged);
            }
            trace.field = contexts.id(ui, hwnd, &element);
            if !native {
                trace.stage = Stage::Ancestry;
                check_ancestry(ui, &element, hwnd, config, trace)?;
            }
            trace.stage = Stage::TextPattern;
            let pattern: IUIAutomationTextPattern =
                match element.GetCurrentPatternAs(UIA_TextPatternId) {
                    Ok(pattern) => pattern,
                    Err(_) if !native => delayed_pattern(ui, hwnd, &element, request)?,
                    Err(_) => return Err(Reason::NoRange),
                };
            trace.stage = Stage::SelectionSupport;
            if pattern
                .SupportedTextSelection()
                .map_err(|_| Reason::NoRange)?
                == SupportedTextSelection_None
            {
                return Err(Reason::NoRange);
            }
            trace.stage = Stage::Writable;
            let value_writable = if let Ok(value) =
                element.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId)
            {
                if value
                    .CurrentIsReadOnly()
                    .map_err(|_| Reason::Protected)?
                    .as_bool()
                {
                    return Err(Reason::Protected);
                }
                true
            } else {
                false
            };
            Ok(Self {
                element,
                hwnd,
                thread,
                native,
                office: if native {
                    None
                } else {
                    office::Window::open(hwnd)?
                },
                automatic: !policy.disable_automatic_processing,
                pattern,
                value_writable,
            })
        }
    }

    pub fn validate(&self, ui: &IUIAutomation, request: &Request) -> Result<(), Reason> {
        request.current()?;
        self.validate_identity(ui, request)?;
        request.current().map(|_| ())
    }

    pub fn validate_identity(&self, ui: &IUIAutomation, request: &Request) -> Result<(), Reason> {
        if request.same_context()? != self.hwnd {
            return Err(Reason::FocusChanged);
        }
        unsafe {
            let now = ui.GetFocusedElement().map_err(|_| Reason::FocusChanged)?;
            if !ui
                .CompareElements(&self.element, &now)
                .map_err(|_| Reason::FocusChanged)?
                .as_bool()
            {
                return Err(Reason::FocusChanged);
            }
            check_focus(&now)?;
        }
        if self.native {
            editable(self.hwnd).ok_or(Reason::Protected)?;
        }
        request.same_context().map(|_| ())
    }

    pub fn writable(&self, range: &IUIAutomationTextRange) -> Result<(), Reason> {
        if self.native {
            return Ok(());
        }
        unsafe {
            let attr = |id| range.GetAttributeValue(id).ok().and_then(boolean);
            if attr(UIA_IsHiddenAttributeId) == Some(true) {
                return Err(Reason::Protected);
            }
            let read_only = attr(UIA_IsReadOnlyAttributeId);
            if read_only == Some(true) || (read_only.is_none() && !self.value_writable) {
                return Err(Reason::Protected);
            }
            if self.value_writable {
                let value: IUIAutomationValuePattern = self
                    .element
                    .GetCurrentPatternAs(UIA_ValuePatternId)
                    .map_err(|_| Reason::Protected)?;
                if value
                    .CurrentIsReadOnly()
                    .map_err(|_| Reason::Protected)?
                    .as_bool()
                {
                    return Err(Reason::Protected);
                }
            }
            Ok(())
        }
    }
}

fn check_focus(element: &IUIAutomationElement) -> Result<(), Reason> {
    unsafe {
        if !element
            .CurrentHasKeyboardFocus()
            .map_err(|_| Reason::FocusChanged)?
            .as_bool()
        {
            return Err(Reason::FocusChanged);
        }
        if element
            .CurrentIsPassword()
            .map_err(|_| Reason::Protected)?
            .as_bool()
            || !element
                .CurrentIsEnabled()
                .map_err(|_| Reason::Protected)?
                .as_bool()
        {
            return Err(Reason::Protected);
        }
        if composing(element) != Some(false) {
            return Err(Reason::Composition);
        }
    }
    Ok(())
}

// WebView hosts may surface a child rendering window before the focused
// ancestor. A child alone is never proof of ownership.
fn anchored(candidate: HWND, focus: HWND, root: HWND, depth: u32) -> Result<bool, Reason> {
    if candidate.is_invalid() {
        return Ok(false);
    }
    unsafe {
        if candidate == focus
            || (candidate == root && depth > 0 && !root.is_invalid())
            || IsChild(candidate, focus).as_bool()
        {
            Ok(true)
        } else if IsChild(focus, candidate).as_bool() {
            Ok(false)
        } else {
            Err(Reason::FocusChanged)
        }
    }
}

#[test]
fn rendering_child_needs_anchor_and_sibling_is_foreign() -> windows::core::Result<()> {
    use windows::core::w;
    unsafe {
        let create = |parent: Option<HWND>| {
            CreateWindowExW(
                Default::default(),
                w!("STATIC"),
                w!(""),
                if parent.is_some() { WS_CHILD } else { WS_POPUP },
                0,
                0,
                20,
                20,
                parent,
                None,
                None,
                None,
            )
        };
        let root = create(None)?;
        let focus = create(Some(root))?;
        let child = create(Some(focus))?;
        let sibling = create(Some(root))?;
        assert_eq!(anchored(child, focus, root, 0), Ok(false));
        assert_eq!(anchored(focus, focus, root, 1), Ok(true));
        assert_eq!(anchored(sibling, focus, root, 1), Err(Reason::FocusChanged));
        DestroyWindow(root)?;
    }
    Ok(())
}

// Web documents can expose many different focused elements with no HWND.
// Require an accessible ancestor in this exact window, and inspect its role
// chain for embedded terminals before asking for any text range.
fn check_ancestry(
    ui: &IUIAutomation,
    element: &IUIAutomationElement,
    hwnd: HWND,
    config: &ResolvedHostConfig,
    trace: &mut Progress,
) -> Result<(), Reason> {
    unsafe {
        let walker = ui.RawViewWalker().map_err(|_| Reason::NoRange)?;
        let mut item = element.clone();
        let root = GetAncestor(hwnd, GA_ROOT);
        for depth in 0..40 {
            trace.stage = Stage::Ancestry;
            let class = item
                .CurrentClassName()
                .map_err(|_| Reason::EditorRejected)?
                .to_string();
            let id = item
                .CurrentAutomationId()
                .map_err(|_| Reason::EditorRejected)?
                .to_string();
            let role = item.CurrentAriaRole().unwrap_or_default().to_string();
            let name = item.CurrentName().unwrap_or_default().to_string();
            let facts = HostSurfaceFactsView {
                input_client_class: Some(&class),
                focused_element_role: Some(&role),
                focused_element_identifier: Some(&id),
                focused_element_context: Some(&name),
                ..Default::default()
            };
            if config
                .resolve_input_policy_view(&facts)
                .disable_manual_switch
            {
                // Identify the policy signal only for a rejected surface.
                let blocked = |facts| {
                    config
                        .resolve_input_policy_view(&facts)
                        .disable_manual_switch
                };
                trace.stage = if blocked(HostSurfaceFactsView {
                    input_client_class: Some(&class),
                    ..Default::default()
                }) {
                    Stage::AncestorClass
                } else if blocked(HostSurfaceFactsView {
                    focused_element_role: Some(&role),
                    ..Default::default()
                }) {
                    Stage::AncestorRole
                } else if blocked(HostSurfaceFactsView {
                    focused_element_identifier: Some(&id),
                    ..Default::default()
                }) {
                    Stage::AncestorId
                } else {
                    Stage::AncestorName
                };
                return Err(Reason::Excluded);
            }
            if role.eq_ignore_ascii_case("log") {
                trace.stage = Stage::LogRole;
                return Err(Reason::Excluded);
            }
            if class.to_ascii_lowercase().contains("xterm") {
                trace.stage = Stage::TerminalClass;
                return Err(Reason::Excluded);
            }
            trace.stage = Stage::WindowAnchor;
            let parent = item
                .CurrentNativeWindowHandle()
                .map_err(|_| Reason::NoRange)?;
            if anchored(parent, hwnd, root, depth)? {
                return Ok(());
            }
            item = walker
                .GetParentElement(&item)
                .map_err(|_| Reason::NoRange)?;
        }
    }
    Err(Reason::NoRange)
}

#[derive(Default)]
pub(super) struct Contexts {
    next: u64,
    fields: std::collections::VecDeque<(u64, HWND, IUIAutomationElement)>,
}

impl Contexts {
    fn id(&mut self, ui: &IUIAutomation, focus: HWND, element: &IUIAutomationElement) -> u64 {
        let previous = self.fields.iter().position(|(_, hwnd, item)| {
            *hwnd == focus
                && unsafe { ui.CompareElements(item, element) }.is_ok_and(|same| same.as_bool())
        });
        let id = if let Some((id, _, _)) = previous.and_then(|index| self.fields.remove(index)) {
            id
        } else {
            self.next += 1;
            self.next
        };
        self.fields.push_front((id, focus, element.clone()));
        self.fields.truncate(32);
        id
    }
}

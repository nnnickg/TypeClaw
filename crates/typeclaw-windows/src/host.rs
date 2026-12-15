use crate::{
    alt::AltTap,
    editor,
    layouts::{self, Layouts},
};
use std::cell::RefCell;
use std::sync::{
    Arc, OnceLock,
    atomic::{AtomicU64, Ordering},
    mpsc::{self, SyncSender},
};
use std::thread;
use std::time::{Duration, Instant};
use typeclaw_core::{Engine, PhysicalKey, data::LanguageBundle};
use typeclaw_host_config::{HostEnvironment, ResolvedHostConfig};
use windows::{
    Win32::{
        Foundation::*,
        System::{Com::*, LibraryLoader::GetModuleHandleW},
        UI::{Accessibility::*, Input::KeyboardAndMouse::*, Shell::*, WindowsAndMessaging::*},
    },
    core::{PCWSTR, w},
};

static WORK: OnceLock<SyncSender<Request>> = OnceLock::new();
static GENERATION: AtomicU64 = AtomicU64::new(0);

pub struct Request {
    generation: u64,
    focus: usize,
    created: Instant,
    pub typed: Option<PhysicalKey>,
}

impl Request {
    pub fn current(&self) -> Option<HWND> {
        let hwnd = focus()?;
        (hwnd.0 as usize == self.focus
            && GENERATION.load(Ordering::Acquire) == self.generation
            && self.created.elapsed() < Duration::from_millis(500))
        .then_some(hwnd)
    }
}

fn focus() -> Option<HWND> {
    let mut info = GUITHREADINFO {
        cbSize: size_of::<GUITHREADINFO>() as u32,
        ..Default::default()
    };
    unsafe {
        GetGUIThreadInfo(0, &mut info).ok()?;
    }
    (!info.hwndFocus.is_invalid() && info.flags.0 & !GUI_CARETBLINKING.0 == 0)
        .then_some(info.hwndFocus)
}

fn schedule(hwnd: HWND, typed: Option<PhysicalKey>) {
    let generation = GENERATION.fetch_add(1, Ordering::AcqRel) + 1;
    if let Some(sender) = WORK.get() {
        let _ = sender.try_send(Request {
            generation,
            focus: hwnd.0 as usize,
            typed,
            created: Instant::now(),
        });
    }
}

fn held(keys: &[VIRTUAL_KEY]) -> bool {
    keys.iter()
        .any(|key| unsafe { GetAsyncKeyState(key.0 as i32) < 0 })
}

fn shortcut() -> bool {
    held(&[VK_CONTROL, VK_MENU, VK_LWIN, VK_RWIN])
}

thread_local! {
    static ALT: RefCell<AltTap> = RefCell::new(AltTap::default());
}

fn eligible_focus() -> Option<HWND> {
    focus().filter(|&hwnd| editor::check_native(hwnd).is_some())
}

const MENU_MASK: usize = 0x54434c57;

// Windows opens the menu on a bare Alt-up. Preserve the original Alt-down for
// shortcuts, then on a standalone tap send an unassigned key and a balanced
// Alt-up as one batch. Never swallow the physical release if delivery fails.
fn release_without_menu() -> bool {
    let event = |vk, flags| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                dwFlags: flags,
                dwExtraInfo: MENU_MASK,
                ..Default::default()
            },
        },
    };
    let batch = [
        event(VIRTUAL_KEY(0xe8), KEYBD_EVENT_FLAGS(0)),
        event(VIRTUAL_KEY(0xe8), KEYEVENTF_KEYUP),
        event(VK_LMENU, KEYEVENTF_KEYUP),
    ];
    unsafe { SendInput(&batch, size_of::<INPUT>() as i32) == batch.len() as u32 }
}

fn handle_key(key: &KBDLLHOOKSTRUCT, down: bool) -> bool {
    let injected = key.flags.contains(LLKHF_INJECTED);
    if injected && key.dwExtraInfo == MENU_MASK {
        return false;
    }
    let extended = key.flags.contains(LLKHF_EXTENDED);
    if !injected && !extended && [VK_LMENU, VK_MENU].contains(&VIRTUAL_KEY(key.vkCode as u16)) {
        let hwnd = if held(&[
            VK_CONTROL, VK_SHIFT, VK_LWIN, VK_RWIN, VK_RMENU, VK_LBUTTON, VK_RBUTTON, VK_MBUTTON,
        ]) {
            None
        } else {
            eligible_focus()
        };
        let id = hwnd.map(|h| h.0 as usize);
        if down {
            GENERATION.fetch_add(1, Ordering::AcqRel);
            ALT.with_borrow_mut(|tap| tap.press(id));
        } else if ALT.with_borrow_mut(|tap| tap.release(id))
            && let Some(hwnd) = hwnd
            && release_without_menu()
        {
            schedule(hwnd, None);
            return true;
        }
    } else {
        ALT.with_borrow_mut(AltTap::cancel);
        if down
            && !injected
            && !extended
            && !shortcut()
            && let Some(key) = layouts::physical(key.scanCode)
            && let Some(hwnd) = eligible_focus()
        {
            schedule(hwnd, Some(key));
        } else if down {
            GENERATION.fetch_add(1, Ordering::AcqRel);
        }
    }
    false
}

// Never block the keyboard on UI Automation or editor calls.
unsafe extern "system" fn keyboard(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        let key = unsafe { &*(l.0 as *const KBDLLHOOKSTRUCT) };
        if handle_key(key, matches!(w.0 as u32, WM_KEYDOWN | WM_SYSKEYDOWN)) {
            return LRESULT(1);
        }
    }
    unsafe { CallNextHookEx(None, code, w, l) }
}

unsafe extern "system" fn mouse(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 && w.0 as u32 != WM_MOUSEMOVE {
        ALT.with_borrow_mut(AltTap::cancel);
        GENERATION.fetch_add(1, Ordering::AcqRel);
    }
    unsafe { CallNextHookEx(None, code, w, l) }
}

fn worker(
    config: ResolvedHostConfig,
    rx: mpsc::Receiver<Request>,
    ready: mpsc::Sender<Result<(), String>>,
) -> Result<(), String> {
    let mut bundle = if config.secondary_language == "uk" && config.data_directory.is_none() {
        LanguageBundle::embedded().map_err(|e| e.to_string())?
    } else {
        Arc::try_unwrap(config.load_language_bundle()?)
            .map_err(|_| "Expected an owned language pack")?
    };
    let layouts = Layouts::detect(&mut bundle)?;
    let mut engine = Engine::new(config.engine, bundle).map_err(|e| e.to_string())?;
    let ui: IUIAutomation = unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED)
            .ok()
            .map_err(|e| e.to_string())?;
        CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).map_err(|e| e.to_string())?
    };
    ready.send(Ok(())).map_err(|e| e.to_string())?;
    for request in rx {
        // Allow the original key to reach the editor and manual modifiers to lift.
        thread::sleep(Duration::from_millis(35).saturating_sub(request.created.elapsed()));
        while request.current().is_some() && (shortcut() || held(&[VK_SHIFT])) {
            thread::sleep(Duration::from_millis(10));
        }
        if request.current().is_some() {
            editor::apply(&request, &ui, &config, &layouts, &mut engine);
        }
    }
    Ok(())
}

const TRAY: u32 = WM_APP + 1;
unsafe extern "system" fn window(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if msg == TRAY && l.0 as u32 == WM_RBUTTONUP {
        unsafe { PostQuitMessage(0) };
        return LRESULT(0);
    }
    unsafe { DefWindowProcW(hwnd, msg, w, l) }
}

pub fn report(error: &str) {
    let message: Vec<_> = error.encode_utf16().chain([0]).collect();
    unsafe {
        let _ = MessageBoxW(None, PCWSTR(message.as_ptr()), w!("TypeClaw"), MB_ICONERROR);
    }
}

pub fn run() -> Result<(), String> {
    // The process owns the mutex handle until exit, including while hooks are live.
    unsafe {
        let _instance = windows::Win32::System::Threading::CreateMutexW(
            None,
            false,
            w!("Local\\TypeClaw.Agent"),
        )
        .map_err(|e| e.to_string())?;
        if GetLastError() == ERROR_ALREADY_EXISTS {
            return Ok(());
        }
    }
    let mut env = HostEnvironment::from_process();
    env.home = std::env::var_os("USERPROFILE").map(Into::into).or(env.home);
    let config = ResolvedHostConfig::load_with_environment(None, &env)?;
    let (tx, rx) = mpsc::sync_channel(8);
    let (ready, status) = mpsc::channel();
    thread::spawn(move || {
        if let Err(e) = worker(config, rx, ready.clone()) {
            let _ = ready.send(Err(e));
        }
    });
    status.recv().map_err(|e| e.to_string())??;
    WORK.set(tx).map_err(|_| "Agent already initialized")?;
    message_loop().map_err(|e| format!("Cannot start TypeClaw. {e}"))
}

fn message_loop() -> windows::core::Result<()> {
    unsafe {
        let instance = HINSTANCE(GetModuleHandleW(None)?.0);
        let class = WNDCLASSW {
            lpfnWndProc: Some(window),
            hInstance: instance,
            lpszClassName: w!("TypeClaw"),
            ..Default::default()
        };
        if RegisterClassW(&class) == 0 {
            return Err(windows::core::Error::from_thread());
        }
        let hwnd = CreateWindowExW(
            Default::default(),
            class.lpszClassName,
            w!("TypeClaw"),
            Default::default(),
            0,
            0,
            0,
            0,
            Some(HWND_MESSAGE),
            None,
            Some(instance),
            None,
        )?;
        let keys = SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard), Some(instance), 0)?;
        let clicks = SetWindowsHookExW(WH_MOUSE_LL, Some(mouse), Some(instance), 0)?;
        let mut tray = NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd,
            uID: 1,
            uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
            uCallbackMessage: TRAY,
            hIcon: LoadIconW(Some(instance), PCWSTR(std::ptr::without_provenance(1)))?,
            ..Default::default()
        };
        for (out, ch) in tray
            .szTip
            .iter_mut()
            .zip("TypeClaw — tap Left Alt to switch, right-click to quit".encode_utf16())
        {
            *out = ch;
        }
        Shell_NotifyIconW(NIM_ADD, &tray).ok()?;
        let mut msg = MSG::default();
        let result = loop {
            match GetMessageW(&mut msg, None, 0, 0).0 {
                -1 => break Err(windows::core::Error::from_thread()),
                0 => break Ok(()),
                _ => {
                    DispatchMessageW(&msg);
                }
            }
        };
        let _ = Shell_NotifyIconW(NIM_DELETE, &tray);
        let _ = UnhookWindowsHookEx(keys);
        let _ = UnhookWindowsHookEx(clicks);
        result
    }
}

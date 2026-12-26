use crate::{
    alt::AltTap,
    caps::CapsLock,
    diagnostics::{self, Reason, record},
    editor,
    layouts::{self, Layouts},
    timing::{self, METRICS},
};
use std::cell::RefCell;
use std::sync::{
    Mutex, OnceLock,
    atomic::{AtomicU64, Ordering},
    mpsc::{self, SyncSender},
};
use std::thread;
use std::time::{Duration, Instant};
use typeclaw_core::typing::Action;
use typeclaw_host_config::{HostEnvironment, ResolvedHostConfig};
use windows::{
    Win32::{
        Foundation::*,
        System::{Com::*, LibraryLoader::GetModuleHandleW},
        UI::{Accessibility::*, Input::KeyboardAndMouse::*, Shell::*, WindowsAndMessaging::*},
    },
    core::{Interface, PCWSTR, w},
};

// A diagnostic must never consume a queue slot or supersede an edit.
struct Work {
    request: Request,
    sample: Option<Sample>,
}

struct Sample {
    ticket: u64,
    focus: crate::stages::Focus,
    arrival: crate::stages::Arrival,
}

static WORK: OnceLock<SyncSender<Work>> = OnceLock::new();
static GENERATION: AtomicU64 = AtomicU64::new(0);

static MANUAL: AtomicU64 = AtomicU64::new(0);
static VERIFIED: Mutex<Option<Surface>> = Mutex::new(None);

// This short-lived hint only controls native menu suppression. It cannot
// authorize reading or editing a field.
#[derive(Clone, Copy)]
struct Surface {
    id: (usize, usize),
    switching_to: Option<usize>,
    boundary: u64,
    generation: u64,
    at: Instant,
}

impl Surface {
    fn matches(self, id: (usize, usize), boundary: u64, generation: u64, at: Instant) -> bool {
        self.id.0 == id.0
            && (self.id.1 == id.1 || self.switching_to == Some(id.1))
            && self.boundary == boundary
            && (self.generation == generation || self.generation.wrapping_add(1) == generation)
            && at.saturating_duration_since(self.at) < Duration::from_millis(500)
    }
}

fn verified(id: (usize, usize), now: Instant) -> bool {
    VERIFIED.try_lock().is_ok_and(|slot| {
        slot.is_some_and(|s| {
            s.matches(
                id,
                BOUNDARY.load(Ordering::Acquire),
                GENERATION.load(Ordering::Acquire),
                now,
            )
        })
    })
}
static BOUNDARY: AtomicU64 = AtomicU64::new(0);

fn source(hwnd: HWND) -> usize {
    unsafe {
        let thread = GetWindowThreadProcessId(hwnd, None);
        if thread == 0 {
            return 0;
        }
        GetKeyboardLayout(thread).0 as usize
    }
}

#[derive(Clone)]
pub struct Request {
    pub boundary: u64,
    pub hkl: usize,
    pub generation: u64,
    focus: usize,
    pub created: Instant,
    pub action: Action,
    pub alt_unverified: bool,
}

// Physical positions queued during a confirmed switch can still carry
// the old HKL. Only those positions can be checked against the new HKL.
pub struct Crossing {
    pub field: u64,
    hwnd: usize,
    boundary: u64,
    original: usize,
    target: usize,
    start: u64,
    end: u64,
}

impl Crossing {
    pub fn accepts(&self, request: &Request) -> bool {
        self.start < request.generation
            && request.generation <= self.end
            && self.hwnd == request.focus
            && self.boundary == request.boundary
            && (request.hkl == self.original || request.hkl == self.target)
            && matches!(request.action, Action::Letter(_) | Action::Space)
    }

    pub fn recheck(&self, request: &Request) -> Request {
        Request {
            hkl: self.target,
            ..*request
        }
    }
}

impl Request {
    pub fn crossing(&self, field: u64, target: usize) -> Option<Crossing> {
        let end = GENERATION.load(Ordering::Acquire);
        (self.hkl != target
            && self.generation < end
            && self.boundary == BOUNDARY.load(Ordering::Acquire))
        .then_some(Crossing {
            field,
            hwnd: self.focus,
            boundary: self.boundary,
            original: self.hkl,
            target,
            start: self.generation,
            end,
        })
    }

    #[cfg(test)]
    pub fn fixture(hwnd: HWND) -> Self {
        Self {
            generation: GENERATION.load(Ordering::Acquire),
            hkl: source(hwnd),
            boundary: BOUNDARY.load(Ordering::Acquire),
            focus: hwnd.0 as usize,
            action: Action::Manual,
            alt_unverified: false,
            created: Instant::now(),
        }
    }

    pub fn remember(&self, active: usize, switching_to: Option<usize>) {
        if let Ok(mut slot) = VERIFIED.lock() {
            *slot = Some(Surface {
                id: (self.focus, active),
                switching_to,
                boundary: self.boundary,
                generation: self.generation,
                at: self.created,
            });
        }
    }

    pub fn same_context(&self) -> Result<HWND, Reason> {
        let hwnd = focus().ok_or(Reason::FocusUnavailable)?;
        if hwnd.0 as usize != self.focus {
            return Err(Reason::WindowChanged);
        }
        if source(hwnd) != self.hkl
            || BOUNDARY.load(Ordering::Acquire) != self.boundary
            || self.created.elapsed() >= Duration::from_millis(500)
        {
            return Err(Reason::StaleRequest);
        }
        Ok(hwnd)
    }

    // A candidate for post-write checks only. Preserve the original source,
    // input generation, boundary and expiry even if the HWND has changed.
    pub fn value_candidate(&self, hwnd: HWND) -> Result<Self, Reason> {
        let candidate = Self {
            focus: hwnd.0 as usize,
            ..*self
        };
        candidate.current()?;
        Ok(candidate)
    }

    pub fn superseded_in_context(&self) -> bool {
        GENERATION.load(Ordering::Acquire) != self.generation && self.same_context().is_ok()
    }

    // A key waiting in the hook may cancel a write while we still own the
    // selection. Once the key is admitted, cleanup is stale too.
    pub fn unchanged_input(&self) -> Result<HWND, Reason> {
        let hwnd = self.same_context()?;
        if GENERATION.load(Ordering::Acquire) != self.generation {
            return Err(Reason::StaleRequest);
        }
        Ok(hwnd)
    }

    pub fn current(&self) -> Result<HWND, Reason> {
        let hwnd = self.unchanged_input()?;
        if crate::selection::EDIT.cancelled() {
            return Err(Reason::StaleRequest);
        }
        Ok(hwnd)
    }

    fn wait_for_input(
        &self,
        delay_ms: u32,
        rx: &mpsc::Receiver<Work>,
        next: &mut Option<Work>,
    ) -> Result<(), Reason> {
        // A new letter or Alt-down interrupts the delay. Keep it for the
        // next iteration so the worker observes every stroke in order.
        let remaining =
            Duration::from_millis(delay_ms.into()).saturating_sub(self.created.elapsed());
        if !remaining.is_zero() {
            match rx.recv_timeout(remaining) {
                Ok(newer) => {
                    *next = Some(newer);
                    return Err(Reason::StaleRequest);
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => return Err(Reason::StaleRequest),
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
        }
        loop {
            self.current()?;
            if !shortcut() && !held(&[VK_SHIFT]) {
                return Ok(());
            }
            thread::sleep(Duration::from_millis(10));
        }
    }
}

#[test]
fn alt_down_preempts_a_pending_burst_without_losing_the_request() -> Result<(), &'static str> {
    let (tx, rx) = mpsc::sync_channel(1);
    let request = |action, generation| Request {
        boundary: 0,
        hkl: 0,
        generation,
        focus: 0,
        created: Instant::now(),
        action,
        alt_unverified: false,
    };
    let previous = request(Action::Backspace, 1);
    tx.send(Work {
        request: request(Action::Arm, 2),
        sample: None,
    })
    .map_err(|_| "queue")?;
    let mut next = None;
    assert_eq!(
        previous.wait_for_input(500, &rx, &mut next),
        Err(Reason::StaleRequest)
    );
    let Some(Work { request: next, .. }) = next else {
        return Err("lost Alt-down");
    };
    assert_eq!((next.action, next.generation), (Action::Arm, 2));

    // One slot must be sufficient even when stage logging is active.
    let focus = crate::stages::Focus::default();
    let sample = Sample {
        ticket: 2,
        focus,
        arrival: crate::stages::Arrival {
            at: Instant::now(),
            focus,
            wait_us: 0,
        },
    };
    tx.try_send(Work {
        request: request(Action::from_position(6, false, false), 3),
        sample: Some(sample),
    })
    .map_err(|_| "sample displaced key")?;
    let mut queued = None;
    assert_eq!(
        next.wait_for_input(500, &rx, &mut queued),
        Err(Reason::StaleRequest)
    );
    let work = queued.ok_or("lost key")?;
    assert_eq!(work.request.generation, 3);
    assert_eq!(work.sample.map(|s| s.ticket), Some(2));
    assert!(rx.try_recv().is_err());
    Ok(())
}

pub(crate) fn focus() -> Option<HWND> {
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

fn next_generation(counter: &AtomicU64, action: Action) -> u64 {
    // The release and the queued Alt-down must identify the same gesture.
    if action == Action::Manual {
        counter.load(Ordering::Acquire)
    } else {
        counter.fetch_add(1, Ordering::AcqRel) + 1
    }
}

#[test]
fn quick_release_keeps_the_pending_arm_valid_until_another_action() {
    let counter = AtomicU64::new(0);
    let arm = next_generation(&counter, Action::Arm);
    let release = next_generation(&counter, Action::Manual);
    assert_eq!(arm, release);
    assert_ne!(arm, next_generation(&counter, Action::Backspace));
    assert_ne!(arm, next_generation(&counter, Action::Arm));
}

fn schedule(
    hwnd: HWND,
    action: Action,
    created: Instant,
    alt_unverified: bool,
    sample: Option<Sample>,
) {
    let generation = next_generation(&GENERATION, action);
    if action == Action::Manual {
        MANUAL.store(generation, Ordering::Release);
    }
    if let Some(sender) = WORK.get()
        && sender
            .try_send(Work {
                sample,
                request: Request {
                    generation,
                    hkl: source(hwnd),
                    boundary: BOUNDARY.load(Ordering::Acquire),
                    focus: hwnd.0 as usize,
                    action,
                    alt_unverified,
                    created,
                },
            })
            .is_err()
    {
        MANUAL.store(0, Ordering::Release);
        BOUNDARY.fetch_add(1, Ordering::AcqRel);
        if let Some(t) = METRICS.get() {
            t.dropped.fetch_add(1, Ordering::Relaxed);
        }
        record(Reason::StaleRequest);
    }
}

fn held(keys: &[VIRTUAL_KEY]) -> bool {
    keys.iter()
        .any(|key| unsafe { GetAsyncKeyState(key.0 as i32) < 0 })
}

fn shortcut() -> bool {
    held(&[VK_CONTROL, VK_MENU, VK_LWIN, VK_RWIN])
}

fn caps_for(hwnd: HWND) -> bool {
    CAPS.with_borrow_mut(|state| {
        state.for_context(hwnd.0 as usize, BOUNDARY.load(Ordering::Acquire), || {
            (
                unsafe { GetKeyState(VK_CAPITAL.0.into()) & 1 != 0 },
                held(&[VK_CAPITAL]),
            )
        })
    })
}

// We may return to the very same HWND after a desktop switch without
// receiving either half of a key press on the other desktop.
unsafe extern "system" fn modifier_boundary(
    _: HWINEVENTHOOK,
    _: u32,
    _: HWND,
    _: i32,
    _: i32,
    _: u32,
    _: u32,
) {
    CAPS.with_borrow_mut(CapsLock::invalidate);
}

fn shift_like(key: VIRTUAL_KEY) -> bool {
    [VK_SHIFT, VK_LSHIFT, VK_RSHIFT, VK_CAPITAL].contains(&key)
}

#[test]
fn casing_modifiers_preserve_generation() {
    for key in [VK_LSHIFT, VK_RSHIFT, VK_SHIFT, VK_CAPITAL] {
        assert!(shift_like(key));
    }
    assert!(!shift_like(VK_MENU));
}

thread_local! {
    static CAPS: RefCell<CapsLock> = RefCell::new(CapsLock::new(
        unsafe { GetKeyState(VK_CAPITAL.0.into()) & 1 != 0 }, held(&[VK_CAPITAL]),
    ));
    static ALT: RefCell<AltTap> = RefCell::new(AltTap::default());
}

fn eligible_focus() -> Option<HWND> {
    let Some(hwnd) = focus() else {
        record(Reason::FocusChanged);
        return None;
    };
    Some(hwnd)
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
    unsafe {
        SetLastError(ERROR_SUCCESS);
        if SendInput(&batch, size_of::<INPUT>() as i32) != batch.len() as u32 {
            record(Reason::AltReleaseFailed(GetLastError().0));
            return false;
        }
    }
    true
}

fn action(key: &KBDLLHOOKSTRUCT, extended: bool, hwnd: HWND) -> Option<Action> {
    match VIRTUAL_KEY(key.vkCode as u16) {
        VK_SPACE if !extended && !held(&[VK_SHIFT]) => Some(Action::Space),
        VK_BACK => Some(Action::Backspace),
        VK_DELETE => Some(Action::Delete),
        VK_LEFT if extended && !held(&[VK_SHIFT]) => Some(Action::Left),
        VK_RIGHT if extended && !held(&[VK_SHIFT]) => Some(Action::Right),
        _ if extended => None,
        _ => Some(Action::from_position(
            layouts::position(key.scanCode)?,
            held(&[VK_SHIFT]),
            caps_for(hwnd),
        )),
    }
}

fn handle_key(key: &KBDLLHOOKSTRUCT, down: bool, started: Instant) -> bool {
    let injected = key.flags.contains(LLKHF_INJECTED);
    if injected && let Some(block) = crate::batch::filter(key.dwExtraInfo) {
        return block;
    }
    if injected && key.dwExtraInfo == MENU_MASK {
        return false;
    }
    let vk = VIRTUAL_KEY(key.vkCode as u16);
    if shift_like(vk) {
        if vk == VK_CAPITAL {
            CAPS.with_borrow_mut(|state| state.update(down));
        }
        if !injected && vk == VK_LSHIFT {
            crate::batch::physical_shift(down);
        }
        ALT.with_borrow_mut(AltTap::cancel);
        return false;
    }
    let extended = key.flags.contains(LLKHF_EXTENDED);
    let sample = if down && !injected {
        crate::stages::take_watch(|| {
            !extended
                && key.vkCode != u32::from(VK_SPACE.0)
                && layouts::physical(key.scanCode).is_some()
                && !shortcut()
        })
        .map(|ticket| (ticket, crate::stages::Focus::current()))
    } else {
        None
    };
    let sampled_at = sample.map(|_| Instant::now());
    if !injected && !extended && [VK_LMENU, VK_MENU].contains(&VIRTUAL_KEY(key.vkCode as u16)) {
        let hwnd = if held(&[
            VK_CONTROL, VK_SHIFT, VK_LWIN, VK_RWIN, VK_RMENU, VK_LBUTTON, VK_RBUTTON, VK_MBUTTON,
        ]) {
            None
        } else {
            eligible_focus()
        };
        let id = hwnd.map(|h| (h.0 as usize, source(h)));
        if down {
            let pending = MANUAL.load(Ordering::Acquire);
            // A new generation during readback can strand converted
            // text on the original layout, even for an automatic edit.
            let duplicate = (crate::selection::EDIT.committed()
                || (pending != 0 && pending == GENERATION.load(Ordering::Acquire)))
                && id.is_some_and(|id| verified(id, started));
            if !ALT.with_borrow_mut(|tap| tap.press(id, duplicate)) || duplicate {
                return false;
            }
            if let Some(hwnd) = hwnd {
                schedule(hwnd, Action::Arm, started, false, None);
            } else {
                BOUNDARY.fetch_add(1, Ordering::AcqRel);
                GENERATION.fetch_add(1, Ordering::AcqRel);
            }
        } else if ALT.with_borrow_mut(|tap| tap.release(id))
            && let (Some(hwnd), Some(id)) = (hwnd, id)
        {
            let mask = verified(id, started);
            if !mask {
                record(Reason::AltUnverified);
            }
            let masked = mask && release_without_menu();
            if !ALT.with_borrow(|tap| tap.duplicate()) && (!mask || masked) {
                schedule(hwnd, Action::Manual, started, !mask, None);
            }
            return masked;
        }
    } else {
        let _input = down.then(|| crate::selection::EDIT.incoming());
        ALT.with_borrow_mut(AltTap::cancel);
        if down
            && !injected
            && !shortcut()
            && let Some(hwnd) = eligible_focus()
            && let Some(action) = action(key, extended, hwnd)
        {
            let sample = sample.map(|(ticket, focus)| Sample {
                ticket,
                focus: crate::stages::Focus::current(),
                arrival: crate::stages::Arrival {
                    focus,
                    at: started,
                    wait_us: sampled_at.map_or(0, |time| time.elapsed().as_micros() as u64),
                },
            });
            schedule(hwnd, action, started, false, sample);
        } else if down {
            BOUNDARY.fetch_add(1, Ordering::AcqRel);
            GENERATION.fetch_add(1, Ordering::AcqRel);
        }
    }
    false
}

// UI Automation and editor calls stay on the worker. Measure collision waits too.
unsafe extern "system" fn keyboard(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        let started = Instant::now();
        let key = unsafe { &*(l.0 as *const KBDLLHOOKSTRUCT) };
        let down = matches!(w.0 as u32, WM_KEYDOWN | WM_SYSKEYDOWN);
        let handled = handle_key(key, down, started);
        if let Some(t) = METRICS.get() {
            t.hook.record_sample(
                started,
                (down && !key.flags.contains(LLKHF_INJECTED)).then_some(&t.physical_down),
            );
        }
        if handled {
            return LRESULT(1);
        }
    }
    unsafe { CallNextHookEx(None, code, w, l) }
}

unsafe extern "system" fn mouse(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    let mut _input = None;
    if code == HC_ACTION as i32 && w.0 as u32 != WM_MOUSEMOVE {
        if matches!(
            w.0 as u32,
            WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_XBUTTONDOWN
        ) {
            _input = crate::selection::EDIT.incoming();
        }
        ALT.with_borrow_mut(AltTap::cancel);
        BOUNDARY.fetch_add(1, Ordering::AcqRel);
        GENERATION.fetch_add(1, Ordering::AcqRel);
    }
    unsafe { CallNextHookEx(None, code, w, l) }
}

#[test]
fn worker_limits_provider_timeouts() -> windows::core::Result<()> {
    unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
        let settings: IUIAutomation2 = automation_client()?.cast()?;
        assert_eq!(settings.ConnectionTimeout()?, 150);
        assert_eq!(settings.TransactionTimeout()?, 150);
        drop(settings);
        CoUninitialize();
    }
    Ok(())
}

pub(crate) unsafe fn automation_client() -> windows::core::Result<IUIAutomation> {
    unsafe {
        let ui: IUIAutomation = CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER)?;
        let settings: IUIAutomation2 = ui.cast()?;
        settings.SetConnectionTimeout(150)?;
        settings.SetTransactionTimeout(150)?;
        Ok(ui)
    }
}

fn worker(
    config: ResolvedHostConfig,
    rx: mpsc::Receiver<Work>,
    mut log: Option<std::fs::File>,
    ready: mpsc::Sender<Result<(), String>>,
) -> Result<(), String> {
    let mut layouts = Layouts::default();
    let mut engine = config.build_engine()?;
    let ui: IUIAutomation = unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED)
            .ok()
            .map_err(|e| e.to_string())?;
        automation_client().map_err(|e| e.to_string())?
    };
    ready.send(Ok(())).map_err(|e| e.to_string())?;
    let mut session = editor::Session::default();
    let mut attempts = crate::stages::Attempts::default();
    let mut next = None;
    while let Some(work) = next.take().or_else(|| rx.recv().ok()) {
        let Work { request, sample } = work;
        crate::selection::EDIT.reset_collision();
        let result = session.handle(
            &request,
            &ui,
            &config,
            &mut layouts,
            &mut engine,
            |request, delay| request.wait_for_input(delay, &rx, &mut next),
        );
        if request.action == Action::Manual {
            let _ =
                MANUAL.compare_exchange(request.generation, 0, Ordering::AcqRel, Ordering::Acquire);
        }
        if let Some(t) = METRICS.get() {
            match result {
                Ok(true) => t.corrected.elapsed(request.created),
                Err(_) => t.rejected.elapsed(request.created),
                Ok(false) => {}
            }
        }
        // Reuse the editor identity from discovery. Never perform a second
        // synchronous UIA query for tracing.
        if let (Some(sample), Some(file)) = (sample, log.as_mut())
            && attempts
                .next_key(file, sample.ticket, sample.focus, sample.arrival, |field| {
                    (session.trace.field != 0).then_some(session.trace.field == field)
                })
                .is_err()
        {
            log = None;
        }
        crate::stages::report(&mut log, &mut attempts, &request, session.trace, result);
        if let Err(reason) = result {
            session.reject(request.action, reason);
            record(reason);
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
    diagnostics::init().map_err(|e| format!("Cannot create diagnostics file. {e}"))?;
    let mut env = HostEnvironment::from_process();
    env.home = std::env::var_os("USERPROFILE").map(Into::into).or(env.home);
    let config = ResolvedHostConfig::load_with_environment(None, &env)?;
    let log = crate::stages::open().map_err(|e| format!("Cannot create stage log. {e}"))?;
    let (tx, rx) = mpsc::sync_channel(64);
    let (ready, status) = mpsc::channel();
    thread::spawn(move || {
        if let Err(e) = worker(config, rx, log, ready.clone()) {
            let _ = ready.send(Err(e));
        }
    });
    status.recv().map_err(|e| e.to_string())??;
    WORK.set(tx).map_err(|_| "Agent already initialized")?;
    let file = timing::init().map_err(|e| format!("Cannot create timings file. {e}"))?;
    let result = message_loop();
    timing::finish(file).map_err(|e| format!("Cannot save timings. {e}"))?;
    result.map_err(|e| format!("Cannot start TypeClaw. {e}"))
}

fn message_loop() -> windows::core::Result<()> {
    CAPS.with(|_| ());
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
        let modifiers = [EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_DESKTOPSWITCH].map(|event| {
            SetWinEventHook(
                event,
                event,
                None,
                Some(modifier_boundary),
                0,
                0,
                WINEVENT_OUTOFCONTEXT,
            )
        });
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
        for hook in modifiers {
            if !hook.is_invalid() {
                let _ = UnhookWinEvent(hook);
            }
        }
        let _ = UnhookWindowsHookEx(keys);
        let _ = UnhookWindowsHookEx(clicks);
        result
    }
}

#[test]
fn menu_hint_is_bound_to_recent_verified_input() {
    let at = Instant::now();
    let surface = Surface {
        id: (1, 2),
        switching_to: None,
        boundary: 3,
        generation: 4,
        at,
    };
    assert!(surface.matches((1, 2), 3, 5, at));
    assert!(!surface.matches((2, 2), 3, 5, at));
    assert!(!surface.matches((1, 3), 3, 5, at));
    assert!(!surface.matches((1, 2), 4, 5, at));
    assert!(!surface.matches((1, 2), 3, 6, at));
    assert!(!surface.matches((1, 2), 3, 5, at + Duration::from_secs(1)));
}

#[test]
fn quick_second_tap_can_straddle_the_confirmed_layout_change() {
    let at = Instant::now();
    let pending = Surface {
        id: (1, 10),
        switching_to: Some(20),
        boundary: 3,
        generation: 4,
        at,
    };
    let mut tap = AltTap::default();
    assert!(tap.press(Some((1, 10)), pending.matches((1, 10), 3, 4, at)));
    assert!(pending.matches((1, 20), 3, 4, at));
    assert!(!pending.matches((1, 30), 3, 4, at));
    assert!(!pending.matches((2, 20), 3, 4, at));
    let confirmed = Surface {
        id: (1, 20),
        switching_to: None,
        ..pending
    };
    assert!(tap.release(Some((1, 20))) && tap.duplicate());
    assert!(confirmed.matches((1, 20), 3, 5, at));
    assert!(!confirmed.matches((1, 10), 3, 5, at));
    assert!(!confirmed.matches((1, 20), 4, 5, at));
    assert!(tap.press(Some((1, 20)), false));
    assert!(tap.release(Some((1, 20))) && !tap.duplicate());
}

#[cfg(test)]
pub(crate) struct ScratchHook(u32, Option<std::thread::JoinHandle<()>>);

#[cfg(test)]
impl Drop for ScratchHook {
    fn drop(&mut self) {
        if unsafe { PostThreadMessageW(self.0, WM_QUIT, WPARAM(0), LPARAM(0)) }.is_ok()
            && let Some(handle) = self.1.take()
        {
            let _ = handle.join();
        }
    }
}

#[cfg(test)]
pub(crate) fn scratch_hook() -> Result<ScratchHook, String> {
    let (tx, rx) = mpsc::channel();
    let handle = thread::spawn(move || unsafe {
        let mut msg = MSG::default();
        let _ = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE);
        let Ok(hook) = SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard), None, 0) else {
            return;
        };
        let Ok(mouse_hook) = SetWindowsHookExW(WH_MOUSE_LL, Some(mouse), None, 0) else {
            let _ = UnhookWindowsHookEx(hook);
            return;
        };
        if tx
            .send(windows::Win32::System::Threading::GetCurrentThreadId())
            .is_ok()
        {
            while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
                DispatchMessageW(&msg);
            }
        }
        let _ = UnhookWindowsHookEx(mouse_hook);
        let _ = UnhookWindowsHookEx(hook);
    });
    let id = rx.recv().map_err(|_| "scratch hook failed")?;
    Ok(ScratchHook(id, Some(handle)))
}

#[test]
fn only_keys_inside_the_verified_switch_can_follow_its_layout() {
    let crossing = Crossing {
        field: 3,
        hwnd: 1,
        boundary: 7,
        original: 10,
        target: 20,
        start: 2,
        end: 4,
    };
    let request = Request {
        focus: 1,
        boundary: 7,
        hkl: 10,
        generation: 3,
        created: Instant::now(),
        action: Action::from_position(0, false, false),
        alt_unverified: false,
    };
    assert!(crossing.accepts(&request));
    let updated = crossing.recheck(&request);
    assert_eq!(updated.hkl, 20);
    assert_eq!(updated.generation, request.generation);
    assert_eq!(updated.created, request.created);
    assert!(crossing.accepts(&Request {
        generation: 4,
        ..updated
    }));
    for other in [
        Request {
            generation: 2,
            ..request
        },
        Request {
            generation: 5,
            ..request
        },
        Request {
            focus: 2,
            ..request
        },
        Request {
            boundary: 8,
            ..request
        },
        Request { hkl: 30, ..request },
        Request {
            action: Action::Manual,
            ..request
        },
        Request {
            action: Action::Delete,
            ..request
        },
    ] {
        assert!(!crossing.accepts(&other));
    }
}

// One opt-in file per scratch session. The worker emits outcomes only,
// coalescing ordinary typing within each field. No event or UIA strings.
use crate::{diagnostics::Reason, host::Request};
use std::{
    fs::File,
    io::{self, Write},
    time::{Duration, Instant},
};

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use typeclaw_core::typing::{Action, PlanError};
use windows::Win32::UI::{
    Input::KeyboardAndMouse::GetKeyboardLayout,
    WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId},
};

static ENABLED: AtomicBool = AtomicBool::new(false);
static WATCH: AtomicU64 = AtomicU64::new(0);

pub fn watch(ticket: u64) {
    if ENABLED.load(Ordering::Relaxed) {
        WATCH.store(ticket, Ordering::Release);
    }
}

pub fn take_watch(typing: impl FnOnce() -> bool) -> Option<u64> {
    take_typing_sample(&WATCH, typing)
}

fn take_typing_sample(watch: &AtomicU64, typing: impl FnOnce() -> bool) -> Option<u64> {
    if watch.load(Ordering::Acquire) == 0 || !typing() {
        return None;
    }
    let id = watch.swap(0, Ordering::AcqRel);
    (id != 0).then_some(id)
}

#[derive(Default, Clone, Copy, PartialEq, Eq)]
pub struct Focus {
    pub hwnd: usize,
    pub thread: u32,
    pub hkl: usize,
    pub foreground: Option<(u32, usize)>,
}

impl Focus {
    pub fn same_editor_layout(self, other: Self) -> bool {
        (self.hwnd, self.thread, self.hkl) == (other.hwnd, other.thread, other.hkl)
    }

    fn layout_agreement(self) -> &'static str {
        match self.foreground {
            Some((_, hkl)) if self.hkl != 0 && hkl == self.hkl => "aligned",
            Some((_, hkl)) if self.hkl != 0 && hkl != 0 => "split",
            _ => "unknown",
        }
    }

    fn foreground_details(self) -> String {
        self.foreground.map_or_else(
            || " foreground_hkl=unknown".into(),
            |(id, hkl)| {
                format!(
                    " foreground_hkl=0x{hkl:08X} foreground_same_thread={}",
                    id == self.thread
                )
            },
        )
    }

    fn sample_foreground(thread: u32, hkl: usize) -> Option<(u32, usize)> {
        if !ENABLED.load(Ordering::Relaxed) {
            return None;
        }
        unsafe {
            let window = GetForegroundWindow();
            if window.is_invalid() {
                return None;
            }
            let id = GetWindowThreadProcessId(window, None);
            if id == 0 {
                return None;
            }
            let layout = if id == thread {
                hkl
            } else {
                GetKeyboardLayout(id).0 as usize
            };
            (layout != 0 && GetForegroundWindow() == window).then_some((id, layout))
        }
    }

    pub fn current() -> Self {
        let Some(hwnd) = crate::host::focus() else {
            return Self::default();
        };
        let thread = unsafe { GetWindowThreadProcessId(hwnd, None) };
        if thread == 0 {
            return Self::default();
        }
        let hkl = unsafe { GetKeyboardLayout(thread).0 as usize };
        let foreground = Self::sample_foreground(thread, hkl);
        if crate::host::focus() != Some(hwnd) {
            return Self::default();
        }
        Self {
            hwnd: hwnd.0 as usize,
            thread,
            hkl,
            foreground,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Arrival {
    pub at: Instant,
    pub focus: Focus,
    pub wait_us: u64,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Switch {
    pub ticket: u64,
    pub original: Focus,
    pub target: usize,
    pub observed: Option<Focus>,
    pub confirmed: Option<Instant>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Stage {
    #[default]
    Focus,
    InputMethod,
    ProcessPolicy,
    FocusedElement,
    FieldSafety,
    OwnerPolicy,
    Ancestry,
    AncestorClass,
    AncestorRole,
    AncestorId,
    AncestorName,
    LogRole,
    TerminalClass,
    WindowAnchor,
    TextControl,
    TextPattern,
    SelectionSupport,
    Writable,
    Context,
    SourcePair,
    ManualArm,
    Coalesce,
    Caret,
    ManualMatch,
    Word,
    Plan,
    Revalidate,
    Range,
    NativeEdit,
    OfficeSelect,
    OfficeWrite,
    RangeSimpleChild,
    RangeClient,
    RangeFocus,
    RangeBridge,
    RangeBridgeIdentity,
    RangeText,
    RangeEditable,
    RangeIdentity,
    BatchPrepare,
    BatchDispatch,
    BatchReadback,
    BatchCaret,
    RangeCommit,
    RangeWrite,
    RangeReadback,
    ValuePattern,
    ValueExtent,
    ValueCompare,
    ValueCommit,
    ValueWrite,
    ValueReadback,
    ValueDocument,
    ValueFinal,
    ValueIdentity,
    ValuePartial,
    ValueUnexpected,
    ValueAppliedAfterError,
    VerifyEdit,
    RestoreCaret,
    BeforeLayout,
    LayoutRequest,
    LayoutConfirm,
    Confirmed,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Route {
    #[default]
    Unknown,
    Native,
    Office,
    Uia,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ValueMatch {
    Old,
    New,
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ValueObservation {
    pub value: ValueMatch,
    pub units: usize,
    pub collapsed: Option<bool>,
}

// Only comparisons leave the worker. Never log handles or UIA identifiers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FocusComparison {
    pub same_root: bool,
    pub same_process: bool,
    pub same_thread: bool,
    pub nested: bool,
    pub same_element: Option<bool>,
    pub same_owner: Option<bool>,
}

#[derive(Default, Clone, Copy, PartialEq, Eq)]
pub struct Progress {
    pub stage: Stage,
    pub route: Route,
    pub field: u64,
    pub alt_unverified: bool,
    pub class_marker: Option<&'static str>,
    pub plan_error: Option<PlanError>,
    pub replaced: bool,
    pub edit_state: Option<typeclaw_core::transaction::Operation>,
    pub switch: Option<Switch>,
    pub ia2: Option<(bool, bool)>,
    pub bridge: Option<&'static str>,
    pub value: Option<ValueObservation>,
    pub waited_for_focus: bool,
    pub transition: Option<FocusComparison>,
}

#[derive(Default)]
pub struct Attempts {
    number: u64,
    pending: Option<(u64, u64, Switch)>,
    previous: Option<(Instant, bool, Progress, Option<Reason>)>,
}

impl Attempts {
    pub fn next_key(
        &mut self,
        file: &mut impl Write,
        ticket: u64,
        next: Focus,
        arrival: Arrival,
        same_field: impl FnOnce(u64) -> Option<bool>,
    ) -> io::Result<()> {
        let Some((attempt, field, switch)) = self.pending.filter(|(_, _, s)| s.ticket == ticket)
        else {
            return Ok(());
        };
        self.pending = None;
        let original = switch.original;
        let field_match = match same_field(field) {
            Some(true) => "true",
            Some(false) => "false",
            None => "unknown",
        };
        // An HKL in a different window is not evidence of continuation.
        let same_editor = next.hwnd == original.hwnd
            && next.thread == original.thread
            && arrival.focus.hwnd == original.hwnd
            && arrival.focus.thread == original.thread
            && field_match == "true";
        let continuation = match (same_editor, next.hkl) {
            (false, _) | (_, 0) => "unverified",
            (_, hkl) if hkl == switch.target => "target",
            _ => "different",
        };
        writeln!(
            file,
            "attempt={attempt} field={field} stage=NextTyping next_hkl=0x{:08X} focus_known={} same_hwnd={} same_thread={} matches_target={} after_confirmation={} same_field_at_read={field_match}{} arrival_hkl=0x{:08X} same_window_during_wait={} guard_us={} continuation={continuation} foreground_layout={}",
            next.hkl,
            next.hwnd != 0,
            next.hwnd == original.hwnd,
            next.thread == original.thread,
            next.hkl == switch.target,
            switch.confirmed.is_some_and(|time| arrival.at >= time),
            next.foreground_details(),
            arrival.focus.hkl,
            next.hwnd != 0
                && next.hwnd == arrival.focus.hwnd
                && next.thread == arrival.focus.thread,
            arrival.wait_us,
            next.layout_agreement()
        )
    }

    fn write(
        &mut self,
        file: &mut impl Write,
        (now, action, hkl): (Instant, Action, usize),
        progress: Progress,
        result: Result<bool, Reason>,
        collision: crate::selection::Collision,
    ) -> io::Result<()> {
        let manual = matches!(action, Action::Arm | Action::Manual);
        let error = result.err();
        // Queue invalidations are normal while the physical token is growing.
        if !manual
            && collision == crate::selection::Collision::None
            && (result == Ok(false)
                || (error == Some(Reason::StaleRequest)
                    && matches!(
                        progress.stage,
                        Stage::Focus | Stage::Context | Stage::Coalesce | Stage::TextPattern
                    )))
        {
            return Ok(());
        }
        let previous = self.previous.replace((now, manual, progress, error));
        let same = previous.is_some_and(|(at, mode, p, _)| {
            mode == manual
                && p.field == progress.field
                && now.saturating_duration_since(at) < Duration::from_secs(1)
                && action != Action::Arm
                && p.stage != Stage::Confirmed
        });
        if !same {
            self.number += 1;
        } else if collision == crate::selection::Collision::None
            && previous.is_some_and(|(_, _, p, e)| p == progress && e == error)
        {
            return Ok(());
        }
        let mode = if manual { "manual" } else { "auto" };
        let hint = if progress.alt_unverified {
            " menu=alt_not_verified"
        } else {
            ""
        };
        let (code, _, os) = match error {
            Some(e) => e.parts(),
            None => (
                if result == Ok(true) {
                    "corrected"
                } else if progress.stage == Stage::Confirmed {
                    "switched"
                } else {
                    "ready"
                },
                None,
                0,
            ),
        };
        let marker = progress
            .class_marker
            .map_or_else(String::new, |m| format!(" class_rule={m}"));
        let readback = progress.value.map_or_else(String::new, |obs| {
            let state = match obs.collapsed {
                Some(true) => "collapsed",
                Some(false) => "selected",
                None => "unknown",
            };
            format!(
                " value={:?} units={} selection={state}",
                obs.value, obs.units
            )
        });
        let focus = if progress.waited_for_focus {
            " waited_for_focus=true"
        } else {
            ""
        };
        let transition = progress.transition.map_or_else(String::new, |c| {
            let flag = |v| match v {
                Some(true) => "true",
                Some(false) => "false",
                None => "unknown",
            };
            format!(
                " hwnd_changed=true same_root={} same_process={} same_thread={} nested={} same_element={} same_owner={}",
                c.same_root, c.same_process, c.same_thread, c.nested, flag(c.same_element), flag(c.same_owner)
            )
        });
        let mut details = String::new();
        if let Some(reason) = progress.plan_error {
            details.push_str(&format!(" plan={reason:?}"));
        }
        if let Some(bridge) = progress.bridge {
            details.push_str(&format!(" bridge={bridge}"));
        }
        if let Some((text, editable)) = progress.ia2 {
            details.push_str(&format!(" msaa_text={text} msaa_editable={editable}"));
        }
        if let Some(state) = progress.edit_state {
            details.push_str(" transaction=");
            details.push_str(&state.code().to_string_lossy());
        }
        if progress.replaced {
            details.push_str(" edit=verified");
        }
        if let Some(s) = progress.switch {
            self.pending = Some((self.number, progress.field, s));
            details.push_str(&format!(" requested=0x{:08X}", s.target));
            if let Some(obs) = s.observed {
                details.push_str(&format!(
                    " observed=0x{:08X} same_hwnd={} same_thread={}",
                    obs.hkl,
                    obs.hwnd == s.original.hwnd,
                    obs.thread == s.original.thread
                ));
                details.push_str(&obs.foreground_details());
                if s.confirmed.is_some() {
                    details.push_str(&format!(" confirmed=0x{:08X}", obs.hkl));
                }
                details.push_str(&format!(" foreground_layout={}", obs.layout_agreement()));
            }
        }
        writeln!(
            file,
            "attempt={} field={} mode={} hkl=0x{:08X} route={:?} stage={:?} result={} os=0x{:08X} collision={:?}{hint}{marker}{readback}{focus}{transition}{details}",
            self.number,
            progress.field,
            mode,
            hkl,
            progress.route,
            progress.stage,
            code,
            os,
            collision
        )
    }
}

pub fn open() -> io::Result<Option<File>> {
    let file = std::env::var_os("TYPECLAW_STAGE_LOG")
        .filter(|p| !p.is_empty())
        .map(File::create_new)
        .transpose()?;
    ENABLED.store(file.is_some(), Ordering::Relaxed);
    Ok(file)
}

pub fn report(
    file: &mut Option<File>,
    attempts: &mut Attempts,
    request: &Request,
    progress: Progress,
    result: Result<bool, Reason>,
) {
    if let Some(out) = file
        && attempts
            .write(
                out,
                (request.created, request.action, request.hkl),
                progress,
                result,
                crate::selection::EDIT.collision(),
            )
            .is_err()
    {
        *file = None;
    }
}

#[test]
fn trace_separates_attempts_fields_and_modes_but_never_emits_input() -> io::Result<()> {
    use crate::selection::Collision;
    use typeclaw_core::{PhysicalKey, sources::Stroke};
    let mut log = Attempts::default();
    let mut out = Vec::new();
    let now = Instant::now();
    let mut trace = Progress {
        field: 1,
        alt_unverified: false,
        class_marker: None,
        stage: Stage::TextPattern,
        route: Route::Uia,
        ..Progress::default()
    };
    for key in [PhysicalKey::Q, PhysicalKey::Y] {
        let action = Action::Letter(Stroke {
            key,
            shift: true,
            caps: false,
        });
        log.write(
            &mut out,
            (now, action, 1),
            trace,
            Err(Reason::NoRange),
            Collision::None,
        )?;
    }
    trace.field = 2;
    trace.class_marker = Some("shell_container");
    log.write(
        &mut out,
        (now, Action::Arm, 1),
        trace,
        Err(Reason::NoRange),
        Collision::None,
    )?;
    log.write(
        &mut out,
        (now, Action::Manual, 1),
        trace,
        Err(Reason::NoRange),
        Collision::None,
    )?;
    trace.alt_unverified = true;
    trace.stage = Stage::ValuePartial;
    trace.waited_for_focus = true;
    trace.transition = Some(FocusComparison {
        same_root: true,
        same_process: true,
        same_thread: true,
        nested: true,
        same_element: Some(true),
        same_owner: Some(true),
    });
    trace.value = Some(ValueObservation {
        value: ValueMatch::Other,
        units: 1,
        collapsed: Some(false),
    });
    log.write(
        &mut out,
        (now + Duration::from_secs(2), Action::Manual, 2),
        trace,
        Err(Reason::EditFailed(5)),
        Collision::ValueTimeout,
    )?;
    assert_eq!(
        String::from_utf8_lossy(&out),
        concat!(
            "attempt=1 field=1 mode=auto hkl=0x00000001 route=Uia stage=TextPattern result=unverified_text_range os=0x00000000 collision=None\n",
            "attempt=2 field=2 mode=manual hkl=0x00000001 route=Uia stage=TextPattern result=unverified_text_range os=0x00000000 collision=None class_rule=shell_container\n",
            "attempt=3 field=2 mode=manual hkl=0x00000002 route=Uia stage=ValuePartial result=edit_failed os=0x00000005 collision=ValueTimeout menu=alt_not_verified class_rule=shell_container value=Other units=1 selection=selected waited_for_focus=true hwnd_changed=true same_root=true same_process=true same_thread=true nested=true same_element=true same_owner=true\n"
        )
    );
    Ok(())
}

#[test]
fn next_layout_is_correlated_once_even_when_focus_or_thread_changes() -> io::Result<()> {
    let now = Instant::now();
    let before = Focus {
        hwnd: 321,
        thread: 123,
        hkl: 1,
        foreground: Some((124, 1)),
    };
    let target = Focus { hkl: 2, ..before };
    assert_eq!(target.layout_agreement(), "split");
    assert_eq!(before.layout_agreement(), "aligned");
    assert_eq!(Focus::default().layout_agreement(), "unknown");
    assert!(target.same_editor_layout(Focus {
        foreground: None,
        ..target
    }));
    assert!(!target.same_editor_layout(before));
    let mut log = Attempts::default();
    let mut out = Vec::new();
    log.write(
        &mut out,
        (now, Action::Manual, 1),
        Progress {
            field: 5,
            stage: Stage::Confirmed,
            replaced: true,
            switch: Some(Switch {
                ticket: 7,
                original: before,
                target: 2,
                observed: Some(target),
                confirmed: Some(now),
            }),
            ..Progress::default()
        },
        Ok(true),
        crate::selection::Collision::None,
    )?;
    let arrival = Arrival {
        at: now,
        focus: before,
        wait_us: 42,
    };
    log.next_key(&mut out, 6, before, arrival, |_| None)?;
    log.next_key(
        &mut out,
        7,
        Focus {
            hwnd: 432,
            thread: 234,
            hkl: 3,
            foreground: Some((234, 3)),
        },
        arrival,
        |id| Some(id != 5),
    )?;
    log.next_key(&mut out, 7, target, arrival, |_| None)?;
    let lines = String::from_utf8_lossy(&out);
    assert_eq!(lines.lines().count(), 2);
    assert!(lines.contains("edit=verified requested=0x00000002 observed=0x00000002"));
    assert!(
        lines.contains(
            "foreground_hkl=0x00000001 foreground_same_thread=false confirmed=0x00000002"
        )
    );
    assert!(lines.contains("foreground_hkl=0x00000003 foreground_same_thread=true"));
    assert!(lines.contains("attempt=1 field=5 stage=NextTyping next_hkl=0x00000003 focus_known=true same_hwnd=false same_thread=false matches_target=false after_confirmation=true same_field_at_read=false"));
    assert!(lines.contains("arrival_hkl=0x00000001 same_window_during_wait=false guard_us=42"));
    assert!(lines.contains("confirmed=0x00000002 foreground_layout=split"));
    assert!(lines.contains("continuation=unverified foreground_layout=aligned"));
    assert!(!lines.contains("321") && !lines.contains("234"));
    Ok(())
}

#[test]
fn only_the_next_typing_key_consumes_a_layout_sample() {
    let ticket = AtomicU64::new(7);
    for _ in 0..3 {
        assert_eq!(take_typing_sample(&ticket, || false), None);
    }
    assert_eq!(take_typing_sample(&ticket, || true), Some(7));
    assert_eq!(take_typing_sample(&ticket, || true), None);
}

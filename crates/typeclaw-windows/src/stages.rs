use typeclaw_core::typing::Action;
// One opt-in file per scratch session. The worker emits outcomes only,
// coalescing ordinary typing within each field. No event or UIA strings.
use crate::{diagnostics::Reason, host::Request};
use std::{
    fs::File,
    io::{self, Write},
    time::{Duration, Instant},
};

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
    RangeCapability,
    RangeCommit,
    RangeWrite,
    RangeReadback,
    ValuePattern,
    ValueExtent,
    ValueCompare,
    ValueCommit,
    ValueWrite,
    ValueReadback,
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
    pub value: Option<ValueObservation>,
    pub waited_for_focus: bool,
    pub transition: Option<FocusComparison>,
}

#[derive(Default)]
pub struct Attempts {
    number: u64,
    previous: Option<(Instant, bool, Progress, Option<Reason>)>,
}

impl Attempts {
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
        writeln!(
            file,
            "attempt={} field={} mode={} hkl=0x{:08X} route={:?} stage={:?} result={} os=0x{:08X} collision={:?}{hint}{marker}{readback}{focus}{transition}",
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
    std::env::var_os("TYPECLAW_STAGE_LOG")
        .filter(|p| !p.is_empty())
        .map(File::create_new)
        .transpose()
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

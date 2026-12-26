mod field;
mod flow;
mod ia2;
mod office;
mod range;
mod transaction;

use crate::{
    diagnostics::Reason,
    host::{Crossing, Request},
    layouts::Layouts,
    stages::{Focus, Progress, Route, Stage, Switch},
};
use field::Field;
#[cfg(test)]
use field::executable;
use std::path::Path;
use typeclaw_core::{
    Engine, HostContext, ObservationAction,
    typing::{Action, Check, PlanError, Replacement, Typing},
};
use typeclaw_host_config::{HostSurfaceFactsView, ResolvedHostConfig};
use windows::{
    Win32::{
        Foundation::*,
        System::Threading::*,
        UI::{
            Accessibility::*,
            Controls::{EM_GETPASSWORDCHAR, EM_GETSEL, EM_REPLACESEL, EM_SETSEL},
            WindowsAndMessaging::*,
        },
    },
    core::PWSTR,
};

fn native_class(hwnd: HWND) -> Option<bool> {
    let mut name = [0; 64];
    unsafe {
        let n = GetClassNameW(hwnd, &mut name);
        if n == 0 {
            return None;
        }
        let mut ascii = [0; 64];
        for (dest, &unit) in ascii.iter_mut().zip(&name[..n as usize]) {
            *dest = u8::try_from(unit).unwrap_or(b'?').to_ascii_lowercase();
        }
        let class = std::str::from_utf8(&ascii[..n as usize]).ok()?;
        Some(matches!(
            class,
            "edit" | "richedit20w" | "richedit50w" | "richeditd2dpt" | "richeditd2d"
        ))
    }
}

fn editable(hwnd: HWND) -> Option<()> {
    if !native_class(hwnd)? {
        return None;
    }
    unsafe {
        let style = GetWindowLongW(hwnd, GWL_STYLE);
        if style == 0
            || style & (ES_PASSWORD | ES_READONLY) != 0
            || !IsWindowUnicode(hwnd).as_bool()
        {
            return None;
        }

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
    caret: u32,
    trailing: u32,
    plan: &Replacement,
    mut current: impl FnMut(bool) -> Result<(), Reason>,
    mut unchanged_input: impl FnMut() -> bool,
) -> Result<(), Reason> {
    let end = caret.checked_add(trailing).ok_or(Reason::EditFailed(0))?;
    let start = u32::try_from(plan.delete)
        .ok()
        .and_then(|n| end.checked_sub(n))
        .ok_or(Reason::EditFailed(0))?;
    let text: Vec<u16> = plan.text.encode_utf16().chain([0]).collect();
    if text.len() != plan.delete + 1 || text[..plan.delete].contains(&0) {
        return Err(Reason::EditFailed(0));
    }
    editable(hwnd).ok_or(Reason::EditorRejected)?;
    if selection(hwnd)? != (caret, caret) {
        return Err(Reason::StaleRequest);
    }
    current(false)?;
    select(hwnd, start, end)?;
    if selection(hwnd)? != (start, end) {
        return Err(Reason::EditFailed(0));
    }
    if let Err(reason) = current(true) {
        // Only undo our own selection before dispatch. Never roll back a
        // delivered or timed-out write, or move a selection made by the user.
        if unchanged_input()
            && editable(hwnd).is_some()
            && selection(hwnd) == Ok((start, end))
            && unchanged_input()
        {
            select(hwnd, caret, caret)?;
        }
        return Err(reason);
    }
    if selection(hwnd)? != (start, end) || !unchanged_input() {
        return Err(Reason::StaleRequest);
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

#[derive(Default)]
pub struct Session {
    pub trace: Progress,
    fields: field::Contexts,
    typing: Typing,
    crossing: Option<Crossing>,
    boundary: u64,
    last_key: Option<(u64, usize, std::time::Instant)>,
    armed: Option<(u64, u64, range::Position)>,
}

impl Session {
    pub fn reject(&mut self, action: Action, reason: Reason) {
        self.armed = None;
        // A transient read failure loses this gesture, not the verified
        // strokes. A new tap must capture and match a fresh position.
        if matches!(reason, Reason::StaleRequest | Reason::NoCorrectionPlan(_))
            || (matches!(action, Action::Arm | Action::Manual)
                && reason == Reason::NoRange
                && matches!(self.trace.stage, Stage::ManualArm | Stage::Caret))
        {
            return;
        }
        self.crossing = None;
        self.typing = Typing::default();
        self.last_key = None;
    }

    fn failed_edit(
        &mut self,
        engine: &mut Engine,
        reason: Reason,
        superseded: impl FnOnce() -> bool,
    ) {
        if reason == Reason::StaleRequest && superseded() && self.typing.interrupt_automatic(engine)
        {
            return;
        }
        self.typing.reset(engine);
    }

    pub fn handle(
        &mut self,
        request: &Request,
        ui: &IUIAutomation,
        config: &ResolvedHostConfig,
        layouts: &mut Layouts,
        engine: &mut Engine,
        wait: impl FnOnce(&Request, u32) -> Result<(), Reason>,
    ) -> Result<bool, Reason> {
        self.trace = Progress {
            alt_unverified: request.alt_unverified,
            ..Progress::default()
        };
        let trace = &mut self.trace;
        let updated;
        let request = if let Some(crossing) = &self.crossing
            && crossing.accepts(request)
        {
            updated = crossing.recheck(request);
            &updated
        } else {
            self.crossing = None;
            request
        };
        // A newer letter may have inherited an uncommitted proposal. If
        // discovery itself times out, it must also go through failed_edit.
        let mut planned = self.typing.pending().is_some();
        let mut transaction = request.clone();
        let result = (|| {
            let hwnd = request.same_context()?;
            let mut field = Field::discover(ui, hwnd, request, config, &mut self.fields, trace)?;
            let id = trace.field;
            if self
                .crossing
                .as_ref()
                .is_some_and(|switch| switch.field != id)
            {
                return Err(Reason::FocusChanged);
            }
            if field.office.is_some() {
                trace.route = Route::Office;
            }
            trace.stage = Stage::Context;
            request.same_context()?;
            let policy = HostContext {
                automatic_switching_disabled: !field.automatic,
                ..Default::default()
            };
            if self.boundary != request.boundary || engine.host_context() != policy {
                self.typing.reset(engine);
                self.boundary = request.boundary;
                self.armed = None;
            }
            engine.set_host_context(policy);
            let pressed = self.armed.take();
            let interval_us = self
                .last_key
                .replace((id, request.hkl, request.created))
                .filter(|&(previous, layout, _)| previous == id && layout == request.hkl)
                .map_or(u64::MAX, |(_, _, at)| {
                    request.created.saturating_duration_since(at).as_micros() as u64
                });
            if request.action != Action::Manual {
                request.remember(request.hkl, None);
            }
            trace.stage = Stage::SourcePair;
            layouts.refresh(engine.bundle());
            if !layouts
                .sources
                .installed
                .iter()
                .any(|s| s.id == request.hkl as u64)
            {
                return Err(Reason::UnsupportedHkl(request.hkl));
            }
            let pair = layouts.sources.resolve(id, request.hkl as u64, [0, 0]);
            if self.typing.bind(engine, id, pair) == 0 {
                return Err(Reason::NoCorrectionPlan(request.hkl));
            }
            let manual = request.action == Action::Manual;
            if !manual {
                let decision = self.typing.observe(engine, request.action);
                if request.action != Action::Arm
                    && !self.typing.probing()
                    && !matches!(decision, ObservationAction::SwitchFutureLayout(_))
                {
                    return Ok(false);
                }
            }
            // Arming and matching a gesture alone do not create a plan.
            planned = !manual && request.action != Action::Arm;
            request.current()?;
            let mut edit = transaction::Edit {
                request: &mut transaction,
                config,
                field: &mut field,
                layouts,
                limit: self.typing.sample_radius(engine) as i32,
            };
            if request.action == Action::Arm {
                trace.stage = Stage::ManualArm;
                let position = edit.capture()?;
                self.armed = Some((id, request.generation, position));
                return Ok(false);
            }
            trace.stage = Stage::Coalesce;
            wait(request, self.typing.delay_ms(interval_us))?;
            trace.stage = Stage::Caret;
            let mut before = edit.capture()?;
            if manual {
                trace.stage = Stage::ManualMatch;
                let (previous, sequence, position) = pressed.ok_or(Reason::StaleRequest)?;
                if previous != id || sequence != request.generation || !before.matches(&position) {
                    return Err(Reason::StaleRequest);
                }
                self.typing.observe(engine, Action::Manual);
                planned = true;
            }
            trace.stage = Stage::Plan;
            let probing = self.typing.probing();
            let mut retried = false;
            let word = loop {
                match self
                    .typing
                    .prepare_detailed(engine, &before.snapshot, retried)
                {
                    Ok(word) => break word,
                    Err(PlanError::Wait(ms)) => {
                        trace.stage = Stage::Word;
                        std::thread::sleep(std::time::Duration::from_millis(ms.into()));
                        let next = edit.capture()?;
                        if !next.follows(&before) {
                            // A changed caret disqualifies even a queued successor.
                            self.typing.reset(engine);
                            return Err(Reason::StaleRequest);
                        }
                        before = next;
                        trace.stage = Stage::Plan;
                        retried = true;
                    }
                    Err(_) if probing => return Ok(false),
                    Err(reason) => {
                        trace.plan_error = Some(reason);
                        return Err(Reason::NoCorrectionPlan(request.hkl));
                    }
                }
            };
            trace.stage = Stage::Revalidate;
            let pending = self
                .typing
                .pending()
                .ok_or(Reason::NoCorrectionPlan(request.hkl))?;
            let verified = edit.revalidate(&before, &word, pending, trace)?;
            let target = self
                .typing
                .destination()
                .ok_or(Reason::NoCorrectionPlan(request.hkl))? as usize;
            let edited = pending.delete != 0;
            let mut flow = edit.flow();
            let applied = edit.apply(verified, &word, pending, trace, &mut flow);
            // A pre-write interruption leaves the original token pending.
            // Even an uncertain dispatch requires proof of a converted prefix.
            if applied.is_ok() || flow.write_dispatched() {
                self.typing
                    .submit()
                    .ok_or(Reason::NoCorrectionPlan(request.hkl))?;
            }
            let _selection = applied?;
            let batch = trace.stage == Stage::BatchCaret;
            trace.replaced = edited;
            trace.stage = Stage::BeforeLayout;
            edit.current()?;
            let request = &*edit.request;
            let hwnd = edit.field.hwnd;
            let original = Focus {
                hwnd: hwnd.0 as usize,
                thread: edit.field.thread,
                hkl: request.hkl,
                foreground: None,
            };
            trace.stage = Stage::LayoutRequest;
            trace.switch = Some(Switch {
                ticket: request.generation,
                original,
                target,
                observed: None,
                confirmed: None,
            });
            // Batch admission armed this before the edit became visible.
            // Re-arming here could report the second key as the first.
            if !batch {
                crate::stages::watch(request.generation);
            }
            // The OS may change HKL before the worker sees confirmation.
            // Only the menu hint spans that gap. Edit authorization never does.
            if target != request.hkl {
                request.remember(request.hkl, Some(target));
                unsafe {
                    PostMessageW(
                        Some(hwnd),
                        WM_INPUTLANGCHANGEREQUEST,
                        WPARAM(0),
                        LPARAM(target as isize),
                    )
                    .map_err(|e| Reason::LayoutRequestFailed(target, e.code().0 as u32))?;
                }
            }
            trace.stage = Stage::LayoutConfirm;
            let sent = std::time::Instant::now();
            loop {
                let observed = Focus::current();
                let switch = trace.switch.as_mut().ok_or(Reason::FocusUnavailable)?;
                switch.observed = Some(observed);
                if observed.hwnd != original.hwnd || observed.thread != original.thread {
                    return Err(Reason::FocusChanged);
                }
                let actual = observed.hkl;
                if actual == target && !edit.field.native {
                    // A browser can change fields without changing its HWND or HKL.
                    edit.field.validate_focused_element()?;
                    let checked = Focus::current();
                    switch.observed = Some(checked);
                    if !checked.same_editor_layout(observed) {
                        return Err(Reason::FocusChanged);
                    }
                }
                match self.typing.check_source(
                    engine,
                    actual as u64,
                    sent.elapsed().as_millis() as u64,
                ) {
                    Ok(()) => {
                        switch.confirmed = Some(std::time::Instant::now());
                        self.crossing = request
                            .crossing(id, target)
                            .filter(|_| self.typing.interrupt_automatic(engine));
                        break;
                    }
                    Err(Check::Wait(ms)) => {
                        std::thread::sleep(std::time::Duration::from_millis(ms.into()))
                    }
                    Err(Check::Reject) => return Err(Reason::LayoutRequestFailed(target, 0)),
                }
            }
            trace.stage = Stage::Confirmed;
            if trace.transition.is_some() {
                self.fields.confirmed_window(id, hwnd);
            }
            request.remember(target, None);
            Ok(edited)
        })();
        if let Err(reason) = result {
            if matches!(trace.stage, Stage::LayoutRequest | Stage::LayoutConfirm) {
                transaction.remember(request.hkl, None);
            }
            if planned {
                self.failed_edit(engine, reason, || request.superseded_in_context());
            }
            if let Some(t) = crate::timing::METRICS.get() {
                t.failed.elapsed(request.created);
            }
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use typeclaw_core::{
        EngineConfig, Layout,
        PhysicalKey::*,
        data::LanguageBundle,
        sources::{MAP_LEN, Pair, Source, Stroke, WIDTH},
    };
    use windows::core::w;

    fn fixture() -> Result<(Engine, Pair), Box<dyn std::error::Error>> {
        let bundle = LanguageBundle::embedded()?;
        let source = |id, layout| {
            let mut m = [0; MAP_LEN];
            for (i, ch) in m.iter_mut().enumerate() {
                if let Some(key) = typeclaw_core::PhysicalKey::from_index((i % WIDTH) as u8) {
                    let kb = &bundle.pack(layout).keyboard;
                    let caps = i / WIDTH >= 2 && kb.render(key, false).is_alphabetic();
                    *ch = kb.render(key, ((i / WIDTH) & 1 == 1) ^ caps) as u32;
                }
            }
            Source::probe(id, m, &bundle)
        };
        let pair = Pair {
            active: source(1, Layout::English).ok_or("English")?,
            target: source(2, Layout::Secondary).ok_or("secondary")?,
        };
        Ok((Engine::new(EngineConfig::default(), bundle)?, pair))
    }

    #[test]
    fn expiry_before_the_first_caret_read_restores_the_actual_layout()
    -> Result<(), Box<dyn std::error::Error>> {
        let (mut engine, pair) = fixture()?;
        let mut session = Session::default();
        session.typing.bind(&mut engine, 7, Some(pair));
        for key in [G, H, S, D] {
            session.typing.observe(
                &mut engine,
                Action::Letter(Stroke {
                    key,
                    shift: false,
                    caps: false,
                }),
            );
        }
        assert!(session.typing.queued_automatic());
        session.failed_edit(&mut engine, Reason::StaleRequest, || false);
        session.reject(Action::Space, Reason::StaleRequest);
        assert_eq!(engine.current_layout(), Layout::English);
        assert!(session.typing.pending().is_none());
        assert!(!session.typing.resume(&mut engine));
        Ok(())
    }

    #[test]
    fn only_an_interrupted_automatic_read_can_resume() -> Result<(), Box<dyn std::error::Error>> {
        for (submitted, superseded, reason, resume) in [
            (false, true, Reason::StaleRequest, true),
            (true, true, Reason::StaleRequest, false),
            (false, false, Reason::StaleRequest, false),
            (false, true, Reason::NoRange, false),
        ] {
            let (mut engine, pair) = fixture()?;
            let mut session = Session::default();
            session.typing.bind(&mut engine, 7, Some(pair));
            let letter = |key| {
                Action::Letter(Stroke {
                    key,
                    shift: false,
                    caps: false,
                })
            };
            for key in [G, H, S, D] {
                session.typing.observe(&mut engine, letter(key));
            }
            let sample = typeclaw_core::edit::Snapshot::new("ghsd".into(), "");
            assert!(session.typing.prepare(&engine, &sample, false).is_ok());
            if submitted {
                session.typing.submit().ok_or("submit")?;
            }
            session.failed_edit(&mut engine, reason, || superseded);
            assert_eq!(session.typing.queued_automatic(), resume);
            for key in [B, N] {
                session.typing.observe(&mut engine, letter(key));
            }
            let complete = typeclaw_core::edit::Snapshot::new("ghsdbn".into(), "");
            assert_eq!(
                session.typing.prepare(&engine, &complete, false).is_ok(),
                resume
            );
            let mixed = typeclaw_core::edit::Snapshot::new("привbn".into(), "");
            assert_eq!(
                session.typing.prepare(&engine, &mixed, false).is_ok(),
                submitted && superseded && reason == Reason::StaleRequest
            );
        }
        Ok(())
    }

    #[test]
    fn repeated_taps_survive_missed_caret_reads_but_not_focus_loss()
    -> Result<(), Box<dyn std::error::Error>> {
        let (mut engine, pair) = fixture()?;
        let mut session = Session::default();
        session.typing.bind(&mut engine, 7, Some(pair));
        for key in [P, O, R, T] {
            session.typing.observe(
                &mut engine,
                Action::Letter(Stroke {
                    key,
                    shift: false,
                    caps: false,
                }),
            );
        }
        for i in 0..21 {
            let (before, expected, target) = if i % 2 == 0 {
                ("port", "зщке", 2)
            } else {
                ("зщке", "port", 1)
            };
            if i == 3 || i == 10 {
                session.trace.stage = Stage::ManualArm;
                session.reject(Action::Arm, Reason::NoRange);
                session.reject(Action::Manual, Reason::StaleRequest);
            }
            if i == 6 {
                session.trace.stage = Stage::Caret;
                session.reject(Action::Manual, Reason::NoRange);
            }
            session.typing.observe(&mut engine, Action::Arm);
            session.typing.observe(&mut engine, Action::Manual);
            let snapshot = typeclaw_core::edit::Snapshot::new(before.into(), "");
            assert!(session.typing.prepare(&engine, &snapshot, false).is_ok());
            assert_eq!(session.typing.submit().ok_or("tap")?.text, expected);
            assert_eq!(session.typing.check_source(&mut engine, target, 0), Ok(()));
        }
        session.typing.observe(&mut engine, Action::Space);
        session.typing.observe(
            &mut engine,
            Action::Letter(Stroke {
                key: P,
                shift: false,
                caps: false,
            }),
        );
        assert_eq!(engine.current_layout(), Layout::Secondary);
        session.typing.observe(&mut engine, Action::Manual);
        assert_eq!(
            session.typing.pending().ok_or("next key")?.inverse_text,
            "з"
        );
        session.reject(Action::Arm, Reason::FocusChanged);
        assert!(session.typing.pair().is_none());
        session.typing.bind(&mut engine, 8, Some(fixture()?.1));
        let other = typeclaw_core::edit::Snapshot::new("port".into(), "");
        assert_eq!(
            session.typing.prepare_detailed(&engine, &other, false),
            Err(PlanError::NoToken)
        );
        session.typing.observe(&mut engine, Action::Arm);
        session.typing.observe(&mut engine, Action::Manual);
        assert!(session.typing.prepare(&engine, &other, false).is_ok());
        assert_eq!(session.typing.submit().ok_or("fresh tap")?.text, "зщке");
        assert_eq!(session.typing.check_source(&mut engine, 2, 0), Ok(()));
        Ok(())
    }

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
    fn late_prefix_cancellation_leaves_all_physical_input_and_no_selection()
    -> windows::core::Result<()> {
        unsafe {
            let hwnd = CreateWindowExW(
                Default::default(),
                w!("EDIT"),
                w!("ghsd"),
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
            let plan = Replacement {
                target: Layout::Secondary,
                delete: 4,
                text: "прив".into(),
                inverse_text: "ghsd".into(),
                trailing: 0,
            };
            assert_eq!(select(hwnd, 4, 4), Ok(()));
            let result = replace(
                hwnd,
                4,
                0,
                &plan,
                |selected| {
                    if selected {
                        Err(Reason::StaleRequest)
                    } else {
                        Ok(())
                    }
                },
                || true,
            );
            assert_eq!(result, Err(Reason::StaleRequest));
            assert_eq!(selection(hwnd), Ok((4, 4)));
            for key in b"bn" {
                SendMessageW(hwnd, WM_CHAR, Some(WPARAM(*key as usize)), Some(LPARAM(1)));
            }
            let mut buf = [0; 32];
            let len = GetWindowTextW(hwnd, &mut buf);
            assert_eq!(String::from_utf16_lossy(&buf[..len as usize]), "ghsdbn");
            assert_eq!(selection(hwnd), Ok((6, 6)));
            let plan = Replacement {
                target: Layout::Secondary,
                delete: 6,
                text: "привіт".into(),
                inverse_text: "ghsdbn".into(),
                trailing: 0,
            };
            assert_eq!(replace(hwnd, 6, 0, &plan, |_| Ok(()), || true), Ok(()));
            let len = GetWindowTextW(hwnd, &mut buf);
            assert_eq!(String::from_utf16_lossy(&buf[..len as usize]), "привіт");
            assert_eq!(selection(hwnd), Ok((6, 6)));
            // Never erase an intervening user selection, even in the same HWND.
            let _ = replace(
                hwnd,
                6,
                0,
                &plan,
                |selected| {
                    if selected {
                        select(hwnd, 1, 3)?;
                        return Err(Reason::StaleRequest);
                    }
                    Ok(())
                },
                || true,
            );
            assert_eq!(selection(hwnd), Ok((1, 3)));
            // A click can reselect the identical range during the final read.
            assert_eq!(select(hwnd, 6, 6), Ok(()));
            let mut checks = 0;
            let result = replace(
                hwnd,
                6,
                0,
                &plan,
                |selected| {
                    if selected {
                        Err(Reason::StaleRequest)
                    } else {
                        Ok(())
                    }
                },
                || {
                    checks += 1;
                    if checks == 2 {
                        assert_eq!(select(hwnd, 0, 6), Ok(()));
                        return false;
                    }
                    true
                },
            );
            assert_eq!(result, Err(Reason::StaleRequest));
            assert_eq!(checks, 2);
            assert_eq!(selection(hwnd), Ok((0, 6)));
            DestroyWindow(hwnd)?;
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
            let plan = Replacement {
                target: Layout::Secondary,
                delete: 4,
                text: "зщке".into(),
                inverse_text: "port".into(),
                trailing: 0,
            };
            assert!(select(hwnd, 11, 11).is_ok());
            assert_eq!(
                replace(hwnd, 3, 0, &plan, |_| Ok(()), || true),
                Err(Reason::EditFailed(0))
            );
            assert_eq!(
                replace(hwnd, 10, 0, &plan, |_| Ok(()), || true),
                Err(Reason::StaleRequest)
            );
            let mut checks = 0;
            assert_eq!(
                replace(
                    hwnd,
                    11,
                    0,
                    &plan,
                    |_| {
                        checks += 1;
                        (checks == 1).then_some(()).ok_or(Reason::FocusChanged)
                    },
                    || false
                ),
                Err(Reason::FocusChanged)
            );
            assert_eq!(selection(hwnd), Ok((7, 11)));
            assert!(select(hwnd, 11, 11).is_ok());
            // The final EM_GETSEL can return our range after input changed.
            assert_eq!(
                replace(hwnd, 11, 0, &plan, |_| Ok(()), || false),
                Err(Reason::StaleRequest)
            );
            assert_eq!(selection(hwnd), Ok((7, 11)));
            assert!(select(hwnd, 11, 11).is_ok());
            assert!(replace(hwnd, 11, 0, &plan, |_| Ok(()), || true).is_ok());
            let read = || {
                let mut buf = [0; 64];
                let len = GetWindowTextW(hwnd, &mut buf);
                String::from_utf16_lossy(&buf[..len as usize])
            };
            assert_eq!(read(), "prefix зщке suffix");
            SendMessageW(hwnd, EM_UNDO, None, None);
            assert_eq!(read(), "prefix port suffix");
            assert!(select(hwnd, 9, 9).is_ok());
            assert!(replace(hwnd, 9, 2, &plan, |_| Ok(()), || true).is_ok());
            assert_eq!(read(), "prefix зщке suffix");
            SendMessageW(hwnd, EM_UNDO, None, None);
            assert_eq!(read(), "prefix port suffix");

            let (mut engine, pair) = fixture().map_err(|_| E_FAIL)?;
            for (initial, caret, original, trailing, result) in [
                (w!("ghsdbn,ghsdbn"), 11, "ghsdbn", 2, "ghsdbn,привіт"),
                (
                    w!("#[derive(Debug, PartialEq, Eq)]"),
                    20,
                    "PartialEq",
                    5,
                    "#[derive(Debug, ЗфкешфдУй, Eq)]",
                ),
            ] {
                SetWindowTextW(hwnd, initial)?;
                let before = read();
                assert!(select(hwnd, caret, caret).is_ok());
                let mut typing = Typing::default();
                typing.bind(&mut engine, 1, Some(pair.clone()));
                typing.observe(&mut engine, Action::Arm);
                typing.observe(&mut engine, Action::Manual);
                let sample = typeclaw_core::edit::Snapshot::from_utf16(
                    &before.encode_utf16().collect::<Vec<_>>(),
                    caret as usize,
                )
                .ok_or(E_FAIL)?;
                let word = typing
                    .prepare(&engine, &sample, false)
                    .map_err(|_| E_FAIL)?;
                let plan = typing.submit().ok_or(E_FAIL)?;
                assert_eq!((word.text, plan.trailing), (original, trailing));
                assert!(
                    replace(hwnd, caret, plan.trailing as u32, plan, |_| Ok(()), || true).is_ok()
                );
                assert_eq!(read(), result);
                SendMessageW(hwnd, EM_UNDO, None, None);
                assert_eq!(read(), before);
            }
            DestroyWindow(hwnd)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod chromium;
#[cfg(test)]
mod physical;

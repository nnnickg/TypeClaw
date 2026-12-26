// Disposable profiles only. Generated typing is restricted to opt-in fixtures.
use super::*;
use std::{
    env, fs,
    os::windows::io::AsRawHandle,
    process::Command,
    time::{Duration, Instant},
};
use typeclaw_core::{Layout, data::LanguageBundle};
use windows::Win32::System::Com::*;

#[test]
#[ignore = "isolated Chromium UIA provider in an isolated profile"]
fn chromium_provider() -> Result<(), Box<dyn std::error::Error>> {
    if env::var("RUNNER_ENVIRONMENT").as_deref() != Ok("github-hosted")
        && env::var("TYPECLAW_SCRATCH_CHROME").as_deref() != Ok("1")
    {
        return Err("set TYPECLAW_SCRATCH_CHROME=1 to launch a disposable Chrome profile".into());
    }
    let scratch = env::var("TYPECLAW_SCRATCH_LAYOUT").as_deref() == Ok("1");
    let _hook = if scratch {
        if env::var("TYPECLAW_SCRATCH_CHROME").as_deref() != Ok("1") {
            return Err("keyboard fixture requires explicit local opt-in".into());
        }
        Some(crate::host::scratch_hook()?)
    } else {
        None
    };
    let chrome =
        Path::new(&env::var("ProgramFiles")?).join(r"Google\Chrome\Application\chrome.exe");
    let root = env::temp_dir().join(format!("typeclaw-uia-{}", std::process::id()));
    fs::create_dir(&root)?;
    let config = ResolvedHostConfig::load_with_environment(None, &Default::default())?;
    let mut layouts = Layouts::default();
    layouts.refresh(&LanguageBundle::embedded()?);
    unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED)
            .ok()
            .map_err(|e| e.to_string())?
    };
    let ui = unsafe { crate::host::automation_client().map_err(|e| e.to_string())? };
    for (label, value, offset) in [
        ("focus", "port", 4),
        ("idle-layout", "", 0),
        ("manual-layout", "", 0),
        ("auto-layout", "", 0),
        ("sequence", "before port", 11),
        ("textarea", "before port", 11),
        ("extra", "before port after", 10),
        ("rich", "before port after", 10),
        ("end", "port", 4),
        ("middle", "port", 3),
    ] {
        if label == "sequence" && !scratch {
            continue;
        }
        let path = root.join(format!("{label}.html"));
        if label == "focus" {
            fs::write(
                &path,
                r#"<!doctype html><title>TypeClaw scratch</title>
            <input id="a" aria-label="TypeClaw scratch" value="port">
            <input id="b" aria-label="Second scratch" value="SAFE">
            <button onclick="b.focus()">Switch scratch</button>
            <script>a.focus();a.setSelectionRange(4,4)</script>"#,
            )?;
        } else if label.ends_with("-layout") {
            if !scratch {
                continue;
            }
            let html = if label == "idle-layout" {
                r#"<!doctype html><title>TypeClaw scratch</title>
                <input id="box" aria-label="TypeClaw scratch">
                <script>box.focus()</script>"#
            } else {
                r#"<!doctype html><title>TypeClaw scratch</title>
            <div id="box" role="textbox" contenteditable="true" aria-label="TypeClaw scratch"><b>one </b>two&nbsp;</div>
            <script>box.focus(); getSelection().collapse(box.lastChild,4);</script>"#
            };
            fs::write(&path, html)?;
        } else if label == "sequence" {
            fs::write(
                &path,
                r#"<!doctype html><title>TypeClaw scratch</title>
            <div id="box" role="textbox" contenteditable="true" aria-label="TypeClaw scratch"><b>before </b>port</div>
            <script>
            box.addEventListener('input', () => {
                if (box.querySelector('b')?.textContent !== 'before ') {
                    box.setAttribute('aria-label', 'formatting lost');
                }
            });
            box.focus(); getSelection().collapse(box.lastChild,4);
            </script>"#,
            )?;
        } else if label == "rich" {
            fs::write(
                &path,
                r#"<!doctype html><title>TypeClaw scratch</title>
            <div id="box" role="textbox" contenteditable="true" aria-label="TypeClaw scratch"><b>before </b>port<i> after</i></div>
            <script>
            box.addEventListener('input', () => {
              if (box.querySelector('b')?.textContent !== 'before ' ||
                  box.querySelector('i')?.textContent !== ' after') {
                box.setAttribute('aria-label', 'formatting lost');
              }
            });
            box.focus(); getSelection().collapse(box.childNodes[1],3);</script>"#,
            )?;
        } else if label == "textarea" {
            fs::write(
                &path,
                r#"<!doctype html><title>TypeClaw scratch</title>
            <textarea id="box" aria-label="TypeClaw scratch">before port</textarea>
            <script>box.focus(); box.setSelectionRange(11,11);</script>"#,
            )?;
        } else {
            fs::write(
                &path,
                format!(
                    r#"<!doctype html><title>TypeClaw scratch</title>
          <p>Separate block preceding the editor.</p>
          <input id="scratch" aria-label="TypeClaw scratch" value="{value}">
          <p>Separate block following the editor.</p>
          <script>const box = document.querySelector("input"); box.focus(); box.setSelectionRange({offset},{offset});</script>"#
                ),
            )?;
        }
        let mut browser = Command::new(&chrome)
            .arg(format!("--user-data-dir={}", root.join(label).display()))
            .args([
                "--force-renderer-accessibility",
                "--no-first-run",
                "--no-default-browser-check",
                "--disable-background-networking",
            ])
            .arg(format!(
                "--app=file:///{}",
                path.display().to_string().replace('\\', "/")
            ))
            .spawn()?;
        let ready = Instant::now();
        let hwnd = loop {
            let mut pid = 0;
            if let Some(hwnd) = crate::host::focus()
                && unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) } != 0
                && pid == browser.id()
                && let Ok(element) = unsafe { ui.GetFocusedElement() }
                && unsafe { element.CurrentName() }.is_ok_and(|n| n == "TypeClaw scratch")
                && unsafe { element.CurrentControlType() }.ok() == Some(UIA_EditControlTypeId)
            {
                if label == "focus" {
                    // Establish the browser's accessibility focus anchor before arming.
                    unsafe { element.SetFocus() }.map_err(|e| e.to_string())?;
                }
                // Wait for Chrome to finish moving focus from the frame to
                // its renderer before recording the initial HWND.
                std::thread::sleep(Duration::from_millis(350));
                if crate::host::focus() == Some(hwnd) {
                    break Some(hwnd);
                }
            }
            if ready.elapsed() > Duration::from_secs(10) {
                break None;
            }
            std::thread::sleep(Duration::from_millis(100));
        };
        // Hosted runners may launch an elevated Chrome. In that environment
        // assert the actual access denial and report the unavailable edit test.
        let elevated = field::elevated(HANDLE(browser.as_raw_handle()));
        let result = match (hwnd, elevated) {
            (Some(hwnd), Some(true)) => {
                let mut progress = Progress::default();
                let field = Field::discover(
                    &ui,
                    hwnd,
                    &Request::fixture(hwnd),
                    &config,
                    &mut field::Contexts::default(),
                    &mut progress,
                );
                if matches!(field, Err(Reason::Protected)) && progress.stage == Stage::ProcessPolicy
                {
                    Ok(())
                } else {
                    Err("expected elevated browser to be rejected before editing".into())
                }
            }
            (Some(hwnd), Some(false)) if label.ends_with("-layout") => {
                layout_case(&ui, hwnd, label)
            }
            (Some(hwnd), Some(false)) => run_case(
                &ui,
                hwnd,
                &config,
                &layouts,
                if value == "port" {
                    4 - offset
                } else {
                    11 - offset
                },
                label,
            ),
            (None, _) => Err("no verified scratch browser focus".into()),
            (_, None) => Err("could not verify scratch browser elevation".into()),
        };
        let _ = browser.kill();
        let _ = browser.wait();
        result.map_err(|e| format!("provider fixture {label}: {e}"))?;
        if elevated == Some(true) {
            println!(
                "::warning::Chromium UIA edits skipped. Elevated Chrome confirmed and rejected by process policy."
            );
            break;
        }
        println!("provider fixture {label} finished");
    }
    drop(ui);
    unsafe { CoUninitialize() };
    Ok(())
}

fn run_case(
    ui: &IUIAutomation,
    mut hwnd: HWND,
    config: &ResolvedHostConfig,
    layouts: &Layouts,
    trailing: usize,
    label: &str,
) -> Result<(), String> {
    let sequence = label == "sequence";
    let extra = !matches!(label, "end" | "middle" | "focus");
    let mut fields = field::Contexts::default();
    // Repeated interior toggles exercise asynchronous caret restoration.
    let mut prefix = String::from("before ");
    let turns = if sequence {
        12
    } else if trailing == 1 && !extra {
        30
    } else {
        3
    };
    for turn in 0..turns {
        let mut request = Request::fixture(hwnd);
        let toggle = if sequence { turn % 3 } else { turn };
        let (expected, replacement) = if toggle % 2 == 0 {
            ("port", "зщке")
        } else {
            ("зщке", "port")
        };
        let mut trace = Progress::default();
        let result = (|| {
            let mut field = Field::discover(ui, hwnd, &request, config, &mut fields, &mut trace)?;
            if field.native || field.office.is_some() || trace.field != 1 {
                return Err(Reason::ElementChanged);
            }
            let mut edit = transaction::Edit {
                request: &mut request,
                config,
                field: &mut field,
                layouts,
                limit: 33,
            };
            trace.stage = Stage::Caret;
            let before = edit.capture()?;
            let word = before.snapshot.word(32).ok_or(Reason::NoRange)?;
            if word.text != expected || word.trailing != trailing {
                return Err(Reason::StaleRequest);
            }
            let plan = Replacement {
                inverse_text: expected.into(),
                trailing,
                text: replacement.into(),
                delete: 4,
                target: Layout::Secondary,
            };
            let verified = edit.revalidate(&before, &word, &plan, &mut trace)?;
            let mut flow = edit.flow();
            if label == "focus" {
                let first = &edit.field.element;
                let second = unsafe {
                    ui.ControlViewWalker()
                        .and_then(|w| w.GetNextSiblingElement(first))
                }
                .map_err(|_| Reason::ElementUnavailable)?;
                let value = |element: &IUIAutomationElement| unsafe {
                    element
                        .GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId)
                        .and_then(|p| p.CurrentValue())
                        .map_err(|_| Reason::NoRange)
                };
                let first = first.clone();
                if value(&first)? != "port"
                    || value(&second)? != "SAFE"
                    || !unsafe { second.CurrentName() }.is_ok_and(|n| n == "Second scratch")
                {
                    return Err(Reason::NoRange);
                }
                // Use the page's own focus() so UIA SetFocus cannot change
                // the native window anchor and mask the same-HWND race.
                unsafe {
                    let button = ui
                        .ControlViewWalker()
                        .and_then(|w| w.GetNextSiblingElement(&second))
                        .map_err(|_| Reason::ElementUnavailable)?;
                    if !button
                        .CurrentName()
                        .is_ok_and(|name| name == "Switch scratch")
                    {
                        return Err(Reason::ElementChanged);
                    }
                    button
                        .GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId)
                        .and_then(|p| p.Invoke())
                        .map_err(|_| Reason::FocusUnavailable)?;
                }
                crate::readback::wait(
                    Reason::FocusUnavailable,
                    || {
                        let focused = unsafe {
                            ui.GetFocusedElement()
                                .and_then(|now| ui.CompareElements(&now, &second))
                        }
                        .map_err(|_| Reason::ElementUnavailable)?;
                        Ok(focused.as_bool().then_some(()))
                    },
                    std::thread::sleep,
                )?;
                // The HWND, generation and layout still match. Only the field changed.
                crate::readback::wait(
                    Reason::WindowChanged,
                    || Ok((crate::host::focus() == Some(edit.field.hwnd)).then_some(())),
                    std::thread::sleep,
                )?;
                edit.request.current()?;
                let result = edit.apply(verified, &word, &plan, &mut trace, &mut flow);
                if !matches!(result, Err(Reason::ElementChanged)) || flow.write_dispatched() {
                    return Err(Reason::EditFailed(0));
                }
                std::thread::sleep(Duration::from_millis(200));
                if value(&first)? != "port" || value(&second)? != "SAFE" {
                    return Err(Reason::EditFailed(0));
                }
                return Ok(false);
            }
            let applied = edit.apply(verified, &word, &plan, &mut trace, &mut flow);
            if !flow.write_dispatched()
                && matches!(applied, Err(Reason::RangeEditUnavailable))
                && edit.capture()?.matches(&before)
            {
                println!("::warning::No range edit capability. Verified unchanged input only.");
                return Ok(false);
            }
            let _guard = applied?;
            if extra {
                let doc = unsafe {
                    edit.field
                        .pattern
                        .DocumentRange()
                        .and_then(|d| d.GetText(64))
                }
                .map_err(|_| Reason::NoRange)?;
                let suffix = if trailing == 0 { "" } else { " after" };
                if doc != format!("{prefix}{replacement}{suffix}").as_str()
                    || !unsafe { edit.field.element.CurrentName() }
                        .is_ok_and(|name| name == "TypeClaw scratch")
                {
                    return Err(Reason::EditFailed(0));
                }
            }
            let after = edit.capture()?;
            let verified = after.snapshot.word(32).ok_or(Reason::NoRange)?;
            if verified.text != replacement || verified.trailing != trailing {
                return Err(Reason::EditFailed(0));
            }
            if extra && !after.snapshot.confirms_restored(&word, replacement) {
                return Err(Reason::EditFailed(0));
            }
            if sequence && turn % 3 == 2 {
                // Append a complete burst immediately after verified delivery.
                // No real keystrokes or OS layout changes in this fixture.
                drop(_guard);
                edit.current()?;
                after.check_caret(edit.field)?;
                let _continuation = crate::batch::scratch_continue(edit.request)?;
                prefix.push_str(replacement);
                prefix.push(' ');
                let expected = typeclaw_core::edit::Snapshot::new(format!("{prefix}port"), "");
                crate::readback::wait(
                    Reason::EditFailed(0),
                    || match edit.capture() {
                        Ok(pos) if pos.snapshot == expected => Ok(Some(())),
                        Ok(_) | Err(Reason::NoRange) => Ok(None),
                        Err(reason) => Err(reason),
                    },
                    std::thread::sleep,
                )?;
            }
            hwnd = edit.field.hwnd;
            fields.confirmed_window(trace.field, hwnd);
            Ok(true)
        })();
        println!(
            "turn={turn} stage={:?} bridge={:?} (text, editable)={:?}",
            trace.stage, trace.bridge, trace.ia2
        );
        if !result.map_err(|err| format!("{:?} {:?} {:?}", trace.stage, err, trace.value))? {
            break;
        }
    }
    Ok(())
}

// Test the real host transaction and the editor's rendered next character.
// Direct actions exercise the worker, not recognition of a physical Alt tap.
fn layout_case(ui: &IUIAutomation, hwnd: HWND, label: &str) -> Result<(), String> {
    let automatic = label == "auto-layout";
    let idle = label == "idle-layout";
    use typeclaw_core::{PhysicalKey, sources::Stroke};
    use typeclaw_host_config::HostEnvironment;
    let mut env = HostEnvironment::from_process();
    env.home = env::var_os("USERPROFILE").map(Into::into).or(env.home);
    let config =
        ResolvedHostConfig::load_with_environment(None, &env).map_err(|e| e.to_string())?;
    let mut engine = config.build_engine()?;
    let mut layouts = Layouts::default();
    layouts.refresh(engine.bundle());
    let mut session = Session::default();
    let request = Request::fixture(hwnd);
    let original = request.hkl;
    let english = layouts
        .sources
        .installed
        .iter()
        .filter(|s| s.layout == Layout::English)
        .min_by_key(|s| s.id != original as u64)
        .ok_or("English layout missing")?
        .id as usize;
    let keys = env::var("TYPECLAW_TEST_AUTO").unwrap_or_default();
    let (prefix, suffix) = if automatic {
        super::physical::auto_keys(&keys).ok_or("missing automatic fixture")?
    } else {
        ("port", "")
    };
    let stroke = |ch| {
        PhysicalKey::from_char(ch)
            .map(|key| Stroke {
                key,
                shift: false,
                caps: false,
            })
            .ok_or("invalid fixture")
    };
    let mut fields = field::Contexts::default();
    let initial = Field::discover(
        ui,
        hwnd,
        &request,
        &config,
        &mut fields,
        &mut Progress::default(),
    )
    .map_err(|e| format!("fixture discovery {e:?}"))?;
    let validate = || {
        let req = Request::fixture(hwnd);
        if req.generation != request.generation || req.boundary != request.boundary {
            return Err("scratch session interrupted".into());
        }
        initial
            .validate(&req)
            .map_err(|e| format!("fixture identity {e:?}"))?;
        if !unsafe { initial.element.CurrentName() }.is_ok_and(|name| name == "TypeClaw scratch") {
            return Err("scratch focus changed".to_string());
        }
        Ok(req)
    };
    let select_source = |id: usize| -> Result<(), String> {
        if validate()?.hkl != id {
            unsafe {
                PostMessageW(
                    Some(hwnd),
                    WM_INPUTLANGCHANGEREQUEST,
                    WPARAM(0),
                    LPARAM(id as isize),
                )
            }
            .map_err(|e| e.to_string())?;
            let at = Instant::now();
            while Request::fixture(hwnd).hkl != id {
                if crate::host::focus() != Some(hwnd) || at.elapsed() > Duration::from_millis(250) {
                    return Err("scratch layout unavailable".into());
                }
                std::thread::sleep(Duration::from_millis(2));
            }
        }
        Ok(())
    };
    let result = (|| -> Result<(), String> {
        select_source(english)?;
        let mut corrected = false;
        let mut letters = String::new();
        if idle {
            // The first character predates observation. Never pass it to
            // Session. Wait past the hint lifetime before resuming typing.
            drop(
                crate::batch::scratch_letters(&validate()?, &prefix[..1])
                    .map_err(|e| format!("fixture start {e:?}"))?,
            );
            letters.push_str(&prefix[..1]);
            std::thread::sleep(Duration::from_millis(600));
        }
        for action in prefix[letters.len()..]
            .chars()
            .map(|ch| stroke(ch).map(Action::Letter))
            .chain(
                [Ok(Action::Arm), Ok(Action::Manual)]
                    .into_iter()
                    .take(if automatic { 0 } else { 2 }),
            )
        {
            let mut req = validate()?;
            req.action = action?;
            if let Action::Letter(_) = req.action {
                let ch = &prefix[letters.len()..letters.len() + 1];
                drop(
                    crate::batch::scratch_letters(&req, ch)
                        .map_err(|e| format!("scratch typing {e:?}"))?,
                );
                letters.push_str(ch);
            }
            let worker_started = std::time::Instant::now();
            corrected = session
                .handle(
                    &req,
                    ui,
                    &config,
                    &mut layouts,
                    &mut engine,
                    |req, delay| {
                        std::thread::sleep(
                            Duration::from_millis(delay.into())
                                .saturating_sub(req.created.elapsed()),
                        );
                        req.current().map(|_| ())
                    },
                )
                .map_err(|e| format!("worker {:?} {e:?}", session.trace.stage))?;
            if corrected {
                eprintln!(
                    "layout fixture automatic={automatic} worker_us={}",
                    worker_started.elapsed().as_micros()
                );
                if !automatic && req.action != Action::Manual {
                    return Err("automatic correction preempted the manual fixture".into());
                }
                break;
            }
        }
        if !corrected || !session.trace.replaced || session.trace.stage != Stage::Confirmed {
            return Err("no verified correction".into());
        }
        let next = validate()?;
        let source = layouts
            .sources
            .installed
            .iter()
            .find(|s| s.id == next.hkl as u64 && s.layout == Layout::Secondary)
            .ok_or("unexpected actual source")?;
        let rest = format!("{}{suffix}p", &prefix[letters.len()..]);
        drop(
            crate::batch::scratch_letters(&next, &rest)
                .map_err(|e| format!("continuation {e:?}"))?,
        );
        letters.push_str(&rest);
        let rendered = letters
            .chars()
            .map(|ch| source.output(stroke(ch)?).ok_or("unsupported fixture key"))
            .collect::<Result<String, _>>()?;
        let matches = |s: &typeclaw_core::edit::Snapshot| {
            if idle {
                return *s == typeclaw_core::edit::Snapshot::new(rendered.clone(), "");
            }
            ["one two ", "one two\u{a0}"].iter().any(|head| {
                *s == typeclaw_core::edit::Snapshot::new(format!("{head}{rendered}"), "")
            })
        };
        crate::readback::wait(
            Reason::EditFailed(0),
            || {
                initial.validate(&next)?;
                match range::Position::capture(&initial, 33) {
                    Ok(pos) if matches(&pos.snapshot) => Ok(Some(())),
                    Ok(_) | Err(Reason::NoRange) => Ok(None),
                    Err(e) => Err(e),
                }
            },
            std::thread::sleep,
        )
        .map_err(|e| format!("rendered continuation {e:?}"))?;
        println!(
            "layout fixture automatic={automatic} editor_source=true rendered_continuation=true"
        );
        Ok(())
    })();
    let restored = select_source(original);
    result.and(restored)
}

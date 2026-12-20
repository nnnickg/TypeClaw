// Disposable profiles only. The batch experiment additionally requires an
// explicit local opt-in before sending input to the foreground scratch field.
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
    let _hook = if crate::batch::enabled() {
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
        ("sequence", "before port", 11),
        ("textarea", "before port", 11),
        ("extra", "before port after", 10),
        ("rich", "before port after", 10),
        ("end", "port", 4),
        ("middle", "port", 3),
    ] {
        if label == "sequence" && !crate::batch::enabled() {
            continue;
        }
        let path = root.join(format!("{label}.html"));
        if label == "sequence" {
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
                break Some(hwnd);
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
                value != "port",
                label == "sequence",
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
    extra: bool,
    sequence: bool,
) -> Result<(), String> {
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
            let applied = edit.apply(&before, &word, &plan, &mut trace);
            if extra
                && !crate::batch::enabled()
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

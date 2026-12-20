// A real UIA provider probe on disposable runners only. No keyboard events,
// layout changes, existing profiles or user windows.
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
#[ignore = "isolated Chromium UIA provider on a hosted Windows runner"]
fn chromium_provider() -> Result<(), Box<dyn std::error::Error>> {
    if env::var("RUNNER_ENVIRONMENT").as_deref() != Ok("github-hosted") {
        return Err("requires disposable hosted runner".into());
    }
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
        ("end", "port", 4),
        ("middle", "port", 3),
        ("extra", "before port after", 10),
    ] {
        let path = root.join(format!("{label}.html"));
        fs::write(
            &path,
            format!(
                r#"<!doctype html><title>TypeClaw scratch</title>
          <input id="scratch" aria-label="TypeClaw scratch" value="{value}">
          <p>Separate block following the editor.</p>
          <script>const box = document.querySelector("input"); box.focus(); box.setSelectionRange({offset},{offset});</script>"#
            ),
        )?;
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
                if label == "extra" { 1 } else { 4 - offset },
                label == "extra",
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
) -> Result<(), String> {
    let mut fields = field::Contexts::default();
    for (expected, replacement) in [("port", "зщке"), ("зщке", "port"), ("port", "зщке")]
    {
        let mut request = Request::fixture(hwnd);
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
                && matches!(applied, Err(Reason::RangeEditUnavailable))
                && trace.stage == Stage::RangeCapability
                && edit.capture()?.matches(&before)
            {
                println!("::warning::No range edit capability. Verified unchanged input only.");
                return Ok(false);
            }
            let _guard = applied?;
            let after = edit.capture()?;
            let word = after.snapshot.word(32).ok_or(Reason::NoRange)?;
            if word.text != replacement || word.trailing != trailing {
                return Err(Reason::EditFailed(0));
            }
            if extra {
                let split = replacement.char_indices().nth(3).ok_or(Reason::NoRange)?.0;
                let (head, tail) = replacement.split_at(split);
                if after.snapshot
                    != typeclaw_core::edit::Snapshot::new(
                        format!("before {head}"),
                        &format!("{tail} after"),
                    )
                {
                    return Err(Reason::EditFailed(0));
                }
            }
            hwnd = edit.field.hwnd;
            fields.confirmed_window(trace.field, hwnd);
            Ok(true)
        })();
        println!("stage={:?} identity={:?}", trace.stage, trace.transition);
        if !result.map_err(|err| format!("{:?} {:?} {:?}", trace.stage, err, trace.value))? {
            break;
        }
    }
    Ok(())
}

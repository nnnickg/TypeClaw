// Interactive observer only. The separately running agent must receive real
// keyboard events. Never set a layout, send input or call the correction path.
use super::*;
use crate::host::focus;
use std::{
    env, fs,
    process::Command,
    sync::Arc,
    thread::sleep,
    time::{Duration, Instant, SystemTime},
};
use typeclaw_core::Layout;
use typeclaw_host_config::HostEnvironment;
use windows::Win32::System::Com::*;

fn scratch(label: &str) -> Option<HWND> {
    let hwnd = focus()?;
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    if executable(pid)? != "notepad.exe" {
        return None;
    }
    let mut title = [0; 512];
    let n = unsafe { GetWindowTextW(GetAncestor(hwnd, GA_ROOT), &mut title) };
    String::from_utf16_lossy(&title[..n as usize])
        .contains(label)
        .then_some(hwnd)
}

fn wait(seconds: u64, mut ready: impl FnMut() -> bool) -> bool {
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(seconds) {
        if ready() {
            return true;
        }
        sleep(Duration::from_millis(75));
    }
    false
}

#[test]
#[ignore = "requires a running agent, Windows Notepad, multiple English maps, Russian and physical input"]
fn notepad_physical() -> Result<(), Box<dyn std::error::Error>> {
    let mut env = HostEnvironment::from_process();
    env.home = env::var_os("USERPROFILE").map(Into::into).or(env.home);
    let config = ResolvedHostConfig::load_with_environment(None, &env)?;
    if config.secondary_language != "ru" {
        return Err("Select the Russian pack before this check".into());
    }
    let bundle = Arc::try_unwrap(config.load_language_bundle()?).map_err(|_| "Shared bundle")?;
    let mut layouts = Layouts::default();
    layouts.refresh(&bundle);
    let installed = &layouts.sources.installed;
    let mut secondaries = installed.iter().filter(|s| s.layout == Layout::Secondary);
    let ru = secondaries.next().ok_or("No compatible Russian source")?.id as usize;
    if secondaries.next().is_some() || installed.len() < 3 {
        return Err("Enable multiple English sources and one Russian source".into());
    }
    let ui: IUIAutomation = unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED)
            .ok()
            .map_err(|e| e.to_string())?;
        CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).map_err(|e| e.to_string())?
    };
    let label = format!(
        "TypeClaw-{}",
        SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)?
            .as_nanos()
    );
    let path = env::temp_dir().join(format!("{label}.txt"));
    fs::File::create_new(&path)?;
    println!("Keep this console visible beside Notepad. Use only the new scratch tab.");
    let mut child = Command::new(
        std::path::PathBuf::from(env::var_os("SystemRoot").ok_or("SystemRoot")?)
            .join("System32/notepad.exe"),
    )
    .arg(&path)
    .spawn()?;
    if !wait(30, || scratch(&label).is_some()) {
        return Err("Scratch Notepad did not receive focus".into());
    }
    let _ = child.try_wait();
    let hwnd = scratch(&label).ok_or("focus_changed")?;
    let thread = unsafe { GetWindowThreadProcessId(hwnd, None) };
    if thread == 0 {
        return Err("editor_rejected".into());
    }
    let hkl = || unsafe { GetKeyboardLayout(thread).0 as usize };
    let matches = |expected: &str| {
        let end = expected.encode_utf16().count() as u32;
        scratch(&label) == Some(hwnd)
            && editable(hwnd).is_some()
            && selection(hwnd) == Ok((end, end))
            && range::scratch_text(&ui, hwnd, 16).as_deref() == Some(expected)
    };
    for source in installed.iter().filter(|s| s.layout == Layout::English) {
        let us = source.id as usize;
        for (input, expected) in [("por", "зщк"), ("port", "зщке"), ("gjxt", "поче")] {
            let manual = input != "gjxt";
            println!("Clear the scratch tab. Use Win+Space to select 0x{us:08X}. Wait for READY.");
            if !wait(60, || hkl() == us && matches("")) {
                println!("observed hkl=0x{:08X}", hkl());
                return Err("Could not confirm the blank editor and starting HKL".into());
            }
            if manual {
                println!("READY hkl=0x{us:08X} - type port and pause.");
                if !wait(20, || hkl() == us && matches("port")) {
                    return Err("Could not verify the manual input before Left Alt".into());
                }
                if input == "por" {
                    println!("Press Backspace and pause.");
                    if !wait(15, || hkl() == us && matches(input)) {
                        return Err("Could not verify the deletion".into());
                    }
                }
                println!("Tap Left Alt alone now.");
            } else {
                println!("READY hkl=0x{us:08X} - type gjxt and pause.");
            }
            if !wait(20, || hkl() == ru && matches(expected)) {
                println!(
                    "observed hkl=0x{:08X} expected hkl=0x{ru:08X} text_match={}",
                    hkl(),
                    matches(expected)
                );
                return Err("First stage failed. Check the diagnostic reasons.".into());
            }
            if !manual {
                println!("Prefix and Russian layout verified. Press physical V then E now.");
                if !wait(15, || hkl() == ru && matches("почему")) {
                    println!(
                        "observed hkl=0x{:08X} text_match={}",
                        hkl(),
                        matches("почему")
                    );
                    return Err("Final stage failed. Check the diagnostic reasons.".into());
                }
            }
            if manual {
                println!("Tap Left Alt again. Checking exact restoration.");
                if !wait(20, || hkl() == us && matches(input)) {
                    return Err("Round trip failed".into());
                }
            }
            println!("PASS hkl=0x{us:08X} -> 0x{ru:08X}");
        }
    }
    println!("Close the scratch tab without saving. Continue with the other fields.");
    Ok(())
}

#[test]
#[ignore = "interactive source display for physical checks in any editor"]
fn foreground_layout() {
    println!("Current foreground HKL. Close this console when finished.");
    let mut previous = None;
    loop {
        let id = focus().and_then(|hwnd| unsafe {
            let thread = GetWindowThreadProcessId(hwnd, None);
            (thread != 0).then(|| GetKeyboardLayout(thread).0 as usize)
        });
        if id != previous {
            if let Some(hkl) = id {
                println!("hkl=0x{hkl:08X}");
            }
            previous = id;
        }
        sleep(Duration::from_millis(100));
    }
}

// Use the same observer with unmodified release binaries and the candidate.
// Only sample the prompted trigger in this uniquely titled, empty scratch tab.
// No input injection, hook installation, event trace or field content output.
#[test]
#[ignore = "physical Notepad latency against a separately running TypeClaw build"]
fn physical_latency() -> Result<(), Box<dyn std::error::Error>> {
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_D, VK_LMENU};
    let ui: IUIAutomation = unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED)
            .ok()
            .map_err(|e| e.to_string())?;
        CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).map_err(|e| e.to_string())?
    };
    let label = format!(
        "TypeClaw-latency-{}",
        SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)?
            .as_nanos()
    );
    let path = env::temp_dir().join(format!("{label}.txt"));
    fs::File::create_new(&path)?;
    println!("Use only the new blank Notepad tab. Select English US. Keep this console visible.");
    let mut child = Command::new(
        std::path::PathBuf::from(env::var_os("SystemRoot").ok_or("SystemRoot")?)
            .join("System32/notepad.exe"),
    )
    .arg(&path)
    .spawn()?;
    let _ = child.try_wait();
    if !wait(45, || scratch(&label).is_some()) {
        return Err("No scratch editor".into());
    }
    let hwnd = scratch(&label).ok_or("focus_changed")?;
    let thread = unsafe { GetWindowThreadProcessId(hwnd, None) };
    let layout = || unsafe { GetKeyboardLayout(thread).0 as usize };
    let same = || scratch(&label) == Some(hwnd) && editable(hwnd).is_some();
    let matches = |expected: &str| {
        let n = expected.encode_utf16().count() as u32;
        same()
            && selection(hwnd) == Ok((n, n))
            && range::scratch_text(&ui, hwnd, 16).as_deref() == Some(expected)
    };
    if !wait(45, || layout() & 0x3ff == 9 && matches("")) {
        return Err("Select English in the blank tab".into());
    }
    let english = layout();
    for (name, key, expected) in [("automatic", VK_D, "прив"), ("manual", VK_LMENU, "зщке")]
    {
        let mut samples = Vec::new();
        let mut failures = 0;
        for i in 1..=20 {
            println!(
                "{name} {i}/20: clear the tab and restore the original English layout. Wait for READY."
            );
            let down = || unsafe { GetAsyncKeyState(key.0 as i32) < 0 };
            if !wait(45, || layout() == english && matches("") && !down()) {
                return Err("Could not verify an empty English field".into());
            }
            if key == VK_LMENU {
                println!("READY: type port, wait.");
                if !wait(20, || layout() == english && matches("port")) {
                    return Err("manual precondition".into());
                }
                println!("Tap Left Alt now.");
            } else {
                println!("READY: type ghbd and pause.");
            }
            let deadline = Instant::now() + Duration::from_secs(20);
            for wanted in [true, false]
                .into_iter()
                .take(if key == VK_D { 1 } else { 2 })
            {
                loop {
                    if Instant::now() >= deadline
                        || scratch(&label) != Some(hwnd)
                        || layout() != english
                    {
                        return Err("Lost trigger, focus or layout".into());
                    }
                    if down() == wanted {
                        break;
                    }
                    sleep(Duration::from_millis(1));
                }
            }
            let start = Instant::now();
            let mut observed = None;
            while start.elapsed() < Duration::from_secs(2) {
                if !same() {
                    return Err("focus_changed".into());
                }
                if observed.is_none() && matches(expected) {
                    observed = Some(start.elapsed());
                }
                if observed.is_some() && layout() & 0x3ff == 0x19 {
                    break;
                }
                sleep(Duration::from_millis(1));
            }
            if let Some(time) = observed
                && layout() & 0x3ff == 0x19
                && matches(expected)
            {
                samples.push(time.as_micros());
            } else {
                failures += 1;
                println!("FAIL: expected text, caret or Russian layout not confirmed.");
            }
        }
        samples.sort_unstable();
        if samples.is_empty() {
            println!("{name} successes=0 failures={failures} latency unavailable");
        } else {
            let percentile = |percent: usize| samples[(samples.len() * percent).div_ceil(100) - 1];
            println!(
                "{name} successes={} failures={failures} replacement_p50_us={} replacement_p95_us={}",
                samples.len(),
                percentile(50),
                percentile(95)
            );
        }
    }
    println!("Close the scratch tab without saving.");
    Ok(())
}

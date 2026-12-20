// Interactive observer only. The separately running agent must receive real
// keyboard events. Never set a layout, send input or call the correction path.
use super::*;
use crate::host::focus;
use std::{
    env, fs,
    process::Command,
    thread::sleep,
    time::{Duration, Instant, SystemTime},
};
use typeclaw_core::{
    Layout, PhysicalKey,
    sources::{Source, Stroke},
};
use typeclaw_host_config::HostEnvironment;
use windows::Win32::System::Com::*;
use windows::Win32::UI::Input::KeyboardAndMouse::GetKeyboardLayout;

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

struct Fixture {
    english: Vec<usize>,
    secondary: Source,
    prefix: String,
    suffix: String,
}

impl Fixture {
    fn load() -> Result<Self, Box<dyn std::error::Error>> {
        let mut env = HostEnvironment::from_process();
        env.home = env::var_os("USERPROFILE").map(Into::into).or(env.home);
        let config = ResolvedHostConfig::load_with_environment(None, &env)?;
        let mut layouts = Layouts::default();
        let bundle = config.load_language_bundle()?;
        layouts.refresh(&bundle);
        let installed = layouts.sources.installed;
        let mut targets = installed.iter().filter(|s| s.layout == Layout::Secondary);
        let secondary = targets
            .next()
            .ok_or("No keyboard matches the configured pack")?
            .clone();
        if targets.next().is_some() {
            return Err("Enable a single matching secondary keyboard for this check".into());
        }
        let english = installed
            .iter()
            .filter(|s| s.layout == Layout::English)
            .map(|s| s.id as usize)
            .collect();
        let keys = env::var("TYPECLAW_TEST_AUTO").unwrap_or_default();
        let keys = if keys.is_empty() && config.secondary_language == "uk" {
            "ghsd+bn"
        } else {
            &keys
        };
        let (prefix, suffix) = auto_keys(keys).ok_or(
            "Set TYPECLAW_TEST_AUTO to a dummy switching prefix + remaining letters for this pack",
        )?;
        Ok(Self {
            english,
            secondary,
            prefix: prefix.into(),
            suffix: suffix.into(),
        })
    }

    fn render(&self, keys: &str) -> Result<String, &'static str> {
        keys.chars()
            .map(|ch| {
                self.secondary
                    .output(Stroke {
                        key: PhysicalKey::from_char(ch).ok_or("Invalid physical key")?,
                        shift: false,
                        caps: false,
                    })
                    .ok_or("Unsupported secondary key position")
            })
            .collect()
    }
}

pub(super) fn auto_keys(keys: &str) -> Option<(&str, &str)> {
    let (prefix, suffix) = keys.split_once('+')?;
    (!prefix.is_empty()
        && !suffix.is_empty()
        && keys.len() <= 17
        && prefix
            .bytes()
            .chain(suffix.bytes())
            .all(|key| key.is_ascii_lowercase()))
    .then_some((prefix, suffix))
}

#[test]
fn physical_fixture_requires_two_bounded_letter_sequences() {
    assert_eq!(auto_keys("abcd+ef"), Some(("abcd", "ef")));
    for bad in ["+ab", "a+", "a+b+c", "a+2", "abcd", "abc+defghijklmnopq"] {
        assert!(auto_keys(bad).is_none());
    }
}

#[test]
#[ignore = "requires a running agent, Notepad, multiple English sources and physical input"]
fn notepad_physical() -> Result<(), Box<dyn std::error::Error>> {
    let fixture = Fixture::load()?;
    if fixture.english.len() < 2 {
        return Err("Enable multiple compatible English keyboards for this check".into());
    }
    let secondary = fixture.secondary.id as usize;
    let complete = fixture.render(&format!("{}{}", fixture.prefix, fixture.suffix))?;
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
            && range::scratch_text(&ui, hwnd, 18).as_deref() == Some(expected)
    };
    for &us in &fixture.english {
        for (input, manual) in [
            ("por", true),
            ("port", true),
            (fixture.prefix.as_str(), false),
        ] {
            let expected = fixture.render(input)?;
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
                println!("READY hkl=0x{us:08X} - type {input} and pause.");
            }
            if !wait(20, || hkl() == secondary && matches(&expected)) {
                println!(
                    "observed hkl=0x{:08X} expected hkl=0x{secondary:08X} text_match={}",
                    hkl(),
                    matches(&expected)
                );
                return Err("First stage failed. Check the diagnostic reasons.".into());
            }
            if !manual {
                println!(
                    "Prefix and secondary layout verified. Type {} now.",
                    fixture.suffix
                );
                if !wait(15, || hkl() == secondary && matches(&complete)) {
                    println!(
                        "observed hkl=0x{:08X} text_match={}",
                        hkl(),
                        matches(&complete)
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
            // One key cannot be rescued by a second automatic conversion.
            let (next_hkl, next_text) = if manual && input == "por" {
                (us, format!("{input} p"))
            } else {
                if manual {
                    println!("Tap Left Alt once more. Wait for the next prompt.");
                    if !wait(20, || hkl() == secondary && matches(&expected)) {
                        return Err("Third toggle failed".into());
                    }
                }
                let prior = if manual { &expected } else { &complete };
                (secondary, format!("{prior} {}", fixture.render("p")?))
            };
            println!("Press Space then physical P. Stop after the single letter.");
            if !wait(15, || hkl() == next_hkl && matches(&next_text)) {
                return Err("Next key or active source did not match the confirmed layout".into());
            }
            println!("PASS start=0x{us:08X} next=0x{next_hkl:08X}");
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
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VIRTUAL_KEY, VK_LMENU};
    let fixture = Fixture::load()?;
    let secondary = fixture.secondary.id as usize;
    // The timing observer starts on the first press of this key in the trial.
    let (&last, earlier) = fixture
        .prefix
        .as_bytes()
        .split_last()
        .ok_or("empty prefix")?;
    if earlier.contains(&last) {
        return Err("Choose a switching prefix whose final letter occurs only once".into());
    }
    let trigger = VIRTUAL_KEY(u16::from(last.to_ascii_uppercase()));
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
    if !wait(45, || fixture.english.contains(&layout()) && matches("")) {
        return Err("Select English in the blank tab".into());
    }
    let english = layout();
    for (name, key, expected) in [
        ("automatic", trigger, fixture.render(&fixture.prefix)?),
        ("manual", VK_LMENU, fixture.render("port")?),
    ] {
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
                println!("READY: type {} and pause.", fixture.prefix);
            }
            let deadline = Instant::now() + Duration::from_secs(20);
            for wanted in [true, false]
                .into_iter()
                .take(if key == trigger { 1 } else { 2 })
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
                if observed.is_none() && matches(&expected) {
                    observed = Some(start.elapsed());
                }
                if observed.is_some() && layout() == secondary {
                    break;
                }
                sleep(Duration::from_millis(1));
            }
            if let Some(time) = observed
                && layout() == secondary
                && matches(&expected)
            {
                samples.push(time.as_micros());
            } else {
                failures += 1;
                println!("FAIL: expected text, caret or secondary layout not confirmed.");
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

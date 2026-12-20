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

fn auto_keys(keys: &str) -> Option<(&str, &str)> {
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
            && range::scratch_text(&ui, hwnd, 16).as_deref() == Some(expected)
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
            println!("PASS hkl=0x{us:08X} -> 0x{secondary:08X}");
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

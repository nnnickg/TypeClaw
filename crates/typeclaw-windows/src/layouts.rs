use typeclaw_core::{KeyboardMap, Layout, PhysicalKey, data::LanguageBundle};
use windows::Win32::UI::Input::KeyboardAndMouse::*;

// Set 1 scan codes in PhysicalKey order, independent of the active language.
const SCANS: [u32; PhysicalKey::COUNT] = [
    0x1e, 0x30, 0x2e, 0x20, 0x12, 0x21, 0x22, 0x23, 0x17, 0x24, 0x25, 0x26, 0x32, 0x31, 0x18, 0x19,
    0x10, 0x13, 0x1f, 0x14, 0x16, 0x2f, 0x11, 0x2d, 0x15, 0x2c, 0x29, 0x1a, 0x1b, 0x27, 0x28, 0x33,
    0x34, 0x2b,
];

pub fn physical(scan: u32) -> Option<PhysicalKey> {
    PhysicalKey::from_index(SCANS.iter().position(|&s| s == scan)? as u8)
}

fn keyboard(hkl: HKL) -> Option<KeyboardMap> {
    let mut rows = [[' '; PhysicalKey::COUNT]; 2];
    for (shift, row) in rows.iter_mut().enumerate() {
        let mut state = [0; 256];
        state[VK_SHIFT.0 as usize] = (shift as u8) << 7;
        for (i, scan) in SCANS.into_iter().enumerate() {
            let mut buf = [0; 4];
            // Flag 4 keeps layout probing from changing dead-key state.
            let len = unsafe {
                let vk = MapVirtualKeyExW(scan, MAPVK_VSC_TO_VK_EX, Some(hkl));
                ToUnicodeEx(vk, scan, &state, &mut buf, 4, Some(hkl))
            };
            if len != 1 {
                return None;
            }
            row[i] = char::from_u32(buf[0] as u32)?;
        }
    }
    Some(KeyboardMap::new(rows[0], rows[1]))
}

fn matches(map: &KeyboardMap, expected: &KeyboardMap, count: usize) -> bool {
    (0..count as u8)
        .filter_map(PhysicalKey::from_index)
        .all(|key| {
            [false, true]
                .into_iter()
                .all(|shift| map.render(key, shift) == expected.render(key, shift))
        })
}

// A language pack can place the same letters on different physical keys.
// Require the full A-Z alphabet for both cases before using the Windows map.
fn compatible(map: &KeyboardMap, expected: &KeyboardMap) -> bool {
    [false, true].into_iter().all(|shift| {
        let letters = |keyboard: &KeyboardMap| {
            let mut row: Vec<_> = (0..26)
                .filter_map(PhysicalKey::from_index)
                .map(|key| keyboard.render(key, shift))
                .collect();
            row.sort_unstable();
            row
        };
        letters(map) == letters(expected)
    })
}

pub struct Layouts {
    english: HKL,
    secondary: HKL,
}

impl Layouts {
    pub fn detect(bundle: &mut LanguageBundle) -> Result<Self, String> {
        let mut list = vec![HKL::default(); unsafe { GetKeyboardLayoutList(None) }.max(0) as usize];
        let n = unsafe { GetKeyboardLayoutList(Some(&mut list)) };
        let mut english = None;
        let mut secondary = None;
        for &hkl in list.iter().take(n.max(0) as usize) {
            let Some(map) = keyboard(hkl) else { continue };
            if matches(&map, &bundle.english.keyboard, PhysicalKey::COUNT) {
                english.get_or_insert(hkl);
            } else if secondary.is_none() && compatible(&map, &bundle.secondary.keyboard) {
                secondary = Some((hkl, map));
            }
        }
        let english = english.ok_or("Install the US English keyboard and restart TypeClaw.")?;
        let (secondary, map) = secondary.ok_or_else(|| {
            format!(
                "Install a Windows keyboard matching {} and restart TypeClaw.",
                bundle.secondary.display_name
            )
        })?;
        bundle.secondary.punctuation_letter_keys =
            map.punctuation_letter_keys_against(&bundle.english.keyboard);
        bundle.secondary.keyboard = map;
        Ok(Self { english, secondary })
    }

    pub fn active(&self, thread: u32) -> Option<Layout> {
        let current = unsafe { GetKeyboardLayout(thread) };
        if current == self.english {
            Some(Layout::English)
        } else if current == self.secondary {
            Some(Layout::Secondary)
        } else {
            None
        }
    }

    pub fn handle(&self, layout: Layout) -> HKL {
        match layout {
            Layout::English => self.english,
            Layout::Secondary => self.secondary,
        }
    }
}

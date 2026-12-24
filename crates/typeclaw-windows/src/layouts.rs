use typeclaw_core::{
    PhysicalKey,
    data::LanguageBundle,
    sources::{MAP_LEN, Source, Sources, WIDTH},
};
use windows::Win32::UI::Input::KeyboardAndMouse::*;

// Set 1 scan codes in PhysicalKey order, independent of the active language.
const SCANS: [u32; WIDTH] = [
    0x1e, 0x30, 0x2e, 0x20, 0x12, 0x21, 0x22, 0x23, 0x17, 0x24, 0x25, 0x26, 0x32, 0x31, 0x18, 0x19,
    0x10, 0x13, 0x1f, 0x14, 0x16, 0x2f, 0x11, 0x2d, 0x15, 0x2c, 0x29, 0x1a, 0x1b, 0x27, 0x28, 0x33,
    0x34, 0x2b, // Number row, slash and ISO key also affect map equivalence.
    2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 0x35, 0x56,
];

#[cfg(test)]
pub fn scratch_scan(key: typeclaw_core::PhysicalKey) -> Option<u16> {
    SCANS
        .iter()
        .copied()
        .find(|&scan| physical(scan) == Some(key))
        .map(|scan| scan as u16)
}

pub fn position(scan: u32) -> Option<u8> {
    SCANS.iter().position(|&s| s == scan).map(|i| i as u8)
}

pub fn physical(scan: u32) -> Option<PhysicalKey> {
    PhysicalKey::from_index(position(scan)?)
}

fn keyboard(hkl: HKL) -> [u32; MAP_LEN] {
    let mut map = [0; MAP_LEN];
    for (layer, row) in map.as_chunks_mut::<WIDTH>().0.iter_mut().enumerate() {
        let mut state = [0; 256];
        state[VK_SHIFT.0 as usize] = ((layer & 1) as u8) << 7;
        state[VK_CAPITAL.0 as usize] = (layer >> 1) as u8;
        for (i, scan) in SCANS.into_iter().enumerate() {
            let mut buf = [0; 4];
            // No state mutation (flag 4). A dead key disables just this slot.
            let len = unsafe {
                let vk = MapVirtualKeyExW(scan, MAPVK_VSC_TO_VK_EX, Some(hkl));
                ToUnicodeEx(vk, scan, &state, &mut buf, 4, Some(hkl))
            };
            if len == 1 {
                row[i] = buf[0] as u32;
            }
        }
    }
    map
}

fn installed() -> Vec<usize> {
    let mut list = vec![HKL::default(); unsafe { GetKeyboardLayoutList(None) }.max(0) as usize];
    let n = unsafe { GetKeyboardLayoutList(Some(&mut list)) };
    let mut ids: Vec<_> = list
        .into_iter()
        .take(n.max(0) as usize)
        .map(|h| h.0 as usize)
        .collect();
    ids.sort_unstable();
    ids
}

#[derive(Default)]
pub struct Layouts {
    ids: Vec<usize>,
    pub sources: Sources,
}

impl Layouts {
    pub fn refresh(&mut self, bundle: &LanguageBundle) {
        let ids = installed();
        if self.ids == ids {
            return;
        }
        self.sources.installed = ids
            .iter()
            .filter_map(|&id| Source::probe(id as u64, keyboard(HKL(id as *mut _)), bundle))
            .collect();
        self.ids = ids;
    }

    pub fn unchanged(&self) -> bool {
        self.ids == installed()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use typeclaw_core::Layout;
    use windows::core::w;

    #[test]
    fn punctuation_uses_the_same_position_for_input_and_probing() {
        use typeclaw_core::typing::Action;
        assert_eq!(physical(0x33), Some(PhysicalKey::Comma));
        assert_eq!(physical(0x34), Some(PhysicalKey::Period));
        assert_eq!(
            position(0x35).map(|p| Action::from_position(p, true, false)),
            Some(Action::ExtraPosition(WIDTH + 46))
        );
        assert_eq!(position(0x1c), None);
    }

    #[test]
    fn native_english_maps() -> Result<(), Box<dyn std::error::Error>> {
        // Loading layouts can change the enabled list. Only exercise this on
        // disposable hosted runners, never in the developer's desktop session.
        if std::env::var("RUNNER_ENVIRONMENT").as_deref() != Ok("github-hosted") {
            return Ok(());
        }
        let bundle = LanguageBundle::embedded()?;
        let mut maps = Vec::new();
        for klid in [w!("00000409"), w!("00000809"), w!("00011009")] {
            let hkl =
                unsafe { LoadKeyboardLayoutW(klid, KLF_NOTELLSHELL).map_err(|e| e.to_string())? };
            let map = keyboard(hkl);
            let source =
                Source::probe(hkl.0 as u64, map, &bundle).ok_or("Unsupported native map")?;
            assert_eq!(source.layout, Layout::English);
            assert_eq!(map[PhysicalKey::Comma.index()], ',' as u32);
            if maps.len() == 2 {
                assert_eq!(map[PhysicalKey::LBracket.index()], 0)
            }
            assert!(!maps.contains(&map));
            maps.push(map);
        }
        Ok(())
    }
}

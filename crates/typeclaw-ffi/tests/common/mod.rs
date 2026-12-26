use typeclaw_core::{
    Layout, PhysicalKey,
    data::LanguageBundle,
    sources::{MAP_LEN, WIDTH},
};
use typeclaw_ffi::{TcEngine, typeclaw_sources_add, typeclaw_sources_bind, typeclaw_sources_clear};

/// # Safety
/// Pass a live, exclusively owned engine using the embedded bundle.
pub unsafe fn bind_native(engine: *mut TcEngine) -> bool {
    let Ok(bundle) = LanguageBundle::embedded_shared() else {
        return false;
    };
    unsafe { typeclaw_sources_clear(engine) };
    for (id, layout) in [(1, Layout::English), (2, Layout::Secondary)] {
        let keyboard = &bundle.pack(layout).keyboard;
        let mut map = [0; MAP_LEN];
        for (i, value) in map.iter_mut().enumerate() {
            if let Some(key) = PhysicalKey::from_index((i % WIDTH) as u8) {
                let shift = i / WIDTH % 2 == 1;
                let caps = i / WIDTH >= 2 && keyboard.render(key, false).is_alphabetic();
                *value = keyboard.render(key, shift ^ caps) as u32;
            }
        }
        unsafe { typeclaw_sources_add(engine, id, map.as_ptr(), map.len()) };
    }
    unsafe { typeclaw_sources_bind(engine, 1, 1, 0, 0) == 2 }
}

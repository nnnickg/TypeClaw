#![no_main]

#[path = "../../crates/typeclaw-ffi/tests/common/mod.rs"]
mod common;

use libfuzzer_sys::fuzz_target;
use typeclaw_ffi::{
    TC_LAYOUT_ENGLISH, TC_OBSERVATION_NONE, TcEvent, TcObservation,
    typeclaw_engine_force_switch_layout, typeclaw_engine_free, typeclaw_engine_new_embedded,
    typeclaw_engine_observe,
};

const MAX_EVENTS_PER_INPUT: usize = 256;

fuzz_target!(|data: &[u8]| {
    let engine = typeclaw_engine_new_embedded();
    if engine.is_null() {
        return;
    }

    let native = byte(data, 0) & 1 == 1;
    if native {
        assert!(unsafe { common::bind_native(engine) });
    }
    let mut observation = empty_observation();
    for chunk in data.chunks(8).take(MAX_EVENTS_PER_INPUT) {
        let event = TcEvent {
            tag: byte(chunk, 0),
            physical: byte(chunk, 1),
            modifiers: byte(chunk, 2),
            codepoint: u32::from_le_bytes([
                byte(chunk, 3),
                byte(chunk, 4),
                byte(chunk, 5),
                byte(chunk, 6),
            ]),
        };
        unsafe {
            typeclaw_engine_observe(engine, event, &mut observation);
        }

        if native && byte(chunk, 7) & 2 != 0 {
            let sample: Vec<u16> = chunk.iter().copied().map(u16::from).collect();
            unsafe {
                typeclaw_ffi::typeclaw_engine_prepare_edit(
                    engine,
                    sample.as_ptr(),
                    sample.len(),
                    sample.len(),
                    0,
                );
                let mut out = [0; 1024];
                typeclaw_ffi::typeclaw_engine_take_pending_replacement_utf8(
                    engine,
                    out.as_mut_ptr(),
                    out.len(),
                );
                if byte(chunk, 7) & 0x80 != 0 {
                    typeclaw_ffi::typeclaw_engine_defer_space(engine);
                }
                typeclaw_ffi::typeclaw_engine_defer_letter(engine, event.physical, event.modifiers);
                typeclaw_ffi::typeclaw_engine_check_source(
                    engine,
                    u64::from(byte(chunk, 6) % 3),
                    u64::from(byte(chunk, 5)),
                );
            }
        }
        if byte(chunk, 7) & 0x01 != 0 {
            unsafe {
                typeclaw_engine_force_switch_layout(engine, &mut observation);
            }
        }
    }

    unsafe {
        typeclaw_engine_free(engine);
    }
});

fn byte(data: &[u8], index: usize) -> u8 {
    data.get(index).copied().unwrap_or_default()
}

fn empty_observation() -> TcObservation {
    TcObservation {
        tag: TC_OBSERVATION_NONE,
        layout: TC_LAYOUT_ENGLISH,
    }
}

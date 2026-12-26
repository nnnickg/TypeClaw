#![allow(clippy::expect_used, clippy::panic, clippy::unwrap_used)]

use std::ffi::CStr;

use typeclaw_ffi::{
    TC_CONTEXT_AUTOMATIC_SWITCHING_DISABLED, TC_EVENT_BACKSPACE, TC_EVENT_END_TOKEN,
    TC_EVENT_LETTER, TC_EVENT_LITERAL, TC_LAYOUT_ENGLISH, TC_LAYOUT_SECONDARY, TC_OBSERVATION_NONE,
    TC_OBSERVATION_RESET_TOKEN, TC_OBSERVATION_SWITCH_FUTURE_LAYOUT, TcEngine, TcEngineConfig,
    TcEvent, TcObservation, typeclaw_engine_current_layout, typeclaw_engine_default_config,
    typeclaw_engine_force_switch_layout, typeclaw_engine_free, typeclaw_engine_new_embedded,
    typeclaw_engine_new_embedded_with_config, typeclaw_engine_observe,
    typeclaw_engine_pending_replacement_delete_count, typeclaw_engine_pending_replacement_utf8_len,
    typeclaw_engine_reset_layout, typeclaw_engine_set_host_context,
    typeclaw_engine_take_pending_replacement_utf8,
};

fn blank_observation() -> TcObservation {
    TcObservation {
        tag: TC_OBSERVATION_NONE,
        layout: TC_LAYOUT_ENGLISH,
    }
}

fn letter(physical: u8) -> TcEvent {
    TcEvent {
        tag: TC_EVENT_LETTER,
        physical,
        modifiers: 0,
        codepoint: 0,
    }
}

fn literal(character: char) -> TcEvent {
    TcEvent {
        tag: TC_EVENT_LITERAL,
        physical: 0,
        modifiers: 0,
        codepoint: character as u32,
    }
}

fn backspace() -> TcEvent {
    TcEvent {
        tag: TC_EVENT_BACKSPACE,
        physical: 0,
        modifiers: 0,
        codepoint: 0,
    }
}

fn end_token() -> TcEvent {
    TcEvent {
        tag: TC_EVENT_END_TOKEN,
        physical: 0,
        modifiers: 0,
        codepoint: 0,
    }
}

fn observe(engine: *mut TcEngine, event: TcEvent) -> TcObservation {
    let mut observation = blank_observation();
    unsafe {
        typeclaw_engine_observe(engine, event, &mut observation);
    }
    observation
}

fn take_pending_replacement_text(engine: *mut TcEngine) -> Option<String> {
    let len = unsafe { typeclaw_engine_pending_replacement_utf8_len(engine) };
    if len == 0 {
        return None;
    }

    let mut buffer = vec![0i8; len + 1];
    let written = unsafe {
        typeclaw_engine_take_pending_replacement_utf8(engine, buffer.as_mut_ptr(), buffer.len())
    };
    assert_eq!(written, len);
    Some(
        unsafe { CStr::from_ptr(buffer.as_ptr()) }
            .to_string_lossy()
            .into_owned(),
    )
}

#[test]
fn public_abi_observes_then_resets_wrong_layout_token() {
    let engine = typeclaw_engine_new_embedded();
    assert!(!engine.is_null());

    let mut observation = observe(engine, letter(6));
    assert_eq!(observation.tag, TC_OBSERVATION_NONE);
    let mut saw_secondary_switch = false;
    for physical in [7, 18, 3, 1, 13] {
        observation = observe(engine, letter(physical));
        saw_secondary_switch |= observation.tag == TC_OBSERVATION_SWITCH_FUTURE_LAYOUT
            && observation.layout == TC_LAYOUT_SECONDARY;
    }

    assert!(saw_secondary_switch);
    assert_eq!(
        unsafe { typeclaw_engine_current_layout(engine) },
        TC_LAYOUT_SECONDARY
    );

    observation = observe(engine, end_token());
    assert_eq!(observation.tag, TC_OBSERVATION_RESET_TOKEN);

    unsafe {
        typeclaw_engine_free(engine);
    }
}

#[test]
fn public_abi_literals_and_backspace_stay_in_sync() {
    let engine = typeclaw_engine_new_embedded();
    assert!(!engine.is_null());

    for physical in [0, 1, 2] {
        let observation = observe(engine, letter(physical));
        assert_eq!(observation.tag, TC_OBSERVATION_NONE);
    }

    let observation = observe(engine, literal('1'));
    assert_eq!(observation.tag, TC_OBSERVATION_RESET_TOKEN);

    for physical in [3, 4, 5] {
        let observation = observe(engine, letter(physical));
        assert_eq!(observation.tag, TC_OBSERVATION_NONE);
    }

    let observation = observe(engine, backspace());
    assert_eq!(observation.tag, TC_OBSERVATION_NONE);

    observe(engine, backspace());
    let observation = observe(engine, backspace());
    assert_eq!(observation.tag, TC_OBSERVATION_RESET_TOKEN);
    assert_eq!(
        unsafe { typeclaw_engine_current_layout(engine) },
        TC_LAYOUT_ENGLISH
    );

    unsafe {
        typeclaw_engine_free(engine);
    }
}

#[test]
fn public_abi_auto_switching_disabled_observes_without_switching() {
    let engine = typeclaw_engine_new_embedded();
    assert!(!engine.is_null());

    unsafe {
        typeclaw_engine_set_host_context(engine, TC_CONTEXT_AUTOMATIC_SWITCHING_DISABLED);
    }

    for physical in [6, 7, 18, 3, 1, 13] {
        let observation = observe(engine, letter(physical));
        assert_eq!(observation.tag, TC_OBSERVATION_NONE);
    }
    let observation = observe(engine, end_token());
    assert_eq!(observation.tag, TC_OBSERVATION_RESET_TOKEN);
    assert_eq!(
        unsafe { typeclaw_engine_current_layout(engine) },
        TC_LAYOUT_ENGLISH
    );

    unsafe {
        typeclaw_engine_reset_layout(engine, TC_LAYOUT_SECONDARY);
    }
    for physical in [6, 7, 18, 3, 1, 13] {
        let observation = observe(engine, letter(physical));
        assert_eq!(observation.tag, TC_OBSERVATION_NONE);
    }
    let observation = observe(engine, end_token());
    assert_eq!(observation.tag, TC_OBSERVATION_RESET_TOKEN);
    assert_eq!(
        unsafe { typeclaw_engine_current_layout(engine) },
        TC_LAYOUT_SECONDARY
    );

    unsafe {
        typeclaw_engine_free(engine);
    }
}

#[test]
fn public_abi_force_switch_changes_future_layout_only() {
    let engine = typeclaw_engine_new_embedded();
    assert!(!engine.is_null());

    for physical in [19, 24, 15, 4] {
        observe(engine, letter(physical));
    }

    let mut observation = blank_observation();
    unsafe {
        typeclaw_engine_force_switch_layout(engine, &mut observation);
    }
    assert_eq!(observation.tag, TC_OBSERVATION_SWITCH_FUTURE_LAYOUT);
    assert_eq!(observation.layout, TC_LAYOUT_SECONDARY);
    assert_eq!(
        unsafe { typeclaw_engine_pending_replacement_delete_count(engine) },
        4
    );
    assert_eq!(
        take_pending_replacement_text(engine).as_deref(),
        Some("ензу")
    );
    assert_eq!(
        unsafe { typeclaw_engine_pending_replacement_delete_count(engine) },
        0
    );

    unsafe {
        typeclaw_engine_free(engine);
    }
}

#[test]
fn public_abi_accepts_explicit_config() {
    let mut config = TcEngineConfig {
        min_token_len: 0,
        max_token_len: 0,
        confidence_margin: 0.0,
        dict_exact_weight: 0.0,
        dict_prefix_weight: 0.0,
        ngram_only_confidence_margin: 0.0,
        bigram_weight: 0.0,
        trigram_weight: 0.0,
        length_normalize: 0,
        disable_on_internal_caps: 0,
    };

    unsafe {
        typeclaw_engine_default_config(&mut config);
    }
    assert_eq!(config.min_token_len, 4);
    assert_eq!(config.max_token_len, 128);

    config.min_token_len = 6;
    let engine = typeclaw_engine_new_embedded_with_config(config);
    assert!(!engine.is_null());

    unsafe {
        typeclaw_engine_free(engine);
    }
}

mod common;

#[test]
fn native_space_cancels_a_submission_without_replaying_deferred_input() {
    use typeclaw_ffi::{
        TC_EVENT_SPACE, typeclaw_engine_check_source, typeclaw_engine_defer_letter,
        typeclaw_engine_queued_automatic,
    };
    let engine = typeclaw_engine_new_embedded();
    assert!(!engine.is_null());
    assert!(unsafe { common::bind_native(engine) });
    for attempt in 0..2 {
        for key in [6, 7, 18, 3] {
            observe(engine, letter(key));
        }
        assert_eq!(
            take_pending_replacement_text(engine).as_deref(),
            Some("прив")
        );
        if attempt == 0 {
            assert_eq!(unsafe { typeclaw_engine_defer_letter(engine, 1, 0) }, 1);
            observe(
                engine,
                TcEvent {
                    tag: TC_EVENT_SPACE,
                    ..letter(0)
                },
            );
        }
    }
    unsafe {
        assert_eq!(typeclaw_engine_check_source(engine, 2, 1).ready, 1);
        assert_eq!(typeclaw_engine_queued_automatic(engine), 0);
        typeclaw_engine_free(engine);
    }
}

#[test]
fn native_flow_requires_a_fresh_snapshot_after_delayed_confirmation() {
    use typeclaw_ffi::{
        typeclaw_engine_check_source, typeclaw_engine_defer_letter, typeclaw_engine_prepare_edit,
    };
    let engine = typeclaw_engine_new_embedded();
    assert!(!engine.is_null());
    assert!(unsafe { common::bind_native(engine) });
    for key in [6, 7, 18, 3] {
        observe(engine, letter(key));
    }
    let sample = |s: &str| {
        let units: Vec<_> = s.encode_utf16().collect();
        unsafe {
            typeclaw_engine_prepare_edit(engine, units.as_ptr(), units.len(), units.len(), 0).ready
        }
    };
    assert_eq!(sample("ghsd"), 1);
    assert_eq!(
        take_pending_replacement_text(engine).as_deref(),
        Some("прив")
    );
    unsafe {
        assert_eq!(typeclaw_engine_check_source(engine, 1, 1).retry_ms, 2);
        assert_eq!(typeclaw_engine_defer_letter(engine, 1, 0), 1);
        assert_eq!(typeclaw_engine_check_source(engine, 2, 4).ready, 1);
    }
    assert_eq!(sample("привb"), 1);
    assert_eq!(
        take_pending_replacement_text(engine).as_deref(),
        Some("приві")
    );
    unsafe { typeclaw_engine_free(engine) };
}

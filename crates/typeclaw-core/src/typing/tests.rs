use super::*;
use crate::EngineConfig;
use crate::data::LanguageBundle;

use crate::{
    PhysicalKey,
    sources::{MAP_LEN, Source, WIDTH},
};

fn correction(
    e: &mut Engine,
    layout: Layout,
    before: &str,
    typed: Option<PhysicalKey>,
) -> Option<Replacement> {
    let source = |layout| {
        let kb = &e.bundle().pack(layout).keyboard;
        let mut map = [0; MAP_LEN];
        for i in 0..PhysicalKey::COUNT {
            let key = PhysicalKey::from_index(i as u8)?;
            map[i] = kb.render(key, false) as u32;
            map[WIDTH + i] = kb.render(key, true) as u32;
        }
        Source::probe(
            if layout == Layout::English { 1 } else { 2 },
            map,
            e.bundle(),
        )
    };
    let other = if layout == Layout::English {
        Layout::Secondary
    } else {
        Layout::English
    };
    let pair = Pair {
        active: source(layout)?,
        target: source(other)?,
    };
    let mut strokes: Vec<_> = before
        .rsplit(char::is_whitespace)
        .next()?
        .chars()
        .filter_map(|ch| {
            let letter = e
                .bundle()
                .pack(layout)
                .keyboard
                .letter_event_from_char(ch)?;
            Some(Stroke {
                key: letter.physical_key,
                shift: letter.shift,
                caps: false,
            })
        })
        .collect();
    if let Some(key) = typed {
        strokes.last_mut()?.key = key;
    }
    let mut typing = Typing::default();
    typing.bind(e, 1, Some(pair));
    for stroke in strokes {
        typing.resume(e);
        typing.observe(e, Action::Letter(stroke));
    }
    if typed.is_none() {
        typing.resume(e);
        typing.observe(e, Action::Manual);
    }
    let text = before.rsplit(char::is_whitespace).next()?;
    if !typing.verify_word(e, text, 0, typed.is_none()) {
        return None;
    }
    match typing.plan {
        Plan::Pending(plan) => Some(plan),
        _ => None,
    }
}

fn engine() -> Result<Engine, Box<dyn std::error::Error>> {
    Ok(Engine::with_shared_bundle(
        EngineConfig::default(),
        LanguageBundle::embedded_shared()?,
    )?)
}

#[test]
fn automatic_switch_needs_matching_input_and_evidence() -> Result<(), Box<dyn std::error::Error>> {
    let mut e = engine()?;
    let plan = correction(
        &mut e,
        Layout::Secondary,
        "other руддщ",
        Some(PhysicalKey::O),
    )
    .ok_or("no switch")?;
    assert_eq!(
        (plan.delete, plan.text.as_str(), plan.target),
        (5, "hello", Layout::English)
    );
    assert!(correction(&mut e, Layout::Secondary, "руддщ", Some(PhysicalKey::A)).is_none());
    assert!(correction(&mut e, Layout::English, "hello", Some(PhysicalKey::O)).is_none());
    Ok(())
}

#[test]
fn manual_switch_preserves_case_and_can_switch_without_text()
-> Result<(), Box<dyn std::error::Error>> {
    let mut e = engine()?;
    let plan = correction(&mut e, Layout::Secondary, "Руддщ", None).ok_or("no conversion")?;
    assert_eq!(plan.text, "Hello");
    let empty = correction(&mut e, Layout::English, "hello ", None).ok_or("no toggle")?;
    assert_eq!((empty.delete, empty.text.len()), (0, 0));
    Ok(())
}

#[test]
fn comma_can_be_a_letter_or_a_separator() -> Result<(), Box<dyn std::error::Error>> {
    let mut e = engine()?;
    let word = correction(&mut e, Layout::English, ",f,f", Some(PhysicalKey::F))
        .ok_or("missing conversion")?;
    assert_eq!(word.text, "баба");
    assert_eq!(word.delete, 4);
    assert!(correction(&mut e, Layout::English, ",", Some(PhysicalKey::Comma)).is_none());
    let manual = correction(&mut e, Layout::English, ",", None).ok_or("missing comma")?;
    assert_eq!(manual.text, "б");
    assert!(correction(&mut e, Layout::English, "hello,", None).is_none());
    Ok(())
}

#[test]
fn rejects_mixed_or_oversized_tokens() -> Result<(), Box<dyn std::error::Error>> {
    let mut e = engine()?;
    for text in [
        "foo@ghsdbn",
        "a2ghsdbn",
        "aб",
        "💡abc",
        &"a".repeat(e.config().max_token_len + 1),
    ] {
        assert!(correction(&mut e, Layout::English, text, None).is_none());
    }
    Ok(())
}

#[test]
fn bundled_pack_fixtures() -> Result<(), Box<dyn std::error::Error>> {
    let mut e = engine()?;
    for (input, typed, expected) in [
        ("port", None, "зщке"),
        ("Port", None, "Зщке"),
        ("ghsd", Some(PhysicalKey::D), "прив"),
        ("ghsdbn", Some(PhysicalKey::N), "привіт"),
        ("lj,ht", Some(PhysicalKey::T), "добре"),
        (",", None, "б"),
    ] {
        let result = correction(&mut e, Layout::English, input, typed)
            .ok_or_else(|| format!("missing plan for fixture {input}"))?;
        assert_eq!(result.text, expected);
        assert_eq!(result.delete, expected.encode_utf16().count());
    }
    assert!(correction(&mut e, Layout::English, "port", Some(PhysicalKey::T)).is_none());
    Ok(())
}

pub(crate) fn fixture() -> Result<(Engine, Pair), Box<dyn std::error::Error>> {
    let bundle = LanguageBundle::embedded()?;
    let source = |id, layout| {
        let mut m = [0; MAP_LEN];
        for (i, ch) in m.iter_mut().enumerate() {
            if let Some(key) = PhysicalKey::from_index((i % WIDTH) as u8) {
                let kb = &bundle.pack(layout).keyboard;
                let caps = i / WIDTH >= 2 && kb.render(key, false).is_alphabetic();
                *ch = kb.render(key, ((i / WIDTH) & 1 == 1) ^ caps) as u32;
            }
        }
        // A literal on the number row, outside the pack alphabet.
        m[PhysicalKey::COUNT] = '1' as u32;
        m[WIDTH + PhysicalKey::COUNT + 1] = '@' as u32;
        m[WIDTH + PhysicalKey::COUNT] = if layout == Layout::English { '!' } else { ',' } as u32;
        Source::probe(id, m, &bundle)
    };
    let pair = Pair {
        active: source(1, Layout::English).ok_or("English")?,
        target: source(2, Layout::Secondary).ok_or("secondary")?,
    };
    Ok((Engine::new(EngineConfig::default(), bundle)?, pair))
}

fn letter(key: PhysicalKey) -> Action {
    Action::Letter(Stroke {
        key,
        shift: false,
        caps: false,
    })
}

fn press(typing: &mut Typing, engine: &mut Engine, keys: &[PhysicalKey]) {
    for &key in keys {
        typing.resume(engine);
        typing.observe(engine, letter(key));
    }
}

#[test]
fn focus_refresh_only_exports_unedited_input_from_the_active_map() {
    use PhysicalKey::*;
    let (mut engine, mut pair) = fixture().unwrap();
    let mut typing = Typing::default();
    assert_eq!(typing.active_prefix(&engine), None);
    for expected in ["gh", "пр"] {
        typing.bind(&mut engine, 1, Some(pair.clone()));
        press(&mut typing, &mut engine, &[G, H]);
        assert_eq!(typing.active_prefix(&engine), Some(expected));
        typing.observe(&mut engine, Action::Left);
        assert_eq!(typing.active_prefix(&engine), None);
        typing.observe(&mut engine, Action::Backspace);
        typing.observe(&mut engine, letter(H));
        assert_eq!(typing.active_prefix(&engine), None);
        std::mem::swap(&mut pair.active, &mut pair.target);
    }
    typing.bind(&mut engine, 1, Some(pair));
    press(&mut typing, &mut engine, &[G, H, S, D]);
    assert!(typing.queued_automatic());
    assert_eq!(typing.active_prefix(&engine), None);
    typing.reset(&mut engine);
    press(&mut typing, &mut engine, &[G, H]);
    engine.set_host_context(crate::HostContext {
        secure_input: true,
        ..Default::default()
    });
    assert_eq!(typing.active_prefix(&engine), None);
}

#[test]
fn recovered_prefix_needs_new_input_in_the_same_field() {
    use PhysicalKey::*;
    let (mut engine, pair) = fixture().unwrap();
    let mut typing = Typing::default();
    typing.bind(&mut engine, 1, Some(pair.clone()));
    let sample = Snapshot::new("before ghsd".into(), "");
    assert!(typing.recover_prefix(&mut engine, &sample, 4));
    assert!(typing.pending().is_none());
    assert!(!typing.recover_prefix(&mut engine, &sample, 4));
    press(&mut typing, &mut engine, &[B, N]);
    assert!(typing.verify_word(&engine, "ghsdbn", 0, false));
    assert!(typing.queued_automatic());
    assert!(!typing.recover_prefix(&mut engine, &sample, 4));
    assert_eq!(typing.submit().unwrap().text, "привіт");
    assert!(!typing.queued_automatic());
    typing.reset(&mut engine);
    assert!(typing.recover_prefix(&mut engine, &sample, 4));
    typing.bind(&mut engine, 2, Some(pair));
    assert_eq!(engine.token_len(), 0);
}

#[test]
fn fresh_manual_tap_can_recover_after_a_verified_first_word_read_fails() {
    let (mut engine, pair) = fixture().unwrap();
    let mut typing = Typing::default();
    typing.bind(&mut engine, 1, Some(pair.clone()));
    typing.bind(&mut engine, 2, Some(pair.clone()));
    let sample = Snapshot::new("before port".into(), "");
    assert!(typing.recover_prefix(&mut engine, &sample, 4));
    assert!(typing.pending().is_none());

    // A transient provider failure cancels the first attempt before a write.
    typing.observe(&mut engine, Action::Manual);
    typing.reset(&mut engine);
    for _ in 0..2 {
        typing.bind(&mut engine, 2, Some(pair.clone()));
        typing.observe(&mut engine, Action::Manual);
        typing.prepare_detailed(&engine, &sample, false).unwrap();
        assert_eq!(typing.pending().unwrap().text, "зщке");
        typing.reset(&mut engine);
    }

    typing.bind(&mut engine, 3, Some(pair));
    assert!(!typing.recover_prefix(&mut engine, &sample, 3));
    assert_eq!(
        typing.prepare_detailed(&engine, &sample, false),
        Err(PlanError::NoToken)
    );
}

#[test]
fn prefix_rejects_partial_words_and_restricted_contexts_without_leaking_state() {
    let (mut engine, pair) = fixture().unwrap();
    let mut typing = Typing::default();
    typing.bind(&mut engine, 1, Some(pair));
    for (left, right, missed) in [
        ("", "", 0),
        ("xgh", "", 2),
        ("gh", "s", 3),
        ("g😀", "", 3),
        ("g1", "", 2),
        ("gh", "", 3),
    ] {
        assert!(!typing.recover_prefix(&mut engine, &Snapshot::new(left.into(), right), missed));
        assert_eq!(engine.token_len(), 0);
        assert!(typing.pending().is_none());
    }
    for secure_input in [false, true] {
        engine.set_host_context(crate::HostContext {
            secure_input,
            automatic_switching_disabled: !secure_input,
            ..Default::default()
        });
        assert!(!typing.recover_prefix(&mut engine, &Snapshot::new("gh".into(), ""), 2));
        assert_eq!(engine.token_len(), 0);
    }
}

#[test]
fn edit_after_automatic_switch_and_coalesced_burst() {
    use PhysicalKey::*;
    let (mut engine, pair) = fixture().unwrap();
    let mut typing = Typing::default();
    typing.bind(&mut engine, 1, Some(pair));
    press(&mut typing, &mut engine, &[G, H, S, D]);
    assert!(typing.verify_word(&engine, "ghsd", 0, false));
    assert_eq!(typing.pending().unwrap().text, "прив");
    press(&mut typing, &mut engine, &[B, N]);
    assert!(typing.verify_word(&engine, "ghsdbn", 0, false));
    assert_eq!(typing.submit().unwrap().text, "привіт");
    assert!(typing.submit().is_none());
    assert!(typing.confirm(&mut engine, 2));
    typing.observe(&mut engine, Action::Backspace);
    typing.observe(&mut engine, Action::Manual);
    assert!(typing.verify_word(&engine, "приві", 0, true));
    assert_eq!(typing.submit().unwrap().text, "ghsdb");
}

#[test]
fn manual_after_finishing_an_auto_corrected_prefix_uses_the_whole_word() {
    use PhysicalKey::*;
    let (mut engine, pair) = fixture().unwrap();
    let mut typing = Typing::default();
    typing.bind(&mut engine, 1, Some(pair));
    press(&mut typing, &mut engine, &[G, H, S, D]);
    assert!(typing.verify_word(&engine, "ghsd", 0, false));
    assert_eq!(typing.submit().unwrap().text, "прив");
    assert!(typing.confirm(&mut engine, 2));
    press(&mut typing, &mut engine, &[B, N]);
    typing.observe(&mut engine, Action::Manual);
    assert!(typing.needs_word());
    assert!(typing.verify_word(&engine, "привіт", 0, true));
    assert_eq!(typing.submit().unwrap().text, "ghsdbn");
    assert!(typing.confirm(&mut engine, 1));
    assert!(!typing.confirm(&mut engine, 1));
    typing.observe(&mut engine, Action::Manual);
    assert!(typing.verify_word(&engine, "ghsdbn", 0, true));
    assert_eq!(typing.submit().unwrap().text, "привіт");
}

#[test]
fn consecutive_switches_at_end_and_middle_preserve_exact_source() {
    use PhysicalKey::*;
    for trailing in [0, 1] {
        let (mut engine, mut pair) = fixture().unwrap();
        let mut typing = Typing::default();
        pair.active.id = 37;
        typing.bind(&mut engine, 4, Some(pair));
        press(&mut typing, &mut engine, &[P, O, R, T]);
        if trailing == 1 {
            for action in [Action::Left, Action::Left, Action::Right] {
                typing.observe(&mut engine, action);
            }
        }
        for (before, after, id) in [
            ("port", "зщке", 2),
            ("зщке", "port", 37),
            ("port", "зщке", 2),
        ] {
            typing.observe(&mut engine, Action::Manual);
            assert!(!typing.verify_word(&engine, "pott", trailing, true));
            assert!(!typing.verify_word(&engine, before, trailing + 1, true));
            assert!(typing.verify_word(&engine, before, trailing, true));
            let plan = typing.submit().unwrap();
            assert_eq!(plan.text, after);
            assert_eq!(plan.trailing, trailing);
            assert!(typing.confirm(&mut engine, id));
            assert_eq!(typing.pair().unwrap().active.id, id);
        }
    }
}

#[test]
fn deleted_or_retyped_word_needs_an_explicit_manual_request() {
    use PhysicalKey::*;
    for deletion in [Action::Delete, Action::Backspace] {
        for (text, offset, expected, retype) in [
            ("por", 0, "зщк", None),
            ("port", 0, "зщке", Some(T)),
            ("pot", 1, "зще", None),
            ("port", 1, "зщке", Some(R)),
        ] {
            let (mut engine, pair) = fixture().unwrap();
            let mut typing = Typing::default();
            typing.bind(&mut engine, 3, Some(pair));
            press(&mut typing, &mut engine, &[P, O, R, T]);
            if offset == 1 {
                typing.observe(&mut engine, Action::Left);
            }
            typing.observe(&mut engine, deletion);
            if let Some(key) = retype {
                typing.observe(&mut engine, letter(key));
            }
            assert!(typing.needs_word());
            assert!(!typing.verify_word(&engine, text, offset, false));
            typing.observe(&mut engine, Action::Manual);
            for bad in ["a2b", "pж", "p,", "a💡", "a b"] {
                assert!(!typing.verify_word(&engine, bad, 0, true));
            }
            assert!(typing.verify_word(&engine, text, offset, true));
            assert_eq!(typing.submit().unwrap().text, expected);
            assert!(typing.confirm(&mut engine, 2));
            typing.observe(&mut engine, Action::Manual);
            assert!(typing.verify_word(&engine, expected, offset, true));
            assert_eq!(typing.submit().unwrap().text, text);
        }
    }
}

#[test]
fn existing_word_in_the_other_map_keeps_the_destination() {
    for (first, second, current, other) in [
        ("port", "зщке", 2, 1),
        ("зщке", "port", 1, 2),
        ("зщке,", "port,", 1, 2),
        ("lj,ht.", "добре.", 2, 1),
    ] {
        for navigation in [Action::Backspace, Action::Delete, Action::Left] {
            let (mut engine, mut pair) = fixture().unwrap();
            if pair.active.id == current {
                std::mem::swap(&mut pair.active, &mut pair.target);
            }
            let mut typing = Typing::default();
            typing.bind(&mut engine, 3, Some(pair));
            let prefix = "some longer text in the same field ".repeat(4);
            for (index, (before, after, id)) in [
                (first, second, current),
                (first, second, current),
                (second, first, other),
            ]
            .into_iter()
            .enumerate()
            {
                if index == 1 {
                    for _ in 0..=first.chars().count() {
                        typing.observe(&mut engine, navigation);
                    }
                }
                typing.observe(&mut engine, Action::Arm);
                typing.observe(&mut engine, Action::Manual);
                let sample = Snapshot::new(format!("{prefix}{before}"), "");
                typing.prepare_detailed(&engine, &sample, false).unwrap();
                let plan = typing.submit().unwrap();
                assert_eq!(plan.inverse_text, before);
                assert_eq!(plan.text, after);
                assert_eq!(typing.destination(), Some(id));
                assert_eq!(typing.check_source(&mut engine, id, 0), Ok(()));
                assert_eq!(typing.pair().unwrap().active.id, id);
            }
        }
    }
}

#[test]
fn opposite_map_requires_a_wholly_unambiguous_word() {
    let (mut engine, pair) = fixture().unwrap();
    let mut typing = Typing::default();
    typing.bind(&mut engine, 3, Some(pair));
    for (deleted, text) in [
        (false, "зщкe"),
        (false, "зщке2"),
        (false, "зщ,ке"),
        (true, "зщкe"),
        (true, "зщке2"),
        (true, "зщ,ке"),
    ] {
        typing.reset(&mut engine);
        if deleted {
            typing.observe(&mut engine, Action::Backspace);
        }
        typing.observe(&mut engine, Action::Manual);
        let sample = Snapshot::new(text.into(), "");
        assert_eq!(
            typing.prepare_detailed(&engine, &sample, false),
            Err(PlanError::Ambiguous)
        );
    }
}

#[test]
fn backspace_after_round_trip_uses_the_fresh_word() {
    use PhysicalKey::*;
    // An editor may consume Backspace to dismiss a completion without deleting a letter.
    for (remaining, converted) in [("port", "зщке"), ("por", "зщк")] {
        let (mut engine, pair) = fixture().unwrap();
        let mut typing = Typing::default();
        typing.bind(&mut engine, 3, Some(pair));
        press(&mut typing, &mut engine, &[P, O, R, T]);
        for (backspace, before, after, id) in [
            (true, "port", "зщке", 2),
            (false, "зщке", "port", 1),
            (true, remaining, converted, 2),
        ] {
            if backspace {
                typing.observe(&mut engine, Action::Backspace);
            }
            typing.observe(&mut engine, Action::Manual);
            let sample = Snapshot::new(before.into(), "");
            typing.prepare_detailed(&engine, &sample, false).unwrap();
            let plan = typing.submit().unwrap();
            assert_eq!(plan.inverse_text, before);
            assert_eq!(plan.text, after);
            if !backspace {
                assert!(sample.confirms_completion(&plan.text, "portal", 2));
            }
            assert_eq!(typing.check_source(&mut engine, id, 0), Ok(()));
        }
    }
}

#[test]
fn automatic_write_with_selected_suffix_keeps_target_for_next_letter() {
    use PhysicalKey::*;
    let (mut engine, pair) = fixture().unwrap();
    let mut typing = Typing::default();
    typing.bind(&mut engine, 1, Some(pair));
    press(&mut typing, &mut engine, &[G, H, S, D]);
    assert!(typing.queued_automatic());
    let sample = Snapshot::new("ghsd".into(), "");
    typing.prepare(&engine, &sample, false).unwrap();
    let plan = typing.submit().unwrap();
    assert!(sample.confirms_completion(&plan.text, "привіт", 2));
    assert_eq!(typing.check_source(&mut engine, 2, 0), Ok(()));
    typing.observe(&mut engine, letter(B));
    assert_eq!(engine.current_layout(), Layout::Secondary);
}

#[test]
fn stale_history_cannot_authorize_a_reverse_switch() {
    use PhysicalKey::*;
    for case in 0..7 {
        let (mut engine, mut pair) = fixture().unwrap();
        let mut typing = Typing::default();
        typing.bind(&mut engine, 3, Some(pair.clone()));
        press(&mut typing, &mut engine, &[P, O, R, T]);
        typing.observe(&mut engine, Action::Manual);
        assert!(typing.submit().is_some());
        if case == 0 {
            assert!(!typing.confirm(&mut engine, 999));
        } else {
            assert!(typing.confirm(&mut engine, 2));
            std::mem::swap(&mut pair.active, &mut pair.target);
            match case {
                1 => {
                    typing.bind(&mut engine, 4, Some(pair));
                }
                2 => {
                    pair.active.id = 42;
                    typing.bind(&mut engine, 3, Some(pair));
                }
                3 => {
                    typing.bind(&mut engine, 3, None);
                }
                4 => {
                    typing.observe(&mut engine, Action::Bypass);
                }
                5 => {
                    typing.observe(&mut engine, Action::Boundary);
                }
                _ => engine.set_host_context(crate::HostContext {
                    secure_input: true,
                    ..Default::default()
                }),
            }
        }
        typing.observe(&mut engine, Action::Manual);
        assert!(!typing.verify_word(&engine, "зщке", 0, true));
    }
}

#[test]
fn manual_and_automatic_edits_keep_the_destination_for_the_next_word() {
    use PhysicalKey::*;
    for manual in [true, false] {
        for separator in [" ", "\u{a0}"] {
            let (mut engine, mut pair) = fixture().unwrap();
            pair.active.id = 37;
            let mut typing = Typing::default();
            typing.bind(&mut engine, 3, Some(pair));
            let (before, after) = if manual {
                press(&mut typing, &mut engine, &[P, O, R, T]);
                typing.observe(&mut engine, Action::Left);
                typing.observe(&mut engine, Action::Arm);
                typing.observe(&mut engine, Action::Manual);
                (
                    Snapshot::new("before por".into(), "t after"),
                    "зщке".to_owned(),
                )
            } else {
                for key in [G, H, S, D, B, N] {
                    typing.observe(&mut engine, letter(key));
                }
                assert!(typing.queued_automatic());
                assert_eq!(
                    typing.observe(&mut engine, Action::Space),
                    ObservationAction::SwitchFutureLayout(Layout::Secondary)
                );
                assert_eq!(typing.delay_ms(38_000), 2);
                let old = Snapshot::new("before ghsdbn".into(), "");
                assert_eq!(typing.prepare(&engine, &old, false), Err(Check::Wait(5)));
                assert_eq!(typing.prepare(&engine, &old, true), Err(Check::Reject));
                (
                    Snapshot::new(format!("before ghsdbn{separator}"), "after"),
                    format!("привіт{separator}"),
                )
            };
            let word = typing.prepare(&engine, &before, !manual).unwrap();
            let edit = typing.submit().unwrap();
            assert_eq!(edit.text, after);
            assert_eq!(edit.inverse_text, word.text);
            assert_eq!(edit.trailing, usize::from(manual));
            assert!(!typing.resume(&mut engine));
            assert_eq!(typing.check_source(&mut engine, 37, 0), Err(Check::Wait(2)));
            assert_eq!(typing.check_source(&mut engine, 2, 4), Ok(()));
            if manual {
                typing.observe(&mut engine, Action::Right);
                typing.observe(&mut engine, Action::Space);
            }
            // One physical key cannot trigger a second automatic correction.
            assert_eq!(
                typing.observe(&mut engine, letter(P)),
                ObservationAction::None
            );
            assert_eq!(engine.current_layout(), Layout::Secondary);
            assert_eq!(typing.pair().unwrap().active.id, 2);
            typing.observe(&mut engine, Action::Manual);
            let sample = Snapshot::new("з".into(), "");
            typing.prepare(&engine, &sample, false).unwrap();
            assert_eq!(typing.submit().unwrap().text, "p");
            assert_eq!(typing.check_source(&mut engine, 37, 0), Ok(()));
            typing.observe(&mut engine, Action::Space);
            typing.observe(&mut engine, letter(P));
            assert_eq!(engine.current_layout(), Layout::English);
            assert_eq!(typing.pair().unwrap().active.id, 37);
        }
    }
}

#[test]
fn only_an_exact_unmodified_space_can_complete_a_queued_automatic_edit() {
    use PhysicalKey::*;
    let (mut engine, pair) = fixture().unwrap();
    let mut typing = Typing::default();
    typing.bind(&mut engine, 1, Some(pair));
    for action in [Action::Space, Action::Boundary, Action::Bypass] {
        press(&mut typing, &mut engine, &[G, H, S, D]);
        let prior = Snapshot::new("ghs".into(), "");
        assert_eq!(typing.prepare(&engine, &prior, false), Err(Check::Wait(5)));
        assert_eq!(typing.prepare(&engine, &prior, true), Err(Check::Reject));
        typing.observe(&mut engine, action);
        for bad in ["ghsd\t", "ghsd\n", "ghsd  ", "ghsdx ", "xghsd ", "ghs "] {
            assert_eq!(
                typing.prepare(&engine, &Snapshot::new(bad.into(), ""), false),
                Err(Check::Reject)
            );
        }
        typing.observe(&mut engine, Action::Space);
        assert!(typing.pending().is_none());
        assert_eq!(engine.current_layout(), Layout::English);
    }
}

#[test]
fn manual_recovery_requires_an_exact_fresh_suffix_and_matching_caret() {
    use PhysicalKey::*;
    let (mut engine, pair) = fixture().unwrap();
    let mut typing = Typing::default();
    typing.bind(&mut engine, 7, Some(pair));
    press(&mut typing, &mut engine, &[O, R, T]);
    typing.observe(&mut engine, Action::Arm);
    typing.observe(&mut engine, Action::Manual);
    for (left, right) in [
        ("before post", ""),
        ("before por", "t"),
        ("before 2ort", ""),
        ("before 🗂ort", ""),
    ] {
        assert!(
            typing
                .prepare(&engine, &Snapshot::new(left.into(), right), false)
                .is_err()
        );
    }
    let sample = Snapshot::new("before port".into(), "");
    assert!(!typing.verify_word(&engine, "port", 0, false));
    let word = typing.prepare(&engine, &sample, false).unwrap();
    assert_eq!(word.text, "port");
    let edit = typing.submit().unwrap();
    assert_eq!((edit.delete, edit.trailing), (4, 0));
    let changed = edit.text.clone();
    assert!(typing.confirm(&mut engine, 2));
    typing.observe(&mut engine, Action::Manual);
    // A previous conversion is not evidence of fresh input.
    assert!(!typing.verify_word(&engine, &format!("{changed}{changed}"), 0, true));
    assert!(typing.verify_word(&engine, &changed, 0, true));
    assert_eq!(typing.submit().unwrap().text, "port");
}

#[test]
fn click_cancels_automatic_work_even_when_the_new_word_matches() {
    use PhysicalKey::*;
    let (mut engine, pair) = fixture().unwrap();
    let mut typing = Typing::default();
    typing.bind(&mut engine, 1, Some(pair));
    press(&mut typing, &mut engine, &[G, H, S, D]);
    assert!(typing.queued_automatic());
    let word = Snapshot::new("before ghsd".into(), " after");
    typing.reset(&mut engine);
    assert!(!typing.queued_automatic());
    assert_eq!(
        typing.prepare_detailed(&engine, &word, false),
        Err(PlanError::NoToken)
    );
    assert!(typing.submit().is_none());
    typing.observe(&mut engine, Action::Manual);
    typing.prepare(&engine, &word, false).unwrap();
    assert_eq!(typing.submit().unwrap().text, "прив");
}

#[test]
fn manual_word_can_be_short_inside_an_overlong_punctuation_run() {
    let (mut engine, pair) = fixture().unwrap();
    let nearby = "ab-".repeat(42);
    let mut typing = Typing::default();
    typing.bind(&mut engine, 1, Some(pair));

    for (prefix, suffix) in [(nearby.as_str(), ""), ("", nearby.as_str())] {
        typing.reset(&mut engine);
        typing.observe(&mut engine, Action::Manual);
        let sample = Snapshot::new(format!("{prefix}(po"), &format!("rt){suffix}"));
        let word = typing.prepare_detailed(&engine, &sample, false).unwrap();
        assert_eq!((word.text, word.trailing), ("port", 2));
        let edit = typing.submit().unwrap();
        assert_eq!(
            (edit.text.as_str(), edit.delete, edit.trailing),
            ("зщке", 4, 2)
        );

        let corrected = Snapshot::new(format!("{prefix}(зщ"), &format!("ке){suffix}"));
        assert!(corrected.confirms_restored(&word, &edit.text));
        let wrong_neighbor = Snapshot::new(format!("x{prefix}(зщ"), &format!("ке){suffix}"));
        assert!(!wrong_neighbor.confirms_restored(&word, &edit.text));
    }
}

#[test]
fn untracked_word_must_be_complete_and_permitted() {
    let (mut engine, pair) = fixture().unwrap();
    let mut typing = Typing::default();
    typing.bind(&mut engine, 1, Some(pair));
    let long = Snapshot::new("p".repeat(engine.config().max_token_len), "t");
    typing.observe(&mut engine, Action::Manual);
    assert_eq!(
        typing.prepare_detailed(&engine, &long, false),
        Err(PlanError::Snapshot)
    );
    typing.reset(&mut engine);
    engine.set_host_context(crate::HostContext {
        secure_input: true,
        ..Default::default()
    });
    typing.observe(&mut engine, Action::Manual);
    let sample = Snapshot::new("before por".into(), "t after");
    assert!(typing.prepare(&engine, &sample, false).is_err());
    assert!(typing.submit().is_none());
}

#[test]
fn changing_field_cancels_the_old_request_but_permits_a_fresh_tap() {
    for detached in [false, true] {
        let (mut engine, pair) = fixture().unwrap();
        let mut typing = Typing::default();
        typing.bind(&mut engine, 1, Some(pair.clone()));
        typing.observe(&mut engine, Action::Manual);
        let sample = Snapshot::new("before por".into(), "t after");
        assert!(typing.prepare(&engine, &sample, false).is_ok());
        if detached {
            typing.bind(&mut engine, 1, None);
        }
        typing.bind(&mut engine, 2, Some(pair));
        assert_eq!(
            typing.prepare_detailed(&engine, &sample, false),
            Err(PlanError::NoToken)
        );
        assert!(typing.submit().is_none());
        typing.observe(&mut engine, Action::Arm);
        assert!(typing.pending().is_none());
        typing.observe(&mut engine, Action::Manual);
        let word = typing.prepare(&engine, &sample, false).unwrap();
        assert_eq!((word.text, word.trailing), ("port", 1));
        assert_eq!(typing.submit().unwrap().text, "зщке");
        assert_eq!(typing.destination(), Some(2));
    }
}

#[test]
fn untracked_navigation_needs_a_verified_word_and_a_new_tap() {
    for action in [Action::Left, Action::Right, Action::Bypass] {
        let (mut engine, pair) = fixture().unwrap();
        let mut typing = Typing::default();
        typing.bind(&mut engine, 1, Some(pair));
        typing.observe(&mut engine, action);
        assert!(typing.pending().is_none());
        typing.observe(&mut engine, Action::Manual);
        assert!(!typing.verify_word(&engine, "port", 1, true));
        assert!(
            typing
                .prepare(&engine, &Snapshot::new(" ".into(), ""), false)
                .is_err()
        );
        let sample = Snapshot::new("before por".into(), "t after");
        typing.prepare(&engine, &sample, false).unwrap();
        assert_eq!(typing.submit().unwrap().text, "зщке");
    }
}

#[test]
fn manual_snapshot_recovers_a_lost_token_and_preserves_the_caret() {
    for (left, right, trailing) in [("before port", "", 0), ("before por", "t after", 1)] {
        let (mut engine, pair) = fixture().unwrap();
        let mut typing = Typing::default();
        typing.bind(&mut engine, 1, Some(pair));
        typing.reset(&mut engine);
        for (old, new, id) in [
            ("port", "зщке", 2),
            ("зщке", "port", 1),
            ("port", "зщке", 2),
        ] {
            let split = old
                .char_indices()
                .nth(4 - trailing)
                .map_or(old.len(), |(i, _)| i);
            let sample = Snapshot::new(
                format!("before {}", &old[..split]),
                &format!("{}{}", &old[split..], &right[trailing..]),
            );
            if old == "port" {
                assert_eq!(sample, Snapshot::new(left.into(), right));
            }
            typing.observe(&mut engine, Action::Arm);
            typing.observe(&mut engine, Action::Manual);
            let word = typing.prepare(&engine, &sample, false).unwrap();
            assert_eq!((word.text, word.trailing), (old, trailing));
            let edit = typing.submit().unwrap();
            assert_eq!((edit.text.as_str(), edit.trailing), (new, trailing));
            assert!(typing.confirm(&mut engine, id));
        }
    }
}

#[test]
fn manual_recovery_rejects_conflicts_and_ambiguous_snapshots() {
    use PhysicalKey::*;
    for (typed, left, right, why) in [
        (false, "before ", "port", PlanError::NoToken),
        (false, "before p2rt", "", PlanError::Ambiguous),
        (true, "before por", "t after", PlanError::CaretMismatch),
        (true, "before sort", "", PlanError::TokenMismatch),
        (true, "before ", "", PlanError::Snapshot),
    ] {
        let (mut engine, pair) = fixture().unwrap();
        let mut typing = Typing::default();
        typing.bind(&mut engine, 1, Some(pair));
        if typed {
            press(&mut typing, &mut engine, &[P, O, R, T]);
        }
        typing.observe(&mut engine, Action::Manual);
        assert_eq!(
            typing.prepare_detailed(&engine, &Snapshot::new(left.into(), right), false),
            Err(why)
        );
    }
}

#[test]
fn a_different_source_or_expired_request_never_confirms_a_switch() {
    for (id, elapsed) in [(1, 250), (3, 1), (0, 10)] {
        let (mut engine, pair) = fixture().unwrap();
        let mut typing = Typing::default();
        typing.bind(&mut engine, 1, Some(pair));
        typing.observe(&mut engine, Action::Manual);
        typing
            .prepare(&engine, &Snapshot::new(String::new(), ""), false)
            .unwrap();
        assert_eq!(typing.submit().unwrap().delete, 0);
        assert_eq!(
            typing.check_source(&mut engine, id, elapsed),
            Err(Check::Reject)
        );
        assert_eq!(
            typing.check_source(&mut engine, 2, elapsed),
            Err(Check::Reject)
        );
        assert_eq!(engine.current_layout(), Layout::English);
    }
}

#[test]
fn trailing_symbols_use_word_evidence_without_changing_the_physical_token() {
    use PhysicalKey::*;
    let (_, pair) = fixture().unwrap();
    for (input, output, keys) in [
        ("ghsdbn,", "привіт,", &[G, H, S, D, B, N, Comma][..]),
        (
            "ghsdbn...",
            "привіт...",
            &[G, H, S, D, B, N, Period, Period, Period],
        ),
        ("lj,ht.", "добре.", &[L, J, Comma, H, T, Period]),
        ("[kb,", "хліб", &[LBracket, K, B, Comma]),
        ("[kb,,", "хліб,", &[LBracket, K, B, Comma, Comma]),
        ("k.,k.", "люблю", &[K, Period, Comma, K, Period]),
    ] {
        let mut engine = Engine::new(
            EngineConfig::default(),
            LanguageBundle::for_testing(
                &[("hello", 1000)],
                &[
                    ("привіт", 10000),
                    ("добре", 10000),
                    ("хліб", 10000),
                    ("люблю", 10000),
                    ("любл", 1),
                ],
            ),
        )
        .unwrap();
        let mut typing = Typing::default();
        typing.bind(&mut engine, 1, Some(pair.clone()));
        for &key in keys {
            typing.observe(&mut engine, letter(key));
        }
        assert!(typing.queued_automatic(), "{input}");
        assert_eq!(engine.token_candidates().english, input);
        assert_eq!(typing.pending().unwrap().text, output);
        typing.observe(&mut engine, Action::Space);
        let sample = Snapshot::new(format!("before {input} "), "");
        typing.prepare(&engine, &sample, false).unwrap();
        assert_eq!(typing.submit().unwrap().text, format!("{output} "));
        assert!(typing.confirm(&mut engine, 2));
        typing.reset(&mut engine);
        typing.bind(&mut engine, 2, Some(pair.clone()));
        typing.observe(&mut engine, Action::Manual);
        typing
            .prepare(&engine, &Snapshot::new(input.into(), ""), false)
            .unwrap();
        assert_eq!(typing.submit().unwrap().text, output);
    }
}

#[test]
fn ambiguous_endings_wait_for_an_explicit_switch_and_rescore_after_deletion() {
    use PhysicalKey::*;
    let (_, pair) = fixture().unwrap();
    let mut engine = Engine::new(
        EngineConfig {
            bigram_weight: 0.0,
            trigram_weight: 0.0,
            ..Default::default()
        },
        LanguageBundle::for_testing(&[("hello", 500)], &[("зщке", 500), ("зщкеб", 500)]),
    )
    .unwrap();
    let mut typing = Typing::default();
    typing.bind(&mut engine, 1, Some(pair));
    press(&mut typing, &mut engine, &[P, O, R, T]);
    assert!(typing.queued_automatic());
    typing.observe(&mut engine, letter(Comma));
    assert!(!typing.queued_automatic());
    assert_eq!(engine.current_layout(), Layout::English);
    typing.observe(&mut engine, Action::Backspace);
    assert_eq!(typing.pending().unwrap().text, "зщке");
    typing.observe(&mut engine, letter(Comma));
    typing.observe(&mut engine, Action::Manual);
    typing
        .prepare(&engine, &Snapshot::new("port,".into(), ""), false)
        .unwrap();
    assert_eq!(typing.submit().unwrap().text, "зщкеб");
}

#[test]
fn manual_symbols_and_case_survive_navigation_deletion_and_reversal() {
    for (before, after) in [
        ("port,", "зщке,"),
        ("port.", "зщке."),
        ("Lj,ht", "Добре"),
        ("LJ,HT", "ДОБРЕ"),
        ("ghsdbn,", "привіт,"),
        ("lj,ht", "добре"),
    ] {
        let (mut engine, pair) = fixture().unwrap();
        let mut typing = Typing::default();
        typing.bind(&mut engine, 1, Some(pair));
        for action in [Action::Left, Action::Delete, Action::Backspace] {
            typing.reset(&mut engine);
            typing.observe(&mut engine, action);
            for (input, output, target) in [(before, after, 2), (after, before, 1)] {
                typing.observe(&mut engine, Action::Manual);
                let last = input.char_indices().next_back().unwrap().0;
                let sample = Snapshot::new(
                    format!("before {}", &input[..last]),
                    &format!("{} after", &input[last..]),
                );
                let word = typing.prepare(&engine, &sample, false).unwrap();
                let plan = typing.submit().unwrap();
                let split = output.char_indices().next_back().unwrap().0;
                let result = Snapshot::new(
                    format!("before {}", &output[..split]),
                    &format!("{} after", &output[split..]),
                );
                assert!(result.confirms_restored(&word, &plan.text));
                assert_eq!(
                    plan.trailing,
                    usize::from(input[last..].starts_with(char::is_alphabetic))
                );
                assert!(typing.confirm(&mut engine, target));
            }
        }
    }
}

#[test]
fn symbol_recovery_requires_an_unambiguous_map_and_a_complete_word() {
    let (mut engine, pair) = fixture().unwrap();
    let mut typing = Typing::default();
    typing.bind(&mut engine, 1, Some(pair));
    for bad in [
        ",", ".", "lJ,ht", "p2rt,", "abc@def.", "port@", "port/", "a💡.",
    ] {
        typing.reset(&mut engine);
        typing.observe(&mut engine, Action::Manual);
        assert_eq!(
            typing.prepare_detailed(&engine, &Snapshot::new(bad.into(), ""), false),
            Err(PlanError::Ambiguous),
            "{bad}"
        );
    }
    typing.reset(&mut engine);
    assert!(typing.recover_prefix(&mut engine, &Snapshot::new("lj,".into(), ""), 3));
    assert!(typing.pending().is_none());
    press(&mut typing, &mut engine, &[PhysicalKey::H, PhysicalKey::T]);
    assert_eq!(typing.pending().unwrap().text, "добре");
}

#[test]
fn a_literal_delimiter_can_only_finish_a_verified_automatic_word() {
    use PhysicalKey::*;
    let (mut engine, pair) = fixture().unwrap();
    let mut typing = Typing::default();
    typing.bind(&mut engine, 1, Some(pair));
    let symbol = Action::from_position(34, true, false);
    typing.observe(&mut engine, symbol);
    assert!(typing.pending().is_none());
    for bad in [
        Action::from_position(34, false, false),
        Action::from_position(35, false, false),
        Action::from_position(35, true, false),
        Action::Bypass,
    ] {
        press(&mut typing, &mut engine, &[G, H, S, D, B, N]);
        typing.observe(&mut engine, bad);
        assert!(typing.pending().is_none());
    }
    press(&mut typing, &mut engine, &[G, H, S, D, B, N]);
    typing.observe(&mut engine, symbol);
    assert!(
        typing
            .prepare(&engine, &Snapshot::new("ghsdbn?".into(), ""), false)
            .is_err()
    );
    typing
        .prepare(&engine, &Snapshot::new("ghsdbn!".into(), ""), false)
        .unwrap();
    assert_eq!(typing.submit().unwrap().text, "привіт!");
    assert!(typing.confirm(&mut engine, 2));
    press(&mut typing, &mut engine, &[H, E, L, L, O]);
    typing.observe(&mut engine, symbol);
    typing
        .prepare(&engine, &Snapshot::new("руддщ,".into(), ""), false)
        .unwrap();
    assert_eq!(typing.submit().unwrap().text, "hello,");
}

#[test]
fn a_shorter_dictionary_entry_cannot_hide_the_last_letter_of_a_complete_word() {
    use PhysicalKey::*;
    let (mut engine, pair) = fixture().unwrap();
    let mut typing = Typing::default();
    typing.bind(&mut engine, 1, Some(pair.clone()));
    press(&mut typing, &mut engine, &[D, C, B, LBracket]);
    assert_eq!(typing.pending().unwrap().text, "всіх");
    typing.observe(&mut engine, letter(Comma));
    assert_eq!(typing.pending().unwrap().text, "всіх,");

    typing.reset(&mut engine);
    typing.bind(&mut engine, 2, Some(pair));
    typing.observe(&mut engine, Action::Manual);
    typing
        .prepare(&engine, &Snapshot::new("dcb[,".into(), ""), false)
        .unwrap();
    assert_eq!(typing.submit().unwrap().text, "всіх,");
}

#[test]
fn literal_punctuation_does_not_reach_the_minimum_word_length() {
    use PhysicalKey::*;
    let (_, pair) = fixture().unwrap();
    let mut engine = Engine::new(
        EngineConfig::default(),
        LanguageBundle::for_testing(&[("hello", 500)], &[("зщк", 500)]),
    )
    .unwrap();
    let mut typing = Typing::default();
    typing.bind(&mut engine, 1, Some(pair));
    press(&mut typing, &mut engine, &[P, O, R, Comma, Comma]);
    assert_eq!(engine.rendered(Layout::Secondary), "зщк,,");
    assert!(!typing.queued_automatic());
    assert_eq!(engine.current_layout(), Layout::English);
}

#[test]
fn punctuation_runs_are_consistent_across_live_input_and_snapshots() {
    use PhysicalKey::*;
    let (mut engine, pair) = fixture().unwrap();
    let mut typing = Typing::default();
    typing.bind(&mut engine, 1, Some(pair));
    let bang = Action::from_position(34, true, false);
    let dot = letter(Period);
    for (ending, keys) in [("!.", [bang, dot]), (".!", [dot, bang])] {
        for manual in [true, false] {
            typing.reset(&mut engine);
            press(&mut typing, &mut engine, &[G, H, S, D, B, N]);
            for key in keys {
                typing.observe(&mut engine, key);
            }
            assert!(typing.queued_automatic(), "{ending}");
            if manual {
                typing.observe(&mut engine, Action::Manual);
            }
            let sample = Snapshot::new(format!("ghsdbn{ending}"), "");
            typing.prepare(&engine, &sample, false).unwrap();
            assert_eq!(typing.submit().unwrap().text, format!("привіт{ending}"));
        }
    }
    for ending in ["!.", ".!", "…", "…»", "。", "?!"] {
        typing.reset(&mut engine);
        typing.observe(&mut engine, Action::Manual);
        let sample = Snapshot::new(format!("ghsdbn{ending}"), "");
        typing.prepare(&engine, &sample, false).unwrap();
        assert_eq!(typing.submit().unwrap().text, format!("привіт{ending}"));
    }
}

#[test]
fn uppercase_word_uses_the_same_case_for_punctuation_letters_on_click_or_tap() {
    let (_, pair) = fixture().unwrap();
    let mut engine = Engine::new(
        EngineConfig::default(),
        LanguageBundle::for_testing(&[("hello", 500)], &[("хліб", 500)]),
    )
    .unwrap();
    let mut typing = Typing::default();
    typing.bind(&mut engine, 1, Some(pair));
    for mode in ["shift", "caps", "snapshot", "wrapped"] {
        typing.reset(&mut engine);
        if matches!(mode, "shift" | "caps") {
            for (position, alpha) in [(27, false), (10, true), (1, true), (31, false)] {
                typing.observe(
                    &mut engine,
                    Action::from_position(position, alpha && mode == "shift", mode == "caps"),
                );
            }
        }
        typing.observe(&mut engine, Action::Manual);
        let sample = if mode == "wrapped" {
            Snapshot::new("([K".into(), "B,)")
        } else {
            Snapshot::new("[KB,".into(), "")
        };
        let word = typing.prepare(&engine, &sample, false).unwrap();
        assert_eq!(word.text, "[KB,", "{mode}");
        assert_eq!(typing.submit().unwrap().text, "ХЛІБ", "{mode}");
    }
}

#[test]
fn a_mapped_letter_can_join_an_unlisted_word_on_both_paths() {
    let (_, pair) = fixture().unwrap();
    let mut engine = Engine::new(
        EngineConfig::default(),
        LanguageBundle::for_testing(
            &[("hello", 1000), ("com", 1000), ("port", 1000)],
            &[
                ("раді", 1000),
                ("радію", 900),
                ("ть", 500),
                ("діють", 3000),
                ("привіт", 1000),
            ],
        ),
    )
    .unwrap();
    let mut typing = Typing::default();
    for (input, expected) in [
        ("hflb.nm", Some("радіють")),
        ("hflb.com", None),
        ("hflb.gh", None),
        ("hflb..nm", None),
        ("port.nm", None),
        ("hflb/nm", None),
        ("hflb@nm", None),
        ("hflb.n", None),
    ] {
        for (typed, manual) in [(true, false), (true, true), (false, true)] {
            typing.bind(&mut engine, 1, Some(pair.clone()));
            typing.reset(&mut engine);
            if typed {
                for c in input.chars() {
                    let key = PhysicalKey::from_char(c).map_or(Action::Bypass, letter);
                    typing.observe(&mut engine, key);
                }
            }
            if manual {
                typing.observe(&mut engine, Action::Manual);
            }
            let sample = Snapshot::new(format!("before {input}"), " after");
            let plan = typing.prepare(&engine, &sample, false).ok().map(|word| {
                assert_eq!(word.text, input);
                let plan = typing.submit().unwrap();
                assert_eq!(plan.inverse_text, input);
                assert_eq!(plan.target, Layout::Secondary);
                plan.text.as_str()
            });
            assert_eq!(plan, expected, "{input} typed={typed} manual={manual}");
        }
    }
}

#[test]
fn punctuation_between_complete_words_limits_the_verified_edit_to_the_caret() {
    use PhysicalKey::*;
    let (mut engine, pair) = fixture().unwrap();
    let mut typing = Typing::default();
    for tracked in [false, true] {
        for (left, right, trailing) in [
            ("ghsdbn,ghsdbn", "", 0),
            ("ghsd", "bn,ghsdbn", 2),
            ("ghsdbn,gh", "sdbn", 4),
        ] {
            typing.bind(&mut engine, 1, Some(pair.clone()));
            typing.reset(&mut engine);
            if tracked {
                press(
                    &mut typing,
                    &mut engine,
                    &[G, H, S, D, B, N, Comma, G, H, S, D, B, N],
                );
                for _ in right.chars() {
                    typing.observe(&mut engine, Action::Left);
                }
            }
            typing.observe(&mut engine, Action::Manual);
            let sample = Snapshot::new(format!("before {left}"), &format!("{right} after"));
            let word = typing.prepare(&engine, &sample, false).unwrap();
            assert_eq!(word.text, "ghsdbn");
            let plan = typing.submit().unwrap();
            assert_eq!((plan.text.as_str(), plan.trailing), ("привіт", trailing));
            let before = if left.contains(',') {
                "before ghsdbn,"
            } else {
                "before "
            };
            let after = if right.contains(',') {
                ",ghsdbn after"
            } else {
                " after"
            };
            let result = Snapshot::new(format!("{before}привіт"), after);
            assert!(result.confirms(&word, "привіт"));
            assert!(!Snapshot::new("привіт".into(), "").confirms(&word, "привіт"));
            assert!(typing.confirm(&mut engine, 2));
            let split = "привіт"
                .char_indices()
                .nth(6 - trailing)
                .map_or("привіт".len(), |(i, _)| i);
            let (start, end) = "привіт".split_at(split);
            typing.observe(&mut engine, Action::Manual);
            typing
                .prepare(
                    &engine,
                    &Snapshot::new(format!("{before}{start}"), &format!("{end}{after}")),
                    false,
                )
                .unwrap();
            assert_eq!(typing.submit().unwrap().text, "ghsdbn");
        }
    }
}

#[test]
fn no_proposal_is_required_to_preserve_a_literal_suffix_on_a_manual_tap() {
    use PhysicalKey::*;
    let (mut engine, pair) = fixture().unwrap();
    let mut typing = Typing::default();
    typing.bind(&mut engine, 1, Some(pair));
    for (ending, first) in [
        ("!.", Action::from_position(34, true, false)),
        ("..", letter(Period)),
    ] {
        typing.reset(&mut engine);
        press(&mut typing, &mut engine, &[P, O, R, T]);
        typing.observe(&mut engine, first);
        typing.observe(&mut engine, letter(Period));
        assert!(!typing.queued_automatic());
        typing.observe(&mut engine, Action::Manual);
        typing
            .prepare(&engine, &Snapshot::new(format!("port{ending}"), ""), false)
            .unwrap();
        assert_eq!(typing.submit().unwrap().text, format!("зщке{ending}"));
    }
}

#[test]
fn a_separator_cannot_override_the_caret_or_an_unsafe_context() {
    use PhysicalKey::*;
    let (mut engine, pair) = fixture().unwrap();
    let mut typing = Typing::default();
    typing.bind(&mut engine, 1, Some(pair));
    for (before, after) in [
        ("port.port", ""),
        ("port@port", ""),
        ("port/port", ""),
        ("ghsdbn,", "ghsdbn"),
        ("port,2port", ""),
    ] {
        typing.reset(&mut engine);
        typing.observe(&mut engine, Action::Manual);
        assert!(
            typing
                .prepare(&engine, &Snapshot::new(before.into(), after), false)
                .is_err(),
            "{before}"
        );
    }
    typing.reset(&mut engine);
    press(
        &mut typing,
        &mut engine,
        &[G, H, S, D, B, N, Comma, G, H, S, D, B, N],
    );
    typing.observe(&mut engine, Action::Manual);
    assert_eq!(
        typing.prepare_detailed(&engine, &Snapshot::new("ghsdbn,ghsd".into(), "bn"), false),
        Err(PlanError::CaretMismatch)
    );
    engine.set_host_context(crate::HostContext {
        secure_input: true,
        ..Default::default()
    });
    assert_eq!(
        typing.prepare_detailed(&engine, &Snapshot::new("ghsdbn,ghsdbn".into(), ""), false),
        Err(PlanError::Snapshot)
    );
}

#[test]
fn manual_word_is_independent_of_navigation_and_surrounding_syntax() {
    let (mut engine, pair) = fixture().unwrap();
    for (prefix, word, suffix) in [
        ("#[", "derive", "(Debug, PartialEq, Eq)]"),
        ("#[derive(", "Debug", ", PartialEq, Eq)]"),
        ("#[derive(Debug, ", "PartialEq", ", Eq)]"),
        ("#[derive(Debug, PartialEq, ", "Eq", ")]"),
        ("«", "PartialEq", "»"),
        ("{", "PartialEq", "}"),
        ("[", "PartialEq", "]"),
        ("a(", "PartialEq", ")b"),
        ("「", "PartialEq", "」"),
    ] {
        let mapped: String = word
            .chars()
            .map(|c| pair.convert_edited_char(c).unwrap())
            .collect();
        for caret in 1..=word.len() {
            let sample = |s: &str| {
                let offset = s.char_indices().nth(caret).map_or(s.len(), |(i, _)| i);
                Snapshot::new(
                    format!("{prefix}{}", &s[..offset]),
                    &format!("{}{suffix}", &s[offset..]),
                )
            };
            for action in [
                Action::Boundary,
                Action::Left,
                Action::Right,
                Action::Backspace,
                Action::Delete,
            ] {
                let mut typing = Typing::default();
                typing.bind(&mut engine, 1, Some(pair.clone()));
                typing.observe(&mut engine, action);
                for (from, to, target) in [(word, mapped.as_str(), 2), (mapped.as_str(), word, 1)] {
                    typing.observe(&mut engine, Action::Manual);
                    let before = sample(from);
                    let range = typing.prepare_detailed(&engine, &before, false).unwrap();
                    let plan = typing.submit().unwrap();
                    assert_eq!(range.text, from);
                    assert_eq!(plan.text, to);
                    assert_eq!(plan.trailing, word.len() - caret);
                    assert!(sample(to).confirms_restored(&range, &plan.text));
                    assert!(typing.confirm(&mut engine, target));
                }
            }
        }
    }
}

#[test]
fn mixed_case_never_needs_a_caps_guess_for_literal_punctuation() {
    let (mut engine, pair) = fixture().unwrap();
    for (stem, mapped) in [("PartialEq", "ЗфкешфдУй"), ("pOrt", "зЩке")] {
        for suffix in [",", ".", ",...", "…", "!"] {
            let mut typing = Typing::default();
            typing.bind(&mut engine, 1, Some(pair.clone()));
            typing.observe(&mut engine, Action::Manual);
            let sample = Snapshot::new(format!("{stem}{suffix}"), "");
            typing.prepare(&engine, &sample, false).unwrap();
            assert_eq!(typing.submit().unwrap().text, format!("{mapped}{suffix}"));
        }
    }
}

#[test]
fn tracked_input_agrees_with_a_fresh_tap_inside_delimiters() {
    let (mut engine, pair) = fixture().unwrap();
    for (typed, left, right, expected) in [
        ("[derive", "#[derive", "(Debug,", "derive"),
        ("Debug", "#[derive(Debug", ", PartialEq,", "Debug"),
        ("PartialEq,", "PartialEq", ", Eq)]", "PartialEq"),
        ("Eq", "PartialEq, Eq", ")]", "Eq"),
        ("port", "(port", ")", "port"),
        ("port", "port", "(", "port"),
    ] {
        let mut typing = Typing::default();
        typing.bind(&mut engine, 1, Some(pair.clone()));
        for ch in typed.chars() {
            let k = engine.letter_event_from_char(ch).unwrap();
            typing.observe(
                &mut engine,
                Action::Letter(Stroke {
                    key: k.physical_key,
                    shift: k.shift,
                    caps: false,
                }),
            );
        }
        if typed.ends_with(',') {
            typing.observe(&mut engine, Action::Left);
        }
        typing.observe(&mut engine, Action::Manual);
        let sample = Snapshot::new(left.into(), right);
        let word = typing
            .prepare_detailed(&engine, &sample, false)
            .unwrap_or_else(|err| panic!("{typed}: {err:?}"));
        assert_eq!(word.text, expected);
        assert_eq!(typing.submit().unwrap().inverse_text, expected);
    }
}

#[test]
fn narrowing_requires_an_exact_token_and_caret_and_a_manual_tap() {
    use PhysicalKey::*;
    let (mut engine, pair) = fixture().unwrap();
    let mut typing = Typing::default();
    typing.bind(&mut engine, 1, Some(pair));
    press(&mut typing, &mut engine, &[G, H, S, D]);
    let sample = Snapshot::new("(ghsd".into(), ")");
    assert!(typing.queued_automatic());
    assert!(typing.prepare(&engine, &sample, false).is_err());

    typing.reset(&mut engine);
    press(&mut typing, &mut engine, &[LBracket, D, E, R, I, V, E]);
    typing.observe(&mut engine, Action::Manual);
    for (left, right) in [("#(derive", ")"), ("#[deriv", "e("), ("#[derive", "d(")] {
        let stale = Snapshot::new(left.into(), right);
        assert!(typing.prepare(&engine, &stale, false).is_err());
    }
}

#[test]
fn a_symbol_alone_still_requires_its_observed_stroke() {
    let (mut engine, pair) = fixture().unwrap();
    let mut typing = Typing::default();
    typing.bind(&mut engine, 1, Some(pair));
    let sample = Snapshot::new("[".into(), "");
    typing.observe(&mut engine, Action::Manual);
    assert!(typing.prepare(&engine, &sample, false).is_err());
    typing.reset(&mut engine);
    press(&mut typing, &mut engine, &[PhysicalKey::LBracket]);
    typing.observe(&mut engine, Action::Manual);
    typing.prepare(&engine, &sample, false).unwrap();
    assert_eq!(typing.submit().unwrap().text, "х");
}

#[test]
fn manual_repair_requires_a_unique_complete_mixed_word() {
    let (mut engine, mut pair) = fixture().unwrap();
    for _ in 0..2 {
        for (left, right) in [("привbn", ""), ("при", "вbn"), ("привb", "n")] {
            let mut typing = Typing::default();
            typing.bind(&mut engine, 7, Some(pair.clone()));
            typing.observe(&mut engine, Action::Manual);
            let sample = Snapshot::new(format!("before {left}"), &format!("{right} after"));
            typing.prepare_detailed(&engine, &sample, false).unwrap();
            let plan = typing.submit().unwrap();
            assert_eq!(plan.inverse_text, "привbn");
            assert_eq!(plan.text, "привіт");
            assert_eq!(plan.trailing, right.chars().count());
            assert_eq!(typing.destination(), Some(2));
            assert!(typing.confirm(&mut engine, 2));
            typing.observe(&mut engine, Action::Manual);
            let clean = Snapshot::new("привіт".into(), "");
            typing.prepare(&engine, &clean, false).unwrap();
            assert_eq!(typing.submit().unwrap().text, "ghsdbn");
        }
        std::mem::swap(&mut pair.active, &mut pair.target);
    }
    for bad in [
        "привzz",
        "привbтn",
        "прив2n",
        "прив@bn",
        "привb",
        "propуx",
        "prщper",
    ] {
        let mut typing = Typing::default();
        typing.bind(&mut engine, 7, Some(pair.clone()));
        typing.observe(&mut engine, Action::Manual);
        assert!(
            typing
                .prepare(&engine, &Snapshot::new(bad.into(), ""), false)
                .is_err()
        );
    }
}

#[test]
fn manual_repair_accepts_one_interior_run_with_a_unique_reading() {
    let (mut engine, pair) = fixture().unwrap();
    for pair in [pair.clone(), pair.reversed()] {
        for (left, right, expected, id) in
            [("propу", "r", "proper", 1), ("привbт", "", "привіт", 2)]
        {
            let mut typing = Typing::default();
            typing.bind(&mut engine, 7, Some(pair.clone()));
            typing.observe(&mut engine, Action::Arm);
            typing.observe(&mut engine, Action::Manual);
            let sample = Snapshot::new(format!("before {left}"), &format!("{right} after"));
            typing.prepare(&engine, &sample, false).unwrap();
            assert_eq!(typing.destination(), Some(id));
            let plan = typing.submit().unwrap();
            assert_eq!(plan.text, expected);
            assert_eq!(plan.trailing, right.len());
            assert!(typing.confirm(&mut engine, id));
        }
    }
}

#[test]
fn manual_repair_must_preserve_a_verified_suffix_already_on_the_target_map() {
    for (key, accepted) in [(PhysicalKey::R, true), (PhysicalKey::T, false)] {
        let (mut engine, pair) = fixture().unwrap();
        let mut typing = Typing::default();
        typing.bind(&mut engine, 7, Some(pair));
        typing.observe(&mut engine, letter(key));
        typing.observe(&mut engine, Action::Arm);
        typing.observe(&mut engine, Action::Manual);
        let sample = Snapshot::new("propуr".into(), "");
        assert_eq!(typing.prepare(&engine, &sample, false).is_ok(), accepted);
        if accepted {
            assert_eq!(typing.destination(), Some(1));
            assert_eq!(typing.submit().unwrap().text, "proper");
        }
    }
}

#[test]
fn interrupted_before_write_rechecks_the_extended_original_token() {
    check_interrupted_word(false, "ghsd", "привbn");
}

#[test]
fn interrupted_submission_needs_new_strokes_and_exact_converted_prefix() {
    check_interrupted_word(true, "прив", "ghsdbn");
}

fn check_interrupted_word(submitted: bool, prefix: &str, wrong_word: &str) {
    use PhysicalKey::*;
    let expected = format!("{prefix}bn");
    for (context, left, right, ok) in [
        (7, expected.clone(), "", true),
        (7, wrong_word.to_owned(), "", false),
        (7, format!("{prefix}b"), "n", false),
        (7, prefix.to_owned(), "", false),
        (7, format!("{prefix}zz"), "", false),
        (7, "привіт".to_owned(), "", false),
        (8, expected.clone(), "", false),
    ] {
        let (mut engine, pair) = fixture().unwrap();
        let mut typing = Typing::default();
        typing.bind(&mut engine, 7, Some(pair.clone()));
        press(&mut typing, &mut engine, &[G, H, S, D]);
        typing
            .prepare(&engine, &Snapshot::new("ghsd".into(), ""), false)
            .unwrap();
        if submitted {
            assert_eq!(typing.submit().unwrap().text, "прив");
        }
        assert!(typing.interrupt_automatic(&mut engine));
        assert_eq!(typing.queued_automatic(), !submitted);
        if submitted {
            assert!(typing.submit().is_none());
            assert!(typing.active_prefix(&engine).is_none());
        }
        typing.bind(&mut engine, context, Some(pair));
        for key in [B, N] {
            typing.observe(&mut engine, letter(key));
        }
        let sample = Snapshot::new(format!("before {left}"), &format!("{right} after"));
        assert_eq!(typing.prepare(&engine, &sample, false).is_ok(), ok);
        if ok {
            let plan = typing.submit().unwrap();
            assert_eq!(plan.inverse_text, expected);
            assert_eq!(plan.text, "привіт");
            assert!(typing.confirm(&mut engine, 2));
            typing.observe(&mut engine, Action::Manual);
            typing
                .prepare(&engine, &Snapshot::new("привіт".into(), ""), false)
                .unwrap();
            assert_eq!(typing.submit().unwrap().text, "ghsdbn");
        }
    }
}

#[test]
fn mixed_repair_respects_observed_suffix_and_direction() {
    use PhysicalKey::*;
    let (mut engine, pair) = fixture().unwrap();
    let mut typing = Typing::default();
    typing.bind(&mut engine, 1, Some(pair));
    press(&mut typing, &mut engine, &[B, N]);
    typing.observe(&mut engine, Action::Manual);
    let sample = Snapshot::new("привbn".into(), "");
    typing.prepare(&engine, &sample, false).unwrap();
    assert_eq!(typing.submit().unwrap().text, "привіт");
    assert!(typing.confirm(&mut engine, 2));
    typing.reset(&mut engine);
    typing.observe(&mut engine, Action::Manual);
    typing
        .prepare(&engine, &Snapshot::new("hellщ".into(), ""), false)
        .unwrap();
    assert_eq!(typing.submit().unwrap().text, "hello");
    assert!(typing.confirm(&mut engine, 1));
    typing.reset(&mut engine);
    press(&mut typing, &mut engine, &[B, X]);
    typing.observe(&mut engine, Action::Manual);
    assert!(typing.prepare(&engine, &sample, false).is_err());
}

#[test]
fn boundaries_cannot_replay_an_interrupted_prefix() {
    use PhysicalKey::*;
    for action in [
        Action::Space,
        Action::Bypass,
        Action::Boundary,
        Action::Left,
        Action::Delete,
    ] {
        let (mut engine, pair) = fixture().unwrap();
        let mut typing = Typing::default();
        typing.bind(&mut engine, 1, Some(pair));
        press(&mut typing, &mut engine, &[G, H, S, D]);
        typing
            .prepare(&engine, &Snapshot::new("ghsd".into(), ""), false)
            .unwrap();
        typing.submit().unwrap();
        assert!(typing.interrupt_automatic(&mut engine));
        typing.observe(&mut engine, action);
        press(&mut typing, &mut engine, &[B, N]);
        assert!(typing.pending().is_none());
        assert!(typing.destination().is_none());
    }
}

#[test]
fn input_before_source_acknowledgement_needs_the_same_field_and_a_fresh_word() {
    use PhysicalKey::*;
    for mode in [
        "mixed",
        "both old",
        "already correct",
        "other field",
        "third source",
        "expired",
        "late target",
        "secure",
    ] {
        let (mut engine, pair) = fixture().unwrap();
        let mut typing = Typing::default();
        typing.bind(&mut engine, 7, Some(pair.clone()));
        press(&mut typing, &mut engine, &[G, H, S, D]);
        typing.submit().unwrap();
        assert_eq!(typing.check_source(&mut engine, 1, 3), Err(Check::Wait(2)));
        assert!(typing.defer_letter(&engine, letter(B)));
        assert!(typing.defer_letter(&engine, letter(N)));
        assert!(typing.pending().is_none());
        if mode == "other field" {
            typing.bind(&mut engine, 8, Some(pair));
        }
        if mode == "secure" {
            engine.set_host_context(crate::HostContext {
                secure_input: true,
                ..Default::default()
            });
        }
        let target = match mode {
            "third source" => 37,
            "expired" => 1,
            _ => 2,
        };
        let result = typing.check_source(
            &mut engine,
            target,
            if matches!(mode, "expired" | "late target") {
                250
            } else {
                8
            },
        );
        if matches!(
            mode,
            "other field" | "third source" | "expired" | "late target" | "secure"
        ) {
            assert_eq!(result, Err(Check::Reject));
            assert!(typing.pending().is_none());
            continue;
        }
        assert_eq!(result, Ok(()));
        let text = match mode {
            "mixed" => "привbт",
            "both old" => "привbn",
            _ => "привіт",
        };
        let sample = Snapshot::new(text.into(), "");
        assert_eq!(
            typing.prepare(&engine, &sample, false).is_ok(),
            mode != "already correct"
        );
        if mode != "already correct" {
            assert_eq!(typing.destination(), Some(2));
            assert_eq!(typing.submit().unwrap().text, "привіт");
        }
    }
}

fn submitted_prefix() -> (Engine, Typing) {
    use PhysicalKey::*;
    let (mut engine, pair) = fixture().unwrap();
    let mut typing = Typing::default();
    typing.bind(&mut engine, 7, Some(pair));
    press(&mut typing, &mut engine, &[G, H, S, D]);
    typing
        .prepare(&engine, &Snapshot::new("ghsd".into(), ""), false)
        .unwrap();
    assert_eq!(typing.submit().unwrap().text, "прив");
    (engine, typing)
}

fn confirmed_prefix() -> (Engine, Typing) {
    let (mut engine, mut typing) = submitted_prefix();
    assert_eq!(typing.check_source(&mut engine, 2, 0), Ok(()));
    (engine, typing)
}

#[test]
fn punctuation_positions_extend_letters_on_either_side_of_confirmation() {
    use PhysicalKey::*;
    for (key, old, new) in [
        (Comma, ',', 'б'),
        (Period, '.', 'ю'),
        (Semicolon, ';', 'ж'),
        (Quote, '\'', 'є'),
        (LBracket, '[', 'х'),
        (RBracket, ']', 'ї'),
        (Backslash, '\\', 'ґ'),
    ] {
        for deferred in [false, true] {
            let (mut engine, mut typing) = submitted_prefix();
            if deferred {
                assert!(typing.defer_letter(&engine, letter(B)));
                assert!(typing.defer_letter(&engine, letter(key)));
            }
            assert!(typing.confirm(&mut engine, 2));
            if !deferred {
                for k in [B, key] {
                    assert_eq!(
                        typing.observe(&mut engine, letter(k)),
                        ObservationAction::SwitchFutureLayout(Layout::Secondary)
                    );
                }
            }
            assert!(typing.queued_automatic());
            let sample = Snapshot::new(format!("привb{old}"), "");
            typing.prepare(&engine, &sample, false).unwrap();
            assert_eq!(typing.submit().unwrap().text, format!("приві{new}"));
            assert_eq!(typing.destination(), Some(2));
        }
    }
}

#[test]
fn failed_continuation_marks_a_suffix_and_never_forces_english_punctuation() {
    use PhysicalKey::*;
    let (mut engine, pair) = fixture().unwrap();
    let mut typing = Typing::default();
    typing.bind(&mut engine, 7, Some(pair.reversed()));
    press(&mut typing, &mut engine, &[H, E, L, L]);
    assert_eq!(typing.submit().unwrap().text, "hell");
    assert!(!typing.defer_letter(&engine, letter(Comma)));
    assert!(typing.confirm(&mut engine, 1));
    typing.observe(&mut engine, letter(Comma));
    assert!(typing.needs_word());
    assert!(!typing.queued_automatic());
}

#[test]
fn discarded_submission_never_extends_the_next_word() {
    use PhysicalKey::*;
    let (mut engine, mut typing) = submitted_prefix();
    assert!(typing.defer_letter(&engine, letter(B)));
    typing.observe(&mut engine, Action::Space);
    press(&mut typing, &mut engine, &[G, H, S, D]);
    assert_eq!(typing.submit().unwrap().text, "прив");
    assert!(typing.confirm(&mut engine, 2));
    assert!(!typing.queued_automatic());
}

#[test]
fn space_while_waiting_for_the_source_never_extends_the_old_word() {
    use PhysicalKey::*;
    for (text, valid) in [
        ("прив gр", true),
        ("прив пр", false),
        ("інше gр", false),
        ("привgр", false),
    ] {
        let (mut engine, mut typing) = submitted_prefix();
        assert!(typing.defer_space(&engine));
        assert!(!typing.defer_space(&engine));
        assert_eq!(typing.check_source(&mut engine, 1, 2), Err(Check::Wait(2)));
        for k in [G, H] {
            assert!(typing.defer_letter(&engine, letter(k)));
        }
        assert_eq!(typing.check_source(&mut engine, 2, 8), Ok(()));
        let sample = Snapshot::new(text.into(), "");
        assert_eq!(typing.prepare(&engine, &sample, false).is_ok(), valid);
        if valid {
            let plan = typing.submit().unwrap();
            assert_eq!(plan.inverse_text, "gр");
            assert_eq!(plan.text, "пр");
        }
    }
    let (mut engine, mut typing) = submitted_prefix();
    assert!(typing.defer_space(&engine));
    assert!(typing.confirm(&mut engine, 2));
    assert!(typing.pending().is_none());
    assert!(!typing.interrupt_automatic(&mut engine));
    press(&mut typing, &mut engine, &[H, E, L, L, O]);
    assert_eq!(typing.submit().unwrap().text, "hello");
}

#[test]
fn deferred_space_separates_physical_letters_before_confirmation() {
    use PhysicalKey::*;
    for next_word in [false, true] {
        let (mut engine, mut typing) = submitted_prefix();
        assert!(typing.defer_letter(&engine, letter(B)));
        assert!(typing.defer_letter(&engine, letter(N)));
        assert!(typing.defer_space(&engine));
        if next_word {
            assert!(typing.defer_letter(&engine, letter(G)));
        }
        assert!(typing.confirm(&mut engine, 2));
        let (before, original, replacement) = if next_word {
            ("привbn g", "g", "п")
        } else {
            ("привbт ", "привbт ", "привіт ")
        };
        typing
            .prepare(&engine, &Snapshot::new(before.into(), ""), false)
            .unwrap();
        let plan = typing.submit().unwrap();
        assert_eq!(plan.inverse_text, original);
        assert_eq!(plan.text, replacement);
    }
}

fn crossed_switch() -> (Engine, Typing) {
    let (mut engine, mut typing) = confirmed_prefix();
    assert!(typing.interrupt_automatic(&mut engine));
    assert!(typing.submit().is_none());
    (engine, typing)
}

#[test]
fn a_letter_can_land_on_the_old_map_even_after_confirmation() {
    use PhysicalKey::*;
    for delimiter in ["", " "] {
        let (mut engine, pair) = fixture().unwrap();
        let mut typing = Typing::default();
        typing.bind(&mut engine, 7, Some(pair.reversed()));
        press(&mut typing, &mut engine, &[P, R, O, P]);
        typing
            .prepare(&engine, &Snapshot::new("зкщз".into(), ""), false)
            .unwrap();
        assert_eq!(typing.submit().unwrap().text, "prop");
        assert!(typing.confirm(&mut engine, 1));
        for key in [E, R] {
            assert_eq!(
                typing.observe(&mut engine, letter(key)),
                ObservationAction::SwitchFutureLayout(Layout::English)
            );
        }
        if !delimiter.is_empty() {
            typing.observe(&mut engine, Action::Space);
        }
        let sample = Snapshot::new(format!("before propуr{delimiter}"), " after");
        typing.prepare(&engine, &sample, false).unwrap();
        assert_eq!(typing.destination(), Some(1));
        let edit = typing.submit().unwrap();
        assert_eq!(edit.inverse_text, format!("propуr{delimiter}"));
        assert_eq!(edit.text, format!("proper{delimiter}"));
        assert!(typing.confirm(&mut engine, 1));
    }
}

#[test]
fn post_confirmation_evidence_expires_at_the_next_word() {
    use PhysicalKey::*;
    let (mut engine, mut typing) = confirmed_prefix();
    press(&mut typing, &mut engine, &[B, N]);
    assert!(typing.queued_automatic());
    typing.observe(&mut engine, Action::Space);
    typing.observe(&mut engine, letter(H));
    assert!(typing.pending().is_none());
    assert_eq!(engine.token_len(), 1);
    press(&mut typing, &mut engine, &[E, L, L, O]);
    typing
        .prepare(&engine, &Snapshot::new("привbт руддщ".into(), ""), false)
        .unwrap();
    assert_eq!(typing.submit().unwrap().text, "hello");
}

#[test]
fn keys_crossing_confirmation_may_straddle_the_switch_only_once() {
    use PhysicalKey::*;
    for (left, right, valid) in [
        ("привbn", "", true),
        ("привbт", "", true),
        ("привіт", "", false),
        ("привіn", "", false),
        ("привbx", "", false),
        ("привb", "n", false),
        ("іншеbn", "", false),
        ("ghsdbn", "", false),
        ("привbnx", "", false),
        ("xпривbn", "", false),
    ] {
        let (mut engine, mut typing) = crossed_switch();
        for key in [B, N] {
            typing.observe(&mut engine, letter(key));
            assert!(typing.queued_automatic());
        }
        let sample = Snapshot::new(format!("before {left}"), &format!("{right} after"));
        assert_eq!(typing.prepare(&engine, &sample, false).is_ok(), valid);
        if valid {
            assert_eq!(typing.destination(), Some(2));
            let plan = typing.submit().unwrap();
            assert_eq!(plan.inverse_text, left);
            assert_eq!(plan.text, "привіт");
            assert!(typing.confirm(&mut engine, 2));
            typing.observe(&mut engine, Action::Manual);
            typing
                .prepare(&engine, &Snapshot::new("привіт".into(), ""), false)
                .unwrap();
            assert_eq!(typing.submit().unwrap().text, "ghsdbn");
        }
    }
}

#[test]
fn crossing_keeps_space_and_discards_stale_evidence() {
    use PhysicalKey::*;
    let (mut engine, mut typing) = crossed_switch();
    press(&mut typing, &mut engine, &[B, N]);
    typing.observe(&mut engine, Action::Space);
    typing
        .prepare(&engine, &Snapshot::new("привbт ".into(), ""), false)
        .unwrap();
    let plan = typing.submit().unwrap();
    assert_eq!(plan.inverse_text, "привbт ");
    assert_eq!(plan.text, "привіт ");
    assert!(typing.confirm(&mut engine, 2));
    assert!(!typing.interrupt_automatic(&mut engine));
    for action in [
        Action::Bypass,
        Action::Backspace,
        Action::Delete,
        Action::Left,
        Action::Boundary,
    ] {
        let (mut engine, mut typing) = crossed_switch();
        typing.observe(&mut engine, letter(B));
        typing.observe(&mut engine, action);
        typing.observe(&mut engine, letter(N));
        assert!(!typing.queued_automatic());
    }
    let (mut engine, mut typing) = crossed_switch();
    let pair = typing.pair().cloned();
    typing.bind(&mut engine, 8, pair);
    press(&mut typing, &mut engine, &[B, N]);
    assert!(typing.pending().is_none());
}

#[test]
fn continuation_after_space_requires_the_previous_edit_and_targets_only_the_new_word() {
    use PhysicalKey::*;
    for (left, ok) in [
        ("привіт gр", true),
        ("інший gр", false),
        ("привіт пр", false),
        ("привіт gх", false),
        ("привіт  gр", false),
    ] {
        let (mut engine, pair) = fixture().unwrap();
        let mut typing = Typing::default();
        typing.bind(&mut engine, 7, Some(pair));
        press(&mut typing, &mut engine, &[G, H, S, D, B, N]);
        typing.observe(&mut engine, Action::Space);
        typing
            .prepare(&engine, &Snapshot::new("ghsdbn ".into(), ""), false)
            .unwrap();
        assert_eq!(typing.submit().unwrap().text, "привіт ");
        assert!(typing.confirm(&mut engine, 2));
        assert!(typing.interrupt_automatic(&mut engine));
        press(&mut typing, &mut engine, &[G, H]);
        let sample = Snapshot::new(left.into(), "");
        assert_eq!(typing.prepare(&engine, &sample, false).is_ok(), ok);
        if ok {
            let plan = typing.submit().unwrap();
            assert_eq!(plan.inverse_text, "gр");
            assert_eq!(plan.text, "пр");
            assert_eq!(typing.destination(), Some(2));
        }
    }
}

#[test]
fn proposal_timing_tracks_word_completion_without_rescoring() {
    use PhysicalKey::*;
    let (mut engine, pair) = fixture().unwrap();
    let mut typing = Typing::default();
    typing.bind(&mut engine, 7, Some(pair));
    press(&mut typing, &mut engine, &[G, H, S, D]);
    assert_eq!(typing.delay_ms(75_000), 80);
    press(&mut typing, &mut engine, &[B, N]);
    assert_eq!(typing.delay_ms(10_000), 15);
    typing.observe(&mut engine, Action::Space);
    assert_eq!(typing.delay_ms(10_000), 2);
}

#[test]
fn crossing_back_to_the_exact_english_source_preserves_case() {
    use PhysicalKey::*;
    let (mut engine, mut pair) = fixture().unwrap();
    pair.active.id = 37;
    let mut typing = Typing::default();
    typing.bind(&mut engine, 7, Some(pair.reversed()));
    press(&mut typing, &mut engine, &[H, E, L, L]);
    typing
        .prepare(&engine, &Snapshot::new("рудд".into(), ""), false)
        .unwrap();
    assert_eq!(typing.submit().unwrap().text, "hell");
    assert!(typing.confirm(&mut engine, 37));
    assert!(typing.interrupt_automatic(&mut engine));
    typing.observe(
        &mut engine,
        Action::Letter(Stroke {
            key: O,
            shift: true,
            caps: false,
        }),
    );
    let sample = Snapshot::new("hellЩ".into(), "");
    typing.prepare(&engine, &sample, false).unwrap();
    assert_eq!(typing.destination(), Some(37));
    assert_eq!(typing.submit().unwrap().text, "hellO");
}

#[test]
fn crossed_input_cannot_survive_a_different_source_or_policy() {
    for change_source in [true, false] {
        let (mut engine, mut typing) = crossed_switch();
        if change_source {
            let mut pair = typing.pair().unwrap().clone();
            pair.target.id = 37;
            typing.bind(&mut engine, 7, Some(pair));
        } else {
            engine.set_host_context(crate::HostContext {
                secure_input: true,
                ..Default::default()
            });
        }
        press(&mut typing, &mut engine, &[PhysicalKey::B, PhysicalKey::N]);
        assert!(typing.pending().is_none());
        assert!(typing.submit().is_none());
    }
}

#[test]
fn regression_deferred_tail_cannot_switch_back_across_space() {
    use PhysicalKey::*;
    for (text, ok) in [
        ("привbn gр", true),
        ("привbn gh", true),
        ("привіт gр", false),
        ("привbт gр", false),
        ("привbn пр", false),
        ("привbn пh", false),
        ("непривbn gр", false),
    ] {
        let (mut engine, mut typing) = submitted_prefix();
        assert!(typing.defer_letter(&engine, letter(B)));
        assert!(typing.defer_letter(&engine, letter(N)));
        assert!(typing.defer_space(&engine));
        assert!(typing.defer_letter(&engine, letter(G)));
        assert!(typing.defer_letter(&engine, letter(H)));
        assert!(typing.confirm(&mut engine, 2));
        let sample = Snapshot::new(text.into(), "");
        assert_eq!(
            typing.prepare(&engine, &sample, false).is_ok(),
            ok,
            "{text}"
        );
        if ok {
            let plan = typing.submit().unwrap();
            assert_eq!(plan.delete, 2);
            assert_eq!(plan.text, "пр");
        }
    }
}

#[test]
fn regression_only_retry_missing_first_letter_at_verified_space() {
    let (mut engine, mut typing) = submitted_prefix();
    assert!(typing.defer_space(&engine));
    assert!(typing.defer_letter(&engine, letter(PhysicalKey::G)));
    assert!(typing.confirm(&mut engine, 2));
    for text in ["", "інше ", "прив  "] {
        assert_eq!(
            typing.prepare(&engine, &Snapshot::new(text.into(), ""), false),
            Err(Check::Reject)
        );
    }
    let stale = Snapshot::new("прив ".into(), "");
    assert_eq!(typing.prepare(&engine, &stale, false), Err(Check::Wait(5)));
    assert_eq!(typing.prepare(&engine, &stale, true), Err(Check::Reject));
    typing
        .prepare(&engine, &Snapshot::new("прив g".into(), ""), true)
        .unwrap();
}

fn confirmed_space() -> (Engine, Typing) {
    use PhysicalKey::*;
    let (mut engine, pair) = fixture().unwrap();
    let mut typing = Typing::default();
    typing.bind(&mut engine, 7, Some(pair));
    press(&mut typing, &mut engine, &[G, H, S, D, B, N]);
    typing.observe(&mut engine, Action::Space);
    typing
        .prepare(&engine, &Snapshot::new("ghsdbn ".into(), ""), false)
        .unwrap();
    typing.submit().unwrap();
    assert!(typing.confirm(&mut engine, 2));
    (engine, typing)
}

#[test]
fn regression_first_letter_after_space_ack_needs_snapshot_before_proposing() {
    use PhysicalKey::*;
    for (text, ok) in [("привіт g", true), ("привіт п", false), ("інше g", false)]
    {
        let (mut engine, mut typing) = confirmed_space();
        assert_eq!(
            typing.observe(&mut engine, letter(G)),
            ObservationAction::None
        );
        assert!(typing.pending().is_none());
        let sample = Snapshot::new(text.into(), "");
        assert_eq!(typing.prepare(&engine, &sample, false).is_ok(), ok);
        if ok {
            assert_eq!(typing.submit().unwrap().text, "п");
        } else {
            assert!(typing.submit().is_none());
        }
    }
}

#[test]
fn after_space_probe_survives_typing_but_expires_on_navigation() {
    use PhysicalKey::*;
    for action in [letter(H), Action::Left, Action::Arm] {
        let (mut engine, mut typing) = confirmed_space();
        typing.observe(&mut engine, letter(G));
        assert!(typing.probing());
        typing.observe(&mut engine, action);
        assert_eq!(typing.probing(), action == letter(H));
        if action == letter(H) {
            typing
                .prepare(&engine, &Snapshot::new("привіт gр".into(), ""), false)
                .unwrap();
            assert_eq!(typing.submit().unwrap().text, "пр");
            assert!(typing.confirm(&mut engine, 2));
            typing.observe(&mut engine, Action::Manual);
            typing
                .prepare(&engine, &Snapshot::new("пр".into(), ""), false)
                .unwrap();
            assert_eq!(typing.submit().unwrap().text, "gh");
        } else {
            assert!(
                typing
                    .prepare(&engine, &Snapshot::new("привіт g".into(), ""), false)
                    .is_err()
            );
        }
    }
}

#[test]
fn space_can_finish_the_first_word_after_ack_before_the_read() {
    for (text, expected) in [("привіт g ", true), ("привіт п ", false)] {
        let (mut engine, mut typing) = confirmed_space();
        typing.observe(&mut engine, letter(PhysicalKey::G));
        typing.observe(&mut engine, Action::Space);
        let sample = Snapshot::new(text.into(), "");
        assert_eq!(typing.prepare(&engine, &sample, false).is_ok(), expected);
        if expected {
            assert_eq!(typing.submit().unwrap().text, "п ");
        }
    }
}

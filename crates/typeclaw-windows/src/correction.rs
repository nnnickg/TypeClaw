use typeclaw_core::{
    Decision, Engine, HostContext, Layout,
    sources::{Pair, Stroke},
};

pub struct Correction {
    pub target: Layout,
    pub delete: usize,
    pub text: String,
}

// Score the final caret token after coalescing. Never guess a physical key by
// reverse lookup. Several positions or layers can produce the same character.
pub fn correction(
    engine: &mut Engine,
    pair: &Pair,
    before: &str,
    strokes: &[Stroke],
    automatic: bool,
) -> Option<Correction> {
    let token = before.rsplit(char::is_whitespace).next()?;
    if token.chars().count() != strokes.len() || (automatic && strokes.is_empty()) {
        return None;
    }
    engine.reset_layout(pair.active.layout);
    engine.set_host_context(HostContext {
        automatic_switching_disabled: true,
        ..Default::default()
    });
    for &stroke in strokes {
        engine.observe_stroke(pair, stroke);
    }
    let target = pair.target.layout;
    if engine.token_len() != strokes.len()
        || engine.token_candidates().get(pair.active.layout) != token
        || (automatic && engine.token_decision() != Decision::Use(target))
    {
        return None;
    }
    Some(Correction {
        target,
        delete: strokes.len(),
        text: engine.token_candidates().get(target).to_owned(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use typeclaw_core::EngineConfig;
    use typeclaw_core::data::LanguageBundle;

    use typeclaw_core::{
        PhysicalKey,
        sources::{MAP_LEN, Source, WIDTH},
    };

    fn correction(
        e: &mut Engine,
        layout: Layout,
        before: &str,
        typed: Option<PhysicalKey>,
    ) -> Option<Correction> {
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
        super::correction(e, &pair, before, &strokes, typed.is_some())
    }

    fn engine() -> Result<Engine, Box<dyn std::error::Error>> {
        Ok(Engine::with_shared_bundle(
            EngineConfig::default(),
            LanguageBundle::embedded_shared()?,
        )?)
    }

    #[test]
    fn automatic_switch_needs_matching_input_and_evidence() -> Result<(), Box<dyn std::error::Error>>
    {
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
    #[ignore = "requires TYPECLAW_TEST_RU with a local ru/ pack"]
    fn russian_fixtures() -> Result<(), Box<dyn std::error::Error>> {
        let path =
            std::path::PathBuf::from(std::env::var_os("TYPECLAW_TEST_RU").ok_or("missing pack")?)
                .join("ru");
        let mut e = Engine::new(
            EngineConfig::default(),
            LanguageBundle::from_secondary_pack_dir(&path)?,
        )?;
        for (input, typed, expected) in [
            ("port", None, "зщке"),
            ("Port", None, "Зщке"),
            ("ghbd", Some(PhysicalKey::D), "прив"),
            ("ghbdtn", Some(PhysicalKey::N), "привет"),
            ("gjxt", Some(PhysicalKey::T), "поче"),
            ("gjxtve", Some(PhysicalKey::E), "почему"),
            ("hf,jnf", Some(PhysicalKey::F), "работа"),
            (",", None, "б"),
        ] {
            let result = correction(&mut e, Layout::English, input, typed).ok_or("missing plan")?;
            assert_eq!(result.text, expected);
            assert_eq!(result.delete, expected.encode_utf16().count());
        }
        assert!(correction(&mut e, Layout::English, "port", Some(PhysicalKey::T)).is_none());
        Ok(())
    }
}

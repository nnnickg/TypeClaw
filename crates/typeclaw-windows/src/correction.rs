use typeclaw_core::{
    Decision, Engine, HostContext, InputEvent, Layout, ObservationAction, PhysicalKey,
};

pub struct Correction {
    pub target: Layout,
    pub delete: usize,
    pub text: String,
}

// The worker may coalesce several keystrokes. Score just the final caret token,
// never a prefix which has already been superseded.
pub fn correction(
    engine: &mut Engine,
    layout: Layout,
    before: &str,
    typed: Option<PhysicalKey>,
) -> Option<Correction> {
    engine.reset_layout(layout);
    engine.set_host_context(HostContext {
        automatic_switching_disabled: true,
        ..Default::default()
    });
    let token = before.rsplit(char::is_whitespace).next()?;
    let keyboard = &engine.bundle().pack(layout).keyboard;
    if let Some(key) = typed {
        let last = token.chars().next_back()?;
        if keyboard.letter_event_from_char(last)?.physical_key != key {
            return None;
        }
    }
    for ch in token.chars() {
        let event = engine
            .bundle()
            .pack(layout)
            .keyboard
            .letter_event_from_char(ch)?;
        if !ch.is_alphabetic()
            && !engine
                .bundle()
                .secondary
                .punctuation_letter_keys
                .contains(ch)
        {
            return None;
        }
        engine.observe(InputEvent::Letter(event));
    }
    if engine.token_candidates().get(layout) != token {
        return None;
    }
    let target = match layout {
        Layout::English => Layout::Secondary,
        Layout::Secondary => Layout::English,
    };
    if typed.is_some() && engine.token_decision() != Decision::Use(target) {
        return None;
    }
    let text = engine.token_candidates().get(target).to_owned();
    let delete = engine.token_len();
    if engine.force_switch_layout().action != ObservationAction::SwitchFutureLayout(target) {
        return None;
    }
    Some(Correction {
        target,
        delete,
        text,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use typeclaw_core::EngineConfig;
    use typeclaw_core::data::LanguageBundle;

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
}

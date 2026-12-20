use crate::correction::{Correction, correction};
use typeclaw_core::{
    Engine,
    sources::{Pair, Stroke},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Letter(Stroke),
    Backspace,
    Delete,
    Left,
    Right,
    Arm,
    Manual,
}

#[derive(Default)]
pub struct Token {
    context: Option<(u64, usize, u64)>,
    strokes: Vec<Stroke>,
    edited: bool,
    trailing: usize,
}

impl Token {
    pub fn observe(&mut self, field: u64, hkl: usize, boundary: u64, action: Action, limit: usize) {
        let id = (field, hkl, boundary);
        if self.context != Some(id)
            || (self.trailing != 0
                && matches!(
                    action,
                    Action::Letter(_) | Action::Backspace | Action::Delete
                ))
        {
            self.context = Some(id);
            self.strokes.clear();
            self.edited = false;
            self.trailing = 0;
        }
        match action {
            Action::Letter(stroke) if self.strokes.len() <= limit => self.strokes.push(stroke),
            // Keep only verifiable whole-word history across unmodified arrows.
            Action::Left if !self.edited && self.trailing < self.strokes.len() => {
                self.trailing += 1
            }
            Action::Right if self.trailing > 0 => self.trailing -= 1,
            Action::Left | Action::Right => {
                self.strokes.clear();
                self.trailing = 0;
                self.edited = false;
            }
            Action::Backspace => {
                self.strokes.pop();
                self.edited = true;
            }
            Action::Delete => {
                self.strokes.clear();
                self.edited = true;
            }
            _ => {}
        }
    }

    pub fn switched(&mut self, hkl: usize) {
        if let Some(context) = self.context.as_mut() {
            context.1 = hkl;
        }
    }

    pub fn plan(
        &self,
        engine: &mut Engine,
        pair: &Pair,
        word: &Word,
        manual: bool,
    ) -> Option<Correction> {
        if word.trailing == self.trailing && (manual || self.trailing == 0) {
            let result = correction(engine, pair, word.text, &self.strokes, !manual);
            engine.reset_layout(pair.active.layout);
            if result.is_some() {
                return result;
            }
        }
        // Never infer a missing prefix on the automatic path. Deletion can
        // invalidate all stroke history, including a previous correction.
        if !manual || !self.edited || word.text.is_empty() {
            return None;
        }
        let text = word
            .text
            .chars()
            .map(|ch| pair.convert_edited_char(ch))
            .collect::<Option<String>>()?;
        Some(Correction {
            target: pair.target.layout,
            delete: word.text.encode_utf16().count(),
            text,
        })
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct Word<'a> {
    prefix: &'a str,
    limit: usize,
    suffix: &'a str,
    pub text: &'a str,
    pub trailing: usize,
}

// Both samples include one extra character to distinguish a complete word
// from the tail of a token longer than the configured maximum.
#[derive(Debug, PartialEq, Eq)]
pub struct Snapshot {
    text: String,
    caret: usize,
}

impl Snapshot {
    pub fn new(mut left: String, right: &str) -> Self {
        let caret = left.len();
        left.push_str(right);
        Self { text: left, caret }
    }
    pub fn word(&self, limit: usize) -> Option<Word<'_>> {
        let (left, right) = self.text.split_at(self.caret);
        let head = left.rsplit(char::is_whitespace).next()?;
        let tail = right.split(char::is_whitespace).next()?;
        let text = &self.text[self.caret - head.len()..self.caret + tail.len()];
        (text.encode_utf16().count() <= limit).then_some(Word {
            limit: limit + 1,
            prefix: &left[..left.len() - head.len()],
            suffix: &right[tail.len()..],
            text,
            trailing: tail.encode_utf16().count(),
        })
    }

    // Compare the surrounding text too. As the caret moves the bounded
    // samples can include more context on one side and less on the other.
    pub fn confirms(&self, old: &Word, inserted: &str) -> bool {
        let (left, right) = self.text.split_at(self.caret);
        let Some(prefix) = left.strip_suffix(inserted) else {
            return false;
        };
        let old_head = old.text.encode_utf16().count() - old.trailing;
        let old_left = old.prefix.encode_utf16().count() + old_head;
        let old_right = old.suffix.encode_utf16().count() + old.trailing;
        let left_ok = prefix == old.prefix
            || (old_left == old.limit && prefix.ends_with(old.prefix))
            || (left.encode_utf16().count() == old.limit && old.prefix.ends_with(prefix));
        left_ok
            && (right == old.suffix || (old_right == old.limit && right.starts_with(old.suffix)))
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use typeclaw_core::{
        EngineConfig, Layout, PhysicalKey,
        data::LanguageBundle,
        sources::{MAP_LEN, Source, WIDTH},
    };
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
            Source::probe(id, m, &bundle)
        };
        let pair = Pair {
            active: source(1, Layout::English).ok_or("English")?,
            target: source(2, Layout::Secondary).ok_or("secondary")?,
        };
        Ok((Engine::new(EngineConfig::default(), bundle)?, pair))
    }

    #[test]
    fn readback_only_allows_context_to_change_at_a_clipped_edge() -> Result<(), &'static str> {
        let s = Snapshot::new("a por".into(), "t end");
        let w = s.word(4).ok_or("word")?;
        assert!(Snapshot::new("xxa з".into(), " end!").confirms(&w, "з"));
        assert!(Snapshot::new(" зщке".into(), " end!").confirms(&w, "зщке"));
        assert!(!Snapshot::new("xxb з".into(), " end!").confirms(&w, "з"));
        assert!(!Snapshot::new(" зщке".into(), " end").confirms(
            &Snapshot::new("por".into(), "t").word(12).ok_or("word")?,
            "зщке"
        ));
        Ok(())
    }

    #[test]
    fn edit_after_automatic_switch() -> Result<(), Box<dyn std::error::Error>> {
        use PhysicalKey::*;
        let (mut engine, mut pair) = fixture()?;
        let mut token = Token::default();
        let stroke = |key| {
            Action::Letter(Stroke {
                key,
                shift: false,
                caps: false,
            })
        };
        for key in [G, H, S, D] {
            token.observe(1, 1, 0, stroke(key), 12);
        }
        let snap = Snapshot::new("ghsd".into(), "");
        assert_eq!(
            token
                .plan(&mut engine, &pair, &snap.word(12).ok_or("word")?, false)
                .ok_or("automatic")?
                .text,
            "прив"
        );
        // If more keys arrive before selection, rescore the full burst.
        let mut burst = Token::default();
        for key in [G, H, S, D, B, N] {
            burst.observe(1, 1, 0, stroke(key), 12);
        }
        let whole = Snapshot::new("ghsdbn".into(), "");
        let word = whole.word(12).ok_or("word")?;
        assert_eq!(
            burst
                .plan(&mut engine, &pair, &word, false)
                .ok_or("burst")?
                .text,
            "привіт"
        );
        burst.observe(2, 1, 0, stroke(N), 12);
        assert!(burst.plan(&mut engine, &pair, &word, false).is_none());
        token.switched(2);
        std::mem::swap(&mut pair.active, &mut pair.target);
        for action in [stroke(B), stroke(N), Action::Backspace] {
            token.observe(1, 2, 0, action, 12);
        }
        let snap = Snapshot::new("приві".into(), "");
        assert_eq!(
            token
                .plan(&mut engine, &pair, &snap.word(12).ok_or("word")?, true)
                .ok_or("manual")?
                .text,
            "ghsdb"
        );
        Ok(())
    }

    #[test]
    fn consecutive_manual_switches_preserve_verified_interior_caret()
    -> Result<(), Box<dyn std::error::Error>> {
        use PhysicalKey::*;
        let (mut engine, mut pair) = fixture()?;
        let mut token = Token::default();
        for key in [P, O, R, T] {
            token.observe(
                7,
                1,
                0,
                Action::Letter(Stroke {
                    key,
                    shift: false,
                    caps: false,
                }),
                12,
            );
        }
        for action in [Action::Left, Action::Left, Action::Right] {
            token.observe(7, 1, 0, action, 12);
        }
        for (left, right) in [("po", "rt"), ("pot", "t"), ("port", "")] {
            let snap = Snapshot::new(left.into(), right);
            assert!(
                token
                    .plan(&mut engine, &pair, &snap.word(12).ok_or("word")?, true)
                    .is_none()
            );
        }
        for (left, right, expected) in [
            ("por", "t", "зщке"),
            ("зщк", "е", "port"),
            ("por", "t", "зщке"),
        ] {
            for action in [Action::Arm, Action::Manual] {
                token.observe(7, pair.active.id as usize, 0, action, 12);
            }
            let snap = Snapshot::new(left.into(), right);
            let word = snap.word(12).ok_or("word")?;
            assert!(token.plan(&mut engine, &pair, &word, false).is_none());
            assert_eq!(
                token
                    .plan(&mut engine, &pair, &word, true)
                    .ok_or("tap")?
                    .text,
                expected
            );
            token.switched(pair.target.id as usize);
            std::mem::swap(&mut pair.active, &mut pair.target);
        }
        token.observe(8, 2, 0, Action::Arm, 12);
        let snap = Snapshot::new("зщк".into(), "е");
        assert!(
            token
                .plan(&mut engine, &pair, &snap.word(12).ok_or("word")?, true)
                .is_none()
        );
        Ok(())
    }

    #[test]
    fn manual_after_deletion_and_switch() -> Result<(), Box<dyn std::error::Error>> {
        let (mut e, mut pair) = fixture()?;
        let mut t = Token::default();
        for key in [
            PhysicalKey::P,
            PhysicalKey::O,
            PhysicalKey::R,
            PhysicalKey::T,
        ] {
            t.observe(
                1,
                1,
                0,
                Action::Letter(Stroke {
                    key,
                    shift: false,
                    caps: false,
                }),
                12,
            );
        }
        t.observe(1, 1, 0, Action::Backspace, 12);
        t.observe(1, 1, 0, Action::Arm, 12);
        t.observe(1, 1, 0, Action::Manual, 12);
        let snap = Snapshot::new("por".into(), "");
        let w = snap.word(12).ok_or("word")?;
        assert_eq!(t.plan(&mut e, &pair, &w, true).ok_or("manual")?.text, "зщк");
        t.switched(2);
        std::mem::swap(&mut pair.active, &mut pair.target);
        t.observe(1, 2, 0, Action::Backspace, 12);
        let snap = Snapshot::new("зщ".into(), "");
        assert_eq!(
            t.plan(&mut e, &pair, &snap.word(12).ok_or("word")?, true)
                .ok_or("manual")?
                .text,
            "po"
        );
        Ok(())
    }

    #[test]
    fn retyped_end_round_trips_after_either_deletion() -> Result<(), Box<dyn std::error::Error>> {
        let (mut engine, mut pair) = fixture()?;
        for deletion in [Action::Backspace, Action::Delete] {
            let mut token = Token::default();
            let t = Action::Letter(Stroke {
                key: PhysicalKey::T,
                shift: false,
                caps: false,
            });
            for action in [deletion, t, Action::Arm, Action::Manual] {
                token.observe(1, 1, 0, action, 12);
            }
            let before = Snapshot::new("port".into(), "");
            let word = before.word(12).ok_or("word")?;
            assert!(token.plan(&mut engine, &pair, &word, false).is_none());
            let converted = token
                .plan(&mut engine, &pair, &word, true)
                .ok_or("manual")?;
            assert_eq!(converted.text, "зщке");
            token.switched(2);
            std::mem::swap(&mut pair.active, &mut pair.target);
            let after = Snapshot::new(converted.text, "");
            for action in [Action::Arm, Action::Manual] {
                token.observe(1, 2, 0, action, 12);
            }
            let reverse = token
                .plan(&mut engine, &pair, &after.word(12).ok_or("word")?, true)
                .ok_or("reverse")?;
            assert_eq!(reverse.text, "port");
            std::mem::swap(&mut pair.active, &mut pair.target);
        }
        Ok(())
    }

    #[test]
    fn middle_delete_retype_and_context_invalidation() -> Result<(), Box<dyn std::error::Error>> {
        let (mut e, pair) = fixture()?;
        let mut t = Token::default();
        let snap = Snapshot::new("one po".into(), "t end");
        let w = snap.word(12).ok_or("word")?;
        assert_eq!((w.text, w.trailing), ("pot", 1));
        assert!(snap.word(2).is_none());
        for action in [Action::Backspace, Action::Delete] {
            t.observe(1, 1, 0, action, 12);
            assert_eq!(t.plan(&mut e, &pair, &w, true).ok_or("manual")?.text, "зще");
            assert!(t.plan(&mut e, &pair, &w, false).is_none());
        }
        assert!(Snapshot::new("one зще".into(), " end").confirms(&w, "зще"));
        assert!(!Snapshot::new("one еее".into(), " end").confirms(&w, "зще"));
        assert!(!Snapshot::new("one зще".into(), " new").confirms(&w, "зще"));
        t.observe(
            1,
            1,
            0,
            Action::Letter(Stroke {
                key: PhysicalKey::R,
                shift: false,
                caps: false,
            }),
            12,
        );
        let retype = Snapshot::new("por".into(), "t");
        assert_eq!(
            t.plan(&mut e, &pair, &retype.word(12).ok_or("word")?, true)
                .ok_or("manual")?
                .text,
            "зщке"
        );
        for text in ["a2b", "pж", "p,", "a💡"] {
            let mixed = Snapshot::new(text.into(), "");
            assert!(
                t.plan(&mut e, &pair, &mixed.word(12).ok_or("word")?, true)
                    .is_none()
            );
        }
        for id in [(2, 1, 0), (1, 3, 0), (1, 1, 4)] {
            t.observe(1, 1, 0, Action::Delete, 12);
            t.observe(id.0, id.1, id.2, Action::Manual, 12);
            assert!(t.plan(&mut e, &pair, &w, true).is_none());
        }
        Ok(())
    }
}

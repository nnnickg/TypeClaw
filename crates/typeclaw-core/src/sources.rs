//! Native IDs belong to a host. Only their observed output determines compatibility.
use crate::{Layout, PhysicalKey, data::LanguageBundle};
use std::{collections::VecDeque, sync::Arc};

/// Plain, Shift, Caps Lock, Shift+Caps Lock. Zero denotes an unsafe slot.
/// Additional positions distinguish maps even when outside the token alphabet.
pub const WIDTH: usize = PhysicalKey::COUNT + 14;
pub const MAP_LEN: usize = WIDTH * 4;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Source {
    pub id: u64,
    pub layout: Layout,
    map: Arc<[u32; MAP_LEN]>,
}

impl Source {
    pub fn probe(id: u64, map: [u32; MAP_LEN], bundle: &LanguageBundle) -> Option<Self> {
        if id == 0 {
            return None;
        }
        let layout = [Layout::English, Layout::Secondary]
            .into_iter()
            .find(|&layout| {
                (0..2).all(|row| {
                    let mut expected = [0; 26];
                    let mut actual = [0; 26];
                    for (i, slot) in expected.iter_mut().enumerate() {
                        let Some(key) = PhysicalKey::from_index(i as u8) else {
                            return false;
                        };
                        *slot = bundle.pack(layout).keyboard.render(key, row == 1) as u32;
                        actual[i] = map[row * WIDTH + i];
                    }
                    actual.sort_unstable();
                    expected.sort_unstable();
                    actual == expected
                })
            })?;
        Some(Self {
            id,
            layout,
            map: Arc::new(map),
        })
    }

    fn maps_to_letter(&self, ch: char, target: &Self) -> bool {
        self.map.iter().enumerate().any(|(i, &value)| {
            value == ch as u32 && target.output_at(i).is_some_and(char::is_alphabetic)
        })
    }

    pub fn output(&self, stroke: Stroke) -> Option<char> {
        let index = stroke.key.index() + WIDTH * (stroke.shift as usize + 2 * stroke.caps as usize);
        self.output_at(index)
    }

    pub(crate) fn output_at(&self, index: usize) -> Option<char> {
        let ch = char::from_u32(*self.map.get(index)?)?;
        (!ch.is_control() && !ch.is_whitespace() && ch.len_utf16() == 1).then_some(ch)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stroke {
    pub key: PhysicalKey,
    pub shift: bool,
    pub caps: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Pair {
    pub active: Source,
    pub target: Source,
}

impl Pair {
    pub(crate) fn reversed(&self) -> Self {
        Self {
            active: self.target.clone(),
            target: self.active.clone(),
        }
    }

    pub(crate) fn exclusive_letter(&self, ch: char) -> bool {
        ch.is_alphabetic()
            && self.active.map.contains(&(ch as u32))
            && !self.target.map.contains(&(ch as u32))
    }

    // An existing word may predate the last layout switch.
    // Only infer the other map when every letter rules out
    // the active one. The caller still verifies every destination stroke.
    pub(crate) fn reversed_for_word(&self, text: &str, snapshot: bool) -> Option<Self> {
        let mut letters = text
            .chars()
            .filter(|&ch| !snapshot || !crate::ending::is_symbol(ch))
            .peekable();
        (letters.peek().is_some()
            && letters.all(|ch| ch.is_alphabetic() && !self.active.map.contains(&(ch as u32))))
        .then(|| self.reversed())
    }

    /// An editor snapshot has no modifier history. Accept a character only
    /// when every possible native stroke agrees on its destination.
    pub fn convert_edited_char(&self, ch: char) -> Option<char> {
        self.stroke_in_word(ch, None)
            .and_then(|s| self.target.output(s))
    }

    pub(crate) fn maps_to_letter(&self, ch: char) -> bool {
        self.active.maps_to_letter(ch, &self.target)
    }

    // An existing word may have been entered on either source.
    pub(crate) fn letter_key(&self, ch: char) -> bool {
        self.maps_to_letter(ch) || self.target.maps_to_letter(ch, &self.active)
    }

    // Only Caps Lock can be inferred, and only if the two renderings
    // are the same letter on the same physical key, differing in case.
    pub(crate) fn stroke_in_word(&self, ch: char, caps: Option<bool>) -> Option<Stroke> {
        let mut converted: Option<char> = None;
        let mut matched: Option<Stroke> = None;
        for (index, &value) in self.active.map.iter().enumerate() {
            if value != ch as u32 {
                continue;
            }
            let stroke = Stroke {
                key: PhysicalKey::from_index((index % WIDTH) as u8)?,
                shift: (index / WIDTH) & 1 != 0,
                caps: index / WIDTH >= 2,
            };
            let (en, secondary) = self.render(stroke)?;
            let output = if self.active.layout == Layout::English {
                secondary
            } else {
                en
            };
            if let (Some(other), Some(prior)) = (converted, matched)
                && other != output
            {
                if prior.key != stroke.key
                    || prior.shift != stroke.shift
                    || prior.caps == stroke.caps
                    || !other.to_lowercase().eq(output.to_lowercase())
                    || other.is_uppercase() == output.is_uppercase()
                {
                    return None;
                }
                if stroke.caps != caps? {
                    continue;
                }
            }
            converted = Some(output);
            matched = Some(stroke);
        }
        matched
    }

    // A punctuation key on the old map can produce a letter on the new one.
    pub(crate) fn continuation(&self, stroke: Stroke, destination: Layout) -> Option<(char, char)> {
        let (en, secondary) = self.render(stroke)?;
        match destination {
            Layout::English => en.is_alphabetic().then_some((secondary, en)),
            Layout::Secondary => Some((en, secondary)),
        }
    }

    pub(crate) fn render(&self, stroke: Stroke) -> Option<(char, char)> {
        let (a, b) = (self.active.output(stroke)?, self.target.output(stroke)?);
        let (en, secondary) = if self.active.layout == Layout::English {
            (a, b)
        } else {
            (b, a)
        };
        secondary.is_alphabetic().then_some((en, secondary))
    }
}

#[derive(Default)]
pub struct Sources {
    pub installed: Vec<Source>,
    // Keep the previous map as well as the ID across enumeration changes.
    history: VecDeque<(u64, Source)>,
}

impl Sources {
    pub fn resolve(&mut self, context: u64, active_id: u64, preferred: [u64; 2]) -> Option<Pair> {
        let active = self.installed.iter().find(|s| s.id == active_id)?.clone();
        self.history
            .retain(|(c, s)| *c != context || s.layout != active.layout);
        self.history.push_front((context, active.clone()));
        self.history.truncate(64);
        let previous = self
            .history
            .iter()
            .find(|(c, s)| *c == context && s.layout != active.layout);
        let mut candidates = self.installed.iter().filter(|s| s.layout != active.layout);
        let target = if let Some((_, old)) = previous {
            candidates
                .filter(|s| s.map == old.map)
                .min_by_key(|s| (s.id != old.id, s.id))?
        } else {
            let preferred = preferred[usize::from(active.layout == Layout::English)];
            if let Some(source) = candidates.clone().find(|s| s.id == preferred) {
                source
            } else {
                let first = candidates.clone().min_by_key(|s| s.id)?;
                if !candidates.all(|s| s.map == first.map) {
                    return None;
                }
                first
            }
        };
        Some(Pair {
            active,
            target: target.clone(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Engine, EngineConfig, HostContext};

    fn map(bundle: &LanguageBundle, layout: Layout) -> [u32; MAP_LEN] {
        let mut output = [0; MAP_LEN];
        for (i, value) in output.iter_mut().enumerate() {
            if let Some(key) = PhysicalKey::from_index((i % WIDTH) as u8) {
                let shift = i / WIDTH % 2 == 1;
                let caps = i / WIDTH >= 2;
                let kb = &bundle.pack(layout).keyboard;
                *value =
                    kb.render(key, shift ^ (caps && kb.render(key, false).is_alphabetic())) as u32;
            }
        }
        output
    }

    #[test]
    fn distinct_maps_aliases_focus_and_removal() {
        let bundle = LanguageBundle::embedded().unwrap();
        let us = map(&bundle, Layout::English);
        let mut uk = us;
        uk[WIDTH + PhysicalKey::Quote.index()] = '@' as u32;
        let secondary = map(&bundle, Layout::Secondary);
        let mut sources = Sources::default();
        for (id, m) in [(3, uk), (2, us), (4, secondary), (1, us)] {
            sources
                .installed
                .push(Source::probe(id, m, &bundle).unwrap());
        }
        for (context, id) in [(10, 2), (11, 3), (12, 1)] {
            assert_eq!(sources.resolve(context, id, [0, 0]).unwrap().target.id, 4);
        }
        for (context, id) in [(12, 1), (10, 2), (11, 3)] {
            assert_eq!(sources.resolve(context, 4, [1, 0]).unwrap().target.id, id);
        }
        assert!(sources.resolve(20, 4, [0, 0]).is_none());
        assert!(sources.resolve(10, 99, [0, 0]).is_none());
        sources.installed.retain(|s| s.id != 2 && s.id != 3);
        assert_eq!(sources.resolve(10, 4, [0, 0]).unwrap().target.id, 1);
        assert!(sources.resolve(11, 4, [1, 0]).is_none());
        sources
            .installed
            .push(Source::probe(9, uk, &bundle).unwrap());
        assert_eq!(sources.resolve(11, 4, [1, 0]).unwrap().target.id, 9);
    }

    #[test]
    fn edited_letters_must_agree_across_all_layers() {
        let bundle = LanguageBundle::embedded().unwrap();
        let english = map(&bundle, Layout::English);
        let other = map(&bundle, Layout::Secondary);
        let mut pair = Pair {
            active: Source::probe(1, english, &bundle).unwrap(),
            target: Source::probe(2, other, &bundle).unwrap(),
        };
        assert_eq!(pair.convert_edited_char('p'), Some('з'));
        assert_eq!(pair.convert_edited_char('P'), Some('З'));
        // A comma with Caps Lock still looks like a comma but maps to Б.
        assert_eq!(pair.convert_edited_char(','), None);
        assert_eq!(pair.convert_edited_char('2'), None);
        assert_eq!(pair.convert_edited_char('λ'), None);
        std::mem::swap(&mut pair.active, &mut pair.target);
        assert_eq!(pair.convert_edited_char('з'), Some('p'));
        assert_eq!(pair.convert_edited_char('З'), Some('P'));
    }

    #[test]
    fn native_layers_and_unavailable_slots() {
        let bundle = LanguageBundle::embedded().unwrap();
        let mut ca = map(&bundle, Layout::English);
        ca[PhysicalKey::LBracket.index()] = 0;
        ca[WIDTH + PhysicalKey::Comma.index()] = 39;
        let other = map(&bundle, Layout::Secondary);
        let pair = Pair {
            active: Source::probe(1, ca, &bundle).unwrap(),
            target: Source::probe(2, other, &bundle).unwrap(),
        };
        let mut engine = Engine::new(EngineConfig::default(), bundle).unwrap();
        engine.set_host_context(HostContext {
            automatic_switching_disabled: true,
            ..Default::default()
        });
        let stroke = |key, shift, caps| Stroke { key, shift, caps };
        for (key, shift, caps, en, secondary) in [
            (PhysicalKey::Comma, true, false, "'", "Б"),
            (PhysicalKey::Comma, false, true, ",", "Б"),
            (PhysicalKey::P, false, true, "P", "З"),
            (PhysicalKey::P, true, true, "p", "з"),
        ] {
            engine.reset_token();
            engine.observe_stroke(&pair, stroke(key, shift, caps));
            assert_eq!(engine.token_candidates().english, en);
            assert_eq!(engine.token_candidates().secondary, secondary);
        }
        engine.observe_stroke(&pair, stroke(PhysicalKey::LBracket, false, false));
        assert_eq!(engine.token_len(), 0);
        ca[0] = ca[1];
        assert!(Source::probe(3, ca, engine.bundle()).is_none());
    }
}

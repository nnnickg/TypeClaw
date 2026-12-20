//! Shared native typing state. Hosts own focus checks, editor I/O and OS switches.
use crate::{
    Engine, InputEvent, Layout, ObservationAction,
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
    Boundary,
    Bypass,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Replacement {
    pub target: Layout,
    pub delete: usize,
    pub text: String,
    pub inverse_text: String,
    pub trailing: usize,
}

impl Replacement {
    pub fn capture(engine: &Engine, target: Layout) -> Self {
        let source = match target {
            Layout::English => Layout::Secondary,
            Layout::Secondary => Layout::English,
        };
        let candidates = engine.token_candidates();
        Self {
            target,
            delete: engine.token_len(),
            text: candidates.get(target).to_owned(),
            inverse_text: candidates.get(source).to_owned(),
            trailing: 0,
        }
    }
}

#[derive(Default)]
enum Plan {
    #[default]
    None,
    Pending(Replacement),
    Submitted(Replacement),
    Confirmed(Replacement),
}

#[derive(Default)]
pub struct Typing {
    binding: Option<(u64, Pair)>,
    plan: Plan,
    edited: bool,
    trailing: usize,
    disallow_empty: bool,
}

impl Typing {
    pub fn pair(&self) -> Option<&Pair> {
        self.binding.as_ref().map(|(_, pair)| pair)
    }

    pub fn bind(&mut self, engine: &mut Engine, context: u64, pair: Option<Pair>) -> u64 {
        let binding = pair.map(|p| (context, p));
        if self.binding != binding || binding.is_none() {
            self.binding = binding;
            self.reset(engine);
        }
        self.pair().map_or(0, |p| p.target.id)
    }

    pub fn reset(&mut self, engine: &mut Engine) {
        if let Some(pair) = self.pair() {
            engine.reset_layout(pair.active.layout);
        } else {
            engine.reset_token();
        }
        self.edited = false;
        self.disallow_empty = false;
        self.trailing = 0;
        self.plan = Plan::None;
    }

    pub fn forget_toggle(&mut self) {
        if matches!(self.plan, Plan::Confirmed(_)) {
            self.plan = Plan::None;
            self.trailing = 0;
        }
    }

    pub fn resume(&mut self, engine: &mut Engine) -> bool {
        if let Some(pair) = self.pair()
            && engine.resume_uncommitted_token(pair.active.layout)
        {
            self.plan = Plan::None;
            return true;
        }
        false
    }

    pub fn observe(&mut self, engine: &mut Engine, action: Action) -> ObservationAction {
        use ObservationAction::{None, ResetToken, SwitchFutureLayout};
        if self.binding.is_none() || engine.host_context().bypasses_engine() {
            self.reset(engine);
            return ResetToken;
        }
        if action == Action::Arm {
            return None;
        }
        if action == Action::Manual {
            let Some(pair) = self.pair() else { return None };
            let target = pair.target.layout;
            let mut plan = match std::mem::take(&mut self.plan) {
                Plan::Confirmed(mut last) => {
                    std::mem::swap(&mut last.text, &mut last.inverse_text);
                    last.target = target;
                    last
                }
                _ => Replacement::capture(engine, target),
            };
            plan.trailing = self.trailing;
            self.plan = Plan::Pending(plan);
            return engine.force_switch_layout().action.clone();
        }

        if matches!(action, Action::Left | Action::Right) {
            let len = match &self.plan {
                Plan::Confirmed(last) => last.delete,
                _ => engine.token_len(),
            };
            match action {
                Action::Left if self.trailing < len => self.trailing += 1,
                Action::Right if self.trailing != 0 => self.trailing -= 1,
                _ => self.reset(engine),
            }
            self.disallow_empty = true;
            return None;
        }

        if self.trailing != 0 || matches!(self.plan, Plan::Confirmed(_)) {
            // The new token only contains a suffix after an edit or a switch
            // inside a word. A manual toggle must verify the complete word.
            self.reset(engine);
            self.edited = matches!(action, Action::Letter(_));
        }
        self.plan = Plan::None;
        self.disallow_empty = matches!(action, Action::Letter(_) | Action::Bypass);
        let output = match action {
            Action::Letter(stroke) => {
                let Some(pair) = self.pair() else {
                    return ResetToken;
                };
                engine.observe_stroke(pair, stroke)
            }
            Action::Backspace => {
                self.edited = true;
                engine.observe(InputEvent::Backspace)
            }
            Action::Delete => {
                self.edited = true;
                engine.reset_token();
                return ResetToken;
            }
            Action::Boundary | Action::Bypass => {
                self.edited = false;
                engine.observe(if action == Action::Boundary {
                    InputEvent::EndToken
                } else {
                    InputEvent::HostBypass
                })
            }
            _ => return None,
        };
        let action = output.action.clone();
        if let SwitchFutureLayout(target) = action {
            self.plan = Plan::Pending(Replacement::capture(engine, target));
        }
        action
    }

    pub fn needs_word(&self) -> bool {
        self.edited || self.trailing != 0
    }

    pub fn pending(&self) -> Option<&Replacement> {
        if let Plan::Pending(plan) = &self.plan {
            Some(plan)
        } else {
            None
        }
    }

    /// A suffix may be stale after deletion. Only a manual request may
    /// reconstruct the complete verified word using unambiguous map entries.
    pub fn verify_word(
        &mut self,
        engine: &Engine,
        text: &str,
        trailing: usize,
        manual: bool,
    ) -> bool {
        let Some(plan) = self.pending() else {
            return false;
        };
        let units = text.encode_utf16().count();
        if engine.host_context().bypasses_engine()
            || units > engine.config().max_token_len
            || trailing > units
            || text.chars().any(char::is_whitespace)
        {
            return false;
        }
        if text.is_empty() {
            return manual && !self.disallow_empty && plan.delete == 0;
        }
        if plan.inverse_text == text && plan.trailing == trailing {
            return units == plan.delete && plan.text.encode_utf16().count() == units;
        }
        if !manual || !self.edited {
            return false;
        }
        let Some(pair) = self.pair() else {
            return false;
        };
        let Some(converted) = text
            .chars()
            .map(|ch| pair.convert_edited_char(ch))
            .collect::<Option<String>>()
        else {
            return false;
        };
        self.plan = Plan::Pending(Replacement {
            target: pair.target.layout,
            delete: units,
            text: converted,
            inverse_text: text.to_owned(),
            trailing,
        });
        self.trailing = trailing;
        true
    }

    pub fn submit(&mut self) -> Option<&Replacement> {
        if !matches!(self.plan, Plan::Pending(_)) {
            return None;
        }
        let Plan::Pending(plan) = std::mem::take(&mut self.plan) else {
            return None;
        };
        self.plan = Plan::Submitted(plan);
        if let Plan::Submitted(plan) = &self.plan {
            Some(plan)
        } else {
            None
        }
    }

    /// Called only after the host has verified both the edit and OS source.
    pub fn confirm(&mut self, engine: &mut Engine, active: u64) -> bool {
        if !matches!(self.plan, Plan::Submitted(_)) {
            return false;
        }
        let Plan::Submitted(plan) = std::mem::take(&mut self.plan) else {
            return false;
        };
        let Some((_, pair)) = &mut self.binding else {
            return false;
        };
        if pair.target.id != active || pair.target.layout != plan.target {
            self.reset(engine);
            return false;
        }
        std::mem::swap(&mut pair.active, &mut pair.target);
        engine.reset_layout(plan.target);
        self.edited = false;
        self.trailing = plan.trailing;
        if plan.delete != 0 {
            self.plan = Plan::Confirmed(plan);
        }
        true
    }
}

#[cfg(test)]
mod tests;

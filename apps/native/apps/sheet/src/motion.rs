//! The inspector's Motion fields: the `transition` and `animation` shorthands split into the
//! parts a person edits (property or name, duration, easing, delay, iterations) and joined back.
//!
//! Only the first comma-separated layer is edited; other layers, and the parts the fields don't
//! show (`alternate`, `forwards`, `paused`), are kept as they were.

/// One of the two motion shorthands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Motion {
    Transition,
    Animation,
}

/// The fields one shorthand shows, in order.
pub const TRANSITION_PARTS: [&str; 4] = ["property", "duration", "easing", "delay"];
pub const ANIMATION_PARTS: [&str; 5] = ["name", "duration", "easing", "iterations", "delay"];

const EASINGS: [&str; 7] = ["ease", "ease-in", "ease-out", "ease-in-out", "linear", "step-start", "step-end"];
const ANIMATION_KEYWORDS: [&str; 10] = ["normal", "reverse", "alternate", "alternate-reverse", "forwards", "backwards", "both", "running", "paused", "none"];

/// The first layer of a shorthand, split; `rest` holds the layers after it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Layer {
    /// Indexed as the shorthand's parts list.
    pub parts: Vec<String>,
    /// Keywords no field shows, kept in order.
    pub extra: Vec<String>,
    pub rest: Option<String>,
}

impl Motion {
    pub fn property(self) -> &'static str {
        match self {
            Motion::Transition => "transition",
            Motion::Animation => "animation",
        }
    }

    pub fn parts(self) -> &'static [&'static str] {
        match self {
            Motion::Transition => &TRANSITION_PARTS,
            Motion::Animation => &ANIMATION_PARTS,
        }
    }

    /// The part index of field `part`, as in `duration`.
    pub fn index(self, part: &str) -> Option<usize> {
        self.parts().iter().position(|p| *p == part)
    }

    pub fn parse(self, value: &str) -> Layer {
        let (first, rest) = split_layer(value);
        let mut layer = Layer { parts: vec![String::new(); self.parts().len()], extra: Vec::new(), rest };
        let dur = self.index("duration").unwrap_or(1);
        let delay = self.index("delay").unwrap_or(3);
        let easing = self.index("easing").unwrap_or(2);
        for token in tokens(first) {
            let lower = token.to_ascii_lowercase();
            if is_time(&lower) {
                let at = if layer.parts[dur].is_empty() { dur } else { delay };
                layer.parts[at] = token;
            } else if is_easing(&lower) {
                layer.parts[easing] = token;
            } else if self == Motion::Animation && (lower == "infinite" || lower.parse::<f32>().is_ok()) {
                layer.parts[self.index("iterations").unwrap_or(3)] = token;
            } else if self == Motion::Animation && ANIMATION_KEYWORDS.contains(&lower.as_str()) {
                layer.extra.push(token);
            } else {
                layer.parts[0] = token;
            }
        }
        layer
    }

    /// The shorthand for `layer`, or `None` when its fields are all empty. A bare number is
    /// milliseconds; a delay with no duration gets `0s`, since CSS reads the first time as the
    /// duration.
    pub fn join(self, layer: &Layer) -> Option<String> {
        let dur = self.index("duration").unwrap_or(1);
        let delay = self.index("delay").unwrap_or(3);
        let mut parts: Vec<String> = layer.parts.iter().map(|p| p.trim().to_owned()).collect();
        for at in [dur, delay] {
            if parts[at].parse::<f32>().is_ok() {
                parts[at] = format!("{}ms", parts[at]);
            }
        }
        if parts[dur].is_empty() && !parts[delay].is_empty() {
            parts[dur] = "0s".into();
        }
        let mut words: Vec<&str> = parts.iter().map(String::as_str).filter(|p| !p.is_empty()).collect();
        if words.is_empty() {
            return layer.rest.clone();
        }
        words.extend(layer.extra.iter().map(String::as_str));
        let first = words.join(" ");
        Some(match &layer.rest {
            Some(rest) => format!("{first}, {rest}"),
            None => first,
        })
    }

    /// `value` with part `index` set to `part`.
    pub fn with_part(self, value: &str, index: usize, part: &str) -> Option<String> {
        let mut layer = self.parse(value);
        if let Some(p) = layer.parts.get_mut(index) {
            *p = part.trim().to_owned();
        }
        self.join(&layer)
    }
}

/// The first comma-separated layer and the rest, splitting outside parentheses.
fn split_layer(value: &str) -> (&str, Option<String>) {
    let mut depth = 0usize;
    for (i, c) in value.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => {
                let rest = value[i + 1..].trim();
                return (&value[..i], (!rest.is_empty()).then(|| rest.to_owned()));
            }
            _ => {}
        }
    }
    (value, None)
}

/// Words split on white space outside parentheses, so `cubic-bezier(0, 0, 1, 1)` is one.
fn tokens(value: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut word = String::new();
    let mut depth = 0usize;
    for c in value.chars() {
        match c {
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            _ => {}
        }
        if c.is_whitespace() && depth == 0 {
            if !word.is_empty() {
                out.push(std::mem::take(&mut word));
            }
        } else {
            word.push(c);
        }
    }
    if !word.is_empty() {
        out.push(word);
    }
    out
}

fn is_time(token: &str) -> bool {
    let n = token.strip_suffix("ms").or_else(|| token.strip_suffix('s'));
    n.is_some_and(|n| n.parse::<f32>().is_ok())
}

fn is_easing(token: &str) -> bool {
    EASINGS.contains(&token) || ["cubic-bezier(", "steps(", "linear("].iter().any(|f| token.starts_with(f))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_transition_splits_into_its_fields_and_joins_back() {
        let layer = Motion::Transition.parse("opacity 200ms cubic-bezier(0.2, 0, 0, 1) 50ms");
        assert_eq!(layer.parts, ["opacity", "200ms", "cubic-bezier(0.2, 0, 0, 1)", "50ms"]);
        assert_eq!(Motion::Transition.join(&layer).as_deref(), Some("opacity 200ms cubic-bezier(0.2, 0, 0, 1) 50ms"));
    }

    #[test]
    fn editing_one_part_keeps_other_layers_and_hidden_keywords() {
        let value = "spin 1s linear infinite alternate, fade 300ms";
        assert_eq!(Motion::Animation.with_part(value, 1, "2").as_deref(), Some("spin 2ms linear infinite alternate, fade 300ms"));
        assert_eq!(Motion::Transition.with_part("all 200ms ease, color 1s", 0, "transform").as_deref(), Some("transform 200ms ease, color 1s"));
    }

    #[test]
    fn a_delay_without_a_duration_gets_a_zero_duration_and_empty_fields_remove_it() {
        assert_eq!(Motion::Transition.with_part("", 3, "100ms").as_deref(), Some("0s 100ms"));
        assert_eq!(Motion::Transition.with_part("opacity", 0, "").as_deref(), None);
    }
}

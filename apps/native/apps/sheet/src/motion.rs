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

    /// Whether part `index` is a time (duration or delay).
    pub fn is_time(self, index: usize) -> bool {
        self.index("duration") == Some(index) || self.index("delay") == Some(index)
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

/// The properties a transition commonly covers, as the Property menu lists them.
pub const PROPERTIES: [(&str, &str); 8] = [
    ("all", "All"),
    ("opacity", "Opacity"),
    ("transform", "Transform"),
    ("background-color", "Background"),
    ("color", "Text colour"),
    ("border-color", "Border colour"),
    ("box-shadow", "Shadow"),
    ("filter", "Filter"),
];

/// Named timing functions, as the Easing menu lists them.
pub const EASINGS_MENU: [(&str, &str); 8] = [
    ("linear", "Linear"),
    ("ease", "Ease"),
    ("ease-in", "Ease in"),
    ("ease-out", "Ease out"),
    ("ease-in-out", "Ease in out"),
    ("cubic-bezier(0.16, 1, 0.3, 1)", "Expo out"),
    ("cubic-bezier(0.34, 1.56, 0.64, 1)", "Back out"),
    ("steps(4)", "Steps"),
];

/// How many times an animation runs, as the Repeat menu lists them.
pub const REPEATS: [(&str, &str); 4] = [("1", "Once"), ("2", "Twice"), ("3", "3 times"), ("infinite", "Forever")];

/// What a menu shows for `value`: its name, or the value itself when no name fits.
pub fn title_of(menu: &[(&str, &str)], value: &str, empty: &str) -> String {
    let v = value.trim();
    if v.is_empty() {
        return empty.to_owned();
    }
    menu.iter().find(|(css, _)| css.eq_ignore_ascii_case(v)).map_or_else(|| v.to_owned(), |(_, t)| (*t).to_owned())
}

/// A ready-made animation: its `@keyframes` blocks and the timing it starts with.
pub struct Preset {
    pub name: &'static str,
    pub title: &'static str,
    pub frames: &'static [(&'static str, &'static [(&'static str, &'static str)])],
    /// Duration, easing and repeat, as the shorthand writes them.
    pub timing: &'static str,
}

pub const PRESETS: [Preset; 6] = [
    Preset { name: "fade-in", title: "Fade in", frames: &[("from", &[("opacity", "0")]), ("to", &[("opacity", "1")])], timing: "400ms ease-out" },
    Preset { name: "slide-up", title: "Slide up", frames: &[("from", &[("opacity", "0"), ("transform", "translateY(16px)")]), ("to", &[("opacity", "1"), ("transform", "translateY(0px)")])], timing: "500ms cubic-bezier(0.16, 1, 0.3, 1)" },
    Preset { name: "scale-in", title: "Scale in", frames: &[("from", &[("opacity", "0"), ("transform", "scale(0.92)")]), ("to", &[("opacity", "1"), ("transform", "scale(1)")])], timing: "400ms cubic-bezier(0.34, 1.56, 0.64, 1)" },
    Preset { name: "pulse", title: "Pulse", frames: &[("0%, 100%", &[("transform", "scale(1)")]), ("50%", &[("transform", "scale(1.06)")])], timing: "1200ms ease-in-out infinite" },
    Preset { name: "float", title: "Float", frames: &[("0%, 100%", &[("transform", "translateY(0px)")]), ("50%", &[("transform", "translateY(-6px)")])], timing: "2400ms ease-in-out infinite" },
    Preset { name: "spin", title: "Spin", frames: &[("from", &[("transform", "rotate(0deg)")]), ("to", &[("transform", "rotate(360deg)")])], timing: "1000ms linear infinite" },
];

/// A time as the scrub fields show it: whole milliseconds, with no unit.
pub fn as_ms(css: &str) -> String {
    match crate::playback::seconds(css) {
        Some(s) if !css.trim().is_empty() => format!("{}", (s * 1000.0).round()),
        _ => css.trim().to_owned(),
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

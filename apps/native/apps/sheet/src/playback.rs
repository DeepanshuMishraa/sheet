//! Playing a layer's motion on the canvas: its `animation` through the document's `@keyframes`,
//! and its `transition` from rest to its `:hover` look and back.
//!
//! A [`Playback`] answers, for a moment on the frame clock, the inline styles the layer shows
//! then. The editor previews those each frame (nothing is saved) and puts the layer back when
//! the playback ends or stops.

use std::collections::BTreeMap;

use sheet_model::{Condition, Document};

use crate::motion::Motion;

/// A timing function: what share of the change has happened at a share of the time.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Easing {
    Bezier(f32, f32, f32, f32),
    /// `steps(n, …)`; `start` jumps at the start of each step instead of its end.
    Steps { n: u32, start: bool },
}

impl Easing {
    pub const LINEAR: Easing = Easing::Bezier(0.0, 0.0, 1.0, 1.0);
    pub const EASE: Easing = Easing::Bezier(0.25, 0.1, 0.25, 1.0);

    /// A CSS timing function; anything unreadable is `ease`, as CSS's initial value.
    pub fn parse(css: &str) -> Easing {
        let css = css.trim().to_ascii_lowercase();
        let args = |f: &str| css.strip_prefix(f).and_then(|r| r.strip_suffix(')')).map(|a| a.split(',').map(str::trim).map(str::to_owned).collect::<Vec<_>>());
        match css.as_str() {
            "linear" => return Easing::LINEAR,
            "ease-in" => return Easing::Bezier(0.42, 0.0, 1.0, 1.0),
            "ease-out" => return Easing::Bezier(0.0, 0.0, 0.58, 1.0),
            "ease-in-out" => return Easing::Bezier(0.42, 0.0, 0.58, 1.0),
            "step-start" => return Easing::Steps { n: 1, start: true },
            "step-end" => return Easing::Steps { n: 1, start: false },
            _ => {}
        }
        if let Some(a) = args("cubic-bezier(") {
            let n: Vec<f32> = a.iter().filter_map(|v| v.parse().ok()).collect();
            if let [x1, y1, x2, y2] = n[..] {
                return Easing::Bezier(x1.clamp(0.0, 1.0), y1, x2.clamp(0.0, 1.0), y2);
            }
        }
        if let Some(a) = args("steps(") {
            let n = a.first().and_then(|v| v.parse::<u32>().ok()).unwrap_or(1).max(1);
            let start = a.get(1).is_some_and(|p| p == "start" || p == "jump-start");
            return Easing::Steps { n, start };
        }
        Easing::EASE
    }

    /// The eased share at `t` (0–1).
    pub fn at(self, t: f32) -> f32 {
        let t = t.clamp(0.0, 1.0);
        match self {
            Easing::Steps { n, start } => {
                let n = n as f32;
                let k = if start { (t * n).ceil() } else { (t * n).floor() };
                (k / n).min(1.0)
            }
            Easing::Bezier(x1, y1, x2, y2) => {
                let curve = |a: f32, b: f32, s: f32| 3.0 * a * s * (1.0 - s).powi(2) + 3.0 * b * s * s * (1.0 - s) + s.powi(3);
                // Find the curve's parameter whose x is `t` by bisection; x rises with it.
                let (mut lo, mut hi) = (0.0_f32, 1.0_f32);
                for _ in 0..24 {
                    let mid = (lo + hi) / 2.0;
                    if curve(x1, x2, mid) < t { lo = mid } else { hi = mid }
                }
                curve(y1, y2, (lo + hi) / 2.0)
            }
        }
    }
}

/// A CSS time in seconds: `200ms`, `0.3s`, or a bare number of milliseconds.
pub fn seconds(css: &str) -> Option<f32> {
    let css = css.trim();
    if let Some(ms) = css.strip_suffix("ms") {
        return ms.trim().parse::<f32>().ok().map(|v| v / 1000.0);
    }
    if let Some(s) = css.strip_suffix('s') {
        return s.trim().parse().ok();
    }
    css.parse::<f32>().ok().map(|v| v / 1000.0)
}

/// The value between `a` and `b` at share `t`. Colours mix in sRGB; values with the same shape
/// (`translateY(16px)` and `translateY(0px)`) mix number by number; anything else flips halfway.
pub fn mix(a: &str, b: &str, t: f32) -> String {
    use sheet_css::color::{ColorValue, parse_color};
    if let (Some(ColorValue::Rgba(x)), Some(ColorValue::Rgba(y))) = (parse_color(a), parse_color(b)) {
        let l = |p: f32, q: f32| p + (q - p) * t;
        let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round();
        return format!("rgba({}, {}, {}, {})", byte(l(x.r, y.r)), byte(l(x.g, y.g)), byte(l(x.b, y.b)), (l(x.a, y.a) * 1000.0).round() / 1000.0);
    }
    let (a, b) = match (a.trim(), b.trim()) {
        ("none", other) => (identity(other), other.to_owned()),
        (other, "none") => (other.to_owned(), identity(other)),
        (x, y) => (x.to_owned(), y.to_owned()),
    };
    let (sa, na) = shape(&a);
    let (sb, nb) = shape(&b);
    if sa != sb || na.len() != nb.len() {
        return if t < 0.5 { a } else { b };
    }
    let mut out = String::new();
    for (i, text) in sa.iter().enumerate() {
        out.push_str(text);
        if let (Some(x), Some(y)) = (na.get(i), nb.get(i)) {
            let v = x + (y - x) * t;
            out.push_str(&format!("{}", (v * 1000.0).round() / 1000.0));
        }
    }
    out
}

/// `value` split into the text around its numbers, and the numbers.
fn shape(value: &str) -> (Vec<String>, Vec<f32>) {
    let (mut texts, mut nums) = (vec![String::new()], Vec::new());
    let chars: Vec<char> = value.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        let starts_number = c.is_ascii_digit()
            || (c == '.' && chars.get(i + 1).is_some_and(char::is_ascii_digit))
            || (c == '-' && chars.get(i + 1).is_some_and(|n| n.is_ascii_digit() || *n == '.'));
        // A digit inside a word (`translate3d`, `#1f1f1f`) belongs to the word.
        let in_word = texts.last().and_then(|t| t.chars().last()).is_some_and(|p| p.is_ascii_alphanumeric() || p == '#' || p == '-');
        if starts_number && !in_word {
            let start = i;
            i += 1;
            while i < chars.len() && (chars[i].is_ascii_digit() || chars[i] == '.') {
                i += 1;
            }
            nums.push(chars[start..i].iter().collect::<String>().parse().unwrap_or(0.0));
            texts.push(String::new());
        } else {
            if let Some(t) = texts.last_mut() {
                t.push(c);
            }
            i += 1;
        }
    }
    (texts, nums)
}

/// A transform like `value` that does nothing: scales of 1, every other number 0.
fn identity(value: &str) -> String {
    let (texts, nums) = shape(value);
    let mut out = String::new();
    for (i, text) in texts.iter().enumerate() {
        out.push_str(text);
        if i < nums.len() {
            let function = out.rsplit([' ', ')']).next().unwrap_or("");
            out.push_str(if function.trim_start().starts_with("scale") { "1" } else { "0" });
        }
    }
    out
}

/// One property's keyframes: offset (0–1), value, and the easing a keyframe sets for the
/// stretch after it (`animation-timing-function` inside a block, as Tailwind's `bounce` uses).
type Points = Vec<(f32, String, Option<Easing>)>;

/// The keyframes of `@keyframes name` in `doc`, by property, with blocks merged by offset.
pub fn keyframes(doc: &Document, name: &str) -> BTreeMap<String, Points> {
    let mut by_prop: BTreeMap<String, Points> = BTreeMap::new();
    for sheet in doc.ordered_stylesheets() {
        for rule in sheet.ordered_rules() {
            if !rule.conditions.iter().any(|c| matches!(c, Condition::Keyframes { name: n } if n == name)) {
                continue;
            }
            let easing = rule.declarations.get("animation-timing-function").map(|e| Easing::parse(e));
            for offset in rule.selector.split(',').filter_map(offset) {
                for (k, v) in rule.declarations.iter().filter(|(k, _)| *k != "animation-timing-function") {
                    let points = by_prop.entry(k.clone()).or_default();
                    points.retain(|(o, _, _)| (*o - offset).abs() > f32::EPSILON);
                    points.push((offset, v.clone(), easing));
                }
            }
        }
    }
    for points in by_prop.values_mut() {
        points.sort_by(|a, b| a.0.total_cmp(&b.0));
    }
    by_prop
}

/// Whether `doc` has `@keyframes name`.
pub fn has_keyframes(doc: &Document, name: &str) -> bool {
    doc.stylesheets.values().any(|s| s.rules.values().any(|r| r.conditions.iter().any(|c| matches!(c, Condition::Keyframes { name: n } if n == name))))
}

/// Every `@keyframes` name in `doc`, sorted.
pub fn keyframe_names(doc: &Document) -> Vec<String> {
    let mut names: Vec<String> = doc.stylesheets.values().flat_map(|s| s.rules.values()).flat_map(|r| r.conditions.iter()).filter_map(|c| match c {
        Condition::Keyframes { name } => Some(name.clone()),
        _ => None,
    }).collect();
    names.sort();
    names.dedup();
    names
}

fn offset(sel: &str) -> Option<f32> {
    match sel.trim().to_ascii_lowercase().as_str() {
        "from" => Some(0.0),
        "to" => Some(1.0),
        s => s.strip_suffix('%')?.trim().parse::<f32>().ok().map(|p| (p / 100.0).clamp(0.0, 1.0)),
    }
}

/// The value of `points` at progress `p`, easing each segment between keyframes. `base` stands
/// in at 0% and 100% when the keyframes leave them out, as CSS uses the element's own value.
fn sample(points: &Points, base: Option<&str>, p: f32, easing: Easing) -> Option<String> {
    let mut pts = points.clone();
    let fallback = |pts: &Points, first: bool| base.map(str::to_owned).or_else(|| (if first { pts.first() } else { pts.last() }).map(|(_, v, _)| v.clone()));
    if pts.first().is_none_or(|(o, _, _)| *o > 0.0) {
        let v = fallback(&pts, true)?;
        pts.insert(0, (0.0, v, None));
    }
    if pts.last().is_none_or(|(o, _, _)| *o < 1.0) {
        let v = fallback(&pts, false)?;
        pts.push((1.0, v, None));
    }
    let i = pts.windows(2).position(|w| p <= w[1].0).unwrap_or(pts.len().saturating_sub(2));
    let (a, b) = (&pts[i], &pts[(i + 1).min(pts.len() - 1)]);
    let span = (b.0 - a.0).max(f32::EPSILON);
    Some(mix(&a.1, &b.1, a.2.unwrap_or(easing).at((p - a.0) / span)))
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Timing {
    pub duration: f32,
    pub delay: f32,
    pub easing: Easing,
}

impl Timing {
    /// The timing of one shorthand layer; with no duration it is CSS's 0s.
    fn of(motion: Motion, layer: &crate::motion::Layer) -> Timing {
        let part = |name: &str| motion.index(name).and_then(|i| layer.parts.get(i)).map(String::as_str).unwrap_or("");
        Timing {
            duration: seconds(part("duration")).unwrap_or(0.0).max(0.0),
            delay: seconds(part("delay")).unwrap_or(0.0).max(0.0),
            easing: if part("easing").is_empty() { Easing::EASE } else { Easing::parse(part("easing")) },
        }
    }
}

/// How many times an animation plays.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Repeat {
    Times(f32),
    Forever,
}

#[derive(Clone, Debug, PartialEq)]
struct AnimationTrack {
    props: BTreeMap<String, Points>,
    timing: Timing,
    repeat: Repeat,
    alternate: bool,
    reverse: bool,
}

#[derive(Clone, Debug, PartialEq)]
struct TransitionTrack {
    /// Property → (rest, hover, timing), for each property the transition covers that changes.
    props: BTreeMap<String, (String, String, Timing)>,
}

impl TransitionTrack {
    /// When the slowest property has gone to its hover look.
    fn forward(&self) -> f32 {
        self.props.values().map(|(_, _, t)| t.delay + t.duration).fold(0.0, f32::max)
    }
}

/// How long the hover look holds before the transition plays back.
const HOLD: f32 = 0.5;

/// A layer's motion, playing from `start` on the frame clock.
#[derive(Clone, Debug, PartialEq)]
pub struct Playback {
    pub id: String,
    pub start: f64,
    base: BTreeMap<String, String>,
    animation: Option<AnimationTrack>,
    transition: Option<TransitionTrack>,
}

/// Why a layer has nothing to play.
#[derive(Clone, Debug, PartialEq)]
pub enum Silent {
    /// No `transition` or `animation`.
    NoMotion,
    /// `animation` names keyframes the document doesn't have.
    MissingKeyframes(String),
    /// A transition with no `:hover` look that changes what it covers.
    NoHoverLook,
    /// Everything it would play takes no time.
    ZeroDuration,
}

impl Silent {
    pub fn message(&self) -> String {
        match self {
            Silent::NoMotion => "This layer has no transition or animation to play. Add one from the Motion section.".into(),
            Silent::MissingKeyframes(name) => format!("No @keyframes named \u{201c}{name}\u{201d} in this design, so the animation can't play. Pick a preset from Keyframes."),
            Silent::NoHoverLook => "The transition has nothing to animate: no :hover rule changes this layer. Add a `:hover` rule in CSS, then press Play.".into(),
            Silent::ZeroDuration => "The motion takes 0ms. Set a duration, then press Play.".into(),
        }
    }
}

impl Playback {
    /// The motion of `id` from `rest` and `hover`, the declarations that win at rest and under
    /// the pointer: inline styles, class CSS and Tailwind alike.
    pub fn new(doc: &Document, id: &str, rest: BTreeMap<String, String>, hover: BTreeMap<String, String>, start: f64) -> Result<Playback, Silent> {
        let clean = |m: BTreeMap<String, String>| -> BTreeMap<String, String> { m.into_iter().map(|(k, v)| (k, v.trim_end_matches("!important").trim().to_owned())).collect() };
        let (rest, hover) = (clean(rest), clean(hover));
        let mut silent = Silent::NoMotion;
        let animation = match Motion::Animation.effective(&rest) {
            Some(layer) => {
                let timing = Timing::of(Motion::Animation, &layer);
                let name = layer.parts.first().cloned().unwrap_or_default();
                let props = keyframes(doc, &name);
                let repeat = match layer.parts.get(3).map(|r| r.trim().to_ascii_lowercase()).filter(|r| !r.is_empty()) {
                    Some(r) if r == "infinite" => Repeat::Forever,
                    Some(r) => Repeat::Times(r.parse::<f32>().unwrap_or(1.0).max(0.0)),
                    None => Repeat::Times(1.0),
                };
                let has = |k: &str| layer.extra.iter().any(|e| e.eq_ignore_ascii_case(k));
                if props.is_empty() {
                    silent = Silent::MissingKeyframes(name);
                    None
                } else if timing.duration <= 0.0 {
                    silent = Silent::ZeroDuration;
                    None
                } else {
                    Some(AnimationTrack { props, timing, repeat, alternate: has("alternate") || has("alternate-reverse"), reverse: has("reverse") || has("alternate-reverse") })
                }
            }
            None => None,
        };
        let transition = match Motion::Transition.effective(&rest) {
            Some(first) => {
                // Each covered property takes the timing of the layer that names it; a
                // longhand list (`color, opacity`) shares one timing.
                let mut layers = vec![first];
                if let Some(more) = rest.get("transition").filter(|_| !rest.contains_key("transition-property")) {
                    layers = Motion::Transition.layers(more);
                }
                let mut covers: Vec<(String, Timing)> = Vec::new();
                for layer in &layers {
                    let timing = Timing::of(Motion::Transition, layer);
                    let list = if layer.parts[0].trim().is_empty() { "all".to_owned() } else { layer.parts[0].to_ascii_lowercase() };
                    for p in list.split(',').map(str::trim).filter(|p| !p.is_empty()) {
                        covers.push((p.to_owned(), timing));
                    }
                }
                let timing_of = |k: &str| covers.iter().rev().find(|(p, _)| p == "all" || p == k || k.starts_with(&format!("{p}-"))).map(|(_, t)| *t);
                let props: BTreeMap<_, _> = hover.iter()
                    .filter(|(k, v)| rest.get(*k) != Some(*v))
                    .filter_map(|(k, v)| timing_of(k).filter(|t| t.duration > 0.0).map(|t| (k.clone(), (rest.get(k).cloned().unwrap_or_else(|| initial(k)), v.clone(), t))))
                    .collect();
                if props.is_empty() {
                    let changes = hover.iter().any(|(k, v)| rest.get(k) != Some(v));
                    if animation.is_none() && silent == Silent::NoMotion {
                        silent = if changes { Silent::ZeroDuration } else { Silent::NoHoverLook };
                    }
                    None
                } else {
                    Some(TransitionTrack { props })
                }
            }
            None => None,
        };
        if animation.is_none() && transition.is_none() {
            return Err(silent);
        }
        Ok(Playback { id: id.to_owned(), start, base: rest, animation, transition })
    }

    /// The inline styles the layer shows at `clock`, or `None` once everything has played.
    pub fn styles_at(&self, clock: f64) -> Option<BTreeMap<String, Option<String>>> {
        let t = (clock - self.start).max(0.0) as f32;
        let mut out = BTreeMap::new();
        let mut running = false;
        if let Some(tr) = &self.transition {
            // Rest → hover, hold, hover → rest; each property keeps its own delay, duration
            // and easing both ways, as in a browser.
            let back = tr.forward() + HOLD;
            if t < back + tr.forward() {
                running = true;
                for (k, (a, b, timing)) in &tr.props {
                    let Timing { duration: d, delay, easing } = *timing;
                    let share = if t < back {
                        easing.at(((t - delay) / d).clamp(0.0, 1.0))
                    } else {
                        1.0 - easing.at(((t - back - delay) / d).clamp(0.0, 1.0))
                    };
                    out.insert(k.clone(), Some(mix(a, b, share)));
                }
            }
        }
        if let Some(an) = &self.animation {
            let Timing { duration: d, delay, easing } = an.timing;
            let elapsed = (t - delay).max(0.0) / d;
            let done = match an.repeat {
                Repeat::Forever => false,
                Repeat::Times(n) => elapsed >= n,
            };
            if !done {
                running = true;
                let round = elapsed.floor();
                let mut p = elapsed - round;
                if an.alternate && (round as u32) % 2 == 1 {
                    p = 1.0 - p;
                }
                if an.reverse {
                    p = 1.0 - p;
                }
                for (k, points) in &an.props {
                    let base = self.base.get(k).cloned().or_else(|| Some(initial(k))).filter(|v| !v.is_empty());
                    if let Some(v) = sample(points, base.as_deref(), p, easing) {
                        out.insert(k.clone(), Some(v));
                    }
                }
            }
        }
        running.then_some(out)
    }

    /// Whether this playback loops until stopped.
    pub fn forever(&self) -> bool {
        self.animation.as_ref().is_some_and(|a| a.repeat == Repeat::Forever)
    }
}

/// A property's value when nothing sets it, for the ones motion commonly moves.
fn initial(prop: &str) -> String {
    match prop {
        "opacity" => "1",
        "transform" | "filter" | "box-shadow" => "none",
        "background-color" => "transparent",
        _ => "",
    }
    .to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn easing_curves_start_at_zero_end_at_one_and_ease_out_leads_ease_in() {
        for e in ["linear", "ease", "ease-in", "ease-out", "cubic-bezier(0.34, 1.56, 0.64, 1)", "steps(4)"] {
            let e = Easing::parse(e);
            assert!(e.at(0.0).abs() < 0.01 && (e.at(1.0) - 1.0).abs() < 0.01, "{e:?}");
        }
        assert!(Easing::parse("ease-out").at(0.3) > Easing::parse("ease-in").at(0.3));
        assert!(Easing::parse("cubic-bezier(0.34, 1.56, 0.64, 1)").at(0.6) > 1.0, "a back-out curve overshoots");
        assert_eq!(Easing::parse("steps(4)").at(0.3), 0.25);
    }

    #[test]
    fn values_mix_number_by_number_colours_by_channel_and_none_as_the_identity() {
        assert_eq!(mix("translateY(16px)", "translateY(0px)", 0.25), "translateY(12px)");
        assert_eq!(mix("none", "scale(1.2) rotate(90deg)", 0.5), "scale(1.1) rotate(45deg)");
        assert_eq!(mix("0", "1", 0.5), "0.5");
        assert_eq!(mix("#000000", "#ffffff", 0.5), "rgba(128, 128, 128, 1)");
        assert_eq!(mix("block", "flex", 0.4), "block", "a value with no numbers flips halfway");
    }

    #[test]
    fn an_animation_samples_its_keyframes_then_ends_and_a_transition_returns_to_rest() {
        let doc = Document::empty("d", "D", 0.0);
        let html = "<style>@keyframes rise{from{opacity:0;transform:translateY(20px)}to{opacity:1;transform:translateY(0px)}}</style><div></div>";
        let Ok(import) = doc.import_html(html, sheet_model::html::Target::Append { parent: None }) else { panic!("the markup imports") };
        let Ok(applied) = doc.apply(&sheet_model::Transaction::new("Import", import.operations)) else { panic!("the import applies") };
        let doc = applied.document;
        assert_eq!(keyframe_names(&doc), ["rise"]);
        let rest = BTreeMap::from([("animation".to_owned(), "rise 1000ms linear".to_owned())]);
        let Ok(play) = Playback::new(&doc, "x", rest, BTreeMap::new(), 10.0) else { panic!("the keyframes play") };
        let mid = play.styles_at(10.5).unwrap_or_default();
        assert_eq!(mid.get("opacity"), Some(&Some("0.5".to_owned())));
        assert_eq!(mid.get("transform"), Some(&Some("translateY(10px)".to_owned())));
        assert_eq!(play.styles_at(11.01), None, "one run, then it is done");

        let rest = BTreeMap::from([("transition".to_owned(), "opacity 200ms linear".to_owned()), ("opacity".to_owned(), "1".to_owned())]);
        let mut hover = rest.clone();
        hover.extend([("opacity".to_owned(), "0.5".to_owned()), ("color".to_owned(), "red".to_owned())]);
        let Ok(play) = Playback::new(&doc, "x", rest, hover, 0.0) else { panic!("the hover look plays") };
        let at = |t: f64| play.styles_at(t).and_then(|s| s.get("opacity").cloned().flatten());
        assert_eq!(at(0.1).as_deref(), Some("0.75"));
        assert_eq!(play.styles_at(0.1).map(|s| s.contains_key("color")), Some(false), "only the covered property moves");
        assert_eq!(at(0.5).as_deref(), Some("0.5"), "it holds the hover look");
        assert_eq!(play.styles_at(1.0), None, "and comes back to rest");
    }

    #[test]
    fn tailwind_longhands_and_important_hover_rules_play_like_the_shorthand() {
        let doc = Document::empty("d", "D", 0.0);
        // `transition duration-300 ease-linear hover:scale-105`, as the Tailwind import writes it.
        let rest = BTreeMap::from([
            ("transition-property".to_owned(), "color, opacity, transform".to_owned()),
            ("transition-duration".to_owned(), "300ms".to_owned()),
            ("transition-timing-function".to_owned(), "linear".to_owned()),
        ]);
        let mut hover = rest.clone();
        hover.insert("transform".into(), "scale(1.05) !important".into());
        let Ok(play) = Playback::new(&doc, "x", rest, hover, 0.0) else { panic!("the Tailwind transition plays") };
        let mid = play.styles_at(0.15).and_then(|s| s.get("transform").cloned().flatten());
        assert_eq!(mid.as_deref(), Some("scale(1.025)"));
    }

    #[test]
    fn a_keyframe_can_set_the_easing_of_the_stretch_after_it() {
        let doc = Document::empty("d", "D", 0.0);
        let html = "<style>@keyframes hop{0%,100%{transform:translateY(-10px);animation-timing-function:steps(1, end)}50%{transform:translateY(0px)}}</style><div></div>";
        let Ok(import) = doc.import_html(html, sheet_model::html::Target::Append { parent: None }) else { panic!("the markup imports") };
        let Ok(applied) = doc.apply(&sheet_model::Transaction::new("Import", import.operations)) else { panic!("the import applies") };
        let rest = BTreeMap::from([("animation".to_owned(), "hop 1s linear".to_owned())]);
        let Ok(play) = Playback::new(&applied.document, "x", rest, BTreeMap::new(), 0.0) else { panic!("it plays") };
        let at = |t: f64| play.styles_at(t).and_then(|s| s.get("transform").cloned().flatten());
        assert_eq!(at(0.4).as_deref(), Some("translateY(-10px)"), "the first stretch steps, so it holds");
        assert_eq!(at(0.75).as_deref(), Some("translateY(-5px)"), "the second has no keyframe easing, so it runs linear");
    }

    #[test]
    fn a_layer_with_nothing_to_play_says_why() {
        let doc = Document::empty("d", "D", 0.0);
        let none = Playback::new(&doc, "x", BTreeMap::new(), BTreeMap::new(), 0.0);
        assert_eq!(none.err(), Some(Silent::NoMotion));
        let rest = BTreeMap::from([("animation".to_owned(), "ghost 1s".to_owned())]);
        let missing = Playback::new(&doc, "x", rest, BTreeMap::new(), 0.0);
        assert_eq!(missing.err(), Some(Silent::MissingKeyframes("ghost".into())));
    }
}

//! First launch, inside the app window, in three screens on the window's own background.
//!
//! 1. **Tour**: a short intro ("This is Sheet."), then one look at Sheet as a bento grid.
//!    Each card fills with a small live illustration in the app's own interface (real CSS
//!    being dragged, agents connecting, React becoming layers, a component rippling to its
//!    instances, versions, shaders, comments).
//! 2. **Setup**: everything Sheet needs on one page: appearance, accent and agents.
//! 3. **Welcome**: a welcome and one button to start designing.

use std::f32::consts::TAU;

use rune::{Color, Cx, El, Key, KeyEvent, Spring, TextStyle, Transition, Tx, col, el, row};

use crate::icons::{agent_logo_color, icon};
use crate::sound::{self, Cue};
use crate::theme::{Accent, Theme, elevation, gloss, mo, ty};
use crate::widgets::{Felt, accent_shell, chip_shell, label, solid_sheet, tick};
use crate::{App, ThemeChoice};

/// Plays the welcome on every launch while it is being tuned. `false` shows it once: finishing
/// or skipping it saves `onboarded` in the prefs.
pub const ALWAYS: bool = false;
/// How long the welcome takes to fade off the file list at the end.
const LEAVE_SECS: f64 = 0.45;

/// Stack Sans, bundled in `fonts/` and registered at launch (see [`register_fonts`]).
const TEXT: rune::Family = rune::Family::Named("Stack Sans Text, Geist, SF Pro Text");
const HEAD: rune::Family = rune::Family::Named("Stack Sans Headline, Stack Sans Text, Geist");
const XS: TextStyle = TextStyle::new(11.0, 400.0).family(TEXT).tracking(-0.05);
const SM: TextStyle = TextStyle::new(12.0, 400.0).family(TEXT).tracking(-0.1);
const MEDIUM: TextStyle = TextStyle::new(13.0, 500.0).family(TEXT).tracking(-0.1);
const BODY: TextStyle = TextStyle::new(15.0, 400.0).family(TEXT).tracking(-0.15);
const TILE: TextStyle = TextStyle::new(14.0, 500.0).family(TEXT).tracking(-0.2);

fn display(size: f32) -> TextStyle {
    TextStyle::new(size, 500.0).family(HEAD).tracking(-size * 0.025)
}

/// Registers the bundled Stack Sans faces. Call once, before the first frame.
pub fn register_fonts() {
    for (name, bytes) in [
        ("Stack Sans Text", &include_bytes!("../fonts/StackSansText.ttf")[..]),
        ("Stack Sans Headline", &include_bytes!("../fonts/StackSansHeadline.ttf")[..]),
    ] {
        if rune::text::add_font(bytes).is_empty() {
            eprintln!("Could not load the bundled {name} font; the welcome falls back to Geist.");
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    /// The app's name and icon, held until Return or a click.
    Intro,
    Tour,
    Setup,
    Welcome,
}

impl Page {
    /// The steps the indicator shows; the intro comes before them.
    const STEPS: [Page; 3] = [Page::Tour, Page::Setup, Page::Welcome];

    fn back(self) -> Option<Page> {
        match self {
            Page::Intro | Page::Tour => None,
            Page::Setup => Some(Page::Tour),
            Page::Welcome => Some(Page::Setup),
        }
    }
}

/// On one of the pages, or fading off the file list since `at` on the clock.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Phase {
    Showing(Page),
    Leaving { at: f64 },
}

pub struct Onboarding {
    pub phase: Phase,
    /// The clock now, and when it first ticked; the intro and the tiles' loops run from these.
    clock: f64,
    opened_at: Option<f64>,
    /// Each agent's MCP connection, in `sheet_setup::Agent::ALL` order.
    connected: [bool; sheet_setup::Agent::ALL.len()],
    /// The agent on the setup shelf under the pointer, which lifts.
    hovered: Option<sheet_setup::Agent>,
}

impl Onboarding {
    pub fn new() -> Onboarding {
        let home = crate::settings::home();
        Onboarding {
            phase: Phase::Showing(Page::Intro),
            clock: 0.0,
            opened_at: None,
            connected: sheet_setup::Agent::ALL.map(|a| sheet_setup::is_installed(a, &home)),
            hovered: None,
        }
    }

    /// The welcome `secs` in, on `page`, for snapshots.
    pub fn at(mut self, page: Page, secs: f64) -> Onboarding {
        self.phase = Phase::Showing(page);
        self.clock = secs;
        self.opened_at = Some(0.0);
        self
    }

    fn elapsed(&self) -> f64 {
        self.opened_at.map_or(0.0, |at| self.clock - at)
    }

    fn in_intro(&self) -> bool {
        self.phase == Phase::Showing(Page::Intro)
    }
}

impl App {
    /// Plays the welcome again (⌘K › Show welcome).
    pub fn open_onboarding(&mut self, _tx: &mut Tx) {
        if self.onboarding.is_none() {
            self.menu = None;
            self.palette = None;
            self.onboarding = Some(Onboarding::new());
        }
    }

    fn cue(&self, c: Cue) {
        if !self.headless {
            sound::play(c);
        }
    }

    fn welcome_page(&mut self, page: Page, tx: &mut Tx) {
        if let Some(o) = self.onboarding.as_mut()
            && matches!(o.phase, Phase::Showing(p) if p != page)
        {
            o.phase = Phase::Showing(page);
            tick(tx);
            self.cue(Cue::Step);
        }
    }

    /// Leaves the intro for the tour.
    fn welcome_begin(&mut self, tx: &mut Tx) {
        if self.onboarding.as_ref().is_some_and(Onboarding::in_intro) {
            self.welcome_page(Page::Tour, tx);
        }
    }

    /// Fades the welcome off the file list and remembers it was seen.
    fn welcome_finish(&mut self, tx: &mut Tx) {
        let Some(o) = self.onboarding.as_mut() else { return };
        if matches!(o.phase, Phase::Leaving { .. }) {
            return;
        }
        o.phase = Phase::Leaving { at: o.clock };
        tick(tx);
        self.cue(Cue::Finish);
        if !ALWAYS && !self.prefs.onboarded {
            self.set_prefs(|p| p.onboarded = true);
        }
    }

    fn welcome_theme(&mut self, choice: ThemeChoice, tx: &mut Tx) {
        if self.prefs.theme != choice {
            self.set_prefs(|p| p.theme = choice);
            tx.set_color_scheme(choice.scheme());
            tick(tx);
        }
    }

    fn welcome_accent(&mut self, accent: Accent, tx: &mut Tx) {
        if self.prefs.accent != accent {
            self.set_prefs(|p| p.accent = accent);
            tick(tx);
        }
    }

    fn welcome_connect(&mut self, agent: sheet_setup::Agent, tx: &mut Tx) {
        self.connect_agent(agent);
        let home = crate::settings::home();
        if let Some(o) = self.onboarding.as_mut()
            && let Some(i) = sheet_setup::Agent::ALL.iter().position(|a| *a == agent)
        {
            o.connected[i] = sheet_setup::is_installed(agent, &home);
        }
        tick(tx);
        self.cue(Cue::Connect);
    }
}

/// Runs from the app's poll while the welcome is up: the tiles move every frame.
pub fn poll(s: &mut App, clock: f64, tx: &mut Tx) -> bool {
    let headless = s.headless;
    let Some(o) = s.onboarding.as_mut() else { return false };
    // Snapshots keep the moment they were staged at.
    if !(headless && o.opened_at.is_some()) {
        o.clock = clock;
    }
    if o.opened_at.is_none() {
        o.opened_at = Some(clock);
        if !headless {
            sound::play(Cue::Bloom);
        }
    }
    if let Phase::Leaving { at } = o.phase
        && clock - at >= LEAVE_SECS
    {
        s.onboarding = None;
        return true;
    }
    // The next frame, at the display's own rate (120 Hz where it has it).
    tx.wake_after(std::time::Duration::ZERO);
    true
}

/// While the welcome is up it takes the keyboard: Return goes on, ← goes back, Escape skips.
pub fn on_key(s: &mut App, ev: &KeyEvent, tx: &mut Tx) -> bool {
    let Some(o) = s.onboarding.as_ref() else { return false };
    let Phase::Showing(page) = o.phase else { return true };
    match (&ev.key, page) {
        (Key::Enter, Page::Intro) => s.welcome_begin(tx),
        (Key::Enter, Page::Tour) => s.welcome_page(Page::Setup, tx),
        (Key::Enter, Page::Setup) => s.welcome_page(Page::Welcome, tx),
        (Key::Enter, Page::Welcome) => s.welcome_finish(tx),
        (Key::Left, p) => {
            if let Some(back) = p.back() {
                s.welcome_page(back, tx);
            }
        }
        (Key::Escape, _) => s.welcome_finish(tx),
        _ => {}
    }
    true
}

/// 0..1 eased in and out, from `x` in 0..1 (clamped).
fn ease(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

/// 0..1 and back, once every `period` seconds.
fn wave(c: f32, period: f32) -> f32 {
    0.5 - 0.5 * (c / period * TAU).cos()
}

/// Rises a little out of a soft blur, `delay` seconds after it mounts: strong ease-out,
/// never from nothing.
fn arrive(e: El, delay: f32) -> El {
    e.transition(Transition::offset(0.0, 10.0).combined(Transition::blur(6.0)).combined(Transition::opacity()))
        .transition_motion(rune::Curve::tween(0.42, mo::OUT), mo::EXIT)
        .enter_delay(delay)
}

/// Words that come in one at a time out of a blur.
fn words(text: &str, style: TextStyle, color: Color, key: &str, delay: f32, stagger: f32) -> El {
    let mut line = row().items_end().gap(style.size * 0.26);
    for (n, word) in text.split(' ').enumerate() {
        line = line.child(label(word.to_owned(), style, color).key(format!("{key}/{n}"))
            .transition(Transition::offset(0.0, style.size * 0.28).combined(Transition::blur(style.size * 0.2)).combined(Transition::opacity()))
            .transition_motion(rune::Curve::tween(0.5, mo::OUT), mo::EXIT)
            .enter_delay(delay + n as f32 * stagger));
    }
    line
}

/// A macOS-style arrow cursor: black with a white edge, legible on any tile.
fn cursor() -> El {
    static CURSOR: rune::Icon = rune::Icon::svg(
        "welcome-cursor",
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path d="M3 1.5v11.2l2.9-2.7 1.9 4.3 1.9-.8-1.9-4.2 4-.2z" fill="#000" stroke="#fff" stroke-width="1.1" stroke-linejoin="round"/></svg>"##,
    );
    rune::icon(&CURSOR, 16.0)
}

thread_local! {
    /// The app icon (`icons/icon.png`), decoded once and scaled for the sizes the welcome uses.
    static APP_ICON: Option<rune::Pixels> = image::load_from_memory(include_bytes!("../icons/icon.png"))
        .map(|img| {
            let rgba = img.thumbnail(512, 512).into_rgba8();
            rune::Pixels::from_rgba(rgba.width(), rgba.height(), rgba.into_raw())
        })
        .inspect_err(|e| eprintln!("Could not decode the bundled app icon ({e}); the welcome shows it as an empty square."))
        .ok();
}

/// Sheet's app icon, `size` points square. The artwork keeps the macOS icon grid's margin:
/// the tile itself is [`ICON_TILE`] of it.
fn app_icon(size: f32) -> El {
    let e = el().size(size, size);
    APP_ICON.with(|px| match px {
        Some(px) => e.pixels_fit(px, rune::SurfaceFit::Fit),
        None => e,
    })
}

/// The share of the icon's square its rounded tile fills.
const ICON_TILE: f32 = 0.805;

/// The app icon sitting on the page: a soft contact shadow under its tile and, while `sheen`
/// runs 0..1, a band of light sweeping across it.
fn app_mark(t: &Theme, size: f32, sheen: f32) -> El {
    let tile = size * ICON_TILE;
    let inset = (size - tile) / 2.0;
    let mut e = el().size(size, size)
        .child(el().absolute(inset + tile * 0.12, inset + tile * 0.9).w(tile * 0.76).h(tile * 0.12).radius(tile * 0.06)
            .fill(Color::BLACK.alpha(if t.dark { 0.55 } else { 0.22 })).blur(tile * 0.09))
        .child(app_icon(size).absolute(0.0, 0.0));
    if sheen > 0.0 && sheen < 1.0 {
        let x = -tile * 0.5 + ease(sheen) * tile * 1.6;
        e = e.child(el().absolute(inset, inset).size(tile, tile).clip_rounded(tile * 0.225)
            .child(el().absolute(x, -tile * 0.3).w(tile * 0.22).h(tile * 1.6).rotate(0.35)
                .fill(Color::WHITE.alpha(0.32 * (1.0 - (sheen * 2.0 - 1.0).abs()))).blur(tile * 0.05)));
    }
    e
}

/// A hairline that reads on either theme.
fn hairline(t: &Theme) -> Color {
    t.ink.alpha(if t.dark { 0.09 } else { 0.08 })
}

/// A raised, lit surface for small decorative pieces (an agent's disc): the glass chip's
/// gradient and lift, without being a control.
fn raised(t: &Theme, e: El) -> El {
    let (top, bottom) = if t.dark { (Color::WHITE.alpha(0.13), Color::WHITE.alpha(0.06)) } else { (Color::WHITE, rune::color::hex("#f3f3f1").unwrap_or(Color::WHITE)) };
    let [highlight, contact, ambient] = elevation(t);
    e.fill(bottom).gradient(top, bottom)
        .box_shadow(rune::Shadow { x: 0.0, y: 0.0, blur: 0.0, spread: 0.5, color: if t.dark { Color::WHITE.alpha(0.1) } else { Color::BLACK.alpha(0.12) }, inset: false })
        .box_shadow(highlight).box_shadow(contact).box_shadow(ambient)
}

/// The glossy accent button the pages go on with, as every primary action in the app.
fn go(t: &Theme, key: &str, text: &str, next: impl Fn(&mut App, &mut Tx) + 'static) -> El {
    accent_shell(t, row().key(key.to_owned()).h(36.0).pl(16.0).pr(13.0).gap(8.0).radius(10.0).continuous_corners().items_center())
        .child(label(text.to_owned(), MEDIUM, t.accent_fg))
        .child(icon("arrow-right", 13.0, t.accent_fg))
        .on_press_tx(move |s: &mut App, tx: &mut Tx| next(s, tx))
}

/// The glass chip beside it, to go back a page.
fn back_button(t: &Theme, to: Page, text: &str) -> El {
    chip_shell(t, row().key(format!("welcome/back/{to:?}")).h(36.0).px(15.0).radius(10.0).continuous_corners().items_center())
        .child(label(text.to_owned(), MEDIUM, t.ink))
        .on_press_tx(move |s: &mut App, tx: &mut Tx| s.welcome_page(to, tx))
}

/// A page's title and one line under it.
fn heading(t: &Theme, key: &str, title: &str, sub: &str, size: f32) -> El {
    col().gap(10.0)
        .child(words(title, display(size), t.ink, key, 0.0, 0.05))
        .child(arrive(label(sub.to_owned(), BODY, t.muted_fg), 0.15))
}

pub fn view(s: &App, cx: &mut Cx<App>) -> El {
    let root = el().key("welcome/root").absolute(0.0, 0.0).w_full().h_full().animated_changes();
    let Some(o) = &s.onboarding else { return root };
    // Leaving: the stage goes, and its exit fades it off the file list.
    let Phase::Showing(page) = o.phase else { return root };
    let t = s.theme(cx);
    let (w, h) = cx.window_size();
    let mut stage = el().key("welcome/stage").absolute(0.0, 0.0).w_full().h_full().fill(t.background)
        .transition(Transition::opacity().combined(Transition::blur(10.0)))
        .transition_motion(rune::Curve::tween(0.3, mo::OUT), rune::Curve::tween(LEAVE_SECS as f32 - 0.05, rune::Easing::EASE_IN))
        .on_press(|_: &mut App| {});
    // Nothing more until the first tick, so the stage mounts after the window and animates in.
    if o.opened_at.is_none() {
        return root.child(stage);
    }
    if page == Page::Intro {
        stage = stage.child(intro(&t, w, h, o.elapsed() as f32));
    } else {
        let body = match page {
            Page::Intro | Page::Tour => tour(&t, o, w, h),
            Page::Setup => setup(s, &t, o),
            Page::Welcome => welcome(&t, h),
        }
        .key(format!("welcome/page/{page:?}"))
        .transition(Transition::asymmetric(Transition::opacity(), Transition::opacity().combined(Transition::blur(6.0))))
        .transition_motion(mo::FADE_IN, rune::Curve::tween(0.16, rune::Easing::EASE_IN));
        stage = stage.child(col().w_full().h_full().scroll(rune::ScrollSpec::default()).child(body))
            .child(steps(&t, page, w));
    }
    root.child(stage)
}

/// Where you are: a raised capsule at the top holding the three steps. The current one is the
/// glossy accent slab the buttons wear; steps behind it carry a check. Each one goes there.
fn steps(t: &Theme, page: Page, w: f32) -> El {
    let at = Page::STEPS.iter().position(|p| *p == page).unwrap_or(0);
    let mut track = raised(t, row().h(34.0).padding(3.0).gap(2.0).radius(11.0).continuous_corners().items_center());
    for (i, (p, name)) in Page::STEPS.into_iter().zip(["Tour", "Setup", "Start"]).enumerate() {
        let on = i == at;
        let fg = if on { t.accent_fg } else if i < at { t.ink } else { t.muted_fg };
        let mark = if i < at {
            icon("check", 11.0, fg)
        } else {
            label(format!("{}", i + 1), ty::MONO_XS, if on { t.accent_fg.alpha(0.75) } else { t.muted_fg.alpha(0.7) })
        };
        let seg = row().key(format!("welcome/step/{p:?}")).h(28.0).px(11.0).gap(7.0).radius(8.0).continuous_corners().items_center();
        let seg = if on { gloss(t, t.accent, seg) } else { seg.hover(t.hover).press(t.hover) };
        track = track.child(seg.focusable(true).label(name).felt().press_scale(mo::PRESS).motion(mo::HOVER)
            .child(mark)
            .child(label(name, MEDIUM, fg))
            .on_press_tx(move |s: &mut App, tx: &mut Tx| s.welcome_page(p, tx)));
    }
    row().absolute(0.0, 14.0).w(w).justify_center().child(track)
        .transition(Transition::opacity()).transition_motion(rune::Curve::tween(0.4, mo::OUT), mo::EXIT).enter_delay(0.3)
}

// ---------------------------------------------------------------------------------------
// Intro

/// A keyboard key, as a physical cap: lit on top, edged, and standing on its own depth.
fn keycap(t: &Theme, key: &str) -> El {
    let (top, bottom) = if t.dark { (Color::WHITE.alpha(0.17), Color::WHITE.alpha(0.08)) } else { (Color::WHITE, rune::color::hex("#efeeeb").unwrap_or(Color::WHITE)) };
    row().h(26.0).min_w(26.0).px(7.0).radius(7.0).continuous_corners().items_center().justify_center()
        .fill(bottom).gradient(top, bottom)
        .box_shadow(rune::Shadow { x: 0.0, y: 0.0, blur: 0.0, spread: 0.5, color: if t.dark { Color::WHITE.alpha(0.12) } else { Color::BLACK.alpha(0.14) }, inset: false })
        .box_shadow(rune::Shadow { x: 0.0, y: 1.0, blur: 0.0, spread: 0.0, color: Color::WHITE.alpha(if t.dark { 0.16 } else { 1.0 }), inset: true })
        .box_shadow(rune::Shadow { x: 0.0, y: 2.0, blur: 0.0, spread: 0.0, color: Color::BLACK.alpha(if t.dark { 0.6 } else { 0.16 }), inset: false })
        .box_shadow(rune::Shadow { x: 0.0, y: 5.0, blur: 10.0, spread: -3.0, color: Color::BLACK.alpha(if t.dark { 0.5 } else { 0.18 }), inset: false })
        .child(label(key.to_owned(), MEDIUM, t.ink.alpha(0.85)))
}

/// A shortcut: its keys as caps over what it does.
fn shortcut(t: &Theme, keys: &[&str], what: &str) -> El {
    col().gap(10.0).items_center()
        .child(row().gap(4.0).items_center().children(keys.iter().map(|k| keycap(t, k))))
        .child(label(what.to_owned(), SM, t.muted_fg))
}

/// The intro: the app icon floats in the middle and catches the light now and then, the name
/// rises under it, and pieces of a live canvas drift around it. It waits for Return or a click.
fn intro(t: &Theme, w: f32, h: f32, elapsed: f32) -> El {
    let c = elapsed;
    let lands = Transition::scale(0.82).combined(Transition::blur(12.0)).combined(Transition::opacity()).allow_small_scale();
    let rise = |e: El, delay: f32| {
        e.transition(Transition::offset(0.0, 14.0).combined(Transition::blur(8.0)).combined(Transition::opacity()))
            .transition_motion(rune::Curve::tween(0.65, mo::OUT), mo::EXIT)
            .enter_delay(delay)
    };
    // A sweep of light shortly after it lands, then every six seconds.
    let sheen = ((c - 0.75).max(-1.0) % 6.0) / 0.9;
    let mark = el().child(app_mark(t, 136.0, sheen).offset(0.0, -4.0 * (c * 1.1).sin()).instant_changes())
        .key("welcome/intro/mark")
        .transition(lands).transition_motion(Spring::new(0.7, 0.18), mo::EXIT).enter_delay(0.1);

    let begin = accent_shell(t, row().key("welcome/intro/begin").h(40.0).pl(18.0).pr(8.0).gap(12.0).radius(11.0).continuous_corners().items_center())
        .child(label("Get started", rune::TextStyle { size: 14.0, ..MEDIUM }, t.accent_fg))
        .child(row().h(24.0).px(7.0).radius(6.0).items_center().fill(t.accent_fg.alpha(0.16)).child(label("↵", SM, t.accent_fg)))
        .on_press_tx(|s: &mut App, tx: &mut Tx| s.welcome_begin(tx));

    let mut scene = el().key("welcome/intro").w(w).h(h).on_press_tx(|s: &mut App, tx: &mut Tx| s.welcome_begin(tx));
    // The pieces sit either side of the words, never over them.
    let dx = (w * 0.3).max(300.0);
    let (cx, cy) = (w / 2.0, h / 2.0 - 12.0);
    let pieces: [(f32, f32, El); 6] = [
        (-dx - 30.0, -h * 0.24, css_piece(t)),
        (-dx + 40.0, h * 0.01, cursor_piece(t)),
        (-dx - 10.0, h * 0.24, swatch_piece(t)),
        (dx + 10.0, -h * 0.25, type_piece(t)),
        (dx - 40.0, -h * 0.01, button_piece(t)),
        (dx + 30.0, h * 0.23, comment_piece(t)),
    ];
    for (n, (x, y, piece)) in pieces.into_iter().enumerate() {
        let phase = n as f32 * 1.3;
        let drift = piece.offset(3.0 * (c * 0.5 + phase).cos(), 6.0 * (c * 0.7 + phase).sin()).instant_changes();
        scene = scene.child(el().key(format!("welcome/intro/piece/{n}")).absolute(cx + x - 120.0, cy + y - 50.0).size(240.0, 100.0).center()
            .child(drift)
            .transition(Transition::scale(0.9).combined(Transition::blur(8.0)).combined(Transition::opacity()))
            .transition_motion(rune::Curve::tween(0.8, mo::OUT), mo::EXIT)
            .enter_delay(0.6 + n as f32 * 0.09));
    }
    scene
        .child(col().absolute(0.0, 0.0).w(w).h(h).items_center().justify_center().pb(24.0)
            .child(mark)
            .child(rise(label("Sheet", display(68.0), t.ink).key("welcome/intro/title").mt(24.0), 0.45))
            .child(rise(label("The design canvas made of the real web.", rune::TextStyle { size: 16.0, ..BODY }, t.muted_fg).key("welcome/intro/sub").mt(8.0), 0.65))
            .child(rise(el().key("welcome/intro/begin-wrap").mt(32.0).child(begin), 0.9)))
        .child(arrive(row().absolute(0.0, h - 60.0).w(w).justify_center().gap(7.0).items_center().key("welcome/intro/hint")
            .child(label("Press", SM, t.muted_fg)).child(keycap(t, "↵")).child(label("to begin", SM, t.muted_fg)), 1.3))
        .transition(Transition::asymmetric(Transition::opacity(), Transition::offset(0.0, -16.0).combined(Transition::blur(10.0)).combined(Transition::opacity())))
        .transition_motion(mo::FADE_IN, rune::Curve::tween(0.3, rune::Easing::EASE_IN))
}

/// A rule from a stylesheet, as the CSS panel shows it.
fn css_piece(t: &Theme) -> El {
    solid_sheet(t, col().padding(12.0).gap(4.0), 10.0)
        .child(label(".hero {", ty::MONO_XS, t.ink.alpha(0.85)))
        .child(row().child(label("  border-radius: ", ty::MONO_XS, t.ink.alpha(0.85))).child(label("24px;", ty::MONO_XS, t.accent)))
        .child(row().child(label("  gap: ", ty::MONO_XS, t.ink.alpha(0.85))).child(label("var(--space-4);", ty::MONO_XS, t.accent)))
        .child(label("}", ty::MONO_XS, t.ink.alpha(0.85)))
}

/// An agent's cursor with its name tag, as agents show on the canvas.
fn cursor_piece(t: &Theme) -> El {
    let purple = rune::color::hex("#8b5cf6").unwrap_or(t.accent);
    el().size(150.0, 50.0)
        .child(el().absolute(0.0, 0.0).child(cursor()))
        .child(gloss(t, purple, row().absolute(14.0, 16.0).h(24.0).px(10.0).gap(6.0).radius(12.0).items_center())
            .child(icon("bot", 11.0, Color::WHITE)).child(label("Claude Code", XS, Color::WHITE)))
}

/// A palette of three swatches and the value of the first.
fn swatch_piece(t: &Theme) -> El {
    let colors = ["#2563eb", "#f97316", "#10b981"].map(|h| rune::color::hex(h).unwrap_or(t.accent));
    solid_sheet(t, row().padding(10.0).gap(10.0).items_center(), 12.0)
        .child(row().gap(-6.0).children(colors.map(|c| gloss(t, c, el().size(26.0, 26.0).radius(13.0)).border(2.0, t.card))))
        .child(col().gap(1.0).child(label("Primary", XS, t.muted_fg)).child(label("#2563EB", ty::MONO_XS, t.ink)))
}

/// A text layer: the face at size, and what it is.
fn type_piece(t: &Theme) -> El {
    solid_sheet(t, row().padding(12.0).gap(12.0).items_center(), 12.0)
        .child(label("Aa", display(30.0), t.ink))
        .child(col().gap(1.0).child(label("Stack Sans", SM, t.ink)).child(label("Headline · 500", XS, t.muted_fg)))
}

/// A button selected on the canvas, its handles out.
fn button_piece(t: &Theme) -> El {
    let handle = |x: f32, y: f32| el().absolute(x, y).size(6.0, 6.0).radius(1.5).fill(Color::WHITE).border(1.0, t.accent);
    el().size(132.0, 58.0)
        .child(label("button.cta", XS, t.accent).absolute(4.0, -2.0))
        .child(gloss(t, t.accent, el().absolute(8.0, 18.0).size(116.0, 32.0).radius(16.0).center()).child(label("Subscribe", MEDIUM, t.accent_fg)))
        .child(el().absolute(4.0, 14.0).size(124.0, 40.0).border(1.0, t.accent))
        .child(handle(1.0, 11.0)).child(handle(125.0, 11.0)).child(handle(1.0, 51.0)).child(handle(125.0, 51.0))
}

/// A comment pinned to the page, with its pin.
fn comment_piece(t: &Theme) -> El {
    row().gap(8.0).items_start()
        .child(el().size(24.0, 24.0).radius(12.0).center().fill(t.accent).border(2.0, t.card).child(label("Y", XS, t.accent_fg)))
        .child(solid_sheet(t, col().padding(10.0).gap(2.0), 10.0)
            .child(label("You", XS, t.muted_fg))
            .child(label("Can the hero breathe more?", SM, t.ink)))
}

// ---------------------------------------------------------------------------------------
// Tour

/// A bento card's copy band; its picture fills the rest.
const COPY_H: f32 = 64.0;
/// The tallest a bento row gets.
const ROW_H: f32 = 268.0;
/// The height every picture is drawn for; a shorter row scales its picture down to fit.
const PIC_H: f32 = ROW_H - COPY_H;
/// The tour's height outside the grid: top inset, header, gap and bottom inset.
const TOUR_CHROME: f32 = 196.0;

fn tour(t: &Theme, o: &Onboarding, w: f32, h: f32) -> El {
    let c = o.clock as f32;
    let gw = (w - 128.0).clamp(832.0, 1100.0).round();
    let cw = (gw / 3.0).round();
    let wide = cw * 2.0;
    let rest = gw - wide;
    // The grid takes what the window has left, so the whole tour is in view.
    let rh = ((h - TOUR_CHROME) / 3.0).floor().clamp(150.0, ROW_H);
    let k = pic_scale(rh);
    let ph = PIC_H;

    let header = row().w(gw).items_end().justify_between()
        .child(heading(t, "welcome/tour/title", "Design with the real web.", "Every layer is an element, every style is CSS, and your agents work beside you.", 34.0))
        .child(arrive(go(t, "welcome/next", "Continue", |s, tx| s.welcome_page(Page::Setup, tx)), 0.25));

    let cells: [(f32, f32, f32, &str, &str, El); 7] = [
        (0.0, 0.0, wide, "Real HTML and CSS", "Every layer is a real element. What you draw is what ships.", canvas_pic(t, c)),
        (wide, 0.0, rest, "Your agents, on the canvas", "Claude Code, Codex, Cursor and more.", agents_pic(t, o, c, rest / k, ph)),
        (0.0, rh, cw, "Paste React", "JSX, TSX and Tailwind become layers.", react_pic(t, c)),
        (cw, rh, cw, "Components with props", "Change the main; instances follow.", components_pic(t, c)),
        (wide, rh, rest, "Every version kept", "Save with ⌘S. Branch to try an idea.", history_pic(t, c, rest / k - 48.0)),
        (0.0, rh * 2.0, cw, "Icons and live shaders", "Hugeicons, Lucide and GPU shaders.", assets_pic(t, c)),
        (cw, rh * 2.0, gw - cw, "Comments your agents act on", "Pin a note to any element and an agent makes the change.", comments_pic(t, c)),
    ];
    // One raised sheet with softly rounded outer corners, its cells sharing hairlines.
    const GRID_R: f32 = 14.0;
    let [highlight, contact, ambient] = elevation(t);
    let mut grid = el().key("welcome/grid").w(gw).h(rh * 3.0).radius(GRID_R).continuous_corners().clip_rounded(GRID_R)
        .fill(t.card).border(1.0, hairline(t))
        .box_shadow(highlight).box_shadow(contact).box_shadow(ambient)
        .transition(Transition::offset(0.0, 12.0).combined(Transition::opacity()))
        .transition_motion(rune::Curve::tween(0.5, mo::OUT), mo::EXIT)
        .enter_delay(0.2);
    for (n, (x, y, cell_w, title, sentence, picture)) in cells.into_iter().enumerate() {
        grid = grid.child(tile(t, n, x, y, cell_w, rh, title, sentence, picture));
    }
    let line = hairline(t);
    for y in [rh, rh * 2.0] {
        grid = grid.child(el().absolute(0.0, y).w(gw).h(1.0).fill(line));
    }
    for (x, y) in [(wide, 0.0), (cw, rh), (wide, rh), (cw, rh * 2.0)] {
        grid = grid.child(el().absolute(x, y).w(1.0).h(rh).fill(line));
    }

    col().w_full().items_center().pt(68.0).pb(28.0).gap(28.0)
        .child(header)
        .child(grid)
}

/// How much a row `h` tall scales the pictures drawn for [`PIC_H`].
fn pic_scale(h: f32) -> f32 {
    (h - COPY_H) / PIC_H
}

/// One bento cell: its copy at the top, its picture centred in the rest. The copy comes in,
/// then the picture.
#[allow(clippy::too_many_arguments)]
fn tile(t: &Theme, n: usize, x: f32, y: f32, w: f32, h: f32, title: &str, sentence: &str, picture: El) -> El {
    let at = 0.35 + n as f32 * 0.06;
    el().key(format!("welcome/tile/{n}")).absolute(x, y).w(w).h(h).clip_rounded(0.0)
        .child(col().w_full().h(COPY_H).px(22.0).pt(20.0).gap(3.0)
            .child(label(title.to_owned(), TILE, t.ink))
            .child(label(sentence.to_owned(), SM, t.muted_fg).truncate())
            .key(format!("welcome/tile/{n}/copy"))
            .transition(Transition::offset(0.0, 6.0).combined(Transition::opacity()))
            .transition_motion(rune::Curve::tween(0.4, mo::OUT), mo::EXIT)
            .enter_delay(at))
        // Each picture is drawn at full size and scaled to the room the row has. Pictures step
        // from the frame clock: their changes land as drawn, not chased by springs, so they
        // move at the display's rate.
        .child(el().absolute(0.0, COPY_H).w(w).h(h - COPY_H)
            .child(el().absolute((w - w / pic_scale(h)) / 2.0, (h - COPY_H - PIC_H) / 2.0).w(w / pic_scale(h)).h(PIC_H).scale(pic_scale(h))
                .child(picture).instant_changes())
            .key(format!("welcome/tile/{n}/picture"))
            .transition(Transition::scale(0.98).combined(Transition::blur(6.0)).combined(Transition::opacity()))
            .transition_motion(rune::Curve::tween(0.55, mo::OUT), mo::EXIT)
            .enter_delay(at + 0.1))
}

/// The hero: a canvas pane, a selected button, and its CSS. On a loop the CSS types out,
/// then a cursor drags the button's handle and the padding follows.
fn canvas_pic(t: &Theme, c: f32) -> El {
    let since = c % 11.0;
    let drag = if since > 3.6 { 10.0 * wave(since - 3.6, 2.6) } else { 0.0 };
    let pad = format!("10px {}px;", (18.0 + drag).round());
    let code = [(".cta", String::new()), ("  padding", pad), ("  border-radius", "999px;".to_owned()), ("  background", "var(--accent);".to_owned())];
    let mut left = ((since - 0.5).max(0.0) * 28.0) as usize;
    let mut lines = col().gap(4.0);
    let mut caret = false;
    for (n, (prop, value)) in code.iter().enumerate() {
        let full = if value.is_empty() { format!("{prop} {{") } else { format!("{prop}: {value}") };
        let len = full.chars().count();
        let shown: String = full.chars().take(left).collect();
        let (p, v) = shown.split_once(':').map_or((shown.clone(), String::new()), |(p, v)| (format!("{p}:"), v.to_owned()));
        let live = if n == 1 { (drag / 3.0).min(1.0) } else { 0.0 };
        let mut r = row().h(15.0).items_center()
            .child(label(p, ty::MONO_XS, t.ink.alpha(0.85)))
            .child(label(v, ty::MONO_XS, t.accent).fill(t.accent.alpha(0.14 * live)).radius(3.0));
        if !caret && left <= len {
            caret = true;
            r = r.child(el().w(1.5).h(12.0).ml(1.0).fill(t.accent.alpha(0.4 + 0.6 * wave(c, 1.0))));
        }
        lines = lines.child(r);
        left = left.saturating_sub(len);
    }
    lines = lines.child(label("}", ty::MONO_XS, t.ink.alpha(if left > 0 { 0.85 } else { 0.0 })));
    let bw = 120.0 + drag * 2.0;
    let handle = |x: f32, y: f32| el().absolute(x, y).size(6.0, 6.0).radius(1.5).fill(Color::WHITE).border(1.0, t.accent);
    let mut button = el().size(176.0, 56.0)
        .child(gloss(t, t.accent, el().absolute(8.0, 12.0).size(bw, 32.0).radius(16.0).center()).child(label("Get started", MEDIUM, t.accent_fg)))
        .child(el().absolute(4.0, 8.0).size(bw + 8.0, 40.0).border(1.0, t.accent))
        .child(handle(1.0, 5.0)).child(handle(bw + 9.0, 5.0)).child(handle(1.0, 45.0)).child(handle(bw + 9.0, 45.0))
        .child(label("button.cta", XS, t.accent).absolute(4.0, -12.0));
    if since > 3.2 {
        button = button.child(el().key("welcome/canvas/pointer").absolute(bw + 10.0, 48.0).child(cursor())
            .transition(Transition::offset(14.0, 14.0).combined(Transition::opacity()))
            .transition_motion(Spring::new(0.5, 0.0), mo::EXIT)
            .animated_changes());
    }
    let chip = solid_sheet(t, col().w(232.0).padding(12.0), 10.0).child(lines);
    el().w_full().h_full().px(22.0).pb(22.0)
        .child(el().w_full().h_full().radius(10.0).continuous_corners().fill(t.canvas).border(1.0, hairline(t)).center()
            .child(row().gap(28.0).items_center().child(button).child(chip)))
}

/// Sheet in the middle, the agents in two staggered rows around it, and a signal running out
/// to each in turn; the agent it reaches rings once.
fn agents_pic(t: &Theme, o: &Onboarding, c: f32, w: f32, h: f32) -> El {
    const NODE: f32 = 36.0;
    const HUB: f32 = 60.0;
    let all = sheet_setup::Agent::ALL;
    let n = all.len();
    let top = n.div_ceil(2);
    let bottom = n - top;
    let (span_x, top_y, bottom_y) = (38.0, 30.0, h - 38.0);
    let span = w - span_x * 2.0;
    let pos = |i: usize| {
        if i < top {
            (span_x + span * i as f32 / (top.max(2) - 1) as f32, top_y)
        } else {
            (span_x + span * ((i - top) as f32 + 0.5) / bottom.max(1) as f32, bottom_y)
        }
    };
    let (cx, cy) = (w / 2.0, (top_y + bottom_y) / 2.0);

    const BEAT: f32 = 1.2;
    let k = (c / BEAT) as usize % n;
    let p = (c / BEAT).fract();
    let mut pic = el().w(w).h(h);
    for i in 0..n {
        let (x, y) = pos(i);
        let (dx, dy) = (x - cx, y - cy);
        let len = (dx * dx + dy * dy).sqrt();
        pic = pic.child(el().absolute(cx + dx / 2.0 - len / 2.0, cy + dy / 2.0 - 0.5).w(len).h(1.0)
            .fill(t.ink.alpha(if o.connected[i] { 0.16 } else { 0.07 }))
            .rotate(dy.atan2(dx)));
    }
    // The signal leaves the hub's edge and eases out to the agent's.
    let (kx, ky) = pos(k);
    let (dx, dy) = (kx - cx, ky - cy);
    let len = (dx * dx + dy * dy).sqrt();
    let from = HUB * 0.42 / len;
    let to = 1.0 - NODE * 0.5 / len;
    let along = from + (to - from) * ease(p / 0.55);
    let fade = 1.0 - ((p - 0.55) / 0.1).clamp(0.0, 1.0);
    pic = pic.child(el().absolute(cx + dx * along - 3.0, cy + dy * along - 3.0).size(6.0, 6.0).radius(3.0).fill(t.accent.alpha(fade)));
    for (i, agent) in all.into_iter().enumerate() {
        let (x, y) = pos(i);
        let ring = if i == k { ((p - 0.55) / 0.45).clamp(0.0, 1.0) } else { 0.0 };
        let bump = (ring * std::f32::consts::PI).sin() * (ring < 1.0) as u8 as f32;
        if ring > 0.0 && ring < 1.0 {
            let d = NODE + ease(ring) * 18.0;
            pic = pic.child(el().absolute(x - d / 2.0, y - d / 2.0).size(d, d).radius(d / 2.0).border(1.0, t.accent.alpha(0.5 * (1.0 - ring))));
        }
        let mut node = raised(t, el().absolute(x - NODE / 2.0, y - NODE / 2.0).size(NODE, NODE).radius(NODE / 2.0).center())
            .scale(1.0 + 0.08 * bump)
            .child(agent_logo_color(agent, 16.0, t.ink));
        if o.connected[i] {
            node = node.child(el().absolute(NODE - 10.0, 1.0).size(9.0, 9.0).radius(4.5).fill(t.success).border(2.0, t.card));
        }
        pic = pic.child(node);
    }
    let hub = app_mark(t, HUB, 0.0).absolute(cx - HUB / 2.0, cy - HUB / 2.0);
    pic.child(hub)
}

/// A light running along a short line, left to right.
fn flow(t: &Theme, c: f32) -> El {
    let p = (c * 0.9).fract();
    el().w(26.0).h(8.0)
        .child(el().absolute(0.0, 3.5).w(26.0).h(1.0).fill(t.muted_fg.alpha(0.3)))
        .child(el().absolute(ease(p / 0.8) * 22.0, 2.0).size(4.0, 4.0).radius(2.0).fill(t.accent.alpha(1.0 - ((p - 0.8) / 0.2).clamp(0.0, 1.0))))
}

/// TSX with Tailwind typing out, and the card it becomes.
fn react_pic(t: &Theme, c: f32) -> El {
    let since = c % 8.0;
    let src = ["<div className=", "  \"rounded-xl", "   p-4 shadow\">", "  Pro"];
    let mut budget = ((since - 0.3).max(0.0) * 26.0) as usize;
    let mut lines = col().gap(3.0);
    for (i, line) in src.into_iter().enumerate() {
        let n = line.chars().count();
        let shown: String = line.chars().take(budget).collect();
        lines = lines.child(label(shown, ty::MONO_XS, if i == 1 || i == 2 { t.accent } else { t.ink.alpha(0.85) }).h(14.0));
        budget = budget.saturating_sub(n);
    }
    let chip = solid_sheet(t, col().w(128.0).padding(10.0).gap(6.0), 10.0)
        .child(label("Plan.tsx", XS, t.muted_fg))
        .child(lines);
    let made = since > 2.4;
    let lift = if made { wave(since - 2.4, 2.4) } else { 0.0 };
    let card = col().w(92.0).padding(10.0).gap(3.0).radius(10.0).continuous_corners().fill(Color::WHITE)
        .box_shadow(rune::Shadow { x: 0.0, y: 5.0 + lift * 5.0, blur: 14.0 + lift * 8.0, spread: -5.0, color: Color::BLACK.alpha(0.3), inset: false })
        .offset(0.0, -lift * 3.0)
        .child(label("Pro", rune::TextStyle { size: 13.0, weight: 600.0, ..MEDIUM }, Color::BLACK))
        .child(label("$12 a month", XS, Color::BLACK.alpha(0.55)))
        .child(gloss(t, t.accent, el().mt(6.0).h(18.0).w_full().radius(6.0)));
    let right = if made {
        col().key("welcome/react/out").gap(5.0).items_start()
            .child(row().gap(4.0).items_center().child(icon("component", 10.0, t.component)).child(label("Plan", XS, t.component)))
            .child(card)
            .transition(Transition::scale(0.9).combined(Transition::opacity()).combined(Transition::blur(4.0)))
            .transition_motion(Spring::new(0.45, 0.1), mo::EXIT)
            .animated_changes()
    } else {
        el().key("welcome/react/wait").size(92.0, 90.0)
    };
    col().w_full().h_full().center().pb(10.0).child(row().gap(10.0).items_center().child(chip).child(flow(t, c)).child(right))
}

/// A main component; a change to it ripples out to each instance in turn.
fn components_pic(t: &Theme, c: f32) -> El {
    let p = (c / 2.6).fract();
    let lit = |at: f32| ease((p - at) / 0.18) * (1.0 - ease((p - at - 0.18) / 0.22));
    let button = |text: &str, variant: u8| {
        let base = row().h(26.0).px(11.0).radius(8.0).continuous_corners().items_center();
        match variant {
            0 => gloss(t, t.accent, base).child(label(text.to_owned(), SM, t.accent_fg)),
            1 => chip_look(t, base).child(label(text.to_owned(), SM, t.ink)),
            _ => base.child(label(text.to_owned(), SM, t.ink.alpha(0.8))),
        }
    };
    let pulse = lit(0.0);
    let main = col().gap(5.0).items_center()
        .child(row().gap(4.0).items_center().child(icon("component", 10.0, t.component)).child(label("Button", XS, t.component)))
        .child(el().padding(8.0).border(1.0, t.component).radius(4.0)
            .box_shadow(rune::Shadow { x: 0.0, y: 0.0, blur: 16.0 * pulse, spread: 0.0, color: t.component.alpha(0.5 * pulse), inset: false })
            .child(button("Button", 0)));
    let mut instances = row().gap(8.0).items_end();
    for (i, (text, variant, prop)) in [("Buy now", 0, "primary"), ("Details", 1, "secondary"), ("Later", 2, "ghost")].into_iter().enumerate() {
        let on = lit(0.22 + i as f32 * 0.1);
        instances = instances.child(col().gap(6.0).items_center()
            .child(el().padding(3.0).radius(10.0).border(1.0, t.component.alpha(on * 0.9)).scale(1.0 + on * 0.05)
                .child(button(text, variant)))
            .child(label(prop, ty::MONO_XS, t.muted_fg)));
    }
    col().w_full().h_full().center().gap(14.0).pb(10.0).child(main).child(instances)
}

/// The glass chip's look, for a picture of a secondary button.
fn chip_look(t: &Theme, e: El) -> El {
    let (top, bottom) = if t.dark { (Color::WHITE.alpha(0.13), Color::WHITE.alpha(0.06)) } else { (Color::WHITE, rune::color::hex("#f3f3f1").unwrap_or(Color::WHITE)) };
    e.fill(bottom).gradient(top, bottom)
        .box_shadow(rune::Shadow { x: 0.0, y: 0.0, blur: 0.0, spread: 0.5, color: if t.dark { Color::WHITE.alpha(0.1) } else { Color::BLACK.alpha(0.14) }, inset: false })
        .box_shadow(rune::Shadow { x: 0.0, y: 1.0, blur: 2.0, spread: 0.0, color: Color::BLACK.alpha(if t.dark { 0.35 } else { 0.08 }), inset: false })
}

/// A version line with a branch peeling off it and a playhead gliding along the history and
/// back.
fn history_pic(t: &Theme, c: f32, w: f32) -> El {
    let w = w.min(300.0);
    let y = 70.0;
    let x = |f: f32| 12.0 + f * (w - 24.0);
    let head = x(wave(c, 6.4));
    let dot = |px: f32, py: f32, fill: Color, near: f32| {
        el().absolute(px - 5.0, py - 5.0).size(10.0, 10.0).radius(5.0).fill(fill).border(2.0, t.card)
            .scale(1.0 + 0.45 * ease(near))
    };
    let near = |px: f32| 1.0 - ((head - px).abs() / 16.0).min(1.0);
    let mut b = el().size(w, 110.0)
        .child(el().absolute(x(0.0), y - 0.75).w(x(1.0) - x(0.0)).h(1.5).fill(t.muted_fg.alpha(0.3)))
        .child(el().absolute(x(0.0), y - 0.75).w(head - x(0.0)).h(1.5).fill(t.ink.alpha(0.8)))
        .child(el().absolute(x(1.0 / 3.0) - 0.75, 26.0).w(1.5).h(y - 26.0).fill(t.accent))
        .child(el().absolute(x(1.0 / 3.0), 26.0 - 0.75).w(x(0.8) - x(1.0 / 3.0)).h(1.5).fill(t.accent));
    for (n, name) in ["Start", "Hero", "Pricing", "Ship"].into_iter().enumerate() {
        let px = x(n as f32 / 3.0);
        b = b.child(dot(px, y, t.ink, near(px)))
            .child(label(name, XS, t.muted_fg).absolute(px - 30.0, y + 11.0).w(60.0).align(rune::Align::Center));
    }
    let b = b.child(dot(x(0.56), 26.0, t.accent, 0.0))
        .child(dot(x(0.8), 26.0, t.accent, 0.0))
        .child(row().absolute(x(0.8) - 66.0, 0.0).h(18.0).px(6.0).radius(5.0).items_center().fill(t.accent.alpha(0.14))
            .child(label("Try dark", XS, t.accent)));
    col().w_full().h_full().center().pb(10.0).child(b)
}

/// Icons lighting up as a search finds them, beside a live shader.
fn assets_pic(t: &Theme, c: f32) -> El {
    const CELL: f32 = 34.0;
    let names = ["sparkles", "layers", "image", "pen-tool", "droplet", "send", "comment", "eye", "hand"];
    let lit = ((c * 1.6) as usize * 4) % names.len();
    let mut grid = col().gap(6.0);
    for r in 0..3 {
        let mut line = row().gap(6.0);
        for col_i in 0..3 {
            let n = r * 3 + col_i;
            let on = n == lit;
            let cell = el().size(CELL, CELL).radius(9.0).continuous_corners().center();
            let cell = if on { cell.fill(t.accent.alpha(0.16)).border(1.0, t.accent.alpha(0.6)) } else { raised(t, cell) };
            line = line.child(cell.child(icon(names[n], 15.0, if on { t.accent } else { t.ink.alpha(0.85) })));
        }
        grid = grid.child(line);
    }
    let side = CELL * 3.0 + 12.0;
    let a = t.accent;
    let shader = el().size(side, side).radius(12.0).continuous_corners().clip_rounded(12.0).fill(a.mix(Color::BLACK, 0.6))
        .child(el().absolute(-side * 0.3, -side * 0.3).size(side * 1.6, side * 1.6)
            .conic_gradient([0.5, 0.5], c * 0.6, [(0.0, a), (0.33, a.mix(Color::WHITE, 0.55)), (0.66, a.mix(Color::BLACK, 0.4)), (1.0, a)])
            .blur(18.0))
        .child(el().absolute(side * 0.1, side * 0.1).size(side * 0.8, side * 0.8)
            .radial_gradient([0.5 + 0.2 * (c * 0.9).sin(), 0.5 + 0.2 * (c * 0.7).cos()], side * 0.45, [(0.0, Color::WHITE.alpha(0.55)), (1.0, Color::WHITE.alpha(0.0))])
            .blur(8.0));
    col().w_full().h_full().center().pb(10.0).child(row().gap(14.0).items_center().child(grid).child(shader))
}

/// On a loop: a cursor pins a comment to a heading, an agent replies and the heading turns
/// bold, then a hand-off link is copied.
fn comments_pic(t: &Theme, c: f32) -> El {
    let ph = c % 6.5;
    let bold = ease((ph - 2.6) / 0.35);
    let frame = col().w(220.0).h(124.0).padding(14.0).gap(7.0).radius(8.0).fill(t.canvas).border(1.0, hairline(t))
        .child(el().w(120.0).h(9.0 + 4.0 * bold).radius(3.0).fill(t.ink.alpha(0.6 + 0.35 * bold))
            .border(1.0, t.accent.alpha(ease((ph - 0.9) / 0.2))))
        .child(el().w(170.0).h(5.0).radius(2.5).fill(t.muted_fg.alpha(0.4)))
        .child(el().w(150.0).h(5.0).radius(2.5).fill(t.muted_fg.alpha(0.3)))
        .child(gloss(t, t.accent, el().mt(10.0).w(64.0).h(20.0).radius(6.0)));
    let mut board = el().child(frame);
    let m = ease(ph / 0.9);
    let (px, py) = (40.0 + 80.0 * m, 104.0 - 90.0 * m);
    if ph < 1.4 {
        let press = ((ph - 0.85) / 0.2).clamp(0.0, 1.0);
        board = board.child(el().key("welcome/comments/pointer").absolute(px, py).child(cursor())
            .scale(1.0 - 0.15 * (press * std::f32::consts::PI).sin())
            .transition(Transition::opacity()).transition_motion(mo::FADE_IN, mo::FADE_OUT)
            .animated_changes());
    }
    if ph > 0.95 {
        board = board.child(el().key("welcome/comments/pin").absolute(122.0, -8.0).size(22.0, 22.0).radius(11.0).center().fill(t.accent)
            .border(2.0, t.card).child(label("Y", XS, t.accent_fg))
            .transition(Transition::scale(0.2).combined(Transition::offset(0.0, -10.0)).combined(Transition::opacity()).allow_small_scale())
            .transition_motion(Spring::new(0.4, 0.35), mo::EXIT)
            .animated_changes());
    }
    let mut thread = col().gap(10.0).items_start().w(196.0).h(140.0);
    if ph > 1.3 {
        let mut card = solid_sheet(t, col().key("welcome/comments/thread").w(196.0).padding(10.0).gap(8.0), 10.0)
            .child(col().gap(2.0).child(label("You", XS, t.muted_fg)).child(label("Make the heading bolder", SM, t.ink)));
        if ph > 2.1 {
            let reply = if ph > 2.6 {
                row().gap(5.0).items_center().child(icon("check", 11.0, t.success)).child(label("Done, weight 700", SM, t.ink))
            } else {
                row().gap(3.0).h(16.0).items_center().children((0..3).map(|n| el().size(4.0, 4.0).radius(2.0).fill(t.muted_fg).offset(0.0, -2.0 * wave(c + n as f32 * 0.15, 0.6))))
            };
            card = card.child(el().w_full().h(1.0).fill(t.line))
                .child(col().key("welcome/comments/reply").gap(2.0)
                    .child(row().gap(4.0).items_center().child(icon("bot", 11.0, t.muted_fg)).child(label("Claude Code", XS, t.muted_fg)))
                    .child(reply)
                    .transition(Transition::opacity()).transition_motion(mo::ENTER, mo::EXIT));
        }
        thread = thread.child(card.transition(Transition::offset(0.0, 8.0).combined(Transition::opacity()))
            .transition_motion(Spring::new(0.45, 0.0), mo::EXIT)
            .animated_changes());
    }
    if ph > 3.4 {
        thread = thread.child(chip_look(t, row().key("welcome/comments/link").h(24.0).px(8.0).gap(6.0).radius(7.0).items_center())
            .child(icon("link", 11.0, t.muted_fg)).child(label("Hand-off link copied", XS, t.ink))
            .transition(Transition::offset(0.0, 6.0).combined(Transition::opacity()))
            .transition_motion(Spring::new(0.4, 0.0), mo::EXIT)
            .animated_changes());
    }
    col().w_full().h_full().center().pb(10.0).child(row().gap(22.0).items_start().child(board).child(thread))
}

// ---------------------------------------------------------------------------------------
// Setup

fn setup(s: &App, t: &Theme, o: &Onboarding) -> El {
    const W: f32 = 600.0;
    let section = |n: usize, title: &str, body: El| {
        arrive(col().w(W).gap(12.0).child(label(title.to_owned(), MEDIUM, t.ink)).child(body), 0.18 + n as f32 * 0.07)
    };

    // Appearance: three little windows, the choice ringed.
    let mut looks = row().gap(12.0);
    for (choice, name) in [(ThemeChoice::System, "System"), (ThemeChoice::Light, "Light"), (ThemeChoice::Dark, "Dark")] {
        let on = s.prefs.theme == choice;
        let accent = s.prefs.accent;
        let preview = match choice {
            ThemeChoice::Light => mini_window(&Theme::light().with_accent(accent), 0.0),
            ThemeChoice::Dark => mini_window(&Theme::dark().with_accent(accent), 0.0),
            ThemeChoice::System => el().size(184.0, 112.0)
                .child(el().absolute(0.0, 0.0).size(92.0, 112.0).clip_rounded(0.0).child(mini_window(&Theme::light().with_accent(accent), 0.0)))
                .child(el().absolute(92.0, 0.0).size(92.0, 112.0).clip_rounded(0.0).child(mini_window(&Theme::dark().with_accent(accent), -92.0))),
        };
        let [_, contact, ambient] = elevation(t);
        looks = looks.child(
            col().key(format!("welcome/look/{name}")).gap(8.0).items_center().focusable(true).label(name).felt().press_scale(mo::PRESS).motion(mo::HOVER)
                .child(el().size(192.0, 120.0).radius(12.0).continuous_corners().padding(3.0)
                    .border(2.0, if on { t.accent } else { t.accent.alpha(0.0) }).motion(Spring::new(0.25, 0.0))
                    .child(el().size(184.0, 112.0).radius(9.0).continuous_corners().clip_rounded(9.0).border(1.0, hairline(t))
                        .box_shadow(contact).box_shadow(ambient).child(preview)))
                .child(label(name, SM, if on { t.ink } else { t.muted_fg }))
                .on_press_tx(move |s: &mut App, tx: &mut Tx| s.welcome_theme(choice, tx)),
        );
    }

    // Accent: swatches, the current one ringed.
    let mut swatches = row().gap(10.0).items_center();
    for a in Accent::ALL {
        let on = a == s.prefs.accent;
        swatches = swatches.child(
            el().key(format!("welcome/accent/{}", a.id())).size(30.0, 30.0).radius(15.0).center()
                .border(2.0, if on { t.ink.alpha(0.85) } else { t.ink.alpha(0.0) })
                .focusable(true).label(a.id()).felt().press_scale(0.9).hover_brightness(1.08).motion(mo::HOVER)
                .child(gloss(t, a.swatch(t.dark), el().size(22.0, 22.0).radius(11.0)))
                .on_press_tx(move |s: &mut App, tx: &mut Tx| s.welcome_accent(a, tx)),
        );
    }

    // Agents: a shelf like the Dock. Each agent is an app-icon tile with its name under it; a
    // connected one wears a glossy green check, the rest a + that connects them. The shelf's
    // foot says how many are in and where any other MCP client connects.
    const TILE: f32 = 56.0;
    const SLOT: f32 = 80.0;
    let badge = |key: String, fill: Color, glyph: &'static str, lift: bool| {
        el().key(key).absolute(TILE - 14.0, -6.0).size(20.0, 20.0).radius(10.0).center()
            .child(gloss(t, fill, el().absolute(0.0, 0.0).size(20.0, 20.0).radius(10.0)).border(2.0, t.card))
            .child(icon(glyph, 10.0, Color::WHITE))
            .scale(if lift { 1.12 } else { 1.0 }).scale_motion(Spring::new(0.3, 0.3))
            .transition(Transition::scale(0.4).combined(Transition::opacity()).allow_small_scale())
            .transition_motion(Spring::new(0.4, 0.35), mo::EXIT)
    };
    // Under the pointer a tile lifts a few points, its shadow deepens and its logo comes up to
    // full strength; it settles back on a soft spring.
    let lifted = t.shadow.alpha(if t.dark { 0.6 } else { 0.2 });
    let agent_slot = |i: usize, agent: sheet_setup::Agent| {
        let on = o.connected[i];
        let lift = o.hovered == Some(agent);
        let mut tile = raised(t, el().size(TILE, TILE).radius(15.0).continuous_corners().center())
            .offset(0.0, if lift { -3.0 } else { 0.0 })
            .motion(Spring::new(0.32, 0.12))
            .child(agent_logo_color(agent, 24.0, t.ink).opacity(if on || lift { 1.0 } else { 0.45 })
                .scale(if lift { 1.08 } else { 1.0 }).scale_motion(Spring::new(0.3, 0.25)))
            .child(if on { badge(format!("welcome/agent/{i}/on"), t.success, "check", lift) } else { badge(format!("welcome/agent/{i}/add"), t.accent, "plus", lift) });
        if lift {
            tile = tile.box_shadow(rune::Shadow { x: 0.0, y: 10.0, blur: 18.0, spread: -6.0, color: lifted, inset: false });
        }
        let name = if on || lift { t.ink } else { t.muted_fg };
        let slot = col().key(format!("welcome/agent/{i}")).w(SLOT).gap(9.0).items_center()
            .on_hover_change(move |s: &mut App, over: bool, _: &mut Tx| {
                if let Some(o) = s.onboarding.as_mut() {
                    if over {
                        o.hovered = Some(agent);
                    } else if o.hovered == Some(agent) {
                        o.hovered = None;
                    }
                }
            })
            .child(tile)
            .child(label(agent.label(), XS, name).w(SLOT).align(rune::Align::Center).truncate().motion(mo::HOVER));
        if on {
            slot
        } else {
            slot.focusable(true).label(format!("Connect {}", agent.label())).felt().press_scale(0.94).motion(mo::HOVER)
                .on_press_tx(move |s: &mut App, tx: &mut Tx| s.welcome_connect(agent, tx))
        }
    };
    let total = sheet_setup::Agent::ALL.len();
    let count = o.connected.iter().filter(|c| **c).count();
    let [highlight, contact, ambient] = elevation(t);
    let agents = col().w(W).radius(18.0).continuous_corners().fill(t.card).border(1.0, hairline(t))
        .box_shadow(highlight).box_shadow(contact).box_shadow(ambient)
        .child(row().w_full().px(2.0).pt(22.0).pb(18.0).justify_between()
            .children(sheet_setup::Agent::ALL.into_iter().enumerate().map(|(i, a)| agent_slot(i, a))))
        .child(el().w_full().h(1.0).fill(hairline(t)))
        .child(row().w_full().h(40.0).px(18.0).items_center().justify_between()
            .child(row().gap(7.0).items_center()
                .child(el().size(6.0, 6.0).radius(3.0).fill(if count > 0 { t.success } else { t.muted_fg }))
                .child(label(format!("{count} of {total} connected"), SM, t.muted_fg)))
            .child(row().gap(6.0).items_center()
                .child(label("Any MCP client", SM, t.muted_fg))
                .child(row().h(20.0).px(6.0).radius(5.0).items_center().fill(t.ink.alpha(0.05)).child(label("127.0.0.1:4100", ty::MONO_XS, t.ink.alpha(0.8))))));

    col().w_full().items_center().pt(68.0).pb(28.0).gap(26.0)
        .child(col().w(W).child(heading(t, "welcome/setup/title", "Make it yours.", "Everything here can change later in Settings.", 30.0)))
        .child(section(0, "Appearance", looks))
        .child(section(1, "Accent", swatches))
        .child(section(2, "Agents", agents))
        .child(arrive(row().w(W).items_center().justify_between()
            .child(back_button(t, Page::Tour, "Back"))
            .child(go(t, "welcome/continue", "Continue", |s, tx| s.welcome_page(Page::Welcome, tx))), 0.42))
}

/// A tiny Sheet window in a theme, drawn `dx` across (to show half of one).
fn mini_window(t: &Theme, dx: f32) -> El {
    let lights = [rune::color::hex("#ff5f57"), rune::color::hex("#febc2e"), rune::color::hex("#28c840")];
    el().absolute(dx, 0.0).size(184.0, 112.0).fill(t.background)
        .child(el().absolute(0.0, 0.0).w(48.0).h(112.0).fill(t.surface).padding(8.0)
            .child(col().gap(5.0)
                .child(row().gap(3.0).children(lights.map(|c| el().size(5.0, 5.0).radius(2.5).fill(c.unwrap_or(Color::WHITE)))))
                .child(el().mt(6.0).w(28.0).h(4.0).radius(2.0).fill(t.muted_fg.alpha(0.5)))
                .child(el().w(22.0).h(4.0).radius(2.0).fill(t.accent.alpha(0.8)))
                .child(el().w(26.0).h(4.0).radius(2.0).fill(t.muted_fg.alpha(0.35)))))
        .child(el().absolute(60.0, 14.0).w(112.0).h(84.0).radius(5.0).fill(t.canvas).border(1.0, t.line)
            .child(el().absolute(14.0, 14.0).w(50.0).h(5.0).radius(2.5).fill(t.ink.alpha(0.7)))
            .child(el().absolute(14.0, 26.0).w(70.0).h(4.0).radius(2.0).fill(t.muted_fg.alpha(0.4)))
            .child(gloss(t, t.accent, el().absolute(14.0, 52.0).w(40.0).h(14.0).radius(7.0))))
}

// ---------------------------------------------------------------------------------------
// Welcome

/// The last page: the app icon, a welcome, and the way in.
fn welcome(t: &Theme, h: f32) -> El {
    let mark = app_mark(t, 128.0, 0.0).key("welcome/ready/mark")
        .transition(Transition::scale(0.9).combined(Transition::blur(10.0)).combined(Transition::opacity()))
        .transition_motion(Spring::new(0.6, 0.18), mo::EXIT)
        .enter_delay(0.05);

    // The same height and corners as Back beside it.
    let start = accent_shell(t, row().key("welcome/start").h(36.0).pl(16.0).pr(7.0).gap(10.0).radius(10.0).continuous_corners().items_center())
        .child(label("Start designing", MEDIUM, t.accent_fg))
        .child(row().h(22.0).px(6.0).radius(6.0).items_center().fill(t.accent_fg.alpha(0.16)).child(label("↵", SM, t.accent_fg)))
        .on_press_tx(|s: &mut App, tx: &mut Tx| s.welcome_finish(tx));

    col().w_full().min_h(h).items_center().justify_center().pb(24.0)
        .child(mark.mb(18.0))
        .child(words("Welcome to Sheet.", display(48.0), t.ink, "welcome/ready/title", 0.2, 0.08))
        .child(arrive(label("Start from a blank page, paste some React, or hand a brief to an agent.", BODY, t.muted_fg).mt(14.0), 0.45))
        .child(arrive(row().mt(36.0).gap(10.0).items_center().child(back_button(t, Page::Setup, "Back")).child(start), 0.6))
        .child(arrive(row().mt(64.0).gap(48.0).items_start()
            .child(shortcut(t, &["⌘", "N"], "New design"))
            .child(shortcut(t, &["⌘", "K"], "Every command"))
            .child(shortcut(t, &["⌘", "S"], "Save a version")), 0.8))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn eases_stay_in_range() {
        for i in 0..=20 {
            let x = i as f32 / 10.0 - 0.5;
            assert!((0.0..=1.0).contains(&ease(x)));
            assert!((0.0..=1.0).contains(&wave(x * 3.0, 1.3)));
        }
    }

    #[test]
    fn pages_go_back_in_order() {
        assert_eq!(Page::Tour.back(), None);
        assert_eq!(Page::Setup.back(), Some(Page::Tour));
        assert_eq!(Page::Welcome.back(), Some(Page::Setup));
    }

    #[test]
    fn intro_waits_until_asked_to_begin() {
        let o = Onboarding::new();
        assert!(o.in_intro());
        // However long it has been up, it is still the intro until Return or a click.
        assert!(Onboarding::new().at(Page::Intro, 600.0).in_intro());
        assert!(!Onboarding::new().at(Page::Tour, 0.0).in_intro());
        assert_eq!(Page::Intro.back(), None);
        assert!(!Page::STEPS.contains(&Page::Intro));
    }

    #[test]
    fn pictures_scale_to_the_row() {
        assert!((pic_scale(ROW_H) - 1.0).abs() < 1e-6);
        let short = pic_scale(160.0);
        assert!(short > 0.0 && short < 1.0);
        assert!((short * PIC_H + COPY_H - 160.0).abs() < 1e-3);
    }

    #[test]
    fn stack_sans_is_bundled() {
        assert!(!rune::text::add_font(&include_bytes!("../fonts/StackSansText.ttf")[..]).is_empty());
        assert!(!rune::text::add_font(&include_bytes!("../fonts/StackSansHeadline.ttf")[..]).is_empty());
    }
}

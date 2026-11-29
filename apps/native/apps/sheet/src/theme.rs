//! Sheet's palette, light and dark, as Rune colours. Dark: #1C1C1C ground, #E5E5E5 text,
//! #A1A1A1 subtle text.

use rune::Color;
use rune::TextStyle;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Theme {
    pub dark: bool,
    pub canvas: Color,
    pub dot: Color,
    pub ink: Color,
    pub accent: Color,
    pub accent_fg: Color,
    pub background: Color,
    pub surface: Color,
    pub surface_2: Color,
    pub well: Color,
    pub secondary: Color,
    pub muted_fg: Color,
    pub hover: Color,
    pub border: Color,
    pub line: Color,
    pub edge: Color,
    pub input: Color,
    pub destructive: Color,
    pub selection: Color,
}

fn hex(s: &str) -> Color {
    rune::color::hex(s).unwrap_or(Color::BLACK)
}

impl Theme {
    pub fn light() -> Theme {
        Theme {
            dark: false,
            canvas: hex("#f2f2f0"),
            dot: hex("#d6d6d2"),
            ink: hex("#0d0d0d"),
            accent: hex("#0d0d0d"),
            accent_fg: hex("#ffffff"),
            background: hex("#fafaf9"),
            surface: hex("#ffffff"),
            surface_2: hex("#f6f6f4"),
            well: hex("#ecece9"),
            secondary: hex("#f0f0ee"),
            muted_fg: hex("#77776f"),
            hover: hex("#0d0d0d").alpha(0.055),
            border: hex("#e4e4e0"),
            line: hex("#e4e4e0"),
            edge: hex("#0d0d0d").alpha(0.08),
            input: hex("#d6d6d2"),
            destructive: hex("#d92d20"),
            selection: hex("#2563eb"),
        }
    }

    pub fn dark() -> Theme {
        Theme {
            dark: true,
            canvas: hex("#161616"),
            dot: hex("#2e2e2e"),
            ink: hex("#e5e5e5"),
            accent: hex("#e5e5e5"),
            accent_fg: hex("#1c1c1c"),
            background: hex("#1c1c1c"),
            surface: hex("#1c1c1c"),
            surface_2: hex("#242424"),
            well: hex("#161616"),
            secondary: hex("#262626"),
            muted_fg: hex("#a1a1a1"),
            hover: Color::WHITE.alpha(0.06),
            border: hex("#2e2e2e"),
            line: hex("#2c2c2c"),
            edge: Color::WHITE.alpha(0.09),
            input: hex("#3a3a3a"),
            destructive: hex("#f04438"),
            selection: hex("#4d8dff"),
        }
    }

    pub fn of(dark: bool) -> Theme {
        if dark { Theme::dark() } else { Theme::light() }
    }

    /// The palette with `accent` spent on selection, focus and whatever is live.
    pub fn with_accent(mut self, accent: Accent) -> Theme {
        let (light, dark, dark_ink) = accent.colors();
        self.accent = hex(if self.dark { dark } else { light });
        self.accent_fg = if self.dark { hex(dark_ink) } else { Color::WHITE };
        if accent != Accent::Mono {
            self.selection = self.accent;
        }
        self
    }
}

/// The accent hues on offer, as `@sheet/shell/lib/accent` has them. Mono is the default.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Accent {
    #[default]
    Mono,
    Orange,
    Blue,
    Violet,
    Green,
    Pink,
    Teal,
}

impl Accent {
    pub const ALL: [Accent; 7] = [Accent::Mono, Accent::Orange, Accent::Blue, Accent::Violet, Accent::Green, Accent::Pink, Accent::Teal];

    pub fn id(self) -> &'static str {
        match self {
            Accent::Mono => "mono",
            Accent::Orange => "orange",
            Accent::Blue => "blue",
            Accent::Violet => "violet",
            Accent::Green => "green",
            Accent::Pink => "pink",
            Accent::Teal => "teal",
        }
    }

    pub fn parse(id: &str) -> Option<Accent> {
        Accent::ALL.into_iter().find(|a| a.id() == id)
    }

    /// Light fill, dark fill, and the ink that reads on the dark fill.
    fn colors(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Accent::Mono => ("#0d0d0d", "#e5e5e5", "#1c1c1c"),
            Accent::Orange => ("#f0541a", "#ff6a2b", "#ffffff"),
            Accent::Blue => ("#2563eb", "#4d8dff", "#ffffff"),
            Accent::Violet => ("#7c3aed", "#9a77ff", "#ffffff"),
            Accent::Green => ("#0f9d58", "#1fb86b", "#ffffff"),
            Accent::Pink => ("#db2777", "#f0549b", "#ffffff"),
            Accent::Teal => ("#0d8f86", "#14a89d", "#ffffff"),
        }
    }

    /// The swatch shown in Settings.
    pub fn swatch(self, dark: bool) -> Color {
        let (l, d, _) = self.colors();
        hex(if dark { d } else { l })
    }
}

/// The interface type scale: Geist at -0.15 pt tracking, and Geist Mono where text is code
/// or a key (CSS values, shortcuts, sizes).
pub mod ty {
    use super::TextStyle;
    use rune::Family;
    const UI: Family = Family::Named("Geist, SF Pro Text, Helvetica Neue");
    const CODE: Family = Family::Named("Geist Mono, SF Mono, Menlo");
    const TRACK: f32 = -0.15;
    pub const XS: TextStyle = TextStyle::new(11.0, 400.0).family(UI).tracking(TRACK);
    pub const SM: TextStyle = TextStyle::new(12.0, 400.0).family(UI).tracking(TRACK);
    pub const BODY: TextStyle = TextStyle::new(13.0, 400.0).family(UI).tracking(TRACK);
    pub const MEDIUM: TextStyle = TextStyle::new(13.0, 500.0).family(UI).tracking(TRACK);
    pub const LABEL: TextStyle = TextStyle::new(12.0, 600.0).family(UI).tracking(TRACK);
    pub const TITLE: TextStyle = TextStyle::new(20.0, 600.0).family(UI).tracking(TRACK);
    pub const MONO_XS: TextStyle = TextStyle::new(11.0, 400.0).family(CODE).tracking(TRACK);
    pub const MONO_SM: TextStyle = TextStyle::new(12.0, 400.0).family(CODE).tracking(TRACK);
}

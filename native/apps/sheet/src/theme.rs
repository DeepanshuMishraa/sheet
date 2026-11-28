//! Sheet's palette (`packages/ui/src/tokens.css`), light and dark, as Rune colours.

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
            canvas: hex("#272727"),
            dot: hex("#3d3d3d"),
            ink: hex("#ececea"),
            accent: hex("#ececea"),
            accent_fg: hex("#0d0d0d"),
            background: hex("#212121"),
            surface: hex("#272727"),
            surface_2: hex("#2d2d2d"),
            well: hex("#1b1b1b"),
            secondary: hex("#2e2e2e"),
            muted_fg: hex("#9d9d98"),
            hover: Color::WHITE.alpha(0.06),
            border: hex("#363636"),
            line: hex("#343434"),
            edge: Color::WHITE.alpha(0.09),
            input: hex("#404040"),
            destructive: hex("#f04438"),
            selection: hex("#4d8dff"),
        }
    }

    pub fn of(dark: bool) -> Theme {
        if dark { Theme::dark() } else { Theme::light() }
    }
}

/// The interface type scale, in Sheet's UI stack: Paper Mono, then the system's monospace.
pub mod ty {
    use super::TextStyle;
    use rune::Family;
    const UI: Family = Family::Named("Paper Mono, SF Mono, Menlo");
    pub const XS: TextStyle = TextStyle::new(11.0, 400.0).family(UI);
    pub const SM: TextStyle = TextStyle::new(12.0, 400.0).family(UI);
    pub const BODY: TextStyle = TextStyle::new(13.0, 400.0).family(UI);
    pub const MEDIUM: TextStyle = TextStyle::new(13.0, 500.0).family(UI);
    pub const LABEL: TextStyle = TextStyle::new(12.0, 600.0).family(UI);
    pub const TITLE: TextStyle = TextStyle::new(20.0, 600.0).family(UI);
}

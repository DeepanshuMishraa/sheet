//! The web fonts the TS app self-hosted (Archivo, DM Sans, Fira Code, Geist, Geist Mono, IBM Plex
//! Sans and Mono, Inter, JetBrains Mono, Lora, Manrope, Outfit, Paper Mono, Playfair Display,
//! Roboto Mono, Space Grotesk, Space Mono, Spline Sans Mono), so designs that name them draw in
//! them here, in the editor and in captures alike. Each family ships its latin and latin-ext
//! subsets as TTF (converted from the woff2 files with fontTools); latin registers first.

use std::sync::Once;

const FACES: &[&[u8]] = &[
    include_bytes!("../fonts/archivo-latin.ttf"),
    include_bytes!("../fonts/archivo-latin-ext.ttf"),
    include_bytes!("../fonts/dm-sans-latin.ttf"),
    include_bytes!("../fonts/dm-sans-latin-ext.ttf"),
    include_bytes!("../fonts/fira-code-latin.ttf"),
    include_bytes!("../fonts/fira-code-latin-ext.ttf"),
    include_bytes!("../fonts/geist-mono-latin.ttf"),
    include_bytes!("../fonts/geist-mono-latin-ext.ttf"),
    include_bytes!("../fonts/geist-latin.ttf"),
    include_bytes!("../fonts/geist-latin-ext.ttf"),
    include_bytes!("../fonts/ibm-plex-mono-latin.ttf"),
    include_bytes!("../fonts/ibm-plex-mono-latin-ext.ttf"),
    include_bytes!("../fonts/ibm-plex-sans-latin.ttf"),
    include_bytes!("../fonts/ibm-plex-sans-latin-ext.ttf"),
    include_bytes!("../fonts/inter-latin.ttf"),
    include_bytes!("../fonts/inter-latin-ext.ttf"),
    include_bytes!("../fonts/jetbrains-mono-latin.ttf"),
    include_bytes!("../fonts/jetbrains-mono-latin-ext.ttf"),
    include_bytes!("../fonts/lora-latin.ttf"),
    include_bytes!("../fonts/lora-latin-ext.ttf"),
    include_bytes!("../fonts/manrope-latin.ttf"),
    include_bytes!("../fonts/manrope-latin-ext.ttf"),
    include_bytes!("../fonts/outfit-latin.ttf"),
    include_bytes!("../fonts/outfit-latin-ext.ttf"),
    include_bytes!("../fonts/paper-mono.ttf"),
    include_bytes!("../fonts/playfair-display-latin.ttf"),
    include_bytes!("../fonts/playfair-display-latin-ext.ttf"),
    include_bytes!("../fonts/roboto-mono-latin.ttf"),
    include_bytes!("../fonts/roboto-mono-latin-ext.ttf"),
    include_bytes!("../fonts/space-grotesk-latin.ttf"),
    include_bytes!("../fonts/space-grotesk-latin-ext.ttf"),
    include_bytes!("../fonts/space-mono-latin.ttf"),
    include_bytes!("../fonts/space-mono-latin-ext.ttf"),
    include_bytes!("../fonts/spline-sans-mono-latin.ttf"),
    include_bytes!("../fonts/spline-sans-mono-latin-ext.ttf"),
];

/// Registers every bundled face with Rune's text system, once per process.
pub fn register() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        for face in FACES {
            rune::text::add_font(*face);
        }
    });
}

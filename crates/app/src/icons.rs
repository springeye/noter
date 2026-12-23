//! Editor toolbar icons: minimal 16×16 line/fill SVGs loaded through rune's
//! restricted icon pipeline (`OwnedIcon::from_restricted_svg`, which admits
//! only the plain-geometry subset: `svg`/`g`/`path`/`circle`/`ellipse`/
//! `rect`/`line`/`polyline`/`polygon`; see `rune-core/src/svg_sanitize`).
//!
//! Semantics the kit glyph catalog lacks (bold / italic / strikethrough /
//! inline code / code block / quote / bullet / ordered / task / link /
//! table) get hand-drawn paths here; `currentColor` is the tint that
//! `El::color` applies to `el::icon(...)`. Heading buttons keep pure-ASCII
//! "H1"/"H2" text glyphs (no heading icon in any set; ASCII is tofu-safe).

use std::sync::OnceLock;

use rune::{IconSource, OwnedIcon};

/// Loads one restricted SVG once and hands back a borrowable `IconSource`.
fn owned(name: &'static str, svg: &'static str, cell: &'static OnceLock<OwnedIcon>) -> IconSource {
    let icon = cell.get_or_init(|| {
        OwnedIcon::from_restricted_svg(name, svg)
            .expect("toolbar icon SVG is a static restricted-subset document")
    });
    IconSource::from(icon)
}

// Each icon: a module holding its OnceLock cell + accessor, named once.
macro_rules! icon_module {
    ($mod_name:ident, $svg:literal) => {
        pub(crate) mod $mod_name {
            use std::sync::OnceLock;
            use rune::{IconSource, OwnedIcon};
            // Platform-gated call sites (sync rows are desktop-only) can
            // leave an icon unused on the other target.
            #[cfg_attr(not(desktop), allow(dead_code))]
            static CELL: OnceLock<OwnedIcon> = OnceLock::new();
            #[cfg_attr(not(desktop), allow(dead_code))]
            pub(crate) fn get() -> IconSource {
                super::owned(stringify!($mod_name), $svg, &CELL)
            }
        }
    };
}

icon_module!(bold, "<svg viewBox=\"0 0 16 16\"><path d=\"M4.5 2.5h4.75a2.9 2.9 0 0 1 .6 5.74A2.9 2.9 0 0 1 9.5 14H4.5a.8.8 0 0 1-.8-.8V3.3a.8.8 0 0 1 .8-.8Zm1.2 2v3h3.3a1.5 1.5 0 0 0 0-3Zm0 5v3h3.8a1.5 1.5 0 0 0 0-3Z\" fill=\"currentColor\"/></svg>");
icon_module!(italic, "<svg viewBox=\"0 0 16 16\"><path d=\"M6.5 2.5h6M3.5 13.5h6M9.9 2.5l-3.8 11\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"1.5\" stroke-linecap=\"round\"/></svg>");
icon_module!(strike, "<svg viewBox=\"0 0 16 16\"><path d=\"M3 8h10\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"1.5\" stroke-linecap=\"round\"/><path d=\"M5.5 3.5h5.25a1.75 1.75 0 0 1 0 3.5H8m-2.5 8h5.25a1.75 1.75 0 0 0 1.75-1.75c0-1.5-1-2.25-2.5-2.6\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"1.5\" stroke-linecap=\"round\"/></svg>");
icon_module!(code, "<svg viewBox=\"0 0 16 16\"><path d=\"M5.5 4.5L2 8l3.5 3.5M10.5 4.5L14 8l-3.5 3.5\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"1.5\" stroke-linecap=\"round\" stroke-linejoin=\"round\"/></svg>");
icon_module!(code_block, "<svg viewBox=\"0 0 16 16\"><path d=\"M2.5 3.5h11a1 1 0 0 1 1 1v7a1 1 0 0 1-1 1h-11a1 1 0 0 1-1-1v-7a1 1 0 0 1 1-1Z\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"1.3\"/><path d=\"M6 7L4.5 8.5L6 10M10 7l1.5 1.5L10 10\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"1.3\" stroke-linecap=\"round\" stroke-linejoin=\"round\"/></svg>");
icon_module!(quote, "<svg viewBox=\"0 0 16 16\"><path d=\"M2.5 3v10\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"1.5\" stroke-linecap=\"round\"/><path d=\"M6.5 5.5h7M6.5 8.5h7M6.5 11.5h4.5\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"1.5\" stroke-linecap=\"round\"/></svg>");
icon_module!(bullet, "<svg viewBox=\"0 0 16 16\"><path d=\"M5.5 4h8M5.5 8h8M5.5 12h8\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"1.5\" stroke-linecap=\"round\"/><path d=\"M2 4h.01M2 8h.01M2 12h.01\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"2.2\" stroke-linecap=\"round\"/></svg>");
icon_module!(ordered, "<svg viewBox=\"0 0 16 16\"><path d=\"M6.5 4h7M6.5 8h7M6.5 12h7\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"1.5\" stroke-linecap=\"round\"/><path d=\"M1.5 2.5h1.6v3M1.5 5.5h2.4\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"1.1\" stroke-linecap=\"round\"/><path d=\"M1.5 7.5h2.4l-2.4 3h2.4\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"1.1\" stroke-linecap=\"round\" stroke-linejoin=\"round\"/><path d=\"M1.5 13.5h2.4\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"1.1\" stroke-linecap=\"round\"/></svg>");
icon_module!(task, "<svg viewBox=\"0 0 16 16\"><path d=\"M13 8.5V12a1.5 1.5 0 0 1-1.5 1.5h-7A1.5 1.5 0 0 1 3 12V5a1.5 1.5 0 0 1 1.5-1.5H9\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"1.5\" stroke-linecap=\"round\"/><path d=\"M5.5 7.5L8 10l5.5-5.5\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"1.5\" stroke-linecap=\"round\" stroke-linejoin=\"round\"/></svg>");
icon_module!(link, "<svg viewBox=\"0 0 16 16\"><path d=\"M6.5 9.5l3-3\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"1.5\" stroke-linecap=\"round\"/><path d=\"M8 5l1.2-1.2a2.55 2.55 0 0 1 3.6 3.6L11.6 8.6a2.55 2.55 0 0 1-3.6 0\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"1.5\" stroke-linecap=\"round\"/><path d=\"M8 11l-1.2 1.2a2.55 2.55 0 0 1-3.6-3.6L4.4 7.4a2.55 2.55 0 0 1 3.6 0\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"1.5\" stroke-linecap=\"round\"/></svg>");
icon_module!(table, "<svg viewBox=\"0 0 16 16\"><path d=\"M2.5 3.5h11a1 1 0 0 1 1 1v7a1 1 0 0 1-1 1h-11a1 1 0 0 1-1-1v-7a1 1 0 0 1 1-1Z\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"1.3\"/><path d=\"M1.5 6.5h13M1.5 10h13M6 6.5V12.5M10.5 6.5V12.5\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"1.1\"/></svg>");
icon_module!(hr, "<svg viewBox=\"0 0 16 16\"><path d=\"M2.5 5.5h11M2.5 8h11\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"1.3\" stroke-linecap=\"round\"/><path d=\"M2.5 11.5h11\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"2.4\" stroke-linecap=\"round\"/></svg>");

// Settings-page tab icons (EdgeEver nav semantics: SlidersHorizontal /
// DatabaseBackup→cloud / User / Plug; the kit's KEYBOARD / INFO / SPARKLE /
// CURSOR_TEXT / EYEDROPPER cover the remaining tabs).
icon_module!(sliders, "<svg viewBox=\"0 0 16 16\"><path d=\"M2 4.5h12M2 8h12M2 11.5h12\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"1.3\" stroke-linecap=\"round\"/><circle cx=\"6\" cy=\"4.5\" r=\"1.7\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"1.3\"/><circle cx=\"10\" cy=\"8\" r=\"1.7\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"1.3\"/><circle cx=\"5\" cy=\"11.5\" r=\"1.7\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"1.3\"/></svg>");
icon_module!(cloud, "<svg viewBox=\"0 0 16 16\"><path d=\"M4.5 11.5a3 3 0 1 1 .4-5.97A4 4 0 0 1 12.7 7.2 2.4 2.4 0 0 1 12 11.5Z\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"1.3\" stroke-linejoin=\"round\"/></svg>");
icon_module!(user, "<svg viewBox=\"0 0 16 16\"><circle cx=\"8\" cy=\"5.5\" r=\"2.6\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"1.3\"/><path d=\"M3 13.5a5 5 0 0 1 10 0\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"1.3\" stroke-linecap=\"round\"/></svg>");
icon_module!(plug, "<svg viewBox=\"0 0 16 16\"><path d=\"M5.5 2v3M10.5 2v3M4 5h8v2.2a4 4 0 0 1-8 0Z\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"1.3\" stroke-linejoin=\"round\"/><path d=\"M8 11.3V14\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"1.3\" stroke-linecap=\"round\"/></svg>");

// Settings-page row icons (EdgeEver row semantics: SunMoon / Palette /
// Type / Languages / Layers / RefreshCw / LogOut / KeyRound / Folder /
// Sparkles / Wand2 / IndentIncrease / Check).
icon_module!(sun, "<svg viewBox=\"0 0 16 16\"><circle cx=\"8\" cy=\"8\" r=\"3\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"1.3\"/><path d=\"M8 1.5v2M8 12.5v2M1.5 8h2M12.5 8h2M3.4 3.4l1.4 1.4M11.2 11.2l1.4 1.4M12.6 3.4l-1.4 1.4M4.8 11.2l-1.4 1.4\" stroke=\"currentColor\" stroke-width=\"1.3\" stroke-linecap=\"round\"/></svg>");
icon_module!(palette, "<svg viewBox=\"0 0 16 16\"><path d=\"M8 1.5a6.5 6.5 0 1 0 0 13c1.1 0 1.5-.7 1.5-1.4 0-1.6 1-1.6 2.3-1.6h1A1.7 1.7 0 0 0 14.5 10 6.5 6.5 0 0 0 8 1.5Z\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"1.3\"/><circle cx=\"5\" cy=\"6.5\" r=\"1\" fill=\"currentColor\"/><circle cx=\"8\" cy=\"5\" r=\"1\" fill=\"currentColor\"/><circle cx=\"11\" cy=\"6.5\" r=\"1\" fill=\"currentColor\"/></svg>");
icon_module!(type_icon, "<svg viewBox=\"0 0 16 16\"><path d=\"M3 4V2.5h10V4M8 2.5v11M5.5 13.5h5\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"1.3\" stroke-linecap=\"round\" stroke-linejoin=\"round\"/></svg>");
icon_module!(globe, "<svg viewBox=\"0 0 16 16\"><circle cx=\"8\" cy=\"8\" r=\"6\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"1.3\"/><path d=\"M2 8h12M8 2c-3.5 3.8-3.5 8.2 0 12M8 2c3.5 3.8 3.5 8.2 0 12\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"1.1\"/></svg>");
icon_module!(layers, "<svg viewBox=\"0 0 16 16\"><path d=\"M8 2l6 3-6 3-6-3 6-3Z\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"1.3\" stroke-linejoin=\"round\"/><path d=\"M2 8.5l6 3 6-3M2 11.5l6 3 6-3\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"1.3\" stroke-linejoin=\"round\"/></svg>");
icon_module!(refresh, "<svg viewBox=\"0 0 16 16\"><path d=\"M13.5 8a5.5 5.5 0 1 1-1.6-3.9M13.5 1.5v3h-3\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"1.3\" stroke-linecap=\"round\" stroke-linejoin=\"round\"/></svg>");
icon_module!(logout, "<svg viewBox=\"0 0 16 16\"><path d=\"M6.5 2.5h-3a1 1 0 0 0-1 1v9a1 1 0 0 0 1 1h3M10 5l3 3-3 3M13 8H6\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"1.3\" stroke-linecap=\"round\" stroke-linejoin=\"round\"/></svg>");
icon_module!(key, "<svg viewBox=\"0 0 16 16\"><circle cx=\"5\" cy=\"8\" r=\"2.6\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"1.3\"/><path d=\"M7.6 8h6.4M11.5 8v2.5M13.5 8v2\" stroke=\"currentColor\" stroke-width=\"1.3\" stroke-linecap=\"round\"/></svg>");
icon_module!(folder, "<svg viewBox=\"0 0 16 16\"><path d=\"M1.5 4a1 1 0 0 1 1-1h3.4l1.6 1.8h6a1 1 0 0 1 1 1V12a1 1 0 0 1-1 1h-11a1 1 0 0 1-1-1V4Z\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"1.3\" stroke-linejoin=\"round\"/></svg>");
icon_module!(sparkle, "<svg viewBox=\"0 0 16 16\"><path d=\"M8 1.5l1.5 4 4 1.5-4 1.5L8 12.5 6.5 8.5l-4-1.5 4-1.5L8 1.5Z\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"1.2\" stroke-linejoin=\"round\"/></svg>");
icon_module!(wand, "<svg viewBox=\"0 0 16 16\"><path d=\"M3 13L11 5M12.5 1.5l.5 1.5 1.5.5-1.5.5-.5 1.5-.5-1.5L10.5 3.5l1.5-.5.5-1.5ZM9 2.5l.3.9.9.3-.9.3-.3.9-.3-.9-.9-.3.9-.3.3-.9Z\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"1.2\" stroke-linecap=\"round\" stroke-linejoin=\"round\"/></svg>");
icon_module!(indent, "<svg viewBox=\"0 0 16 16\"><path d=\"M2.5 3.5h11M2.5 8h6M2.5 12.5h11\" stroke=\"currentColor\" stroke-width=\"1.3\" stroke-linecap=\"round\"/><path d=\"M9.5 5.5l2 2.5-2 2.5\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"1.3\" stroke-linecap=\"round\" stroke-linejoin=\"round\"/></svg>");
icon_module!(check, "<svg viewBox=\"0 0 16 16\"><path d=\"M3 8.5l3.2 3.2L13 5\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"1.5\" stroke-linecap=\"round\" stroke-linejoin=\"round\"/></svg>");

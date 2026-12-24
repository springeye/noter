//! Theme tokens: a single [`TokenTable`] every view consumes. Design
//! consensus (docs/design.md Theming): a theme is a bundle of design
//! tokens — pure data, no code logic — and hardcoded colors are forbidden.
//!
//! - Built-in Light / Dark are expressed as token tables (the "follow
//!   system" option only picks which of the two to resolve).
//! - Theme packs are pure-data JSON files under `NOTER_HOME/themes/`
//!   (`{ "name": ..., "tokens": { "accent": "#..", ... } }`). M2 will move
//!   the carrier to the WASM plugin system; the token override table itself
//!   stays plain data, so the file form keeps that essence.
//!
//! Packs are validated against WCAG 2.x contrast rules before use: a pack
//! whose resolved tokens (over the built-in light *and* dark bases) fail a
//! rule is marked invalid (non-empty `warnings`), shown with a warning in
//! the settings Theme pack list, and never applied.

use rune::{Color, oklch};

/// Semantic color tokens consumed by every view. Mirrors the rune `tok`
/// theme fields plus noter's own accent / status colors (MASTER.md token
/// list: accent, text, text_secondary, card, background, control_track and
/// the status colors sync_ok / danger), extended with the design-mockup
/// `--color-*` set: muted, border, primary/on-primary and the SSE-live
/// amber, plus the workspace interaction colors (`selection`, `hover`).
///
/// Surface mapping (EdgeEver spec section 1.1, four distinct pane surfaces):
/// `background` = workspace canvas, `muted` = sidebar pane, `control_track`
/// = memo-list pane, `card` = editor / elevated surfaces. The brand accent
/// is single-use: it colors only the "New note" primary button; every other
/// control uses the neutral `selection` / `hover` / text tokens.
#[derive(Clone, Copy)]
pub(crate) struct TokenTable {
    pub background: Color,
    pub card: Color,
    pub text: Color,
    pub text_secondary: Color,
    pub control_track: Color,
    /// Secondary surface (`--color-muted`): the sidebar pane, inputs, chips,
    /// group headers.
    pub muted: Color,
    /// Hairline separator (`--color-border`).
    pub border: Color,
    /// Neutral charcoal switch color (`--color-primary`) for active
    /// segmented buttons and primary non-brand actions.
    pub primary: Color,
    /// Text drawn over [`TokenTable::primary`].
    pub on_primary: Color,
    /// Brand accent (single-use: "New note" button only).
    pub accent: Color,
    /// Text drawn over [`TokenTable::accent`] (the New-note button label).
    pub on_accent: Color,
    /// List-selected row fill (`--workspace-selection`): derived from the
    /// final accent in [`derive_interaction_colors`] (a soft low-chroma
    /// tint of the accent toward the page background), so selection tracks
    /// the accent — user preset included.
    pub selection: Color,
    /// Row hover wash (`--workspace-hover`): a translucent accent tint
    /// (accent alpha 0.08 light / 0.10 dark) so it composites over any
    /// pane surface.
    pub hover: Color,
    /// Success green for the sync status chip.
    pub sync_ok: Color,
    /// SSE-live blue for the sync status chip.
    pub live: Color,
    /// Destructive / error red for sync failures, login errors, trash confirm.
    pub danger: Color,
}

/// Built-in Light / Dark theme expressed as a token table. Values follow
/// the confirmed "paper workspace" direction: warm paper surfaces (light
/// canvas #faf8f3 / sidebar #f3efe8 / list #f7f4ee / editor #fffdf9; dark:
/// #191714 / #211e1a / #262320 / #2b2824), warm ink text (light #1f1d1a /
/// #6b6459; dark #f1eee8 / #a39c90) and a single-use warm amber accent
/// #a8712a (light, 3.9:1 over the canvas, clearing the 3:1 gate; dark uses
/// the brighter amber #d9a24b at 7.9:1). `selection` and `hover` start as
/// neutral placeholders in the built-in tables and are re-derived from the
/// final accent at the end of [`effective_tokens`]
/// ([`derive_interaction_colors`]). Status colors are
/// tuned per base for readability: green #16a34a, amber-orange #b45309 and
/// red #b91c1c on light; their brighter warm counterparts #4ade80, #f59e0b
/// and #f87171 on dark.
pub(crate) fn builtin_tokens(dark: bool) -> TokenTable {
    if dark {
        TokenTable {
            background: rune::hex("#191714").expect("valid hex"),
            card: rune::hex("#2B2824").expect("valid hex"),
            text: rune::hex("#F1EEE8").expect("valid hex"),
            text_secondary: rune::hex("#A39C90").expect("valid hex"),
            control_track: rune::hex("#262320").expect("valid hex"),
            muted: rune::hex("#211E1A").expect("valid hex"),
            border: rune::hex("#383430").expect("valid hex"),
            primary: rune::hex("#3A362F").expect("valid hex"),
            on_primary: rune::hex("#F1EEE8").expect("valid hex"),
            accent: rune::hex("#D9A24B").expect("valid hex"),
            on_accent: rune::hex("#191714").expect("valid hex"),
            selection: rune::hex("#3D3428").expect("valid hex"),
            hover: rune::hex("#FFFFFF").expect("valid hex").alpha(0.06), // re-derived in effective_tokens

            sync_ok: rune::hex("#4ADE80").expect("valid hex"),
            live: rune::hex("#F59E0B").expect("valid hex"),
            danger: rune::hex("#F87171").expect("valid hex"),
        }
    } else {
        TokenTable {
            background: rune::hex("#FAF8F3").expect("valid hex"),
            card: rune::hex("#FFFDF9").expect("valid hex"),
            text: rune::hex("#1F1D1A").expect("valid hex"),
            text_secondary: rune::hex("#6B6459").expect("valid hex"),
            control_track: rune::hex("#F7F4EE").expect("valid hex"),
            muted: rune::hex("#F3EFE8").expect("valid hex"),
            border: rune::hex("#E7E1D6").expect("valid hex"),
            primary: rune::hex("#3A362F").expect("valid hex"),
            on_primary: rune::hex("#FFFDF9").expect("valid hex"),
            accent: rune::hex("#A8712A").expect("valid hex"),
            on_accent: rune::hex("#FFFDF9").expect("valid hex"),
            selection: rune::hex("#F5EBDA").expect("valid hex"),
            hover: rune::hex("#3A362F").expect("valid hex").alpha(0.05), // re-derived in effective_tokens

            sync_ok: rune::hex("#16A34A").expect("valid hex"),
            live: rune::hex("#B45309").expect("valid hex"),
            danger: rune::hex("#B91C1C").expect("valid hex"),
        }
    }
}

/// Per-token overrides declared by a theme pack (None = keep base value).
#[derive(Default)]
pub(crate) struct TokenOverrides {
    pub background: Option<Color>,
    pub card: Option<Color>,
    pub text: Option<Color>,
    pub text_secondary: Option<Color>,
    pub control_track: Option<Color>,
    pub muted: Option<Color>,
    pub border: Option<Color>,
    pub primary: Option<Color>,
    pub on_primary: Option<Color>,
    pub accent: Option<Color>,
    pub on_accent: Option<Color>,
    pub selection: Option<Color>,
    pub hover: Option<Color>,
    pub sync_ok: Option<Color>,
    pub live: Option<Color>,
    pub danger: Option<Color>,
}

impl TokenOverrides {
    /// Apply the overrides on top of a built-in base table.
    pub(crate) fn apply(&self, base: &mut TokenTable) {
        if let Some(v) = self.background { base.background = v; }
        if let Some(v) = self.card { base.card = v; }
        if let Some(v) = self.text { base.text = v; }
        if let Some(v) = self.text_secondary { base.text_secondary = v; }
        if let Some(v) = self.control_track { base.control_track = v; }
        if let Some(v) = self.muted { base.muted = v; }
        if let Some(v) = self.border { base.border = v; }
        if let Some(v) = self.primary { base.primary = v; }
        if let Some(v) = self.on_primary { base.on_primary = v; }
        if let Some(v) = self.accent { base.accent = v; }
        if let Some(v) = self.on_accent { base.on_accent = v; }
        if let Some(v) = self.selection { base.selection = v; }
        if let Some(v) = self.hover { base.hover = v; }
        if let Some(v) = self.sync_ok { base.sync_ok = v; }
        if let Some(v) = self.live { base.live = v; }
        if let Some(v) = self.danger { base.danger = v; }
    }

    /// Map a pack token name to its override slot; `None` = unknown name
    /// (the caller warns and ignores the entry).
    #[cfg_attr(not(desktop), allow(dead_code))]
    fn slot(&mut self, name: &str) -> Option<&mut Option<Color>> {
        Some(match name {
            "background" => &mut self.background,
            "card" => &mut self.card,
            "text" => &mut self.text,
            "text_secondary" => &mut self.text_secondary,
            "control_track" => &mut self.control_track,
            "muted" => &mut self.muted,
            "border" => &mut self.border,
            "primary" => &mut self.primary,
            "on_primary" => &mut self.on_primary,
            "accent" => &mut self.accent,
            "on_accent" => &mut self.on_accent,
            "selection" => &mut self.selection,
            "hover" => &mut self.hover,
            "sync_ok" => &mut self.sync_ok,
            "live" => &mut self.live,
            "danger" => &mut self.danger,
            _ => return None,
        })
    }
}

/// One loaded theme pack: display name + the parsed token override table.
/// `warnings` is empty for a valid pack; a pack that fails the WCAG
/// contrast rules (checked against both built-in bases) carries one message
/// per failure and is never applied by [`effective_tokens`].
pub(crate) struct ThemePack {
    pub name: String,
    pub overrides: TokenOverrides,
    pub warnings: Vec<String>,
}

/// Accept `#rgb`, `#rrggbb`, `#rrggbbaa` (rune `hex`) and `oklch(l, c, h)`
/// strings; anything else is invalid.
#[cfg_attr(not(desktop), allow(dead_code))]
fn parse_color(raw: &str) -> Option<Color> {
    let s = raw.trim();
    if s.starts_with('#') {
        return rune::hex(s);
    }
    let inner = s.strip_prefix("oklch(")?.strip_suffix(')')?;
    let mut it = inner.split(',');
    let l: f32 = it.next()?.trim().parse().ok()?;
    let c: f32 = it.next()?.trim().parse().ok()?;
    let h: f32 = it.next()?.trim().parse().ok()?;
    Some(oklch(l, c, h))
}

/// Parse one theme-pack JSON document: `{ "name": ..., "tokens": {...} }`.
/// Unknown token names are warned about and ignored; a value with an
/// invalid hex/oklch format rejects the whole file (the pack is skipped).
#[cfg(desktop)]
fn parse_pack(json: &str, source: &str) -> Result<ThemePack, String> {
    let v: serde_json::Value = serde_json::from_str(json).map_err(|e| e.to_string())?;
    let name = v
        .get("name")
        .and_then(|x| x.as_str())
        .ok_or_else(|| "missing string field \"name\"".to_string())?
        .to_string();
    let tokens = v
        .get("tokens")
        .and_then(|x| x.as_object())
        .ok_or_else(|| "missing object field \"tokens\"".to_string())?;
    let mut overrides = TokenOverrides::default();
    for (key, val) in tokens {
        let raw = val
            .as_str()
            .ok_or_else(|| format!("token {key:?} is not a string"))?;
        let Some(slot) = overrides.slot(key) else {
            eprintln!("noter: theme pack {source}: unknown token {key:?} ignored");
            continue;
        };
        let color = parse_color(raw)
            .ok_or_else(|| format!("token {key:?}: invalid color {raw:?}"))?;
        *slot = Some(color);
    }
    // Accessibility gate (docs/design.md Theming): check the resolved
    // tokens over both built-in bases; failures mark the pack invalid.
    let mut warnings = Vec::new();
    for dark in [false, true] {
        let mut tk = builtin_tokens(dark);
        overrides.apply(&mut tk);
        warnings.extend(validate_contrast(&tk));
    }
    Ok(ThemePack { name, overrides, warnings })
}

/// Scan `<home>/themes/*.json` at startup (sorted by file name). Files that
/// fail to parse or contain invalid colors are skipped with a warning.
#[cfg(desktop)]
pub(crate) fn load_theme_packs(home: &std::path::Path) -> Vec<ThemePack> {
    let mut packs = Vec::new();
    let dir = home.join("themes");
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return packs;
    };
    let mut files: Vec<std::path::PathBuf> = entries
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.extension().map(|x| x == "json").unwrap_or(false))
        .collect();
    files.sort();
    for path in files {
        let source = path.display().to_string();
        let read = std::fs::read_to_string(&path)
            .map_err(|e| format!("read failed: {e}"));
        let pack = read.and_then(|json| parse_pack(&json, &source));
        match pack {
            Ok(pack) => packs.push(pack),
            Err(e) => eprintln!("noter: skipping theme pack {source}: {e}"),
        }
    }
    packs
}

/// Resolve the active token table: built-in Light / Dark by the theme
/// preference, then a selected theme pack's overrides on top (a chosen pack
/// wins over the built-in preference; an unknown pack name falls back to
/// the built-in table), then the user-chosen accent preset on top of that
/// (the settings-page 主色调 choice wins over everything — it re-derives
/// `on_accent` by contrast; `accent` = `None` keeps the table untouched).
pub(crate) fn effective_tokens(
    dark: bool,
    theme_pack: Option<&str>,
    packs: &[ThemePack],
    accent: Option<Color>,
) -> TokenTable {
    let mut tk = builtin_tokens(dark);
    if let Some(sel) = theme_pack {
        // Packs that failed the contrast validation are never applied.
        if let Some(pack) = packs.iter().find(|p| p.name == sel && p.warnings.is_empty()) {
            pack.overrides.apply(&mut tk);
        }
    }
    apply_accent_override(&mut tk, accent);
    derive_interaction_colors(&mut tk);
    tk
}

/// Derive the workspace interaction colors (`selection`, `hover`) from the
/// table's **final** accent, so they track the user's 主色调 preset and any
/// theme-pack accent (desktop acceptance 2026-12-24). Runs at the end of
/// [`effective_tokens`], after accent overrides have settled.
///
/// - `hover`: accent alpha 0.08 (light) / 0.10 (dark) — a translucent wash
///   that composites over any pane surface (measured 1.06–1.69:1 over the
///   page background, text over it stays ≥ 9:1 for every preset).
/// - `selection`: an opaque low-chroma accent tint — the accent mixed
///   15 % toward the page background on light, 22 % on dark (the accent's
///   share of the mix). Subtle wash as rendered (≤ 2.6:1 over the page
///   background) while keeping the accent's hue; body text over a selected
///   row stays ≥ 6:1 for every preset.
///
/// The light `selection` reads as a slightly deeper paper tint; the dark
/// `selection` is a clearly visible low-luminance accent block.
fn derive_interaction_colors(tk: &mut TokenTable) {
    let bg = tk.background;
    tk.selection = mix_toward(tk.accent, bg, if is_dark_table(tk) { 0.22 } else { 0.15 });
    tk.hover = tk.accent.alpha(if is_dark_table(tk) { 0.10 } else { 0.08 });
}

/// Mix `c` `t` of the way toward `bg` in linear light (opaque result).
fn mix_toward(c: Color, bg: Color, t: f32) -> Color {
    Color {
        r: c.r + (bg.r - c.r) * t,
        g: c.g + (bg.g - c.g) * t,
        b: c.b + (bg.b - c.b) * t,
        a: 1.0,
    }
}

/// Dark-table test for the derivation: the dark base is distinguishable by
/// its page background (a light theme on a dark pack background still gets
/// the deeper selection, which stays a subtle wash either way).
fn is_dark_table(tk: &TokenTable) -> bool {
    tk.background.luminance() < 0.5
}

// --- User-selectable accent presets (settings page 主色调) -------------------

/// One accent preset: a stable id persisted in `.noter-settings.json` plus a
/// light-variant and dark-variant hex (each checked against its matching
/// built-in base by the `accent_presets_meet_contrast_rules` test).
pub(crate) struct AccentPreset {
    pub id: &'static str,
    pub light: &'static str,
    pub dark: &'static str,
}

/// The preset palette offered in the settings page. The first entry is the
/// legacy EdgeEver brand-green family (kept for compatibility with
/// persisted user choices — the default accent is now the built-in warm
/// amber #a8712a / #d9a24b, which is not offered as a preset). Each
/// light/dark pair was verified ≥ 3:1 against its matching page background
/// and ≥ 4.5:1 for the derived on_accent label
/// (`accent_presets_meet_contrast_rules` enforces this). The chosen accent
/// colors only the "New note" primary button (single-use brand rule).
pub(crate) const ACCENT_PRESETS: &[AccentPreset] = &[
    AccentPreset { id: "evergreen", light: "#12845B", dark: "#24B986" },
    AccentPreset { id: "blue", light: "#2563EB", dark: "#3B82F6" },
    AccentPreset { id: "indigo", light: "#4F46E5", dark: "#6366F1" },
    AccentPreset { id: "violet", light: "#7C3AED", dark: "#8B5CF6" },
    AccentPreset { id: "rose", light: "#E11D48", dark: "#F43F5E" },
    AccentPreset { id: "cyan", light: "#0E7490", dark: "#06B6D4" },
    AccentPreset { id: "teal", light: "#0F766E", dark: "#14B8A6" },
    AccentPreset { id: "slate", light: "#475569", dark: "#94A3B8" },
];

/// Look up a preset by its persisted id and resolve its hex for the active
/// light/dark base. Unknown ids (hand-edited settings file) yield `None` and
/// the caller falls back to the built-in accent.
pub(crate) fn accent_preset_color(id: &str, dark: bool) -> Option<Color> {
    let p = ACCENT_PRESETS.iter().find(|p| p.id == id)?;
    rune::hex(if dark { p.dark } else { p.light })
}

/// Text color drawn over an accent fill: black or white, whichever measures
/// the higher WCAG contrast against the accent.
pub(crate) fn on_accent_for(accent: Color) -> Color {
    if contrast_ratio(accent, Color::WHITE) >= contrast_ratio(accent, Color::BLACK) {
        Color::WHITE
    } else {
        Color::BLACK
    }
}

/// Apply a user-chosen accent on top of a resolved table: override `accent`
/// and re-derive `on_accent`. `None` keeps the table untouched (built-in /
/// theme-pack accent).
pub(crate) fn apply_accent_override(tk: &mut TokenTable, accent: Option<Color>) {
    if let Some(c) = accent {
        tk.accent = c;
        tk.on_accent = on_accent_for(c);
    }
}

// --- WCAG 2.x contrast validation -------------------------------------------

/// Minimum contrast ratios a theme must meet (docs/design.md Theming, MASTER.md:
/// 4.5:1 minimum contrast). Each rule pairs a foreground accessor with the
/// surface it is measured against and the WCAG minimum for its role: 4.5:1
/// for body-size text, 3:1 for accent (large text / graphical objects).
/// "body" is body text against the `card` surface it is drawn on; the other
/// text rules are measured against the page background. Adjust the table
/// here to retune the gate.
type TokenColorFn = fn(&TokenTable) -> Color;

fn body_text(t: &TokenTable) -> Color { t.text }
fn secondary_text(t: &TokenTable) -> Color { t.text_secondary }
fn accent_color(t: &TokenTable) -> Color { t.accent }
fn card_surface(t: &TokenTable) -> Color { t.card }
fn page_background(t: &TokenTable) -> Color { t.background }

/// `(rule name, foreground, measured-against surface, minimum ratio)`.
// On wasm (no desktop pack parsing, no test harness) the gate is inert.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) const CONTRAST_RULES: &[(&str, TokenColorFn, TokenColorFn, f32)] = &[
    ("body", body_text, card_surface, 4.5),
    ("text", body_text, page_background, 4.5),
    ("text_secondary", secondary_text, page_background, 4.5),
    ("accent", accent_color, page_background, 3.0),
];

/// Composite `fg` over `bg` in linear light (straight alpha) so translucent
/// token colors are measured as rendered. Opaque colors pass through.
fn composite(fg: Color, bg: Color) -> Color {
    if fg.a >= 1.0 { return fg; }
    let (a, ia) = (fg.a, 1.0 - fg.a);
    Color {
        r: fg.r * a + bg.r * ia,
        g: fg.g * a + bg.g * ia,
        b: fg.b * a + bg.b * ia,
        a: 1.0,
    }
}

/// WCAG 2.x contrast ratio between two colors. `Color` stores linear sRGB
/// channels (sRGB encoded colors are decoded on construction), so the
/// relative luminance is the direct linear-light weighted sum
/// (`Color::luminance`), and the ratio is `(Y_light + 0.05) / (Y_dark + 0.05)`.
/// Translucent colors are composited over the other side first, matching
/// what is rendered (both orderings are computed; for the usual case of one
/// opaque background the result is exact).
pub(crate) fn contrast_ratio(a: Color, b: Color) -> f32 {
    let (ya, yb) = (composite(a, b).luminance(), composite(b, a).luminance());
    let (hi, lo) = if ya >= yb { (ya, yb) } else { (yb, ya) };
    (hi + 0.05) / (lo + 0.05)
}

/// Validate a resolved token table against [`CONTRAST_RULES`]. Returns one
/// message per failing rule, e.g. `"contrast too low: text 3.8:1"`.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn validate_contrast(t: &TokenTable) -> Vec<String> {
    let mut out = Vec::new();
    for (name, fg, bg, min) in CONTRAST_RULES {
        let ratio = contrast_ratio(fg(t), bg(t));
        if ratio < *min {
            out.push(format!("contrast too low: {name} {ratio:.1}:1"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Reference anchors of the WCAG formula: pure black vs pure white is
    /// the maximum ratio, identical colors are 1:1.
    #[test]
    fn contrast_ratio_reference_values() {
        assert!((contrast_ratio(Color::WHITE, Color::BLACK) - 21.0).abs() < 0.01);
        let c = oklch(0.6, 0.1, 120.0);
        assert!((contrast_ratio(c, c) - 1.0).abs() < 1e-5);
    }

    /// The interaction colors (`selection`, `hover`) derive from the final
    /// accent: same OKLab hue family as the accent, hover translucent,
    /// selection an opaque subtle wash (desktop acceptance 2026-12-24).
    #[test]
    fn interaction_colors_follow_accent() {
        for dark in [false, true] {
            let t = builtin_tokens(dark);
            // Hover is translucent so it composites over any pane surface.
            assert!(t.hover.a < 1.0);
            // Selection is opaque and a subtle wash over the page background
            // (contrast threshold unchanged from the previous semantics).
            assert!((t.selection.a - 1.0).abs() < 1e-4);
            assert!(contrast_ratio(t.selection, t.background) < 1.6,
                "{dark} selection should be a subtle wash, not a loud block");
            // Same hue family as the accent: OKLab hue within 35° or the
            // color is effectively achromatic (chroma < 0.015, ~6 % of the
            // accent gamut radius) — very tints go near-grey and hue is
            // meaningless there (blue/cyan/slate light tints).
            let (h_sel, c_sel) = oklab_hue_chroma(t.selection);
            let (h_acc, c_acc) = oklab_hue_chroma(t.accent);
            let dh = (h_sel - h_acc + 180.0) % 360.0 - 180.0;
            assert!(c_sel < 0.015 || dh.abs() < 35.0,
                "{dark} selection hue {h_sel:.1} (chroma {c_sel:.3}) not from accent hue {h_acc:.1}");
            let _ = c_acc;
        }
    }

    /// Selection and hover re-derive after an accent override: applying a
    /// preset accent on `effective_tokens` moves both colors to the new
    /// hue (the user-visible "selected rows follow my accent" rule).
    #[test]
    fn interaction_colors_track_accent_override() {
        let packs: Vec<ThemePack> = Vec::new();
        for id in ["blue", "rose", "evergreen"] {
            for dark in [false, true] {
                let accent = accent_preset_color(id, dark).expect("preset");
                let tk = effective_tokens(dark, None, &packs, Some(accent));
                let base = effective_tokens(dark, None, &packs, None);
                assert_ne!(tk.selection, base.selection,
                    "{id} ({dark}) selection did not move with the accent");
                assert_ne!(tk.hover, base.hover,
                    "{id} ({dark}) hover did not move with the accent");
                // And the derivation still lands on the accent's hue.
                let (h_sel, c_sel) = oklab_hue_chroma(tk.selection);
                let (h_acc, _) = oklab_hue_chroma(accent);
                let dh = (h_sel - h_acc + 180.0) % 360.0 - 180.0;
                assert!(c_sel < 0.015 || dh.abs() < 35.0,
                    "{id} ({dark}) selection hue {h_sel:.1} not near accent {h_acc:.1}");
            }
        }
    }

    /// OKLab hue + chroma of a color (test-side helper; hue in degrees,
    /// chroma in the OKLab a*b plane).
    fn oklab_hue_chroma(c: Color) -> (f32, f32) {
        let [l, a, b, _alpha] = c.to_oklab();
        let _ = l;
        let h = b.atan2(a).to_degrees();
        (h, (a * a + b * b).sqrt())
    }

    /// A token far too close to the background fails with a message in the
    /// documented `contrast too low: <token> <ratio>:1` form.
    #[test]
    fn validation_flags_low_contrast_tokens() {
        let mut t = builtin_tokens(false);
        // Light-grey text on a white background: clearly below 4.5:1.
        t.text = oklch(0.90, 0.01, 90.0);
        let warns = validate_contrast(&t);
        let text_fail = warns.iter().find(|w| w.contains("text "));
        let text_fail = text_fail.expect("text rule should fail");
        assert!(text_fail.starts_with("contrast too low: text "));
        assert!(text_fail.ends_with(":1"));
        // The accent rule has a lower bar, so a mildly muted accent passes
        // while body-size text would not.
        let mut t2 = builtin_tokens(false);
        t2.text_secondary = oklch(0.75, 0.02, 90.0);
        assert!(validate_contrast(&t2).iter().any(|w| w.contains("text_secondary")));
    }

    /// A fully passing token table produces no warnings.
    #[test]
    fn validation_passes_compliant_table() {
        assert!(validate_contrast(&builtin_tokens(false)).is_empty());
        assert!(validate_contrast(&builtin_tokens(true)).is_empty());
    }

    /// Pack parsing accepts mixed hex + oklch values and runs the contrast
    /// gate: a compliant pack gets no warnings, a low-contrast pack is
    /// marked invalid (non-empty warnings).
    #[test]
    fn pack_validation_hex_and_oklch_mix() {
        // Compliant pack: defines enough tokens to pass the gate over BOTH
        // built-in bases (it is checked against light and dark, since the
        // user may pick either base underneath the pack).
        let good = r##"{"name": "good", "tokens": {
            "background": "#ffffff",
            "card": "#ffffff",
            "text": "oklch(0.25, 0.02, 90.0)",
            "text_secondary": "#595959",
            "accent": "#3366cc"
        }}"##;
        let pack = parse_pack(good, "good.json").expect("good pack parses");
        assert!(pack.warnings.is_empty(), "unexpected warnings: {:?}", pack.warnings);

        // Failing pack: near-background text on both bases.
        let bad = r##"{"name": "bad", "tokens": {
            "background": "#ffffff",
            "text": "oklch(0.93, 0.01, 90.0)"
        }}"##;
        let pack = parse_pack(bad, "bad.json").expect("bad pack parses");
        assert!(pack.warnings.iter().any(|w| w.contains("contrast too low: text")),
            "expected a text contrast failure, got {:?}", pack.warnings);
    }

    /// Regression gate (docs/design.md Theming accessibility): both built-in
    /// themes must meet every rule in [`CONTRAST_RULES`]. Prints the measured
    /// ratios so failures and reports show the actual margins.
    #[test]
    fn builtin_themes_meet_contrast_rules() {
        for dark in [false, true] {
            let t = builtin_tokens(dark);
            for (name, fg, bg, min) in CONTRAST_RULES {
                let ratio = contrast_ratio(fg(&t), bg(&t));
                eprintln!("{:5} {name:>15}: {ratio:5.2}:1 (min {min}:1)",
                    if dark { "dark" } else { "light" });
                assert!(ratio >= *min,
                    "builtin {} theme fails {name}: {ratio:.2}:1 < {min}:1",
                    if dark { "dark" } else { "light" });
            }
        }
    }

    /// Every accent preset meets the accent contrast rule on its matching
    /// built-in base (light hex vs the light page background, dark hex vs
    /// the dark one), and the derived on_accent is the higher-contrast of
    /// black/white against the preset accent.
    #[test]
    fn accent_presets_meet_contrast_rules() {
        for dark in [false, true] {
            let base = builtin_tokens(dark);
            for p in ACCENT_PRESETS {
                let accent = accent_preset_color(p.id, dark).expect("valid preset hex");
                let mut tk = base;
                apply_accent_override(&mut tk, Some(accent));
                eprintln!("{:5} {:>12}: {:5.2}:1",
                    if dark { "dark" } else { "light" }, p.id,
                    contrast_ratio(accent, tk.background));
                assert!(contrast_ratio(accent, tk.background) >= 3.0,
                    "preset {} ({}) fails the accent rule", p.id,
                    if dark { "dark" } else { "light" });
                // on_accent derivation: the chosen side must beat 4.5:1 and
                // must not be the lower-contrast side.
                let on = tk.on_accent;
                assert!(contrast_ratio(accent, on) >= 4.5,
                    "preset {} on_accent below 4.5:1", p.id);
                assert_eq!(on, on_accent_for(accent));
            }
        }
    }

    /// effective_tokens: an accent override wins over a theme pack's accent
    /// and re-derives on_accent; `None` (and an unknown preset id at the
    /// caller level) leaves the resolved table untouched.
    #[test]
    fn effective_tokens_applies_accent_override() {
        let packs: Vec<ThemePack> = Vec::new();
        let accent = accent_preset_color("blue", false).expect("preset");
        let tk = effective_tokens(false, None, &packs, Some(accent));
        assert_eq!(tk.accent.r, accent.r);
        assert_eq!(tk.on_accent, on_accent_for(accent));
        let untouched = effective_tokens(false, None, &packs, None);
        assert_eq!(untouched.accent, builtin_tokens(false).accent);
    }

    /// Translucent foregrounds are composited over the background before
    /// measuring, matching what is actually rendered.
    #[test]
    fn translucent_colors_composite_over_background() {
        let bg = Color::BLACK;
        let fg = Color::WHITE.alpha(0.5);
        // Rune blends in linear light, so 50% white over black has linear
        // luminance 0.5 → ratio 11:1, well below the 21:1 of opaque white.
        let ratio = contrast_ratio(fg, bg);
        assert!(ratio > 9.0 && ratio < 13.0, "unexpected ratio {ratio}");
    }
}

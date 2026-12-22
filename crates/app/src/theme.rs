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
//! Contrast / accessibility validation of pack colors is out of scope this
//! milestone (noted in design.md's M2 plugin requirements).

use rune::{Color, oklch};

/// Semantic color tokens consumed by every view. Mirrors the rune `tok`
/// theme fields plus noter's own accent / status colors (MASTER.md token
/// list: accent, text, text_secondary, card, background, control_track and
/// the status colors sync_ok / danger).
#[derive(Clone, Copy)]
pub(crate) struct TokenTable {
    pub background: Color,
    pub card: Color,
    pub text: Color,
    pub text_secondary: Color,
    pub control_track: Color,
    pub accent: Color,
    /// Success green for the sync status chip.
    pub sync_ok: Color,
    /// Destructive / error red for sync failures, login errors, trash confirm.
    pub danger: Color,
}

/// Accent from the design mockup (`--color-accent`), light / dark.
fn accent(dark: bool) -> Color {
    if dark { oklch(0.802, 0.161, 86.0) } else { oklch(0.666, 0.157, 58.0) }
}

/// Built-in Light / Dark theme expressed as a token table (values unchanged
/// from the previous inline constants).
pub(crate) fn builtin_tokens(dark: bool) -> TokenTable {
    let t = rune::tok::theme(dark);
    TokenTable {
        background: t.bg,
        card: t.card,
        text: t.text,
        text_secondary: t.text_secondary,
        control_track: t.control_track,
        accent: accent(dark),
        sync_ok: oklch(0.72, 0.17, 150.0),
        danger: oklch(0.62, 0.19, 25.0),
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
    pub accent: Option<Color>,
    pub sync_ok: Option<Color>,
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
        if let Some(v) = self.accent { base.accent = v; }
        if let Some(v) = self.sync_ok { base.sync_ok = v; }
        if let Some(v) = self.danger { base.danger = v; }
    }

    /// Map a pack token name to its override slot; `None` = unknown name
    /// (the caller warns and ignores the entry).
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    fn slot(&mut self, name: &str) -> Option<&mut Option<Color>> {
        Some(match name {
            "background" => &mut self.background,
            "card" => &mut self.card,
            "text" => &mut self.text,
            "text_secondary" => &mut self.text_secondary,
            "control_track" => &mut self.control_track,
            "accent" => &mut self.accent,
            "sync_ok" => &mut self.sync_ok,
            "danger" => &mut self.danger,
            _ => return None,
        })
    }
}

/// One loaded theme pack: display name + the parsed token override table.
pub(crate) struct ThemePack {
    pub name: String,
    pub overrides: TokenOverrides,
}

/// Accept `#rgb`, `#rrggbb`, `#rrggbbaa` (rune `hex`) and `oklch(l, c, h)`
/// strings; anything else is invalid.
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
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
#[cfg(not(target_arch = "wasm32"))]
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
    Ok(ThemePack { name, overrides })
}

/// Scan `<home>/themes/*.json` at startup (sorted by file name). Files that
/// fail to parse or contain invalid colors are skipped with a warning.
#[cfg(not(target_arch = "wasm32"))]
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
/// the built-in table).
pub(crate) fn effective_tokens(
    dark: bool,
    theme_pack: Option<&str>,
    packs: &[ThemePack],
) -> TokenTable {
    let mut tk = builtin_tokens(dark);
    if let Some(sel) = theme_pack {
        if let Some(pack) = packs.iter().find(|p| p.name == sel) {
            pack.overrides.apply(&mut tk);
        }
    }
    tk
}

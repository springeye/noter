//! Route C pseudo-WYSIWYG: live Markdown decorations over the plain source editor.
//!
//! The source `text_input` stays the single source of truth: this layer computes
//! display-only decorations ([`El::spans`], [`El::conceal`], [`El::line_fills`])
//! from the note text on every view build and paints them over the field. The
//! authored string is never mutated, so export, sync and the debounced writer
//! keep seeing the exact Markdown source — Route C's source-fidelity guarantee,
//! asserted in the tests below.
//!
//! Marker characters are concealed only on lines away from the caret; the
//! caret's line always shows raw Markdown (Notion-style) so editing stays
//! predictable. Concealed bytes keep their offsets: caret motion and hit-testing
//! step over them, while copy/cut/undo still operate on the full text
//! (`El::conceal` semantics in `.verify/rune/crates/rune-el/src/el/text/spans.rs`).
//!
//! Performance: Rune does not expose the field's visible-line viewport to apps,
//! so the scan covers the whole document. It is one linear byte pass with no
//! allocation beyond the decoration vectors; a 1000-line document is exercised
//! in the tests. Phase 2 adds [`Cache`]: when neither the text fingerprint nor
//! the caret layout changed since the last view build, the previous result is
//! reused instead of rescanning. Splitting into a per-changed-line incremental
//! pass was considered and skipped — the full scan is a single linear pass and
//! the cache already absorbs the common "idle note, caret moved within one
//! line" rebuilds; revisit only if profiling shows a need.
//!
//! Not in this spike (Phase 2): in-place checkbox toggling. `text_input` exposes
//! no per-range click handler (`El::on_link` needs `Link` spans, which the
//! editable field does not take), so task lines are toggled with the Ctrl+L
//! shortcut or through the Tasks view. Task prefixes are styled away from the
//! caret (dash concealed, `[ ]`/`[x]` reads as a checkbox); rune offers no
//! strikethrough on editable-field spans, so done lines are muted instead.

use rune::{Caret, Color, LineFill, Span};

use crate::theme::TokenTable;

/// Display-only decorations for the editor field (byte offsets into the note text).
pub struct Decorations {
    pub spans: Vec<Span>,
    /// Marker byte ranges hidden from display; the underlying text is untouched.
    pub conceal: Vec<std::ops::Range<usize>>,
    pub fills: Vec<LineFill>,
}

/// Colors derived from the active theme tokens.
struct Palette {
    heading: Color,
    marker: Color,
    code_text: Color,
    code_bg: Color,
    link: Color,
    done: Color,
    quote_bar: Color,
}

fn palette(tk: &TokenTable) -> Palette {
    Palette {
        // EdgeEver editor palette (batch A): headings stay neutral charcoal
        // (the spec's editor uses slate-900 for headings), links use the
        // muted slate-500 tone, and the quote bar is a neutral slate. The
        // brand green is single-use on the New-note button, so no editor
        // decoration derives from `accent` anymore.
        heading: tk.text,
        marker: tk.text_secondary,
        code_text: tk.text,
        code_bg: tk.control_track.mix(tk.text, 0.10),
        link: tk.text_secondary,
        done: tk.text_secondary,
        quote_bar: tk.text_secondary.alpha(0.55),
    }
}

/// ATX heading content font sizes by marker run length (`#` → 20px,
/// `##` → 17px, `###`+ → 15px). Rendered line-height behavior is verified
/// visually in the GUI; correctness here is covered by unit tests.
fn heading_size(run: usize) -> f32 {
    match run {
        1 => 20.0,
        2 => 17.0,
        _ => 15.0,
    }
}

/// Key identifying an exact decoration result: the text content fingerprint
/// (Rune's `TextEdit::text_fingerprint().1`, a hash of the content bytes —
/// used instead of `content_revision` because the wasm edit stub always
/// reports revision 0) plus the caret layout, since moving the caret changes
/// which lines conceal their markers. `theme` is a caller-chosen discriminator
/// that must change whenever the palette can change (theme switch).
type CacheKey = (u64, Vec<(usize, usize)>, u64);

/// Memoizes the last decoration computation (Phase 2 incremental parsing).
///
/// Held by the app `State` in a `RefCell`; `decorations_cached` reuses the
/// stored result whenever the key matches, avoiding a full rescan on every
/// view build of an unchanged note.
pub struct Cache {
    key: Option<CacheKey>,
    deco: Decorations,
    /// Times a lookup was served from the cache (test observability).
    pub hits: usize,
}

impl Cache {
    pub fn empty() -> Cache {
        Cache { key: None, deco: Decorations { spans: Vec::new(), conceal: Vec::new(), fills: Vec::new() }, hits: 0 }
    }
}

/// Cached variant of [`decorations`]: on a cache hit the stored decorations
/// are cloned back; otherwise the full scan runs and the result is stored.
pub fn decorations_cached(
    text: &str,
    carets: &[Caret],
    theme_key: u64,
    fingerprint: u64,
    tk: &TokenTable,
    cache: &mut Cache,
) -> Decorations {
    let caret_key: Vec<(usize, usize)> = carets.iter().map(|c| (c.anchor, c.focus)).collect();
    let key: CacheKey = (fingerprint, caret_key, theme_key);
    if cache.key.as_ref() == Some(&key) {
        cache.hits += 1;
        return clone_decorations(&cache.deco);
    }
    let deco = decorations(text, carets, tk);
    cache.key = Some(key);
    cache.deco = clone_decorations(&deco);
    deco
}

fn clone_decorations(d: &Decorations) -> Decorations {
    Decorations { spans: d.spans.clone(), conceal: d.conceal.clone(), fills: d.fills.clone() }
}

/// Scan the whole document and build the editor decorations.
///
/// `carets` are the field's active carets/selections (`TextEdit::carets()`):
/// any line a caret or selection touches keeps its Markdown markers visible.
pub fn decorations(text: &str, carets: &[Caret], tk: &TokenTable) -> Decorations {
    let p = palette(tk);
    let mut d = Decorations { spans: Vec::new(), conceal: Vec::new(), fills: Vec::new() };
    let mut offset = 0usize;
    let mut in_fence = false;
    for line in text.split('\n') {
        let start = offset;
        let end = start + line.len();
        let last_line = end + 1 >= text.len();
        offset = end + 1; // past the '\n' byte (past EOF on the last line)
        let caret_line = carets.iter().any(|c| {
            let (a, b) = (c.anchor.min(c.focus), c.anchor.max(c.focus));
            if a == b {
                // Collapsed caret: belongs to the line holding its byte; the
                // very end of the document counts as the last line.
                a >= start && (a < end || (last_line && a == end))
            } else {
                a < end && b > start
            }
        });
        decorate_line(line, start, caret_line, &mut in_fence, &p, &mut d);
    }
    d
}

fn decorate_line(
    line: &str,
    base: usize,
    caret_line: bool,
    in_fence: &mut bool,
    p: &Palette,
    d: &mut Decorations,
) {
    let b = line.as_bytes();
    let len = b.len();
    let lead = b.iter().take_while(|&&c| c == b' ' || c == b'\t').count();
    let t = &b[lead..];

    // Fenced code blocks: the fence line folds away (marker only) and the
    // interior gets a full-width background fill + monospace spans.
    if t.starts_with(b"```") || t.starts_with(b"~~~") {
        *in_fence = !*in_fence;
        let marker_len = t.iter().take_while(|&&c| c == t[0]).count();
        if !caret_line && marker_len >= 3 {
            d.conceal.push(base + lead..base + lead + marker_len);
        }
        if lead + marker_len < len {
            d.spans.push(
                Span::new(base + lead + marker_len, base + len).mono().color(p.marker),
            );
        }
        return;
    }
    if *in_fence {
        if len > 0 {
            d.spans.push(Span::new(base, base + len).mono().color(p.code_text));
        }
        d.fills.push(LineFill::new(base, base + len).bg(p.code_bg));
        return;
    }

    // ATX heading: neutral charcoal marker and content, content semibold and
    // scaled by level (h1 20px, h2 17px, h3+ 15px).
    if t.first() == Some(&b'#') {
        let run = t.iter().take_while(|&&c| c == b'#').count();
        if run <= 6 && (run == t.len() || t[run] == b' ') {
            let marker_end = if run == t.len() { len } else { lead + run + 1 };
            let size = heading_size(run);
            d.spans.push(
                Span::new(base + lead, base + lead + run).bold().size(size).color(p.heading),
            );
            if lead + run < len {
                d.spans.push(
                    Span::new(base + lead + run, base + len).weight(600.0).size(size).color(p.heading),
                );
            }
            if !caret_line {
                d.conceal.push(base + lead..base + marker_end);
            } else {
                d.spans.push(Span::new(base + lead, base + marker_end).color(p.marker));
            }
            return;
        }
    }

    // Block quote: neutral slate left bar over the line, muted `>` marker.
    if t.first() == Some(&b'>') {
        d.spans.push(Span::new(base + lead, base + lead + 1).color(p.marker));
        d.fills.push(LineFill::new(base, base + len).left_bar(2.0, p.quote_bar));
        scan_inline(line, base, lead + 1, caret_line, p, d);
        return;
    }

    // Task list item: `- [ ]` / `- [x]` prefix. Away from the caret the
    // `- ` dash is concealed so the remaining `[ ]` / `[x]` reads as a
    // checkbox glyph, tinted (open → neutral charcoal, done → green); a
    // done line's content is muted in place of a strikethrough (rune has no
    // strikethrough decoration on `text_input` spans). On the caret's line
    // the raw markers stay visible so the syntax remains editable.
    if lead + 5 <= len && matches!(t[0], b'-' | b'*' | b'+') && t[1] == b' '
        && t[2] == b'[' && matches!(t[3], b' ' | b'x' | b'X') && t[4] == b']'
    {
        let done = t[3] != b' ';
        let check_color = if done { p.done } else { p.heading };
        if caret_line {
            d.spans.push(Span::new(base + lead, base + lead + 5).bold().color(check_color));
        } else {
            // Conceal the `- ` dash (marker bytes only; offsets preserved).
            d.conceal.push(base + lead..base + lead + 2);
            d.spans.push(Span::new(base + lead + 2, base + lead + 5).bold().color(check_color));
            if done {
                // Done content muted (no strikethrough on editable fields).
                d.spans.push(Span::new(base + lead + 5, base + len).color(p.marker));
            }
        }
        scan_inline(line, base, lead + 5, caret_line, p, d);
        return;
    }

    // Plain bullet / numbered list marker: muted, content styled inline.
    if lead + 2 <= len && matches!(t[0], b'-' | b'*' | b'+') && t[1] == b' ' {
        d.spans.push(Span::new(base + lead, base + lead + 1).color(p.marker));
        scan_inline(line, base, lead + 2, caret_line, p, d);
        return;
    }
    let mut digits = 0;
    while lead + digits < len && b[lead + digits].is_ascii_digit() {
        digits += 1;
    }
    if digits > 0 && lead + digits + 2 <= len && b[lead + digits] == b'.' && b[lead + digits + 1] == b' ' {
        d.spans.push(Span::new(base + lead, base + lead + digits + 1).color(p.marker));
        scan_inline(line, base, lead + digits + 2, caret_line, p, d);
        return;
    }

    scan_inline(line, base, lead, caret_line, p, d);
}

/// Inline emphasis / code / link styling within one line, starting at `from`.
///
/// Delimiter characters (`**`, `*`, `` ` ``) are concealed on lines without the
/// caret and faintly tinted on the caret's line; inner content gets the style.
fn scan_inline(
    line: &str,
    base: usize,
    from: usize,
    caret_line: bool,
    p: &Palette,
    d: &mut Decorations,
) {
    let b = line.as_bytes();
    let n = b.len();
    let mut i = from;
    while i < n {
        match b[i] {
            b'`' => {
                if let Some(j) = find_byte(b, i + 1, b'`') {
                    if j > i + 1 {
                        d.spans.push(
                            Span::new(base + i + 1, base + j).mono().color(p.code_text)
                                .bg(p.code_bg, 2.0),
                        );
                        delimiters(i, i + 1, j, j + 1, base, caret_line, p, d);
                        i = j + 1;
                        continue;
                    }
                }
                i += 1;
            }
            b'*' if i + 1 < n && b[i + 1] == b'*' => {
                if let Some(j) = find_sub(b, i + 2, b"**") {
                    if j > i + 2 && b[i + 2] != b' ' {
                        d.spans.push(Span::new(base + i + 2, base + j).bold());
                        delimiters(i, i + 2, j, j + 2, base, caret_line, p, d);
                        i = j + 2;
                        continue;
                    }
                }
                i += 2;
            }
            b'*' => {
                if let Some(j) = find_byte(b, i + 1, b'*') {
                    if j > i + 1 && b[i + 1] != b' ' && b[j - 1] != b' ' {
                        d.spans.push(Span::new(base + i + 1, base + j).italic());
                        delimiters(i, i + 1, j, j + 1, base, caret_line, p, d);
                        i = j + 1;
                        continue;
                    }
                }
                i += 1;
            }
            b'[' => {
                // [text](url) fully on one line: text in the muted slate link
                // tone, url muted.
                if let Some(cb) = find_byte(b, i + 1, b']') {
                    if cb + 1 < n && b[cb + 1] == b'(' {
                        if let Some(cp) = find_byte(b, cb + 2, b')') {
                            d.spans.push(Span::new(base + i + 1, base + cb).color(p.link));
                            d.spans.push(Span::new(base + cb + 2, base + cp).color(p.marker));
                            i = cp + 1;
                            continue;
                        }
                    }
                }
                i += 1;
            }
            _ => i += 1,
        }
    }
}

/// Handle one emphasis delimiter pair: conceal both markers away from the
/// caret, faintly tint them on the caret's line.
fn delimiters(
    a0: usize,
    a1: usize,
    b0: usize,
    b1: usize,
    base: usize,
    caret_line: bool,
    p: &Palette,
    d: &mut Decorations,
) {
    if caret_line {
        d.spans.push(Span::new(base + a0, base + a1).color(p.marker));
        d.spans.push(Span::new(base + b0, base + b1).color(p.marker));
    } else {
        d.conceal.push(base + a0..base + a1);
        d.conceal.push(base + b0..base + b1);
    }
}

fn find_byte(b: &[u8], from: usize, needle: u8) -> Option<usize> {
    if from >= b.len() {
        return None;
    }
    b[from..].iter().position(|&c| c == needle).map(|p| p + from)
}

/// Find a 2-byte needle (only `**` today) at or after `from`.
fn find_sub(b: &[u8], from: usize, needle: &[u8]) -> Option<usize> {
    let mut i = from;
    while i + needle.len() <= b.len() {
        if &b[i..i + needle.len()] == needle {
            return Some(i);
        }
        i += 1;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::TextEdit;

    const DOC: &str = "# Title

Some **bold** and *italic* and `code` text.

- [ ] open task
- [x] done task

```rust
fn main() {}
```

> quoted line

See [docs](https://example.com) here.
";

    fn deco(text: &str, carets: &[Caret]) -> Decorations {
        decorations(text, carets, &crate::theme::builtin_tokens(false))
    }

    /// Source fidelity: decorations are pure metadata over the text; the
    /// `TextEdit` (what export/sync/writer see) is byte-identical afterwards.
    #[test]
    fn decorations_never_mutate_the_source_text() {
        let edit = TextEdit::new(DOC);
        let before = edit.text.clone();
        let d = deco(&edit.text, &edit.carets());
        assert_eq!(edit.text, before);
        assert_eq!(edit.text, DOC);
        // Every conceal range must point at marker bytes only (never content).
        for r in &d.conceal {
            for c in DOC[r.start..r.end].bytes() {
                assert!(matches!(c, b'#' | b'*' | b'`' | b'~' | b' ' | b'-' | b'+'),
                    "concealed content byte {c:?}");
            }
        }
    }

    /// Notion-style reveal: with the caret on the bold line, that line keeps
    /// its markers visible (no conceal inside its byte range) while the
    /// content still gets the bold span.
    #[test]
    fn caret_line_keeps_its_markers_visible() {
        let bold_line_start = DOC.find("Some **bold**").unwrap();
        let caret = Caret::caret(bold_line_start + 6);
        let d = deco(DOC, &[caret]);
        let line_end = DOC[bold_line_start..].find('\n').unwrap() + bold_line_start;
        assert!(
            d.conceal.iter().all(|r| r.end <= bold_line_start || r.start >= line_end),
            "no conceal may touch the caret's line",
        );
        assert!(
            d.spans.iter().any(|s| s.weight == Some(600.0)
                && s.start as usize == bold_line_start + 7
                && s.end as usize == bold_line_start + 11),
            "bold content span still emitted on the caret line",
        );
    }

    /// Away from the caret, emphasis markers are concealed and code fences
    /// produce background fills.
    #[test]
    fn markers_conceal_and_fences_fill_away_from_the_caret() {
        let d = deco(DOC, &[Caret::caret(0)]);
        assert!(d.conceal.iter().any(|r| &DOC[r.clone()] == "**"));
        assert!(!d.fills.is_empty(), "fence interior gets line fills");
        assert!(d.spans.iter().any(|s| s.weight == Some(600.0)));
        assert!(d.spans.iter().any(|s| s.italic));
        assert!(d.spans.iter().any(|s| s.mono && s.bg.is_some()));
    }

    /// Performance guardrail: a 1000-line document scans in one linear pass
    /// and yields a sane decoration set (compile-and-run level; a UI-level
    /// benchmark is out of scope for the spike).
    #[test]
    fn large_document_scan_stays_linear_and_bounded() {
        let mut text = String::new();
        for i in 0..1000 {
            text.push_str(&format!(
                "{}. Item **{i}** with `code` and - [ ] task\n\n",
                i % 9 + 1
            ));
        }
        let d = deco(&text, &[Caret::caret(0)]);
        assert!(d.spans.len() > 1000);
        // Marker-only conceal invariant holds on generated content too.
        for r in &d.conceal {
            for c in text[r.start..r.end].bytes() {
                assert!(matches!(c, b'#' | b'*' | b'`' | b'~' | b' ' | b'-' | b'+'));
            }
        }
    }

    /// Headings scale by level: h1 20px, h2 17px, h3 15px, applied to the
    /// content spans (line-height rendering is a GUI-level check).
    #[test]
    fn heading_spans_carry_level_sizes() {
        let text = "# One\n\n## Two\n\n### Three\n";
        let d = deco(text, &[Caret::caret(0)]);
        let size_at = |needle: &str| {
            let s = text.find(needle).unwrap();
            d.spans.iter().find(|sp| (sp.start as usize..sp.end as usize).contains(&s))
                .map(|sp| sp.size)
        };
        assert_eq!(size_at("One"), Some(Some(20.0)), "h1 content at 20px");
        assert_eq!(size_at("Two"), Some(Some(17.0)), "h2 content at 17px");
        assert_eq!(size_at("Three"), Some(Some(15.0)), "h3 content at 15px");
        // Non-heading lines stay unsized (None = inherit editor font).
        let plain = deco("plain text\n", &[Caret::caret(0)]);
        assert!(plain.spans.iter().all(|sp| sp.size.is_none()));
    }

    /// Task lines: away from the caret the `- ` dash is concealed and the
    /// `[ ]`/`[x]` checkbox keeps the neutral ink tone (the done green was
    /// removed with the paper-workshop amber-noise pass; done state reads
    /// from the muted content); a done line's content
    /// is muted. The caret's line keeps the raw markers.
    #[test]
    fn task_prefix_conceals_the_dash_and_tints_the_checkbox() {
        let text = "- [ ] open task\n- [x] done task\n";
        let open_at = text.find("open").unwrap();
        let done_at = text.find("done").unwrap();
        // Caret on the second line: its markers stay raw, the first line's
        // dash is concealed.
        let d = deco(text, &[Caret::caret(done_at)]);
        assert!(d.conceal.contains(&(0..2)), "dash of the first line concealed: {:?}", d.conceal);
        assert!(d.conceal.iter().all(|r| r.end <= 15), "no conceal on the caret's line: {:?}", d.conceal);
        // Caret on the first line: no conceal there either.
        let caret_d = deco(text, &[Caret::caret(open_at)]);
        assert!(caret_d.conceal.iter().all(|r| r.start >= 16), "{:?}", caret_d.conceal);
    }

    /// Incremental parsing: an unchanged (fingerprint, carets, theme) key is
    /// served from the cache; any change rescans and refreshes the entry.
    #[test]
    fn cache_hits_on_same_key_and_misses_on_change() {
        let tk = crate::theme::builtin_tokens(false);
        let mut cache = Cache::empty();
        let text = DOC;
        let carets = vec![Caret::caret(0)];

        let first = decorations_cached(text, &carets, 7, 42, &tk, &mut cache);
        assert_eq!(cache.hits, 0, "first call is a miss");

        let second = decorations_cached(text, &carets, 7, 42, &tk, &mut cache);
        assert_eq!(cache.hits, 1, "same key served from the cache");
        assert_eq!(second.spans, first.spans);
        assert_eq!(second.conceal, first.conceal);
        assert_eq!(second.fills, first.fills);

        // Text change (different fingerprint) rescans.
        let edited = decorations_cached("# Changed\n", &carets, 7, 43, &tk, &mut cache);
        assert_eq!(cache.hits, 1);
        assert_ne!(edited.spans.len(), 0);
        assert!(edited.spans.iter().any(|sp| sp.size == Some(20.0)));

        // Caret move (marker reveal on the caret's line) rescans.
        let moved = decorations_cached(text, &[Caret::caret(20)], 7, 42, &tk, &mut cache);
        assert_eq!(cache.hits, 1);
        assert_ne!(moved.conceal, first.conceal, "caret line conceal differs");

        // Theme switch rescans.
        decorations_cached(text, &carets, 8, 42, &tk, &mut cache);
        assert_eq!(cache.hits, 1);
    }
}

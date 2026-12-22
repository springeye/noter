//! noter Android shell (M2 "mobile lite"): local read/write note library.
//!
//! Scope is deliberately trimmed per the M2 mobile cut (docs/design.md):
//! no sync, no AI, no plugins. The shell is a note list plus a multi-line
//! text editor over plain `.md` files, with an explicit "Save" button —
//! simpler than mirroring the desktop `SaveCore` debounce writer thread;
//! notes are small and saves are user-driven. Writes run on a spawned
//! thread so the UI thread never does file I/O.
//!
//! Data directory: the rune Android host captures `Context.getFilesDir()`
//! during `RuneView` bind (before the app entry runs), so notes live in the
//! app sandbox at `<filesDir>/notes` (`rune::android::files_dir()`). If the
//! host has not registered a directory (custom hosts only), fall back to the
//! relative path `data/notes` next to the process CWD and surface that in
//! the UI footer.
//!
//! This crate keeps the dedicated Android entry because `rune android build`
//! expects a standalone cdylib crate (see scripts/build-android.md); the
//! full `noter-app` shell stays desktop/wasm.

#![forbid(unsafe_code)]

use std::path::{Path, PathBuf};

use rune::tok::{self, radius, type_};
use rune::{App, AppSpec, Cx, El, TextEdit, col, el, row, text, text_input};

/// Relative fallback root when the Android host exposes no files directory.
const FALLBACK_ROOT: &str = "data/notes";

struct NoteDoc {
    path: String,
    text: TextEdit,
}

struct State {
    root: PathBuf,
    /// Root is the sandbox files dir (vs the relative fallback).
    sandbox: bool,
    notes: Vec<NoteDoc>,
    selected: Option<String>,
    error: Option<String>,
}

/// `filesDir/notes` on Android, `data/notes` elsewhere (custom-host fallback).
fn notes_root() -> (PathBuf, bool) {
    #[cfg(target_os = "android")]
    if let Some(files) = rune::android::files_dir() {
        return (files.join("notes"), true);
    }
    (PathBuf::from(FALLBACK_ROOT), false)
}

/// Recursively collect `.md` paths under `root`, as `/`-separated relative
/// paths, sorted.
fn collect_md(root: &Path) -> Vec<String> {
    let mut out = Vec::new();
    walk_md(root, root, &mut out);
    out.sort();
    out
}

fn walk_md(root: &Path, dir: &Path, out: &mut Vec<String>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_dir() {
            walk_md(root, &p, out);
        } else if p.extension().is_some_and(|x| x == "md") {
            if let Ok(rel) = p.strip_prefix(root) {
                out.push(rel.to_string_lossy().replace('\\', "/"));
            }
        }
    }
}

/// Load every note into memory at startup (small library assumption; the
/// desktop shell keeps the same "load everything once" model).
fn init() -> State {
    let (root, sandbox) = notes_root();
    let _ = std::fs::create_dir_all(&root);
    let paths = collect_md(&root);
    let notes: Vec<NoteDoc> = paths
        .iter()
        .filter_map(|p: &String| -> Option<NoteDoc> {
            let bytes = std::fs::read(root.join(p)).ok()?;
            let text = String::from_utf8(bytes).ok()?;
            Some(NoteDoc { path: p.clone(), text: TextEdit::new(text) })
        })
        .collect();
    let selected = notes.first().map(|n| n.path.clone());
    State { root, sandbox, notes, selected, error: None }
}

fn view(s: &State, cx: &mut Cx<State>) -> El {
    let dark = cx.system_dark();
    let t = tok::theme(dark);
    let [top, right, bottom, left] = cx.safe_area();
    let body = match &s.selected {
        Some(path) => editor_page(s, path, t),
        None => list_page(s, t),
    };
    col()
        .w_full()
        .h_full()
        .pt(12.0 + top)
        .pr(12.0 + right)
        .pb(12.0 + bottom.max(cx.keyboard_inset()))
        .pl(12.0 + left)
        .gap(8.0)
        .fill(t.bg)
        .child(body)
        // Trimmed-scope banner (M2 mobile lite: no sync / AI / plugins).
        .child(text("mobile lite — local notes only (no sync / AI / plugins)")
            .key("lite-banner")
            .font(type_::LABEL)
            .color(t.text_secondary))
}

/// Note list: one row per `.md` file plus a "New note" button.
fn list_page(s: &State, t: tok::Theme) -> El {
    let rows = s.notes.iter().map(|n| {
        let path = n.path.clone();
        text(n.path.clone())
            .key(format!("row-{}", n.path))
            .font(type_::BODY)
            .color(t.text)
            .w_full()
            .px(10.0)
            .py(8.0)
            .radius(radius::SM)
            .fill(t.card)
            .on_press(move |st: &mut State| st.selected = Some(path.clone()))
    });
    col()
        .key("list")
        .w_full()
        .h_full()
        .gap(8.0)
        .child(row().w_full().center_y().gap(8.0)
            .child(text("Notes").font(type_::TITLE).color(t.text))
            .child(el().grow(1.0))
            .child(text("+ New note").key("new-note")
                .font(type_::LABEL).color(t.text)
                .px(10.0).py(6.0).radius(radius::SM).fill(t.card)
                .on_press(|st: &mut State| st.new_note())))
        .child(el().grow(1.0).min_h(0.0)
            .child(col().w_full().gap(6.0).children(rows)))
        .child(match &s.error {
            Some(e) => text(e.clone()).font(type_::LABEL).color(t.text_secondary),
            None if s.sandbox => text(format!("Library: app filesDir/notes ({})", s.root.display()))
                .font(type_::LABEL).color(t.text_secondary),
            None => text(format!("Library: relative {FALLBACK_ROOT} (no sandbox dir from host)"))
                .font(type_::LABEL).color(t.text_secondary),
        })
}

/// Editor page for the selected note: title, multi-line editor, Save + back.
fn editor_page(s: &State, path: &str, t: tok::Theme) -> El {
    let key = format!("editor-{}", path);
    let input_key = format!("{key}-input");
    let Some(note) = s.notes.iter().find(|n| n.path == path) else {
        return list_page(s, t);
    };
    let edit = &note.text;
    let open_path = path.to_string();
    col()
        .key(key)
        .w_full()
        .h_full()
        .gap(8.0)
        .child(row().w_full().center_y().gap(8.0)
            .child(text("< Notes").key("back")
                .font(type_::LABEL).color(t.text)
                .on_press(|st: &mut State| st.selected = None))
            .child(text(path).font(type_::SECTION).color(t.text))
            .child(el().grow(1.0))
            .child(text("Save").key("save")
                .font(type_::LABEL).color(t.text)
                .px(10.0).py(6.0).radius(radius::SM).fill(t.card)
                .on_press(move |st: &mut State| st.save_open())))
        .child(el().w_full().grow(1.0).min_h(0.0).radius(radius::SM)
            .fill(t.control_track)
            .child(text_input(edit, type_::BODY)
                .key(input_key)
                .w_full().h_full().padding(8.0)
                .color(t.text)
                .on_edit(move |st: &mut State| {
                    st.note_edit_lens(&open_path)
                })))
}

impl State {
    /// `on_edit` lens: point the framework at the selected note's `TextEdit`
    /// so edits land in the in-memory document (write-back stays explicit).
    fn note_edit_lens(&mut self, path: &str) -> &mut TextEdit {
        let sel = self.selected.clone();
        let target = sel.unwrap_or_else(|| path.to_string());
        if !self.notes.iter().any(|n| n.path == target) {
            self.notes.push(NoteDoc { path: target.clone(), text: TextEdit::new(String::new()) });
        }
        let idx = self.notes.iter().position(|n| n.path == target).expect("just ensured");
        &mut self.notes[idx].text
    }

    /// Create `<filesDir>/notes/Untitled[-N].md` on disk, cache it and open
    /// the editor. The write is synchronous because it must exist before the
    /// editor can save into it.
    fn new_note(&mut self) {
        let mut name = "Untitled.md".to_owned();
        let mut i = 2;
        while self.notes.iter().any(|n| n.path == name) {
            name = format!("Untitled-{i}.md");
            i += 1;
        }
        let full = self.root.join(&name);
        if let Err(e) = std::fs::write(&full, "") {
            self.error = Some(format!("create failed: {e}"));
            return;
        }
        self.notes.push(NoteDoc { path: name.clone(), text: TextEdit::new(String::new()) });
        self.notes.sort_by(|a, b| a.path.cmp(&b.path));
        self.selected = Some(name);
        self.error = None;
    }

    /// Write the open note back to disk on a spawned thread (no file I/O on
    /// the UI thread). The in-memory copy is the source of truth for the
    /// editor; the file catches up immediately after Save.
    fn save_open(&mut self) {
        let Some(path) = self.selected.clone() else { return };
        let Some(text) = self
            .notes
            .iter()
            .find(|n| n.path == path)
            .map(|n| n.text.text.clone())
        else {
            return;
        };
        let full = self.root.join(&path);
        self.error = None;
        std::thread::spawn(move || {
            if let Err(e) = std::fs::write(&full, text) {
                eprintln!("noter: save {} failed: {e}", full.display());
            }
        });
    }
}

pub fn start() {
    App::new(AppSpec::new("noter", (360.0, 800.0), init, view)).run();
}

rune::android_main!(start);

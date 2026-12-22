//! noter app shell: a minimal Rune window with the three-pane App Shell
//! (sidebar / editor / right panel) as placeholder text.
//!
//! Mirrors `rune/examples/web-hello`: lib with `start()` (wasm-bindgen start
//! on wasm32), thin `main.rs` bin for desktop.

#![forbid(unsafe_code)]

use rune::{AppSpec, Cx, El, col, el, row, text};
use rune::tok::{self, type_};

struct State;

impl Default for State {
    fn default() -> Self {
        Self
    }
}

fn view(_state: &State, cx: &mut Cx<State>) -> El {
    let dark = cx.system_dark();
    let t = tok::theme(dark);
    let [top, right, bottom, left] = cx.safe_area();

    let pane = |label: &str, body: &str, key: &str| {
        col().key(key).w_full().h_full().grow(1.0).padding(16.0).gap(8.0)
            .child(text(label.to_string()).font(type_::TITLE).color(t.text))
            .child(text(body.to_string()).font(type_::BODY).color(t.text_secondary))
    };

    let sidebar = pane("Noter", "Sidebar placeholder\n(notes tree)", "sidebar");
    let editor = pane("Untitled.md", "Editor placeholder\n(Markdown source + preview split)", "editor");
    let panel = pane("Todos", "Right panel placeholder\n(todo aggregate view)", "panel");

    row().w_full().h_full()
        .pt(16.0 + top).pr(16.0 + right).pb(16.0 + bottom).pl(16.0 + left)
        .gap(8.0).fill(t.bg)
        .child(el().key("shell-sidebar").w(220.0).h_full().child(sidebar))
        .child(el().key("shell-editor").grow(1.0).h_full().child(editor))
        .child(el().key("shell-panel").w(280.0).h_full().child(panel))
}

#[cfg_attr(target_arch = "wasm32", wasm_bindgen::prelude::wasm_bindgen(start))]
pub fn start() {
    let app = rune::App::new(AppSpec::new("noter", (1280.0, 800.0), State::default, view));
    app.run();
}

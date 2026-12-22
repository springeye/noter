//! Minimal Android entry for noter (M2 mobile step 1: build-chain feasibility).
//!
//! This crate deliberately contains no business UI: it only proves that the
//! rune Android toolchain (cargo -> aarch64-linux-android .so -> APK via
//! `rune android build`) works for this workspace. The full noter shell
//! (`noter-app`) is desktop/wasm for now; extending its `cfg` gating to
//! Android (like the existing `wasm32` demo path) is a follow-up step, so
//! nothing in `crates/app` had to change for this verification.

#![forbid(unsafe_code)]

use rune::tok::{self, type_};
use rune::{App, AppSpec, Cx, El, col, text};

#[derive(Default)]
struct State;

fn view(_s: &State, cx: &mut Cx<State>) -> El {
    let dark = cx.system_dark();
    let t = tok::theme(dark);
    let [top, right, bottom, left] = cx.safe_area();
    col()
        .w_full()
        .h_full()
        .pt(16.0 + top)
        .pr(16.0 + right)
        .pb(16.0 + bottom.max(cx.keyboard_inset()))
        .pl(16.0 + left)
        .center()
        .gap(12.0)
        .fill(t.bg)
        .child(text("noter").font(type_::TITLE).color(t.text))
        .child(text("Android build chain OK").font(type_::BODY).color(t.text_secondary))
}

pub fn start() {
    App::new(AppSpec::new("noter", (360.0, 800.0), State::default, view)).run();
}

rune::android_main!(start);

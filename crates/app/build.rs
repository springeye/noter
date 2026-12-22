//! Crate-level cfg aliases for the noter app shell:
//!
//! - `desktop`: full stack (storage / sync / AI / plugins / trash). Set when
//!   the target is native AND not mobile (i.e. not wasm32, not Android).
//! - Everything else (wasm32 demo, Android minimal shell) compiles the
//!   lightweight demo path and never links the heavy desktop stack.
//!
//! Using a build script keeps ~100 call sites as a single `cfg(desktop)` /
//! `cfg(not(desktop))` predicate instead of repeating the full
//! `all(not(target_arch = "wasm32"), not(target_os = "android"))` expression
//! everywhere.

fn main() {
    println!("cargo:rustc-check-cfg=cfg(desktop)");
    let target = std::env::var("TARGET").unwrap_or_default();
    if !target.contains("wasm32") && !target.contains("android") {
        println!("cargo:rustc-cfg=desktop");
    }
}

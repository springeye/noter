# iOS Build (Feasibility)

Status: **YELLOW — feasible, pending macOS verification.** The full Rust
dependency tree of `noter-app` compiles for `aarch64-apple-ios` (verified by
`cargo check --target aarch64-apple-ios -p noter-app --lib` on Windows; only
failures were C build scripts that require the macOS/Xcode toolchain, which
is expected). What has **not** been verified: linking, XCFramework assembly,
and running on device/simulator — all require macOS + Xcode.

## Prerequisites (macOS only)

- macOS with Xcode and the iOS SDK (`xcodebuild`, `codesign`, `xcrun simctl`).
- Rust iOS targets:

  ```sh
  rustup target add aarch64-apple-ios aarch64-apple-ios-sim
  ```

  (Already installed on the dev Windows machine for `cargo check` purposes;
  actual linking still requires macOS.)

## Rune-side facts (from `.verify/rune`)

- Rune ships a full native iOS host: UIKit `RuneView` backed by `CAMetalLayer`,
  `CADisplayLink` pacing, touch/trackpad/text-input/haptics/a11y
  (`IOS.md` in the rune repo). Core crates are CI-checked on
  `aarch64-apple-ios` (`.github/workflows/ios.yml`, macos-15) — rune itself is
  green on iOS.
- Product forms:
  - Standalone app bundle: rune `scripts/ios-app` builds an `.app` / `.ipa`.
  - Embedded: rune `scripts/ios-lib` builds a `staticlib` XCFramework; the
    Swift package `.verify/rune/ios/RuneView` (`RuneHostView` /
    `RuneViewController`) hosts the Rust view via a C factory
    (`rune::ios::view_app`). `examples/ios-hello` is the reference app.
- Recommended form for noter: **XCFramework + SwiftUI embed** (`RuneHostView`),
  matching the Web target's embedding style.

## noter-app adaptation checklist

1. **Dependency gating (blocking).** The whole native stack
   (`noter-storage`, `noter-sync-*`, `noter-ai`, `noter-plugin-host`,
   `wasmtime`, `tokio` full, `reqwest`) is gated on
   `cfg(not(target_arch = "wasm32"))` — iOS currently hits that gate. Either:
   - gate on "desktop" instead (`cfg(not(any(target_arch = "wasm32",
     target_os = "ios", target_os = "android")))`), and have iOS reuse the
     wasm static-demo path initially, or
   - keep the native stack on iOS if the plugin stack is wanted there
     (see risk list).
2. **`crate-type` (blocking).** `crates/app/Cargo.toml` has
   `["cdylib", "rlib"]`; iOS needs `staticlib` (or a third entry) plus a C
   entry point:

   ```rust
   #[cfg(target_os = "ios")]
   #[unsafe(no_mangle)]
   pub extern "C" fn noter_app_create_view() -> *mut std::ffi::c_void {
       rune::ios::view_app(app())
   }
   ```

   (Pattern from `examples/ios-hello/src/lib.rs`.)
3. **Mobile shell (blocking, UI).** Views must pad with `Cx::safe_area()`,
   reserve `bottom.max(cx.keyboard_inset())`, use ≥44 pt touch targets, and
   gate desktop-only APIs (system tray, native file dialogs) behind `cfg`
   per rune's "Staying mobile-ready" guidance.
4. **Persistence backend (follow-up).** `noter-storage`'s disk backend uses
   `tokio::spawn_blocking` + `std::fs` — this compiles on iOS and works inside
   the app-sandbox Documents directory, but path selection must come from iOS
   APIs, not hard-coded desktop paths. The IndexedDB backend is wasm-only.
   Sync/AI/plugin subsystems work as on desktop (tokio + reqwest compile for
   iOS), but network access needs `Info.plist` ATS exceptions if any plain
   HTTP is used.

## Dependency audit (aarch64-apple-ios)

Verified empirically with `cargo check --target aarch64-apple-ios` on
Windows (2026-12-23); no Rust compile errors, only the expected C-toolchain
gap:

| Dependency | Verdict | Notes |
|---|---|---|
| rune (all core crates) | OK | compiled with only dead-code warnings |
| tokio (`full`) | OK | compiles for iOS (mio/net support iOS) |
| reqwest + rustls-tls | OK* | Rust side compiles; `ring`'s C build needs clang → macOS only |
| wasmtime 52 | OK* | Rust-side compilation runs clean; final check blocked by an indirect C build script needing `xcrun` (macOS only) |
| wat / serde / futures-util / base64 | OK | pure Rust |
| wiremock (dev-dep) | untested | not in `cargo check --lib` scope; only affects `cargo test`, not the app binary |

`*` = blocked solely by missing host C toolchain on Windows; these crates'
build scripts resolve normally on macOS where `xcrun`/`clang` exist.

## Known risks

- **wasmtime on iOS is officially unsupported** (wasmtime's documented target
  list covers macOS/Linux/Windows; iOS is not a supported triple). It appears
  to compile, but JIT/WAMR-style platform quirks (code allocation permissions
  under iOS sandbox) are unverified. If plugins on iOS misbehave, fall back to
  an iOS build without `noter-plugin-host`.
- **Metal validation / ProMotion specifics** (120 Hz, drawable counts) are
  handled by rune but only provable on real hardware/simulator.
- **Signing/provisioning** for physical devices is manual (Apple Developer
  account, provisioning profile).
- **No CI verification possible from Windows** — first real build must happen
  on a Mac.

## Build command sequence (template, macOS)

```sh
# 0. once
rustup target add aarch64-apple-ios aarch64-apple-ios-sim

# 1. build the XCFramework from crates/app (after adaptations 1–2 above)
scripts/build-ios.sh sim     # or: device / all

#    which wraps (from .verify/rune):
#    .verify/rune/scripts/ios-lib crates/app --release --name NoterApp \
#        --target sim --out target/ios/NoterApp.xcframework

# 2. Xcode: add local Swift package .verify/rune/ios/RuneView, embed
#    RuneHostView(factory: { noter_app_create_view() }).ignoresSafeArea()

# 3. simulator smoke run
xcodebuild -scheme NoterApp -destination 'platform=iOS Simulator,name=iPhone 16' build
```

## Re-runnable script

`scripts/build-ios.sh` (bash, macOS): wraps rune `scripts/ios-lib` for
`crates/app`, outputs `target/ios/NoterApp.xcframework`. Cannot be executed on
this Windows machine.

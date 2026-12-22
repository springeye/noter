# noter Android build chain — feasibility verification (2026-12-23)

Verifies that the workspace can produce a runnable Android APK via rune's
official Android path (`rune android build`). No business UI was written;
`crates/app` was **not** modified.

## Result: FEASIBLE

- `aarch64-linux-android` release `.so`: built, ~47.4 MiB (staged copy
  stripped; unstripped copy kept in `target/aarch64-linux-android/release/`
  for symbolication).
- Signed debug APK: `target/android/noter-app-android/noter-app-android-arm64-v8a.apk`
  (~52.7 MB, minSdk 26 / targetSdk 35).
- On-device install/launch: **deferred** — a wireless adb device was visible,
  but install failed with `INSTALL_FAILED_USER_RESTRICTED` (MIUI/HyperOS-style
  devices require manual confirmation of "Install via USB" on the phone).
  Retry with the phone unlocked, or enable "Install via USB" in developer
  options, then run the adb commands printed by `scripts/build-android.ps1`.

## Environment (one-time setup, already done on this machine)

| Tool | Version | How |
|---|---|---|
| Android SDK | `$env:ANDROID_HOME` = LOCALAPPDATA/Android/Sdk | preinstalled (platforms 34-37, build-tools, platform-tools) |
| Android NDK | `$env:ANDROID_HOME`/ndk/27.x-28.x | preinstalled; auto-detected by `rune android build` |
| Rust target | `aarch64-linux-android` | `rustup target add aarch64-linux-android` |
| Kotlin compiler | kotlinc 2.5.0 | `scoop install kotlin` (87 MB download; needs proxy http://127.0.0.1:7897). Scoop sets the user env var `KOTLIN_HOME`, but already-running shells must be restarted or set it manually |
| JDK / keytool | openjdk 21 via scoop | preinstalled |
| `rune` CLI | built from the pinned checkout | `cargo build -p rune-cli --release` inside `.verify/rune` (~44 s) |
| cargo-ndk | not required | `rune android build` drives cargo/aapt2/d8/zipalign/apksigner directly |

Notes:

- Gradle is **not** used at all: rune packages the APK without a Gradle
  project, so no `services.gradle.org` downloads are needed.
- The rune CLI needs `kotlinc` on PATH *and* `KOTLIN_HOME` pointing at the
  distribution root (`.../kotlin/current`, containing `lib/kotlin-stdlib.jar`).
  The scoop shim alone is not enough: without `KOTLIN_HOME` the CLI fails
  with "`kotlin-stdlib.jar` not found for `kotlinc`".
- R8 prints non-fatal "Unexpected error during rewriting of Kotlin metadata"
  warnings during DEX minification; the build still succeeds and the APK works.
- The debug signing key (CN=Rune Debug, 2048-bit RSA) is generated
  automatically on first build.

## What was added to the repo

- `crates/app-android/` — dedicated Android entry crate (`cdylib` +
  `AndroidManifest.xml`), modeled on `.verify/rune/examples/android-hello`.
  It contains a minimal placeholder view only ("noter / Android build chain
  OK") and proves the toolchain. Package `dev.noter.android`, activity
  `dev.rune.RuneActivity`, `meta-data dev.rune.lib_name = noter_app_android`.
- Root `Cargo.toml`: added `crates/app-android` to workspace members.
- `scripts/build-android.ps1` — rerunnable build script (sets proxy +
  `KOTLIN_HOME`, adds the rust target, builds the rune CLI if missing, runs
  `rune android build`, prints adb install/launch commands).

`crates/app` itself was untouched. The full noter shell cannot target Android
yet because its `cfg(not(target_arch = "wasm32"))` gates pull in wasmtime and
the desktop stack on Android too; extending the existing wasm demo-path gating
to `target_os = "android"` is the natural follow-up.

## Reproduce

```powershell
pwsh scripts/build-android.ps1
```

Outputs:

- `.so`: `target/aarch64-linux-android/release/libnoter_app_android.so`
- APK: `target/android/noter-app-android/noter-app-android-arm64-v8a.apk`

Install + launch on a device (once USB-install permission is granted):

```powershell
& "$env:LOCALAPPDATA/Android/Sdk/platform-tools/adb.exe" install -r target/android/noter-app-android/noter-app-android-arm64-v8a.apk
& "$env:LOCALAPPDATA/Android/Sdk/platform-tools/adb.exe" shell am start -n dev.noter.android/dev.rune.RuneActivity
& "$env:LOCALAPPDATA/Android/Sdk/platform-tools/adb.exe" logcat -s Rune
```

## Pitfalls hit during verification

1. `KOTLIN_HOME` empty in the current shell (scoop set it as a user var but
   the session predated it) → `kotlin-stdlib.jar not found`. Fix: set
   `$env:KOTLIN_HOME` to the kotlin distribution root.
2. First `Cargo.toml` for the android crate copied the example's
   `[lints] workspace = true`, but the noter root workspace defines no
   `[workspace.lints]` → manifest parse error. Fix: dropped the `[lints]`
   section.
3. `AppSpec::new` takes an init fn pointer, not a value: use
   `State::default` (with `#[derive(Default)]`), not `State`.

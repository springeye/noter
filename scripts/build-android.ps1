# Builds the noter Android APK (arm64-v8a) via rune's official Android path.
# Prerequisites (one-time): rustup target add aarch64-linux-android;
# scoop install kotlin (KOTLIN_HOME set below if missing);
# cargo build -p rune-cli --release inside .verify/rune (done here automatically).
# See scripts/build-android.md for the full write-up.
$ErrorActionPreference = "Stop"
$repo = Split-Path -Parent $PSScriptRoot

# Proxy for outbound downloads (cargo registry goes through rsproxy already).
$env:HTTP_PROXY = "http://127.0.0.1:7897"
$env:HTTPS_PROXY = "http://127.0.0.1:7897"

# Kotlin compiler (rune CLI needs kotlinc + $KOTLIN_HOME/lib/kotlin-stdlib.jar).
if (-not $env:KOTLIN_HOME) {
    $env:KOTLIN_HOME = "$env:USERPROFILE\scoop\apps\kotlin\current"
}
if (-not (Test-Path "$env:KOTLIN_HOME/lib/kotlin-stdlib.jar")) {
    throw "KOTLIN_HOME ($env:KOTLIN_HOME) lacks lib/kotlin-stdlib.jar; run: scoop install kotlin"
}

rustup target add aarch64-linux-android | Out-Host

# Host rune CLI from the pinned rune checkout.
$rune = Join-Path $repo ".verify/rune/target/release/rune.exe"
if (-not (Test-Path $rune)) {
    Push-Location (Join-Path $repo ".verify/rune")
    try { cargo build -p rune-cli --release } finally { Pop-Location }
}
if (-not (Test-Path $rune)) { throw "rune CLI build failed: $rune missing" }

& $rune android build --release --abi arm64-v8a `
    --manifest-path (Join-Path $repo "crates/app-android/Cargo.toml")

$apk = Join-Path $repo "target/android/noter-app-android/noter-app-android-arm64-v8a.apk"
if (Test-Path $apk) {
    Write-Host "OK: $apk"
    Write-Host "Install/launch (device permitting):"
    Write-Host "  & `"$env:LOCALAPPDATA/Android/Sdk/platform-tools/adb.exe`" install -r `"$apk`""
    Write-Host "  & `"$env:LOCALAPPDATA/Android/Sdk/platform-tools/adb.exe`" shell am start -n dev.noter.android/dev.rune.RuneActivity"
    Write-Host "  & `"$env:LOCALAPPDATA/Android/Sdk/platform-tools/adb.exe`" logcat -s Rune"
} else {
    throw "APK not found after build"
}

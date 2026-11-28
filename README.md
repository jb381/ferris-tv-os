# FerrisTV OS

An ultra-minimal, **100% pure-Rust** shell / home launcher and companion GitHub Releases store for Android TV & Google TV, rendered directly on the GPU with **EGL + OpenGL ES 2.0**.

- **Zero Java / Kotlin / Flutter / DEX bytecode** (`android:hasCode="false"` — just a native Rust `cdylib` inside an APK)
- **100% offline home shell** — `ferris-tv-os` requests **zero Internet permission** (only `QUERY_ALL_PACKAGES` & `REQUEST_DELETE_PACKAGES`)
- **Sub-1 MB per ABI** with Android’s built-in system fonts
- **Event-driven rendering** with cubic D-pad focus animations. Home draws immediately and loads app artwork in the background.
- **Harmonized borderless tvOS design** across both **FerrisTV OS** and **Ferris Store**
- **HDMI & app auto-refresh** when Home regains focus. Uses `TvInputManager` for connection status and device labels.
- **Built-in `MENU` action sheet** — **Pin / Reorder** favorite apps to the top, **1-click Uninstall** (native Android TV dialog), Hide/Unhide apps persistently, App Info, or manual Reload

![FerrisTV OS Home running on TCL Google TV](docs/screenshot-home.png)

<details>
<summary>Ferris MENU action sheet</summary>

![FerrisTV OS MENU options modal](docs/screenshot-menu.png)

</details>

---

## Companion App: Ferris Store (GitHub Releases Sideloader)

To keep **FerrisTV OS** provably offline (zero Internet permission), GitHub Releases sideloading & updates live in an optional pure-Rust companion app: **`ferris-store`** (`dev.ferristv.store`, also `android:hasCode="false"`).

![Ferris Store v0.8.0 running on TCL Google TV](docs/screenshot-store.png)

- **Curated open-source TV catalog:** SmartTube, FerrisTV OS (self-update), Jellyfin TV, Moonlight, Nova Video Player, Aerial Views, Obtainium, and Ferris Store (self-update)
- **Real app artwork:** Fetched asynchronously in parallel, cached on disk, and decoded natively via Android's `BitmapFactory` (zero extra image crates)
- **Unmistakable installed state:** Emerald card tint, corner checkmark badge, and solid high-contrast `INSTALLED` / `UPDATE` / `GET` pills with prerelease-aware version comparison
- **Full app management (`OK` on installed / `MENU` on any card):** Open app, Update / Reinstall, **1-click Uninstall** (native Android TV confirmation dialog), App Info / Force Stop, and Remove custom repos
- **Custom GitHub repos from your remote:** Built-in on-TV D-pad keyboard (`+ Add Repo`) to install from any `owner/repo`, with automatic APK `packageName` inspection so custom repos also get Installed detection, Open, and Uninstall
- **Fast & resilient:**
  - **15-minute per-release cache** keyed by the TV’s supported ABIs, with bounded concurrent fetching
  - **GitHub web fallback** for release metadata when the API request fails
  - **Download and install feedback:** Back cancels downloads. Android confirmation opens when the Store is in focus, and the Store reports whether the install succeeded, was declined, or failed.
- **APK verification:** Checks compatible ABIs, package identity, the installed signer for upgrades, and the GitHub SHA-256 digest when supplied before staging with Android’s `PackageInstaller`.

```sh
adb install -r ferris-store-universal.apk
# Optional: pre-grant unknown-apps install permission so installs work immediately
adb shell appops set --user 0 dev.ferristv.store REQUEST_INSTALL_PACKAGES allow
```

---

## Why?

FerrisTV OS is an offline Home launcher for TVs with limited memory. It keeps the clock and tiles visible without a continuously running render loop. During a D-pad test on a TCL G07 running Android TV 11, SurfaceFlinger presented the navigation frames at the active 50 Hz compositor cadence.

---

## Install via ADB

Download signed APKs from [Releases](https://github.com/jb381/ferris-tv-os/releases) (`universal`, `armeabi-v7a` for 32-bit TVs, or `arm64-v8a` for 64-bit devices like NVIDIA Shield / Google TV Streamer):

```sh
adb connect <TV_IP>:5555
adb install -r ferris-tv-os-universal.apk
adb install -r ferris-store-universal.apk

# Set FerrisTV OS as default HOME launcher
adb shell cmd role add-role-holder --user 0 android.app.role.HOME dev.ferristv.os
adb shell cmd package set-home-activity --user 0 dev.ferristv.os/android.app.NativeActivity
```

> **Note for Google TV (Android 11+):** If the physical **Home** button still opens stock Google TV or `setupwraith/.RecoveryActivity`, see [docs/debloat-tcl-g07.md](docs/debloat-tcl-g07.md) for safe, 100% reversible debloat instructions (including the important Wi-Fi ownership check before disabling `setupwraith`).

### Remote Controls

**FerrisTV OS:**
- **D-Pad:** Navigate quick controls and app grid (GPU focus glide)
- **OK / Enter:** Launch app, direct HDMI input, or system screen
- **MENU / INFO:** Open action sheet (Open, Pin / Move Earlier / Move Later / Unpin, Uninstall, App Info, Hide/Unhide, Reload)
- **BACK:** Close modal or return focus to top-left

**Ferris Store:**
- **D-Pad:** Browse catalog, `+ Add Repo`, and `Refresh`
- **OK / Enter:** 1-click Download & Install on uninstalled apps; opens Manage sheet (Open / Update / Uninstall / App Info) on installed apps
- **MENU / INFO:** Open Manage sheet on any app card (including Remove Repo for custom repos)
- **BACK:** Cancel an active download, close modal, or exit store

---

## Architecture

- [`src/lib.rs`](src/lib.rs): `NativeActivity` event loop (`android-activity`), cubic ease-out focus animations, persistent pins and hidden apps, app and HDMI refresh on focus, and asynchronous app artwork.
- [`src/gles.rs`](src/gles.rs): Direct FFI bindings to Android's system `libEGL`, `libGLESv2`, and `liblog`.
- [`src/gpu_ui.rs`](src/gpu_ui.rs): Three tiny GLSL ES 1.00 shaders (matte gradient background, SDF rounded rectangles, and SDF-clipped GPU textures for banners, bounded system Roboto `fontdue` text textures, and Ferris). Immediately drops CPU banner buffers after GPU upload.
- [`src/android_bridge.rs`](src/android_bridge.rs): Defensive JNI calls to Android's `PackageManager`, `TvInputManager` (multi-HDMI discovery & custom labels), `ACTION_DELETE` native uninstall, and `APPLICATION_DETAILS_SETTINGS`.
- [`ferris-store/`](ferris-store/): Self-contained pure-Rust companion crate (`catalog.rs`, `android_net.rs`, `store_ui.rs`, `lib.rs`) using Android's `HttpsURLConnection`, `BitmapFactory`, and `PackageInstaller.Session` with zero Java bytecode.

---

## Building from Source

Prerequisites:
- Rust toolchain with Android targets:
  ```sh
  rustup target add armv7-linux-androideabi aarch64-linux-android
  ```
- Android NDK (r27+ recommended) and Android SDK (`platforms;android-30` and `build-tools;35.0.0`)
- Java 17+ (`keytool` and `apksigner`)

Build:
```sh
export ANDROID_NDK_HOME=/path/to/android-ndk-r27c
export ANDROID_SDK_ROOT=/path/to/android-sdk

# Build FerrisTV OS or Ferris Store (universal, armv7, or arm64)
./scripts/build-apk.sh --app os    --abi universal
./scripts/build-apk.sh --app store --abi universal
```

Release tags require the persistent signing keystore. Configure `SIGNING_KEYSTORE_BASE64`, `SIGNING_KEYSTORE_PASS`, and `SIGNING_KEY_ALIAS`, then increase both Android manifest version codes before tagging a new release. CI compares the signing certificates and version codes with the previous published APKs. ARM64 builds use 16 KB ELF and APK alignment. [Release workflow](.github/workflows/release.yml)

Run the Store’s release selection and cache tests on your workstation with `cargo test --locked --manifest-path ferris-store/Cargo.toml`.

---

## Credits & License

- Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or [MIT License](LICENSE-MIT) at your option.
- **Ferris** the Rust crab artwork is CC0 / Public Domain from [rustacean.net](https://rustacean.net/).
- UI typography is loaded dynamically from Android's built-in system fonts (`/system/fonts/Roboto-*.ttf`).

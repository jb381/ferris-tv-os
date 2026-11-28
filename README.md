# FerrisTV OS

An ultra-minimal, **100% pure-Rust** shell / home launcher and companion GitHub Releases store for Android TV & Google TV, rendered directly on the GPU with **EGL + OpenGL ES 2.0**.

- **Zero Java / Kotlin / Flutter / DEX bytecode** (`android:hasCode="false"` — just a native Rust `cdylib` inside an APK)
- **100% offline home shell** — `ferris-tv-os` requests **zero Internet permission** (only `QUERY_ALL_PACKAGES` & `REQUEST_DELETE_PACKAGES`)
- **653 KB** (`armeabi-v7a`) / **865 KB** (`arm64-v8a`) / **1.5 MB** universal APK — loads Android's native system Roboto fonts at runtime
- **~3 ms/frame** on a budget 2 GB Realtek/Mali TV with **60 FPS cubic focus-glide** animations and **0.0% idle CPU**
- **Harmonized borderless tvOS design** across both **FerrisTV OS** and **Ferris Store**
- **Live HDMI & app auto-refresh** — discovers connected HDMI devices via `TvInputManager` (with green live indicators & custom names like `AppleTV`) and refreshes apps + HDMI ports automatically on `Resume`
- **Built-in `MENU` action sheet** — **Pin / Reorder** favorite apps to the top, **1-click Uninstall** (native Android TV dialog), Hide/Unhide apps persistently, App Info, or manual Reload

![FerrisTV OS Home running on TCL Google TV](docs/screenshot-home.png)

<details>
<summary>Ferris boot splash &amp; MENU action sheet</summary>

![FerrisTV OS boot splash](docs/screenshot-splash.png)

![FerrisTV OS MENU options modal](docs/screenshot-menu.png)

</details>

---

## Companion App: Ferris Store (GitHub Releases Sideloader)

To keep **FerrisTV OS** provably offline (zero Internet permission), GitHub Releases sideloading & updates live in an optional pure-Rust companion app: **`ferris-store`** (`dev.ferristv.store`, **701 KB** ARMv7 / **933 KB** ARM64 / **1.6 MB** universal, also `android:hasCode="false"`).

![Ferris Store v0.8.0 running on TCL Google TV](docs/screenshot-store.png)

- **Curated open-source TV catalog:** SmartTube, FerrisTV OS (self-update), Jellyfin TV, Moonlight, Nova Video Player, Aerial Views, Obtainium, and Ferris Store (self-update)
- **Real app artwork:** Fetched asynchronously in parallel, cached on disk, and decoded natively via Android's `BitmapFactory` (zero extra image crates)
- **Unmistakable installed state:** Emerald card tint, corner checkmark badge, and solid high-contrast `INSTALLED` / `UPDATE` / `GET` pills with true semver comparison
- **Full app management (`OK` on installed / `MENU` on any card):** Open app, Update / Reinstall, **1-click Uninstall** (native Android TV confirmation dialog), App Info / Force Stop, and Remove custom repos
- **Custom GitHub repos from your remote:** Built-in on-TV D-pad keyboard (`+ Add Repo`) to install from any `owner/repo`, with automatic APK `packageName` inspection so custom repos also get Installed detection, Open, and Uninstall
- **Fast & resilient:**
  - **15-minute disk cache + parallel fetching** (0 ms cached startup, <1 s refresh)
  - **Rate-limit-free GitHub fallback:** Automatically falls back to `github.com/<owner>/<repo>/releases/latest` + `expanded_assets` whenever `api.github.com` returns HTTP `403`
  - **Download resilience:** Holds `KEEP_SCREEN_ON` during downloads, `BACK` cancels active downloads cleanly, and downloads finishing in the background defer `PackageInstaller` confirmation until you return to Ferris Store
- **Auto-ABI selection & zero-Java installs:** Reads `Build.SUPPORTED_ABIS`, downloads the right `armeabi-v7a` / `arm64-v8a` / `universal` APK via Android's `HttpsURLConnection`, and streams directly into `PackageInstaller.Session`

```sh
adb install -r ferris-store-universal.apk
# Optional: pre-grant unknown-apps install permission so installs work immediately
adb shell appops set --user 0 dev.ferristv.store REQUEST_INSTALL_PACKAGES allow
```

---

## Why?

Stock Google TV on a 2 GB Smart TV routinely burns **~550+ MB** of RAM just on the ad-filled Home screen (`launcherx`) and Ambient Mode (`dreamx`), plus OEM telemetry and recommendation services.

FerrisTV OS replaces the TV home shell with a sub-1 MB native Rust binary:

| Metric (measured on TCL G07, 2 GB RAM, 32-bit ARMv7) | Stock Google TV Home + Ambient | FerrisTV OS v0.8 |
|---|---|---|
| APK size (`armeabi-v7a`) | ~100+ MB system stack | **653 KB** |
| Render engine | Android Views / Web / Ads | Pure Rust + OpenGL ES 2.0 SDF shaders |
| Frame time on D-pad navigation | Laggy / GC stutters | **~2.7 – 3.1 ms** (60 FPS cubic glide) |
| Idle CPU | Background sync & ad refresh | **0.0%** (event-driven redraws) |
| Available TV RAM after debloat | ~700 MB free | **~900+ MB free** (on 2 GB TV) |
| Network permissions (Home) | Full Internet + Ad ID | **None** |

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
- **D-Pad:** Navigate quick controls and app grid (60 FPS GPU focus glide)
- **OK / Enter:** Launch app, direct HDMI input, or system screen
- **MENU / INFO:** Open action sheet (Open, Pin to Top / Move Earlier / Move Later / Unpin, Uninstall, App Info, Hide/Unhide, Reload)
- **BACK:** Close modal or return focus to top-left

**Ferris Store:**
- **D-Pad:** Browse catalog, `+ Add Repo`, and `Refresh`
- **OK / Enter:** 1-click Download & Install on uninstalled apps; opens Manage sheet (Open / Update / Uninstall / App Info) on installed apps
- **MENU / INFO:** Open Manage sheet on any app card (including Remove Repo for custom repos)
- **BACK:** Cancel an active download, close modal, or exit store

---

## Architecture

- [`src/lib.rs`](src/lib.rs): `NativeActivity` event loop (`android-activity`), 60 FPS cubic ease-out focus glide, Ferris boot splash, persistent pinned/hidden app lists, live app + HDMI auto-refresh on `Resume`, and 0% idle CPU event-driven redraws.
- [`src/gles.rs`](src/gles.rs): Direct FFI bindings to Android's system `libEGL`, `libGLESv2`, and `liblog`.
- [`src/gpu_ui.rs`](src/gpu_ui.rs): Three tiny GLSL ES 1.00 shaders (matte gradient background, SDF rounded rectangles, and SDF-clipped GPU textures for banners, cached system Roboto `fontdue` text, and Ferris). Immediately drops CPU banner buffers after GPU upload.
- [`src/android_bridge.rs`](src/android_bridge.rs): Defensive JNI calls to Android's `PackageManager`, `TvInputManager` (multi-HDMI discovery & custom labels), `ACTION_DELETE` native uninstall, and `APPLICATION_DETAILS_SETTINGS`.
- [`ferris-store/`](ferris-store/): Self-contained pure-Rust companion crate (`catalog.rs`, `android_net.rs`, `store_ui.rs`, `lib.rs`) using Android's `HttpsURLConnection`, `BitmapFactory`, and `PackageInstaller.Session` with zero Java bytecode.

---

## Building from Source

Prerequisites:
- Rust toolchain with Android targets:
  ```sh
  rustup target add armv7-linux-androideabi aarch64-linux-android
  ```
- Android NDK (r27+ recommended) and Android SDK (`platforms;android-30` and `build-tools;34.0.0`)
- Java 17+ (`keytool` and `apksigner`)

Build:
```sh
export ANDROID_NDK_HOME=/path/to/android-ndk-r27c
export ANDROID_SDK_ROOT=/path/to/android-sdk

# Build FerrisTV OS or Ferris Store (universal, armv7, or arm64)
./scripts/build-apk.sh --app os    --abi universal
./scripts/build-apk.sh --app store --abi universal
```

For CI releases with consistent Android update signatures across versions, configure repository secrets `SIGNING_KEYSTORE_BASE64`, `SIGNING_KEYSTORE_PASS`, and `SIGNING_KEY_ALIAS` (used automatically by [`.github/workflows/release.yml`](.github/workflows/release.yml)).

---

## Credits & License

- Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or [MIT License](LICENSE-MIT) at your option.
- **Ferris** the Rust crab artwork is CC0 / Public Domain from [rustacean.net](https://rustacean.net/).
- UI typography is loaded dynamically from Android's built-in system fonts (`/system/fonts/Roboto-*.ttf`).

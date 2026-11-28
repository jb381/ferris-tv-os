# FerrisTV OS

An ultra-minimal, **100% pure-Rust** shell / home launcher for Android TV & Google TV rendered directly on the GPU with **EGL + OpenGL ES 2.0**.

- **Zero Java / Kotlin / Flutter / DEX bytecode** (`android:hasCode="false"` — just a native Rust `cdylib` inside an APK)
- **Zero Internet permission** — requests only `QUERY_ALL_PACKAGES` to list installed apps
- **641 KB** (`armeabi-v7a`) / **845 KB** (`arm64-v8a`) / **1.4 MB** universal APK — loads Android's native system Roboto fonts at runtime
- **~3 ms/frame** on a budget 2 GB Realtek/Mali TV with **60 FPS cubic focus-glide** animations and **0.0% idle CPU**
- **Ferris startup splash** on cold boot + Ferris badge in the header
- **Dynamic HDMI input discovery** via Android's `TvInputManager` (live green connected indicator + custom labels like Apple TV / PS5)
- **Built-in `MENU` modal** — hide/unhide apps persistently, jump straight to Android App Info / Uninstall, or reload apps & HDMI inputs from your remote

![FerrisTV OS running on TCL Google TV](docs/screenshot-home.png)

<details>
<summary>Ferris boot splash, MENU options modal & Ferris Store (GitHub sideloader)</summary>

![FerrisTV OS boot splash](docs/screenshot-splash.png)

![FerrisTV OS options modal](docs/screenshot-menu.png)

![Ferris Store GitHub Releases sideloader](docs/screenshot-store.png)

</details>

---

## Companion App: Ferris Store (GitHub Sideloader)

To keep **FerrisTV OS** provably **100% offline** (zero Internet permission), GitHub Releases sideloading lives in an optional pure-Rust companion app: **`ferris-store`** (`dev.ferristv.store`, **661 KB** ARMv7 / **873 KB** ARM64, also `android:hasCode="false"`).

- **Curated open-source TV catalog:** SmartTube, FerrisTV OS (self-update!), Jellyfin TV, Moonlight, Nova Video Player, Aerial Views, Obtainium
- **Custom GitHub repos from your remote:** Built-in on-TV D-pad keyboard (`+ Add GitHub Repo`) to install from any `owner/repo`
- **Auto-ABI selection:** Reads `Build.SUPPORTED_ABIS` and grabs the right `armeabi-v7a` / `arm64-v8a` / `universal` APK automatically
- **Zero-Java installs:** Streams APKs via Android's `HttpsURLConnection` directly into `PackageInstaller.Session`

```sh
adb install -r ferris-store-universal.apk
# Optional: pre-grant unknown-apps install permission so installs work immediately
adb shell appops set --user 0 dev.ferristv.store REQUEST_INSTALL_PACKAGES allow
```

---

## Why?

Stock Google TV on a 2 GB Smart TV routinely burns **~550+ MB** of RAM just on the ad-filled Home screen (`launcherx`) and Ambient Mode (`dreamx`), plus OEM telemetry and recommendation services.

FerrisTV OS replaces the TV home shell with a sub-1 MB native Rust binary:

| Metric (measured on TCL G07, 2 GB RAM, 32-bit ARMv7) | Stock Google TV Home + Ambient | FerrisTV OS v0.5 |
|---|---|---|
| APK size (`armeabi-v7a`) | ~100+ MB system stack | **641 KB** |
| Render engine | Android Views / Web / Ads | Pure Rust + OpenGL ES 2.0 SDF shaders |
| Frame time on D-pad navigation | Laggy / GC stutters | **~2.7 – 3.1 ms** (60 FPS cubic glide) |
| Idle CPU | Background sync & ad refresh | **0.0%** (event-driven redraws) |
| Available TV RAM after debloat | ~700 MB free | **~930 MB free** (on 2 GB TV) |
| Network permissions | Full Internet + Ad ID | **None** |

---

## Install via ADB

Download an APK from [Releases](https://github.com/jb381/ferris-tv-os/releases) (`universal`, `armeabi-v7a` for 32-bit TVs, or `arm64-v8a` for 64-bit devices like Nvidia Shield):

```sh
adb connect <TV_IP>:5555
adb install -r ferris-tv-os-universal.apk

# Set as default HOME role
adb shell cmd role add-role-holder --user 0 android.app.role.HOME dev.ferristv.os
adb shell cmd package set-home-activity --user 0 dev.ferristv.os/android.app.NativeActivity
```

> **Note for Google TV (Android 11+):** If the physical **Home** button still opens stock Google TV or `setupwraith/.RecoveryActivity`, see [docs/debloat-tcl-g07.md](docs/debloat-tcl-g07.md) for safe instructions (including the important Wi-Fi ownership check before disabling `setupwraith`).

### Remote Controls
- **D-Pad:** Navigate quick controls and app grid (60 FPS GPU focus glide)
- **OK / Enter:** Launch app, HDMI input, or system screen
- **MENU / INFO:** Open context options modal (Launch, App Info / Uninstall, Hide/Unhide App, Reload)
- **BACK:** Close modal or return focus to top-left

---

## Architecture

- [`src/lib.rs`](src/lib.rs): `NativeActivity` event loop (`android-activity`), 60 FPS cubic ease-out focus glide, Ferris boot splash, persistent hidden-app store, and 0% idle CPU event-driven redraws.
- [`src/gles.rs`](src/gles.rs): Direct FFI bindings to Android's system `libEGL`, `libGLESv2`, and `liblog`.
- [`src/gpu_ui.rs`](src/gpu_ui.rs): Three tiny GLSL ES 1.00 shaders (ambient radial background, SDF rounded rectangles with crisp anti-aliased borders/glows, and SDF-clipped GPU textures for banners, cached system Roboto `fontdue` text, and Ferris). Immediately drops CPU banner buffers after GPU upload.
- [`src/android_bridge.rs`](src/android_bridge.rs): Defensive JNI calls to Android's `PackageManager`, `TvInputManager` (multi-HDMI discovery & custom labels), `Window.setBackgroundDrawable(null)`, and `APPLICATION_DETAILS_SETTINGS`.
- [`android/AndroidManifest.xml`](android/AndroidManifest.xml): `android:hasCode="false"`, Ferris cold-start `windowBackground` theme, `QUERY_ALL_PACKAGES` only.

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

# Build universal APK (both armeabi-v7a + arm64-v8a)
./scripts/build-apk.sh --abi universal

# Or build single-ABI APKs
./scripts/build-apk.sh --abi armv7
./scripts/build-apk.sh --abi arm64
```

---

## Credits & License

- Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or [MIT License](LICENSE-MIT) at your option.
- **Ferris** the Rust crab artwork is CC0 / Public Domain from [rustacean.net](https://rustacean.net/).
- UI typography is loaded dynamically from Android's built-in system fonts (`/system/fonts/Roboto-*.ttf`).

# FerrisTV OS

An ultra-minimal, **100% pure-Rust** shell / home launcher for Android TV & Google TV rendered directly on the GPU with **EGL + OpenGL ES 2.0**.

- **Zero Java / Kotlin / Flutter / DEX bytecode** (`android:hasCode="false"` — just a native Rust `cdylib` inside an APK)
- **Zero Internet permission** — requests only `QUERY_ALL_PACKAGES` to list installed apps
- **~1.7 MB** per-ABI APK (`armeabi-v7a` & `arm64-v8a`, or 3.6 MB universal)
- **~2.7 ms/frame** on a budget 2 GB Realtek/Mali TV (locked 60 FPS), **0.0% idle CPU**
- **Ferris startup splash** on cold boot + Ferris badge in the header
- **Dynamic HDMI input discovery** via Android's `TvInputManager` (automatically surfaces your connected HDMI device and its custom label, e.g. Apple TV / PS5)

![FerrisTV OS running on TCL Google TV](docs/screenshot-home.png)

<details>
<summary>Ferris boot splash screenshot</summary>

![FerrisTV OS boot splash](docs/screenshot-splash.png)

</details>

---

## Why?

Stock Google TV on a 2 GB Smart TV routinely burns **~550+ MB** of RAM just on the ad-filled Home screen (`launcherx`) and Ambient Mode (`dreamx`), plus OEM telemetry and recommendation services.

FerrisTV OS replaces the TV home shell with a single self-contained native binary:

| Metric (measured on TCL G07, 2 GB RAM, 32-bit ARMv7) | Stock Google TV Home + Ambient | FerrisTV OS |
|---|---|---|
| Render engine | Android Views / Web / Ads | Pure Rust + OpenGL ES 2.0 SDF shaders |
| Frame time on D-pad navigation | Laggy / GC stutters | **2.6 – 4.0 ms** (60 FPS) |
| Idle CPU | Background sync & ad refresh | **0.0%** (event-driven redraws) |
| Memory footprint | ~545 MB combined RSS | **~52 MB PSS** (~0.7 MB Dalvik) |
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
- **D-Pad:** Navigate quick controls and app grid
- **OK / Enter:** Launch app, HDMI input, or system screen
- **MENU:** Reload installed apps and HDMI inputs (e.g., right after sideloading an APK)
- **BACK:** Return focus to top-left

---

## Architecture

- [`src/lib.rs`](src/lib.rs): `NativeActivity` event loop (`android-activity`), D-pad navigation, 60 FPS Ferris boot splash, 0% idle CPU event-driven redraws.
- [`src/gles.rs`](src/gles.rs): Direct FFI bindings to Android's system `libEGL`, `libGLESv2`, and `liblog`.
- [`src/gpu_ui.rs`](src/gpu_ui.rs): Three tiny GLSL ES 1.00 shaders (ambient radial background, SDF rounded rectangles with crisp anti-aliased borders/glows, and SDF-clipped GPU textures for banners, cached `fontdue` text, and Ferris).
- [`src/android_bridge.rs`](src/android_bridge.rs): Defensive JNI calls to Android's `PackageManager` (apps + banners/icons) and `TvInputManager` (dynamic HDMI passthrough input & custom label discovery).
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
- Embedded UI fonts are Liberation Sans (SIL OFL / Liberation Font License).

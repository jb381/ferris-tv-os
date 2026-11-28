# Safe Android TV / TCL G07 Debloat Field Notes

Field-tested on a **TCL G07 (`TCL-EU-RTD51A-S1`, Realtek RTD2851A, 2 GB RAM, 32-bit `armeabi-v7a`, Android TV 11 / Google TV, build AR20)**.

Always use `adb shell pm disable-user --user 0 <pkg>` instead of uninstalling system packages—every change is 100% reversible via `pm enable --user 0 <pkg>`.

## Critical Safety Warnings

1. **DO NOT disable `com.tcl.suspension`**
   - Despite its name, this is TCL's `Quick_Panel`. Disabling it breaks the physical remote's **Input / Source** button and quick settings overlay.
2. **Check Wi-Fi ownership BEFORE disabling `com.google.android.tungsten.setupwraith`**
   - On Google TV, `setupwraith/.RecoveryActivity` has `priority=1` and will hijack the physical **Home** button once `launcherx` is disabled.
   - However, if you originally connected to Wi-Fi during Google TV first-time setup, `setupwraith` owns that saved Wi-Fi profile (`dumpsys wifi | grep cname=`). Disabling it before transferring ownership can drop your Wi-Fi!
   - **Fix:** Open **Settings → Network & Internet**, forget and reconnect to your Wi-Fi once so `com.android.tv.settings` owns the saved network (`cname=com.android.tv.settings`). Then disabling `setupwraith` is safe and permanently hands the physical **Home** button to FerrisTV OS.
3. **Keep core TV hardware packages:**
   - `com.tcl.tv`, `com.tcl.tvinput`, `com.tvos`, `com.tcl.settings`, `com.tcl.system.server`, `com.tcl.providers.config`, `com.tcl.autopair`, `com.tcl.keyhelp`, `com.tcl.initsetup`, `com.tcl.suspension`, `com.android.tv.settings`, `com.android.systemui`, `com.android.bluetooth`.

## Verified Safe Debloat Packages

### Tier 1 — TCL Bloat, Ads & Trackers
```sh
for pkg in \
  com.tcl.guard \
  com.tcl.ttvs \
  com.tcl.waterfall.overseas \
  com.tcl.dashboard \
  com.tcl.partnercustomizer \
  com.tcl.esticker \
  com.tcl.notereminder \
  com.tcl.tv.tclhome_passive \
  com.tcl.t_solo \
  com.tcl.channelplus \
  com.tcl.MultiScreenInteraction_TV \
  com.tcl.miracast \
  com.tcl.useragreement \
  com.tcl.hotelmenu \
  com.tcl.ui_mediaCenter \
  com.tcl.android.webview; do
  adb shell pm disable-user --user 0 "$pkg"
done
```
*(Note: `com.tcl.ttvs` includes Samba ACR permissions and TCL's OTA update checker. Re-enable briefly only if you want to check for firmware updates. Only disable `com.tcl.android.webview` if `adb shell dumpsys webviewupdate` confirms `com.google.android.webview` is active. Because `com.tcl.guard` shares `android.uid.system`, TCL's system services may still respawn it after `pm disable-user`; use `adb shell pm uninstall -k --user 0 com.tcl.guard` to keep it stopped—reversible via `adb shell cmd package install-existing com.tcl.guard`.)*

### Extra RAM Win — Duplicate Keyboard
On TCL G07 EU builds, `com.tcl.inputmethod.international` (~11 MB) is the active default IME (`adb shell ime list -s`), while Gboard (`com.google.android.inputmethod.latin`) idles in RAM at **~42 MB PSS**. Verify your active IME first, then disable the unused one:
```sh
adb shell ime list -s
adb shell pm disable-user --user 0 com.google.android.inputmethod.latin
```

### Tier 2 — Stock Google TV Launcher, Ambient Mode & Unused Android Services
*(Install FerrisTV OS FIRST before disabling `launcherx`!)*
```sh
for pkg in \
  android.autoinstalls.config.google.gtvpai \
  com.android.deskclock \
  com.android.printspooler \
  com.android.providers.calendar \
  com.android.settings.intelligence \
  com.android.wallpaper.livepicker \
  com.android.wallpaperbackup \
  com.google.android.apps.nbu.smartconnect.tv \
  com.google.android.apps.tv.dreamx \
  com.google.android.apps.tv.launcherx \
  com.google.android.feedback \
  com.google.android.marvin.talkback \
  com.google.android.onetimeinitializer \
  com.google.android.partnersetup \
  com.google.android.syncadapters.calendar \
  com.google.android.tts \
  com.google.android.tv.assistant; do
  adb shell pm disable-user --user 0 "$pkg"
done
```

### Tier 3 — Optional Full De-Google / "Dumb Display" Mode (For Apple TV / External Box Users)
```sh
for pkg in \
  com.amazon.amazonvideo.livingroom \
  com.netflix.ninja \
  com.google.android.youtube.tv \
  tv.wuaki.apptv \
  com.android.vending \
  com.google.android.gms \
  com.google.android.gsf \
  com.google.android.sss.authbridge; do
  adb shell pm disable-user --user 0 "$pkg"
done
```

## Speed & Privacy Settings (Android TV 11+)
```sh
adb shell settings put global window_animation_scale 0
adb shell settings put global transition_animation_scale 0
adb shell settings put global animator_duration_scale 0
adb shell settings put secure send_action_app_error 0
adb shell settings put secure screensaver_enabled 0
adb shell settings put global private_dns_specifier dns.adguard-dns.com
adb shell settings put global private_dns_mode hostname
```

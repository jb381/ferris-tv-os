use serde_json::Value;
use std::path::Path;

pub struct RgbaIcon {
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
}

pub struct CatalogEntry {
    pub name: String,
    pub repo: String,
    pub description: String,
    pub package: Option<String>,
    pub asset_hint: Option<String>,
    pub icon_url: Option<String>,
    pub use_ferris_icon: bool,
    pub installed_version: Option<String>,
    pub latest_tag: Option<String>,
    pub apk_name: Option<String>,
    pub apk_url: Option<String>,
    pub apk_size: u64,
    pub custom: bool,
}

impl CatalogEntry {
    pub fn clone_meta(&self) -> Self {
        Self {
            name: self.name.clone(),
            repo: self.repo.clone(),
            description: self.description.clone(),
            package: self.package.clone(),
            asset_hint: self.asset_hint.clone(),
            icon_url: self.icon_url.clone(),
            use_ferris_icon: self.use_ferris_icon,
            installed_version: self.installed_version.clone(),
            latest_tag: self.latest_tag.clone(),
            apk_name: self.apk_name.clone(),
            apk_url: self.apk_url.clone(),
            apk_size: self.apk_size,
            custom: self.custom,
        }
    }

    pub fn is_up_to_date(&self) -> bool {
        match (&self.installed_version, &self.latest_tag) {
            (Some(inst), Some(lat)) => {
                let ni = inst.trim_start_matches('v');
                let nl = lat.trim_start_matches('v');
                nl.contains(ni) || ni.contains(nl)
            }
            (Some(_), None) => true,
            _ => false,
        }
    }
}

pub fn default_catalog() -> Vec<CatalogEntry> {
    vec![
        CatalogEntry {
            name: "SmartTube".into(),
            repo: "yuliskov/SmartTube".into(),
            description: "Ad-free YouTube with SponsorBlock & 4K HDR".into(),
            package: Some("com.teamsmart.videomanager.tv".into()),
            asset_hint: Some("smarttube_stable".into()),
            icon_url: Some(
                "https://raw.githubusercontent.com/yuliskov/SmartTube/master/smarttubetv/src/ststable/res/mipmap-nodpi/app_icon.png"
                    .into(),
            ),
            use_ferris_icon: false,
            installed_version: None,
            latest_tag: None,
            apk_name: None,
            apk_url: None,
            apk_size: 0,
            custom: false,
        },
        CatalogEntry {
            name: "FerrisTV OS".into(),
            repo: "jb381/ferris-tv-os".into(),
            description: "Pure-Rust OpenGL ES 2.0 TV home shell".into(),
            package: Some("dev.ferristv.os".into()),
            asset_hint: Some("ferris-tv-os".into()),
            icon_url: None,
            use_ferris_icon: true,
            installed_version: None,
            latest_tag: None,
            apk_name: None,
            apk_url: None,
            apk_size: 0,
            custom: false,
        },
        CatalogEntry {
            name: "Jellyfin TV".into(),
            repo: "jellyfin/jellyfin-androidtv".into(),
            description: "Self-hosted movies, shows & live TV".into(),
            package: Some("org.jellyfin.androidtv".into()),
            asset_hint: Some("release".into()),
            icon_url: Some("https://github.com/jellyfin.png?size=200".into()),
            use_ferris_icon: false,
            installed_version: None,
            latest_tag: None,
            apk_name: None,
            apk_url: None,
            apk_size: 0,
            custom: false,
        },
        CatalogEntry {
            name: "Moonlight".into(),
            repo: "moonlight-stream/moonlight-android".into(),
            description: "Low-latency Sunshine & PC game streaming".into(),
            package: Some("com.limelight".into()),
            asset_hint: Some("nonroot".into()),
            icon_url: Some(
                "https://raw.githubusercontent.com/moonlight-stream/moonlight-android/master/app/src/main/res/mipmap-xxxhdpi/ic_launcher.png"
                    .into(),
            ),
            use_ferris_icon: false,
            installed_version: None,
            latest_tag: None,
            apk_name: None,
            apk_url: None,
            apk_size: 0,
            custom: false,
        },
        CatalogEntry {
            name: "Nova Video Player".into(),
            repo: "nova-video-player/aos-AVP".into(),
            description: "Local, USB, SMB & NAS media player".into(),
            package: Some("org.courville.nova".into()),
            asset_hint: Some("release".into()),
            icon_url: Some("https://github.com/nova-video-player.png?size=200".into()),
            use_ferris_icon: false,
            installed_version: None,
            latest_tag: None,
            apk_name: None,
            apk_url: None,
            apk_size: 0,
            custom: false,
        },
        CatalogEntry {
            name: "Aerial Views".into(),
            repo: "theothernt/AerialViews".into(),
            description: "4K Dolby Vision & HDR Apple TV screensaver".into(),
            package: Some("com.neilturner.aerialviews".into()),
            asset_hint: None,
            icon_url: Some(
                "https://raw.githubusercontent.com/theothernt/AerialViews/master/app/src/main/res/mipmap-xxxhdpi/ic_launcher.webp"
                    .into(),
            ),
            use_ferris_icon: false,
            installed_version: None,
            latest_tag: None,
            apk_name: None,
            apk_url: None,
            apk_size: 0,
            custom: false,
        },
        CatalogEntry {
            name: "Obtainium".into(),
            repo: "ImranR98/Obtainium".into(),
            description: "Track & update arbitrary GitHub & F-Droid apps".into(),
            package: Some("dev.imranr.obtainium".into()),
            asset_hint: None,
            icon_url: Some(
                "https://raw.githubusercontent.com/ImranR98/Obtainium/main/assets/graphics/icon_small.png"
                    .into(),
            ),
            use_ferris_icon: false,
            installed_version: None,
            latest_tag: None,
            apk_name: None,
            apk_url: None,
            apk_size: 0,
            custom: false,
        },
    ]
}

pub fn make_custom_entry(repo: String) -> CatalogEntry {
    let owner = repo.split('/').next().unwrap_or("");
    let name = repo.split('/').nth(1).unwrap_or(&repo).to_string();
    let icon_url = if !owner.is_empty() {
        Some(format!("https://github.com/{}.png?size=200", owner))
    } else {
        None
    };
    CatalogEntry {
        name,
        repo,
        description: "Custom GitHub Releases repository".into(),
        package: None,
        asset_hint: None,
        icon_url,
        use_ferris_icon: false,
        installed_version: None,
        latest_tag: None,
        apk_name: None,
        apk_url: None,
        apk_size: 0,
        custom: true,
    }
}

pub fn load_custom_repos(path: &Path) -> Vec<CatalogEntry> {
    let Ok(text) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') || !trimmed.contains('/') {
            continue;
        }
        out.push(make_custom_entry(trimmed.to_string()));
    }
    out
}

pub fn save_custom_repos(path: &Path, entries: &[CatalogEntry]) {
    let lines: Vec<&str> = entries
        .iter()
        .filter(|e| e.custom)
        .map(|e| e.repo.as_str())
        .collect();
    let _ = std::fs::write(path, lines.join("\n"));
}

#[derive(Clone, Debug)]
pub struct ReleaseAsset {
    pub tag: String,
    pub name: String,
    pub url: String,
    pub size: u64,
}

pub fn pick_best_apk(
    json_str: &str,
    device_abi: &str,
    asset_hint: Option<&str>,
) -> Option<ReleaseAsset> {
    let root: Value = serde_json::from_str(json_str).ok()?;
    let tag = root.get("tag_name")?.as_str()?.to_string();
    let assets = root.get("assets")?.as_array()?;

    let abi_lower = device_abi.to_lowercase();
    let is_arm64 = abi_lower.contains("arm64") || abi_lower.contains("aarch64");
    let is_armv7 = abi_lower.contains("armeabi-v7a") || abi_lower.contains("armv7");
    let hint_lower = asset_hint.map(|h| h.to_lowercase());

    let mut best: Option<(i32, ReleaseAsset)> = None;

    for a in assets {
        let Some(name) = a.get("name").and_then(|v| v.as_str()) else {
            continue;
        };
        let lower = name.to_lowercase();
        if !lower.ends_with(".apk") {
            continue;
        }
        let Some(url) = a.get("browser_download_url").and_then(|v| v.as_str()) else {
            continue;
        };
        let size = a.get("size").and_then(|v| v.as_u64()).unwrap_or(0);

        let mut score: i32 = 0;

        if let Some(ref hint) = hint_lower {
            if lower.contains(hint) {
                score += 60;
            }
        }
        if lower.contains("debug") {
            score -= 80;
        }
        if lower.contains("x86") {
            score -= 100;
        }
        if lower.contains("root") && !lower.contains("nonroot") {
            score -= 70;
        }
        if lower.contains("fdroid") {
            score -= 5;
        }

        if is_arm64 {
            if lower.contains("arm64-v8a") || lower.contains("arm64") {
                score += 50;
            } else if lower.contains("armeabi-v7a") || lower.contains("armv7") {
                score += 10;
            } else if lower.contains("universal") {
                score += 30;
            } else {
                score += 20;
            }
        } else if is_armv7 {
            if lower.contains("armeabi-v7a") || lower.contains("armv7") {
                score += 50;
            } else if lower.contains("arm64") {
                score -= 100;
            } else if lower.contains("universal") {
                score += 30;
            } else {
                score += 20;
            }
        } else if lower.contains("universal") {
            score += 30;
        }

        if lower.contains("release") || lower.contains("stable") {
            score += 10;
        }

        let cand = ReleaseAsset {
            tag: tag.clone(),
            name: name.to_string(),
            url: url.to_string(),
            size,
        };
        if best.as_ref().map(|(s, _)| score > *s).unwrap_or(true) {
            best = Some((score, cand));
        }
    }

    best.and_then(|(score, asset)| if score > -50 { Some(asset) } else { None })
}

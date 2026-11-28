use serde_json::Value;
use std::path::Path;

#[derive(Clone, Debug)]
pub struct CatalogEntry {
    pub name: String,
    pub repo: String,
    pub description: String,
    pub package: Option<String>,
    pub asset_hint: Option<String>,
    pub accent: [f32; 3],
    pub installed_version: Option<String>,
    pub latest_tag: Option<String>,
    pub apk_name: Option<String>,
    pub apk_url: Option<String>,
    pub apk_size: u64,
    pub custom: bool,
}

pub fn default_catalog() -> Vec<CatalogEntry> {
    vec![
        CatalogEntry {
            name: "SmartTube".into(),
            repo: "yuliskov/SmartTube".into(),
            description: "Ad-free YouTube + SponsorBlock + 4K HDR (no GMS)".into(),
            package: Some("com.teamsmart.videomanager.tv".into()),
            asset_hint: Some("smarttube_stable".into()),
            accent: [239.0 / 255.0, 68.0 / 255.0, 68.0 / 255.0],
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
            description: "Self-update your pure-Rust GLES2 TV shell".into(),
            package: Some("dev.ferristv.os".into()),
            asset_hint: Some("ferris-tv-os".into()),
            accent: [247.0 / 255.0, 76.0 / 255.0, 0.0],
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
            description: "Open-source self-hosted movies, TV & music".into(),
            package: Some("org.jellyfin.androidtv".into()),
            asset_hint: Some("release".into()),
            accent: [168.0 / 255.0, 85.0 / 255.0, 247.0 / 255.0],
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
            description: "Low-latency Sunshine / GameStream PC streaming".into(),
            package: Some("com.limelight".into()),
            asset_hint: Some("nonroot".into()),
            accent: [56.0 / 255.0, 189.0 / 255.0, 248.0 / 255.0],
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
            description: "Open-source local, USB, SMB & NAS video player".into(),
            package: Some("org.courville.nova".into()),
            asset_hint: Some("release".into()),
            accent: [52.0 / 255.0, 211.0 / 255.0, 153.0 / 255.0],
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
            description: "4K Dolby Vision & HDR Apple TV–style screensaver".into(),
            package: Some("com.neilturner.aerialviews".into()),
            asset_hint: None,
            accent: [251.0 / 255.0, 191.0 / 255.0, 36.0 / 255.0],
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
            description: "Track & update apps from GitHub, GitLab & F-Droid".into(),
            package: Some("dev.imranr.obtainium".into()),
            asset_hint: None,
            accent: [148.0 / 255.0, 163.0 / 255.0, 184.0 / 255.0],
            installed_version: None,
            latest_tag: None,
            apk_name: None,
            apk_url: None,
            apk_size: 0,
            custom: false,
        },
    ]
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
        let repo = trimmed.to_string();
        let name = repo.split('/').nth(1).unwrap_or(&repo).to_string();
        out.push(CatalogEntry {
            name,
            repo,
            description: "Custom GitHub Releases repository".into(),
            package: None,
            asset_hint: None,
            accent: [96.0 / 255.0, 165.0 / 255.0, 250.0 / 255.0],
            installed_version: None,
            latest_tag: None,
            apk_name: None,
            apk_url: None,
            apk_size: 0,
            custom: true,
        });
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

/// Parses GitHub `/releases/latest` JSON and selects the best APK for the TV's CPU ABI.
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

        // Strongly penalize debug / x86 / rooted builds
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

        // Exact ABI matching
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

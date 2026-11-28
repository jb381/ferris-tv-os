use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

pub struct RgbaIcon {
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
}

pub struct CatalogEntry {
    pub id: String,
    pub name: String,
    pub repo: String,
    pub description: String,
    pub packages: Vec<String>,
    pub asset_hint: Option<String>,
    pub icon_url: Option<String>,
    pub use_ferris_icon: bool,
    pub installed_package: Option<String>,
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
            id: self.id.clone(),
            name: self.name.clone(),
            repo: self.repo.clone(),
            description: self.description.clone(),
            packages: self.packages.clone(),
            asset_hint: self.asset_hint.clone(),
            icon_url: self.icon_url.clone(),
            use_ferris_icon: self.use_ferris_icon,
            installed_package: self.installed_package.clone(),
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
                let vi = parse_version_nums(inst);
                let vl = parse_version_nums(lat);
                if !vi.is_empty() && !vl.is_empty() {
                    let len = vi.len().max(vl.len());
                    for i in 0..len {
                        let a = vi.get(i).copied().unwrap_or(0);
                        let b = vl.get(i).copied().unwrap_or(0);
                        if a != b {
                            return a > b;
                        }
                    }
                    return true;
                }
                let ni = inst.trim_start_matches('v').to_lowercase();
                let nl = lat.trim_start_matches('v').to_lowercase();
                !ni.is_empty() && !nl.is_empty() && (nl.contains(&ni) || ni.contains(&nl))
            }
            (Some(_), None) => true,
            _ => false,
        }
    }
}

fn parse_version_nums(s: &str) -> Vec<u32> {
    let mut nums = Vec::new();
    let mut cur: Option<u32> = None;
    for b in s.bytes() {
        if b.is_ascii_digit() {
            let d = (b - b'0') as u32;
            cur = Some(cur.unwrap_or(0).saturating_mul(10).saturating_add(d));
        } else {
            if let Some(n) = cur.take() {
                nums.push(n);
                if nums.len() >= 4 {
                    break;
                }
            }
            if !nums.is_empty() && b != b'.' && b != b'-' {
                break;
            }
        }
    }
    if let Some(n) = cur {
        if nums.len() < 4 {
            nums.push(n);
        }
    }
    nums
}

pub fn default_catalog() -> Vec<CatalogEntry> {
    vec![
        CatalogEntry {
            id: "smarttube".into(),
            name: "SmartTube".into(),
            repo: "yuliskov/SmartTube".into(),
            description: "Ad-free YouTube with SponsorBlock & 4K HDR".into(),
            packages: vec![
                "org.smarttube.stable".into(),
                "com.teamsmart.videomanager.tv".into(),
                "org.smarttube.beta".into(),
                "com.liskovsoft.smarttubetv.beta".into(),
            ],
            asset_hint: Some("smarttube_stable".into()),
            icon_url: Some(
                "https://raw.githubusercontent.com/yuliskov/SmartTube/master/smarttubetv/src/ststable/res/mipmap-nodpi/app_icon.png"
                    .into(),
            ),
            use_ferris_icon: false,
            installed_package: None,
            installed_version: None,
            latest_tag: None,
            apk_name: None,
            apk_url: None,
            apk_size: 0,
            custom: false,
        },
        CatalogEntry {
            id: "ferris-tv-os".into(),
            name: "FerrisTV OS".into(),
            repo: "jb381/ferris-tv-os".into(),
            description: "Pure-Rust OpenGL ES 2.0 TV home shell".into(),
            packages: vec!["dev.ferristv.os".into()],
            asset_hint: Some("ferris-tv-os".into()),
            icon_url: None,
            use_ferris_icon: true,
            installed_package: None,
            installed_version: None,
            latest_tag: None,
            apk_name: None,
            apk_url: None,
            apk_size: 0,
            custom: false,
        },
        CatalogEntry {
            id: "jellyfin".into(),
            name: "Jellyfin TV".into(),
            repo: "jellyfin/jellyfin-androidtv".into(),
            description: "Self-hosted movies, shows & live TV".into(),
            packages: vec!["org.jellyfin.androidtv".into()],
            asset_hint: Some("release".into()),
            icon_url: Some("https://github.com/jellyfin.png?size=200".into()),
            use_ferris_icon: false,
            installed_package: None,
            installed_version: None,
            latest_tag: None,
            apk_name: None,
            apk_url: None,
            apk_size: 0,
            custom: false,
        },
        CatalogEntry {
            id: "moonlight".into(),
            name: "Moonlight".into(),
            repo: "moonlight-stream/moonlight-android".into(),
            description: "Low-latency Sunshine & PC game streaming".into(),
            packages: vec!["com.limelight".into(), "com.limelight.root".into()],
            asset_hint: Some("nonroot".into()),
            icon_url: Some(
                "https://raw.githubusercontent.com/moonlight-stream/moonlight-android/master/app/src/main/res/mipmap-xxxhdpi/ic_launcher.png"
                    .into(),
            ),
            use_ferris_icon: false,
            installed_package: None,
            installed_version: None,
            latest_tag: None,
            apk_name: None,
            apk_url: None,
            apk_size: 0,
            custom: false,
        },
        CatalogEntry {
            id: "nova".into(),
            name: "Nova Video Player".into(),
            repo: "nova-video-player/aos-AVP".into(),
            description: "Local, USB, SMB & NAS media player".into(),
            packages: vec!["org.courville.nova".into()],
            asset_hint: Some("release".into()),
            icon_url: Some("https://github.com/nova-video-player.png?size=200".into()),
            use_ferris_icon: false,
            installed_package: None,
            installed_version: None,
            latest_tag: None,
            apk_name: None,
            apk_url: None,
            apk_size: 0,
            custom: false,
        },
        CatalogEntry {
            id: "aerial-views".into(),
            name: "Aerial Views".into(),
            repo: "theothernt/AerialViews".into(),
            description: "4K Dolby Vision & HDR Apple TV screensaver".into(),
            packages: vec!["com.neilturner.aerialviews".into()],
            asset_hint: None,
            icon_url: Some(
                "https://raw.githubusercontent.com/theothernt/AerialViews/master/app/src/main/res/mipmap-xxxhdpi/ic_launcher.webp"
                    .into(),
            ),
            use_ferris_icon: false,
            installed_package: None,
            installed_version: None,
            latest_tag: None,
            apk_name: None,
            apk_url: None,
            apk_size: 0,
            custom: false,
        },
        CatalogEntry {
            id: "obtainium".into(),
            name: "Obtainium".into(),
            repo: "ImranR98/Obtainium".into(),
            description: "Track & update arbitrary GitHub & F-Droid apps".into(),
            packages: vec![
                "dev.imranr.obtainium".into(),
                "dev.imranr.obtainium.fdroid".into(),
            ],
            asset_hint: None,
            icon_url: Some(
                "https://raw.githubusercontent.com/ImranR98/Obtainium/main/assets/graphics/icon_small.png"
                    .into(),
            ),
            use_ferris_icon: false,
            installed_package: None,
            installed_version: None,
            latest_tag: None,
            apk_name: None,
            apk_url: None,
            apk_size: 0,
            custom: false,
        },
        CatalogEntry {
            id: "ferris-store".into(),
            name: "Ferris Store".into(),
            repo: "jb381/ferris-tv-os".into(),
            description: "GitHub Releases sideloader & updater".into(),
            packages: vec!["dev.ferristv.store".into()],
            asset_hint: Some("ferris-store".into()),
            icon_url: None,
            use_ferris_icon: true,
            installed_package: None,
            installed_version: None,
            latest_tag: None,
            apk_name: None,
            apk_url: None,
            apk_size: 0,
            custom: false,
        },
    ]
}

pub fn make_custom_entry(repo: String, known_pkg: Option<String>) -> CatalogEntry {
    let owner = repo.split('/').next().unwrap_or("");
    let name = repo.split('/').nth(1).unwrap_or(&repo).to_string();
    let icon_url = if !owner.is_empty() {
        Some(format!("https://github.com/{}.png?size=200", owner))
    } else {
        None
    };
    let id = format!("custom:{}", repo.to_lowercase());
    let packages = known_pkg.into_iter().collect();
    CatalogEntry {
        id,
        name,
        repo,
        description: "Custom GitHub Releases repository".into(),
        packages,
        asset_hint: None,
        icon_url,
        use_ferris_icon: false,
        installed_package: None,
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
        let mut parts = trimmed.splitn(2, '|');
        let repo = parts.next().unwrap_or("").trim();
        let pkg = parts
            .next()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        if repo.contains('/') {
            out.push(make_custom_entry(repo.to_string(), pkg));
        }
    }
    out
}

pub fn save_custom_repos(path: &Path, entries: &[CatalogEntry]) {
    let lines: Vec<String> = entries
        .iter()
        .filter(|e| e.custom)
        .map(|e| {
            if let Some(pkg) = e.packages.first() {
                format!("{}|{}", e.repo, pkg)
            } else {
                e.repo.clone()
            }
        })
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

pub fn score_apk_name(name: &str, device_abi: &str, asset_hint: Option<&str>) -> Option<i32> {
    let lower = name.to_lowercase();
    if !lower.ends_with(".apk") {
        return None;
    }

    let abi_lower = device_abi.to_lowercase();
    let is_arm64 = abi_lower.contains("arm64") || abi_lower.contains("aarch64");
    let is_armv7 = abi_lower.contains("armeabi-v7a") || abi_lower.contains("armv7");
    let hint_lower = asset_hint.map(|h| h.to_lowercase());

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

    if score > -50 {
        Some(score)
    } else {
        None
    }
}

pub fn pick_best_apk(
    json_str: &str,
    device_abi: &str,
    asset_hint: Option<&str>,
) -> Option<ReleaseAsset> {
    let root: Value = serde_json::from_str(json_str).ok()?;
    let tag = root.get("tag_name")?.as_str()?.to_string();
    let assets = root.get("assets")?.as_array()?;

    let mut best: Option<(i32, ReleaseAsset)> = None;

    for a in assets {
        let Some(name) = a.get("name").and_then(|v| v.as_str()) else {
            continue;
        };
        let Some(score) = score_apk_name(name, device_abi, asset_hint) else {
            continue;
        };
        let Some(url) = a.get("browser_download_url").and_then(|v| v.as_str()) else {
            continue;
        };
        let size = a.get("size").and_then(|v| v.as_u64()).unwrap_or(0);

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

    best.map(|(_, asset)| asset)
}

/// Rate-limit-free fallback parser for GitHub's `expanded_assets/<tag>` HTML fragment.
pub fn pick_best_apk_from_html(
    tag: &str,
    html: &str,
    device_abi: &str,
    asset_hint: Option<&str>,
) -> Option<ReleaseAsset> {
    let mut best: Option<(i32, ReleaseAsset)> = None;
    let mut rest = html;
    while let Some(pos) = rest.find("href=\"") {
        rest = &rest[pos + 6..];
        let Some(end) = rest.find('"') else {
            break;
        };
        let href = &rest[..end];
        rest = &rest[end + 1..];

        if !href.contains("/releases/download/") || !href.to_lowercase().ends_with(".apk") {
            continue;
        }
        let Some(name) = href.rsplit('/').next() else {
            continue;
        };
        let Some(score) = score_apk_name(name, device_abi, asset_hint) else {
            continue;
        };
        let url = if href.starts_with("http") {
            href.to_string()
        } else {
            format!("https://github.com{}", href)
        };
        let cand = ReleaseAsset {
            tag: tag.to_string(),
            name: name.to_string(),
            url,
            size: 0,
        };
        if best.as_ref().map(|(s, _)| score > *s).unwrap_or(true) {
            best = Some((score, cand));
        }
    }
    best.map(|(_, asset)| asset)
}

fn now_epoch_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Loads cached release metadata from `cacheDir/releases_cache.json`.
/// Returns `(entries_map, is_fresh)` so the UI can show cached versions at 0 ms
/// even when stale, and skip network calls completely when fresh.
pub fn load_release_cache(
    path: &Path,
    max_age_secs: u64,
) -> (HashMap<String, ReleaseAsset>, bool) {
    let mut map = HashMap::new();
    let Ok(text) = std::fs::read_to_string(path) else {
        return (map, false);
    };
    let Ok(root) = serde_json::from_str::<Value>(&text) else {
        return (map, false);
    };
    let updated_at = root.get("updated_at").and_then(|v| v.as_u64()).unwrap_or(0);
    let age = now_epoch_secs().saturating_sub(updated_at);
    let fresh = updated_at > 0 && age < max_age_secs;

    if let Some(obj) = root.get("entries").and_then(|v| v.as_object()) {
        for (id, item) in obj {
            let Some(tag) = item.get("tag").and_then(|v| v.as_str()) else {
                continue;
            };
            let Some(name) = item.get("name").and_then(|v| v.as_str()) else {
                continue;
            };
            let Some(url) = item.get("url").and_then(|v| v.as_str()) else {
                continue;
            };
            let size = item.get("size").and_then(|v| v.as_u64()).unwrap_or(0);
            map.insert(
                id.clone(),
                ReleaseAsset {
                    tag: tag.to_string(),
                    name: name.to_string(),
                    url: url.to_string(),
                    size,
                },
            );
        }
    }
    (map, fresh)
}

pub fn save_release_cache(path: &Path, catalog: &[CatalogEntry]) {
    let mut entries = serde_json::Map::new();
    for e in catalog {
        if let (Some(tag), Some(name), Some(url)) = (&e.latest_tag, &e.apk_name, &e.apk_url) {
            entries.insert(
                e.id.clone(),
                json!({
                    "tag": tag,
                    "name": name,
                    "url": url,
                    "size": e.apk_size,
                }),
            );
        }
    }
    if entries.is_empty() {
        return;
    }
    let payload = json!({
        "updated_at": now_epoch_secs(),
        "entries": entries,
    });
    if let Ok(text) = serde_json::to_string(&payload) {
        let _ = std::fs::write(path, text);
    }
}

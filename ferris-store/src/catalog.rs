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
    pub release: Option<ReleaseAsset>,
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
            release: self.release.clone(),
            custom: self.custom,
        }
    }

    pub fn latest_tag(&self) -> Option<&str> {
        self.release.as_ref().map(|release| release.tag.as_str())
    }

    pub fn apk_size(&self) -> u64 {
        self.release.as_ref().map_or(0, |release| release.size)
    }

    pub fn is_up_to_date(&self) -> bool {
        match (self.installed_version.as_deref(), self.latest_tag()) {
            (Some(installed), Some(latest)) => {
                let latest = if self.id == "smarttube" {
                    latest
                        .strip_suffix('s')
                        .or_else(|| latest.strip_suffix('b'))
                        .unwrap_or(latest)
                } else {
                    latest
                };
                match (parse_version(installed), parse_version(latest)) {
                    (Some(a), Some(b)) => a.cmp_precedence(&b).is_ge(),
                    _ => installed.eq_ignore_ascii_case(latest),
                }
            }
            (Some(_), None) => true,
            _ => false,
        }
    }
}

fn parse_version(input: &str) -> Option<semver::Version> {
    // Projects commonly tag releases as vX.Y, X.Y.Z, or with a product prefix.
    let start = input.find(|c: char| c.is_ascii_digit())?;
    let version = input[start..].trim();
    if let Ok(parsed) = semver::Version::parse(version) {
        return Some(parsed);
    }

    let suffix = version.find(['-', '+']).unwrap_or(version.len());
    let (core, suffix) = version.split_at(suffix);
    let fields = core.split('.').count();
    if fields <= 3 {
        let normalized = format!("{core}{}{suffix}", ".0".repeat(3 - fields));
        return semver::Version::parse(&normalized).ok();
    }
    None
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
            release: None,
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
            release: None,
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
            release: None,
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
            release: None,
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
            release: None,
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
            release: None,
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
            release: None,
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
            release: None,
            custom: false,
        },
    ]
}

pub fn valid_repo(repo: &str) -> bool {
    let Some((owner, name)) = repo.split_once('/') else {
        return false;
    };
    !owner.is_empty()
        && !name.is_empty()
        && !matches!(name, "." | "..")
        && owner
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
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
        release: None,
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
        if valid_repo(repo)
            && !out
                .iter()
                .any(|e: &CatalogEntry| e.repo.eq_ignore_ascii_case(repo))
        {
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
    let _ = atomic_write(path, &lines.join("\n"));
}

#[derive(Clone, Debug)]
pub struct ReleaseAsset {
    pub tag: String,
    pub name: String,
    pub url: String,
    pub size: u64,
    pub digest: Option<String>,
    pub fetched_at: u64,
}

impl ReleaseAsset {
    pub fn is_fresh(&self, ttl: u64) -> bool {
        let now = now_epoch_secs();
        self.fetched_at > 0 && self.fetched_at <= now && now - self.fetched_at < ttl
    }
}

pub fn score_apk_name(name: &str, device_abis: &[String], asset_hint: Option<&str>) -> Option<i32> {
    let lower = name.to_ascii_lowercase();
    if !lower.ends_with(".apk") {
        return None;
    }

    let known_abi = [
        ("arm64-v8a", &["arm64", "aarch64"][..]),
        ("armeabi-v7a", &["armeabi-v7a", "armv7"][..]),
        ("x86_64", &["x86_64", "x86-64", "amd64"][..]),
        ("x86", &["x86", "i686"][..]),
    ]
    .into_iter()
    .find(|(_, names)| names.iter().any(|name| lower.contains(name)))
    .map(|(abi, _)| abi);

    let mut score = match known_abi {
        Some(abi) => {
            let rank = device_abis.iter().position(|supported| supported == abi)?;
            if rank == 0 {
                50
            } else {
                10
            }
        }
        None if lower.contains("universal") => 30,
        None => 20,
    };

    if let Some(hint) = asset_hint {
        let matched = lower.contains(&hint.to_ascii_lowercase());
        // The Ferris projects share a release and publish two distinct APKs.
        if hint.starts_with("ferris-") && !matched {
            return None;
        }
        if matched {
            score += 60;
        }
    }
    if lower.contains("debug") {
        score -= 80;
    }
    if lower.contains("root") && !lower.contains("nonroot") {
        score -= 70;
    }
    if lower.contains("fdroid") {
        score -= 5;
    }
    if lower.contains("release") || lower.contains("stable") {
        score += 10;
    }

    (score > -50).then_some(score)
}

fn release_url(url: &str) -> Option<String> {
    let path = url.strip_prefix("https://github.com").unwrap_or(url);
    let slug = path.strip_prefix('/')?.split_once("/releases/download/")?.0;
    valid_repo(slug).then(|| format!("https://github.com{path}"))
}

pub fn pick_best_apk(
    json_str: &str,
    device_abis: &[String],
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
        let Some(score) = score_apk_name(name, device_abis, asset_hint) else {
            continue;
        };
        let Some(url) = a
            .get("browser_download_url")
            .and_then(Value::as_str)
            .and_then(release_url)
        else {
            continue;
        };
        let size = a.get("size").and_then(|v| v.as_u64()).unwrap_or(0);

        let cand = ReleaseAsset {
            tag: tag.clone(),
            name: name.to_string(),
            url,
            size,
            digest: a.get("digest").and_then(Value::as_str).map(str::to_owned),
            fetched_at: now_epoch_secs(),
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
    device_abis: &[String],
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
        let Some(score) = score_apk_name(name, device_abis, asset_hint) else {
            continue;
        };
        let Some(url) = release_url(href) else {
            continue;
        };
        let cand = ReleaseAsset {
            tag: tag.to_string(),
            name: name.to_string(),
            url,
            size: 0,
            digest: None,
            fetched_at: now_epoch_secs(),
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

/// Old cache files have no per-entry ABI or timestamp. Refresh them before use.
pub fn load_release_cache(path: &Path, abis: &[String]) -> HashMap<String, ReleaseAsset> {
    let Some(root) = std::fs::read_to_string(path)
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
    else {
        return HashMap::new();
    };
    if root.get("abis") != Some(&json!(abis)) {
        return HashMap::new();
    }
    root.get("entries")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .filter_map(|(id, item)| {
            Some((
                id.clone(),
                ReleaseAsset {
                    tag: item.get("tag")?.as_str()?.to_owned(),
                    name: item.get("name")?.as_str()?.to_owned(),
                    url: release_url(item.get("url")?.as_str()?)?,
                    size: item.get("size")?.as_u64()?,
                    digest: item
                        .get("digest")
                        .and_then(Value::as_str)
                        .map(str::to_owned),
                    fetched_at: item.get("fetched_at")?.as_u64()?,
                },
            ))
        })
        .collect()
}

pub fn save_release_cache(path: &Path, catalog: &[CatalogEntry], abis: &[String]) {
    let entries: serde_json::Map<String, Value> = catalog
        .iter()
        .filter_map(|entry| {
            let asset = entry.release.as_ref()?;
            Some((
                entry.id.clone(),
                json!({
                    "tag": asset.tag,
                    "name": asset.name,
                    "url": asset.url,
                    "size": asset.size,
                    "digest": asset.digest,
                    "fetched_at": asset.fetched_at,
                }),
            ))
        })
        .collect();
    let payload = json!({ "abis": abis, "entries": entries });
    if let Ok(text) = serde_json::to_string(&payload) {
        let _ = atomic_write(path, &text);
    }
}

fn atomic_write(path: &Path, text: &str) -> std::io::Result<()> {
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, text)?;
    std::fs::rename(tmp, path)
}

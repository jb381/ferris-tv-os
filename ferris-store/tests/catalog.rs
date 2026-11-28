#[allow(dead_code)]
#[path = "../src/catalog.rs"]
mod catalog;

use catalog::{
    default_catalog, load_release_cache, pick_best_apk, pick_best_apk_from_html,
    save_release_cache, score_apk_name, valid_repo, ReleaseAsset,
};
use serde_json::json;
use std::time::{SystemTime, UNIX_EPOCH};

fn abis(names: &[&str]) -> Vec<String> {
    names.iter().map(|name| name.to_string()).collect()
}

#[test]
fn unsupported_abis_cannot_be_outweighed_by_name_hints() {
    let armv7 = abis(&["armeabi-v7a"]);
    for name in [
        "ferris-tv-os-arm64-v8a-release.apk",
        "ferris-tv-os-aarch64.apk",
        "ferris-tv-os-x86_64-release.apk",
    ] {
        assert_eq!(score_apk_name(name, &armv7, Some("ferris-tv-os")), None);
    }

    let name = "ferris-tv-os-armeabi-v7a.apk";
    assert_eq!(score_apk_name(name, &abis(&["arm64-v8a"]), None), None);
    assert!(score_apk_name(name, &abis(&["arm64-v8a", "armeabi-v7a"]), None).is_some());
}

#[test]
fn ferris_apks_are_selected_by_product_in_both_release_formats() {
    let abi = abis(&["armeabi-v7a"]);
    let sibling = "ferris-store-armeabi-v7a.apk";
    let launcher = "ferris-tv-os-universal.apk";
    let path = "/jb381/ferris-tv-os/releases/download/v0.9.0/";
    let asset = |name| json!({"name": name, "browser_download_url": format!("https://github.com{path}{name}"), "size": 1});
    let response = |assets| json!({"tag_name": "v0.9.0", "assets": assets}).to_string();

    assert!(pick_best_apk(&response(vec![asset(sibling)]), &abi, Some("ferris-tv-os")).is_none());
    let both = response(vec![asset(sibling), asset(launcher)]);
    assert_eq!(
        pick_best_apk(&both, &abi, Some("ferris-tv-os"))
            .unwrap()
            .name,
        launcher
    );

    let html = format!("<a href=\"{path}{sibling}\">Download</a>");
    assert!(pick_best_apk_from_html("v0.9.0", &html, &abi, Some("ferris-tv-os")).is_none());
    let html = format!("{html}<a href=\"{path}{launcher}\">Download</a>");
    assert_eq!(
        pick_best_apk_from_html("v0.9.0", &html, &abi, Some("ferris-tv-os"))
            .unwrap()
            .name,
        launcher
    );
}

#[test]
fn versions_handle_prereleases_and_publisher_tags() {
    let mut entries = default_catalog();
    let mut release = ReleaseAsset {
        tag: "v1.2.3".into(),
        name: String::new(),
        url: String::new(),
        size: 0,
        digest: None,
        fetched_at: 0,
    };
    let launcher = entries
        .iter_mut()
        .find(|entry| entry.id == "ferris-tv-os")
        .unwrap();
    launcher.installed_version = Some("1.2.3-rc.1".into());
    launcher.release = Some(release.clone());
    assert!(!launcher.is_up_to_date());
    launcher.installed_version = Some("1.2.3+local".into());
    assert!(launcher.is_up_to_date());

    let smarttube = entries
        .iter_mut()
        .find(|entry| entry.id == "smarttube")
        .unwrap();
    release.tag = "32.80s".into();
    smarttube.installed_version = Some("32.80".into());
    smarttube.release = Some(release);
    assert!(smarttube.is_up_to_date());
}

#[test]
fn partial_refresh_preserves_other_repositories_age_and_checks_abi() {
    let mut catalog = default_catalog();
    let abi = abis(&["armeabi-v7a"]);
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    let path = std::env::temp_dir().join(format!(
        "ferris-release-cache-{}-{}",
        std::process::id(),
        now.as_nanos()
    ));
    let mut asset = ReleaseAsset {
        tag: "v1.0".into(),
        name: "app.apk".into(),
        url: "https://github.com/test/app/releases/download/v1.0/app.apk".into(),
        size: 1,
        digest: Some("sha256:example".into()),
        fetched_at: 1,
    };
    catalog[0].release = Some(asset.clone());
    catalog[1].release = Some(asset.clone());
    save_release_cache(&path, &catalog, &abi);

    asset.fetched_at = now.as_secs();
    asset.tag = "v2.0".into();
    catalog[0].release = Some(asset);
    save_release_cache(&path, &catalog, &abi);

    let cached = load_release_cache(&path, &abi);
    assert!(cached[&catalog[0].id].is_fresh(900));
    assert!(!cached[&catalog[1].id].is_fresh(900));
    assert_eq!(cached[&catalog[1].id].tag, "v1.0");
    assert_eq!(
        cached[&catalog[0].id].digest.as_deref(),
        Some("sha256:example")
    );
    assert!(load_release_cache(&path, &abis(&["arm64-v8a"])).is_empty());
    std::fs::remove_file(path).unwrap();
}

#[test]
fn rejects_invalid_repo_slugs() {
    assert!(valid_repo("valid-owner/repo.name_2"));
    for invalid in ["a/", "/b", "a/b/c", "a/..", "a/b?c"] {
        assert!(!valid_repo(invalid), "{invalid}");
    }
}

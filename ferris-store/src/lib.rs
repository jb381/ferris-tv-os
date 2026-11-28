mod android_net;
mod catalog;
mod gles;
mod store_ui;

use android_activity::input::{InputEvent, KeyAction, Keycode};
use android_activity::{AndroidApp, InputStatus, MainEvent, PollEvent, WindowManagerFlags};
use android_net::{
    check_and_forward_installer_intent, clear_window_background, decode_icon_bytes_via_android,
    get_app_dirs, get_installed_version, get_primary_abi, http_download_to_file, http_get_bytes,
    http_get_redirect_location, http_get_string, http_get_text, inspect_apk_package_name,
    install_apk_via_session, launch_package, make_activity_global_ref, open_app_info,
    uninstall_package,
};
use catalog::{
    default_catalog, load_custom_repos, load_release_cache, make_custom_entry, pick_best_apk,
    pick_best_apk_from_html, save_custom_repos, save_release_cache, CatalogEntry, ReleaseAsset,
    RgbaIcon,
};
use gles::{log_info, EGLNativeWindowType};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use store_ui::{
    focus_rect_for, AddRepoModal, AppAction, AppActionModal, AppActionOption, DownloadProgress,
    FocusRect, FocusZone, StoreRenderer, CATALOG_COLS, KB_ROWS,
};

const GLIDE_DURATION: Duration = Duration::from_millis(120);
const RELEASE_CACHE_TTL_SECS: u64 = 15 * 60; // 15 minutes

struct PendingInstall {
    apk_path: PathBuf,
    app_name: String,
    tag: String,
}

struct SharedWorker {
    checking_updates: bool,
    installing: bool,
    status: String,
    progress: Option<DownloadProgress>,
    release_updates: Vec<(String, ReleaseAsset)>,
    save_cache_needed: bool,
    learned_packages: Vec<(String, String)>,
    icon_updates: Vec<(String, RgbaIcon)>,
    pending_install: Option<PendingInstall>,
    dirty: bool,
}

struct FocusGlide {
    from: FocusRect,
    to: FocusRect,
    started_at: Option<Instant>,
}

impl FocusGlide {
    fn new(initial: FocusRect) -> Self {
        Self {
            from: initial,
            to: initial,
            started_at: None,
        }
    }
    fn current(&self) -> FocusRect {
        let Some(t0) = self.started_at else {
            return self.to;
        };
        let t = (t0.elapsed().as_secs_f32() / GLIDE_DURATION.as_secs_f32()).clamp(0.0, 1.0);
        let ease = 1.0 - (1.0 - t).powi(3);
        FocusRect::lerp(self.from, self.to, ease)
    }
    fn move_to(&mut self, target: FocusRect) {
        self.from = self.current();
        self.to = target;
        self.started_at = Some(Instant::now());
    }
    fn snap_to(&mut self, target: FocusRect) {
        self.from = target;
        self.to = target;
        self.started_at = None;
    }
    fn is_animating(&mut self) -> bool {
        if let Some(t0) = self.started_at {
            if t0.elapsed() < GLIDE_DURATION {
                return true;
            }
            self.from = self.to;
            self.started_at = None;
        }
        false
    }
}

fn refresh_installed_versions(app: &AndroidApp, catalog: &mut [CatalogEntry]) {
    for entry in catalog.iter_mut() {
        entry.installed_package = None;
        entry.installed_version = None;
        for pkg in &entry.packages {
            if let Some(ver) = get_installed_version(app, pkg) {
                entry.installed_package = Some(pkg.clone());
                entry.installed_version = Some(ver);
                break;
            }
        }
    }
}

fn sanitize_filename(id: &str) -> String {
    id.chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect()
}

fn build_app_action_modal(idx: usize, entry: &CatalogEntry) -> AppActionModal {
    let mut options = Vec::new();
    let is_installed = entry.installed_version.is_some();
    let is_up_to_date = entry.is_up_to_date();

    if let Some(ref pkg) = entry.installed_package {
        if pkg != "dev.ferristv.store" {
            options.push(AppActionOption {
                label: format!("Open {}", entry.name),
                destructive: false,
                action: AppAction::Open(pkg.clone()),
            });
        }
    }

    if is_installed {
        let label = if !is_up_to_date {
            match &entry.latest_tag {
                Some(tag) => format!("Update to {}", tag),
                None => "Check & Update".into(),
            }
        } else {
            match &entry.latest_tag {
                Some(tag) => format!("Reinstall {}", tag),
                None => "Reinstall Latest".into(),
            }
        };
        options.push(AppActionOption {
            label,
            destructive: false,
            action: AppAction::Install(idx),
        });
    } else {
        let label = match &entry.latest_tag {
            Some(tag) => format!("Install {}", tag),
            None => "Download & Install".into(),
        };
        options.push(AppActionOption {
            label,
            destructive: false,
            action: AppAction::Install(idx),
        });
    }

    if let Some(ref pkg) = entry.installed_package {
        if pkg != "dev.ferristv.os" {
            options.push(AppActionOption {
                label: format!("Uninstall {}", entry.name),
                destructive: true,
                action: AppAction::Uninstall(pkg.clone()),
            });
        }
        options.push(AppActionOption {
            label: "App Info / Cache / Force Stop".into(),
            destructive: false,
            action: AppAction::AppInfo(pkg.clone()),
        });
    }

    if entry.custom {
        options.push(AppActionOption {
            label: "Remove Repo from Catalog".into(),
            destructive: true,
            action: AppAction::RemoveRepo(idx),
        });
    }

    let subtitle = match (&entry.installed_package, &entry.installed_version) {
        (Some(pkg), Some(ver)) => format!("{}  ·  v{}", pkg, ver.trim_start_matches('v')),
        _ => entry.repo.clone(),
    };

    AppActionModal {
        title: entry.name.clone(),
        subtitle,
        options,
        selected: 0,
    }
}

fn spawn_fetch_icons(
    app: &AndroidApp,
    jobs: Vec<(String, String)>,
    icon_cache_dir: PathBuf,
    shared: Arc<Mutex<SharedWorker>>,
) {
    if jobs.is_empty() {
        return;
    }
    let Some((vm_raw, _gref)) = make_activity_global_ref(app) else {
        return;
    };

    std::thread::spawn(move || {
        let _ = std::fs::create_dir_all(&icon_cache_dir);
        // Fetch icons in parallel so cold starts populate all artwork in <1s!
        std::thread::scope(|s| {
            for (entry_id, url) in jobs {
                let dir = &icon_cache_dir;
                let shared_ref = &shared;
                s.spawn(move || {
                    let cache_file = dir.join(format!("{}.img", sanitize_filename(&entry_id)));

                    let mut decoded = None;
                    if let Ok(cached) = std::fs::read(&cache_file) {
                        if !cached.is_empty() {
                            decoded = decode_icon_bytes_via_android(vm_raw, &cached);
                        }
                        if decoded.is_none() {
                            let _ = std::fs::remove_file(&cache_file);
                        }
                    }

                    if decoded.is_none() {
                        if let Ok(raw) = http_get_bytes(vm_raw, &url) {
                            if let Some(icon) = decode_icon_bytes_via_android(vm_raw, &raw) {
                                let _ = std::fs::write(&cache_file, &raw);
                                decoded = Some(icon);
                            }
                        }
                    }

                    if let Some(icon) = decoded {
                        let mut st = shared_ref.lock().unwrap();
                        st.icon_updates.push((entry_id, icon));
                        st.dirty = true;
                    }
                });
            }
        });
    });
}

enum RepoReleaseData {
    ApiJson(String),
    WebHtml { tag: String, html: String },
}

fn fetch_repo_release_data(vm_raw: usize, repo: &str) -> Result<RepoReleaseData, String> {
    let api_url = format!("https://api.github.com/repos/{}/releases/latest", repo);
    match http_get_string(vm_raw, &api_url) {
        Ok(json) => return Ok(RepoReleaseData::ApiJson(json)),
        Err(api_err) => {
            log_info(&format!(
                "GitHub API {} failed ({}), trying web fallback",
                repo, api_err
            ));
        }
    }

    // Rate-limit-free fallback: resolve /releases/latest redirect -> /releases/expanded_assets/<tag>
    let latest_url = format!("https://github.com/{}/releases/latest", repo);
    let loc = http_get_redirect_location(vm_raw, &latest_url)?;
    let tag = loc
        .split("/releases/tag/")
        .nth(1)
        .map(|s| s.split(&['?', '#'][..]).next().unwrap_or(s).to_string())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| format!("Could not parse release tag from {}", loc))?;
    let assets_url = format!(
        "https://github.com/{}/releases/expanded_assets/{}",
        repo, tag
    );
    let html = http_get_text(vm_raw, &assets_url, "text/html")?;
    Ok(RepoReleaseData::WebHtml { tag, html })
}

fn select_asset_from_data(
    data: &RepoReleaseData,
    abi: &str,
    hint: Option<&str>,
) -> Option<ReleaseAsset> {
    match data {
        RepoReleaseData::ApiJson(json) => pick_best_apk(json, abi, hint),
        RepoReleaseData::WebHtml { tag, html } => pick_best_apk_from_html(tag, html, abi, hint),
    }
}

fn spawn_check_updates(
    app: &AndroidApp,
    catalog: &[CatalogEntry],
    abi: String,
    shared: Arc<Mutex<SharedWorker>>,
) {
    let Some((vm_raw, _gref)) = make_activity_global_ref(app) else {
        return;
    };
    let jobs: Vec<(String, String, Option<String>)> = catalog
        .iter()
        .map(|e| (e.id.clone(), e.repo.clone(), e.asset_hint.clone()))
        .collect();

    {
        let mut st = shared.lock().unwrap();
        if st.checking_updates {
            return;
        }
        st.checking_updates = true;
        if !st.installing {
            st.status = format!("Refreshing {} GitHub releases...", jobs.len());
        }
        st.dirty = true;
    }

    std::thread::spawn(move || {
        // Deduplicate unique repos and fetch ALL of them in parallel!
        let mut unique_repos: Vec<String> = Vec::new();
        let mut seen: HashSet<String> = HashSet::new();
        for (_, repo, _) in &jobs {
            if seen.insert(repo.clone()) {
                unique_repos.push(repo.clone());
            }
        }

        let repo_results: Mutex<HashMap<String, RepoReleaseData>> = Mutex::new(HashMap::new());
        std::thread::scope(|s| {
            for repo in &unique_repos {
                let results_ref = &repo_results;
                s.spawn(move || match fetch_repo_release_data(vm_raw, repo) {
                    Ok(data) => {
                        results_ref.lock().unwrap().insert(repo.clone(), data);
                    }
                    Err(e) => {
                        log_info(&format!("Release fetch failed for {}: {}", repo, e));
                    }
                });
            }
        });

        let map = repo_results.into_inner().unwrap();
        let mut found = 0usize;
        let mut updates = Vec::new();
        for (entry_id, repo, hint) in jobs {
            if let Some(data) = map.get(&repo) {
                if let Some(asset) = select_asset_from_data(data, &abi, hint.as_deref()) {
                    found += 1;
                    updates.push((entry_id, asset));
                }
            }
        }

        let mut st = shared.lock().unwrap();
        st.release_updates.extend(updates);
        if found > 0 {
            st.save_cache_needed = true;
        }
        st.checking_updates = false;
        if !st.installing {
            st.status = format!("{} GitHub releases ready for {}", found, abi);
        }
        st.dirty = true;
    });
}

fn spawn_commit_pending_install(
    app: &AndroidApp,
    pending: PendingInstall,
    shared: Arc<Mutex<SharedWorker>>,
) {
    let Some((vm_raw, act_ref)) = make_activity_global_ref(app) else {
        return;
    };
    std::thread::spawn(move || {
        let res = install_apk_via_session(vm_raw, &act_ref, &pending.apk_path);
        let mut st = shared.lock().unwrap();
        match res {
            Ok(()) => {
                st.status = format!("Confirm install for {} ({})", pending.app_name, pending.tag);
            }
            Err(e) => {
                st.status = format!("Error: {}", e);
            }
        }
        st.dirty = true;
    });
}

fn spawn_install_repo(
    app: &AndroidApp,
    entry: CatalogEntry,
    abi: String,
    cache_dir: PathBuf,
    shared: Arc<Mutex<SharedWorker>>,
    cancel_flag: Arc<AtomicBool>,
    in_foreground: Arc<AtomicBool>,
) {
    let Some((vm_raw, act_ref)) = make_activity_global_ref(app) else {
        return;
    };
    {
        let mut st = shared.lock().unwrap();
        if st.installing {
            st.status = "Download already in progress (press BACK to cancel)".into();
            st.dirty = true;
            return;
        }
        cancel_flag.store(false, Ordering::Relaxed);
        st.installing = true;
        st.pending_install = None;
        st.status = format!("Fetching latest release for {}...", entry.name);
        st.progress = Some(DownloadProgress {
            entry_id: entry.id.clone(),
            stage: "Querying GitHub Releases...".into(),
            fraction: 0.05,
        });
        st.dirty = true;
    }

    std::thread::spawn(move || {
        let res: Result<String, String> = (|| {
            let asset = if let (Some(url), Some(name), Some(tag)) = (
                entry.apk_url.clone(),
                entry.apk_name.clone(),
                entry.latest_tag.clone(),
            ) {
                ReleaseAsset {
                    tag,
                    name,
                    url,
                    size: entry.apk_size,
                }
            } else {
                let data = fetch_repo_release_data(vm_raw, &entry.repo)?;
                let a = select_asset_from_data(&data, &abi, entry.asset_hint.as_deref())
                    .ok_or_else(|| format!("No compatible {} APK in latest release", abi))?;
                {
                    let mut st = shared.lock().unwrap();
                    st.release_updates.push((entry.id.clone(), a.clone()));
                    st.save_cache_needed = true;
                    st.dirty = true;
                }
                a
            };

            let dest = cache_dir.join("ferris_store_install.apk");
            let id_for_cb = entry.id.clone();
            let shared_cb = shared.clone();
            let mut last_tick = Instant::now();

            http_download_to_file(vm_raw, &asset.url, &dest, &cancel_flag, |dl, tot| {
                if last_tick.elapsed() >= Duration::from_millis(80) || (tot > 0 && dl >= tot) {
                    last_tick = Instant::now();
                    let frac = if tot > 0 {
                        (dl as f32 / tot as f32).clamp(0.05, 0.96)
                    } else {
                        0.5
                    };
                    let stage = if tot > 0 {
                        format!(
                            "Downloading {} · {:.1}/{:.1} MB ({}%)",
                            asset.tag,
                            dl as f64 / (1024.0 * 1024.0),
                            tot as f64 / (1024.0 * 1024.0),
                            (frac * 100.0) as u32
                        )
                    } else {
                        format!("Downloading {:.1} MB...", dl as f64 / (1024.0 * 1024.0))
                    };
                    let mut st = shared_cb.lock().unwrap();
                    st.progress = Some(DownloadProgress {
                        entry_id: id_for_cb.clone(),
                        stage: stage.clone(),
                        fraction: frac,
                    });
                    st.status = stage;
                    st.dirty = true;
                }
            })?;

            // Learn exact packageName from the APK archive (works for custom repos & renamed apps!)
            if let Some(pkg) = inspect_apk_package_name(vm_raw, &act_ref, &dest) {
                log_info(&format!("APK {} packageName = {}", asset.name, pkg));
                let mut st = shared.lock().unwrap();
                st.learned_packages.push((entry.id.clone(), pkg));
                st.dirty = true;
            }

            // If user navigated away during download, defer PackageInstaller commit until foreground!
            if !in_foreground.load(Ordering::Relaxed) {
                let mut st = shared.lock().unwrap();
                st.pending_install = Some(PendingInstall {
                    apk_path: dest,
                    app_name: entry.name.clone(),
                    tag: asset.tag.clone(),
                });
                return Ok(format!(
                    "Downloaded {} ({}) — return to Ferris Store to install",
                    entry.name, asset.tag
                ));
            }

            {
                let mut st = shared.lock().unwrap();
                st.progress = Some(DownloadProgress {
                    entry_id: entry.id.clone(),
                    stage: "Opening installer...".into(),
                    fraction: 0.99,
                });
                st.status = format!("Staging {}...", asset.name);
                st.dirty = true;
            }

            install_apk_via_session(vm_raw, &act_ref, &dest)?;
            Ok(format!("Confirm install for {} ({})", entry.name, asset.tag))
        })();

        let mut st = shared.lock().unwrap();
        st.installing = false;
        st.progress = None;
        match res {
            Ok(msg) => {
                log_info(&msg);
                st.status = msg;
            }
            Err(err) => {
                log_info(&format!("Install error: {}", err));
                st.status = if err == "Download cancelled" {
                    "Download cancelled".into()
                } else {
                    format!("Error: {}", err)
                };
            }
        }
        st.dirty = true;
    });
}

#[no_mangle]
fn android_main(app: AndroidApp) {
    if check_and_forward_installer_intent(&app) {
        return;
    }

    let abi = get_primary_abi(&app);
    let (files_dir, cache_dir) = get_app_dirs(&app);
    let custom_path = files_dir
        .map(PathBuf::from)
        .map(|p| p.join("custom_repos.txt"));
    let cache_path = cache_dir
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/data/local/tmp"));
    let icon_cache_dir = cache_path.join("icons");
    let release_cache_path = cache_path.join("releases_cache.json");

    let mut catalog = default_catalog();
    if let Some(ref p) = custom_path {
        catalog.extend(load_custom_repos(p));
    }
    refresh_installed_versions(&app, &mut catalog);

    // Pre-populate from 15-minute disk cache for instant 0ms startup!
    let (cached_releases, cache_fresh) =
        load_release_cache(&release_cache_path, RELEASE_CACHE_TTL_SECS);
    let mut cached_hits = 0usize;
    for entry in catalog.iter_mut() {
        if let Some(asset) = cached_releases.get(&entry.id) {
            entry.latest_tag = Some(asset.tag.clone());
            entry.apk_name = Some(asset.name.clone());
            entry.apk_url = Some(asset.url.clone());
            entry.apk_size = asset.size;
            cached_hits += 1;
        }
    }
    let all_cached_fresh = cache_fresh && cached_hits == catalog.len();

    let initial_status = if all_cached_fresh {
        format!("{} GitHub releases ready for {} (cached)", cached_hits, abi)
    } else {
        format!("Checking GitHub Releases for {}...", abi)
    };

    let shared = Arc::new(Mutex::new(SharedWorker {
        checking_updates: false,
        installing: false,
        status: initial_status,
        progress: None,
        release_updates: Vec::new(),
        save_cache_needed: false,
        learned_packages: Vec::new(),
        icon_updates: Vec::new(),
        pending_install: None,
        dirty: true,
    }));

    let cancel_flag = Arc::new(AtomicBool::new(false));
    let in_foreground = Arc::new(AtomicBool::new(true));

    // Fetch real app icons in parallel on startup
    let initial_icon_jobs: Vec<(String, String)> = catalog
        .iter()
        .filter_map(|e| e.icon_url.as_ref().map(|u| (e.id.clone(), u.clone())))
        .collect();
    spawn_fetch_icons(&app, initial_icon_jobs, icon_cache_dir.clone(), shared.clone());

    if !all_cached_fresh {
        spawn_check_updates(&app, &catalog, abi.clone(), shared.clone());
    }

    let mut gpu: Option<StoreRenderer> = None;
    let mut focus = FocusZone::Catalog(0);
    let mut scroll_row: usize = 0;
    let mut glide = FocusGlide::new(focus_rect_for(focus, scroll_row));
    let mut add_modal: Option<AddRepoModal> = None;
    let mut action_modal: Option<AppActionModal> = None;

    let mut window_ready = false;
    let mut bg_cleared = false;
    let mut keep_screen_on = false;
    let mut needs_redraw = true;
    let mut should_quit = false;

    while !should_quit {
        let (worker_active, is_installing) = {
            let st = shared.lock().unwrap();
            (
                st.checking_updates || st.installing || !st.icon_updates.is_empty(),
                st.installing,
            )
        };

        // Keep TV awake while an APK is actively downloading
        if is_installing != keep_screen_on {
            keep_screen_on = is_installing;
            if keep_screen_on {
                app.set_window_flags(
                    WindowManagerFlags::KEEP_SCREEN_ON,
                    WindowManagerFlags::empty(),
                );
            } else {
                app.set_window_flags(
                    WindowManagerFlags::empty(),
                    WindowManagerFlags::KEEP_SCREEN_ON,
                );
            }
        }

        let animating = window_ready && (glide.is_animating() || worker_active);
        let timeout = if animating {
            Duration::from_millis(16)
        } else {
            Duration::from_millis(200)
        };

        app.poll_events(Some(timeout), |event| match event {
            PollEvent::Main(main_event) => match main_event {
                MainEvent::InitWindow { .. } => {
                    if let Some(win) = app.native_window() {
                        let ptr = win.ptr().as_ptr() as EGLNativeWindowType;
                        let w = win.width();
                        let h = win.height();
                        if let Some(ref mut g) = gpu {
                            window_ready = g.rebind_window(ptr, w, h);
                        } else {
                            gpu = StoreRenderer::new(ptr, w, h);
                            window_ready = gpu.is_some();
                        }
                        needs_redraw = true;
                    }
                }
                MainEvent::TerminateWindow { .. } => {
                    if let Some(ref mut g) = gpu {
                        g.detach_window();
                    }
                    window_ready = false;
                }
                MainEvent::WindowResized { .. } | MainEvent::RedrawNeeded { .. } => {
                    if let (Some(win), Some(ref mut g)) = (app.native_window(), &mut gpu) {
                        window_ready = g.rebind_window(
                            win.ptr().as_ptr() as EGLNativeWindowType,
                            win.width(),
                            win.height(),
                        );
                    }
                    needs_redraw = true;
                }
                MainEvent::Pause | MainEvent::LostFocus => {
                    in_foreground.store(false, Ordering::Relaxed);
                }
                MainEvent::Resume { .. } | MainEvent::GainedFocus => {
                    in_foreground.store(true, Ordering::Relaxed);
                    refresh_installed_versions(&app, &mut catalog);
                    // If a download finished while backgrounded, open installer now in foreground!
                    let pending = shared.lock().unwrap().pending_install.take();
                    if let Some(p) = pending {
                        spawn_commit_pending_install(&app, p, shared.clone());
                    }
                    needs_redraw = true;
                }
                MainEvent::Destroy => {
                    should_quit = true;
                }
                MainEvent::InputAvailable => {
                    if let Ok(mut iter) = app.input_events_iter() {
                        loop {
                            let consumed = iter.next(|input_event| {
                                if let InputEvent::KeyEvent(key) = input_event {
                                    if key.action() == KeyAction::Down {
                                        let code = key.key_code();

                                        // 0) BACK cancels an active download cleanly without exiting!
                                        if code == Keycode::Back
                                            && add_modal.is_none()
                                            && action_modal.is_none()
                                        {
                                            let mut st = shared.lock().unwrap();
                                            if st.installing {
                                                cancel_flag.store(true, Ordering::Relaxed);
                                                st.status = "Cancelling download...".into();
                                                st.dirty = true;
                                                needs_redraw = true;
                                                return InputStatus::Handled;
                                            }
                                        }

                                        // 1) App Action Modal
                                        if let Some(ref mut m) = action_modal {
                                            match code {
                                                Keycode::DpadUp => {
                                                    if m.selected > 0 {
                                                        m.selected -= 1;
                                                        needs_redraw = true;
                                                    }
                                                }
                                                Keycode::DpadDown => {
                                                    if m.selected + 1 < m.options.len() {
                                                        m.selected += 1;
                                                        needs_redraw = true;
                                                    }
                                                }
                                                Keycode::Back | Keycode::Menu | Keycode::Info => {
                                                    action_modal = None;
                                                    needs_redraw = true;
                                                }
                                                Keycode::DpadCenter
                                                | Keycode::Enter
                                                | Keycode::NumpadEnter => {
                                                    let chosen = m
                                                        .options
                                                        .get(m.selected)
                                                        .map(|o| o.action.clone());
                                                    action_modal = None;
                                                    if let Some(action) = chosen {
                                                        match action {
                                                            AppAction::Open(pkg) => {
                                                                if !launch_package(&app, &pkg) {
                                                                    let mut st =
                                                                        shared.lock().unwrap();
                                                                    st.status = format!(
                                                                        "Could not launch {}",
                                                                        pkg
                                                                    );
                                                                    st.dirty = true;
                                                                }
                                                            }
                                                            AppAction::Install(idx) => {
                                                                if let Some(entry) = catalog
                                                                    .get(idx)
                                                                    .map(|e| e.clone_meta())
                                                                {
                                                                    spawn_install_repo(
                                                                        &app,
                                                                        entry,
                                                                        abi.clone(),
                                                                        cache_path.clone(),
                                                                        shared.clone(),
                                                                        cancel_flag.clone(),
                                                                        in_foreground.clone(),
                                                                    );
                                                                }
                                                            }
                                                            AppAction::Uninstall(pkg) => {
                                                                let ok =
                                                                    uninstall_package(&app, &pkg);
                                                                let mut st = shared.lock().unwrap();
                                                                st.status = if ok {
                                                                    format!(
                                                                        "Confirm uninstall for {}",
                                                                        pkg
                                                                    )
                                                                } else {
                                                                    format!(
                                                                        "Could not uninstall {}",
                                                                        pkg
                                                                    )
                                                                };
                                                                st.dirty = true;
                                                            }
                                                            AppAction::AppInfo(pkg) => {
                                                                open_app_info(&app, &pkg);
                                                            }
                                                            AppAction::RemoveRepo(idx) => {
                                                                if idx < catalog.len()
                                                                    && catalog[idx].custom
                                                                {
                                                                    let removed =
                                                                        catalog.remove(idx);
                                                                    if let Some(ref p) = custom_path
                                                                    {
                                                                        save_custom_repos(
                                                                            p, &catalog,
                                                                        );
                                                                    }
                                                                    if catalog.is_empty() {
                                                                        focus = FocusZone::TopBar(0);
                                                                        scroll_row = 0;
                                                                    } else if let FocusZone::Catalog(
                                                                        i,
                                                                    ) = focus
                                                                    {
                                                                        if i >= catalog.len() {
                                                                            focus =
                                                                                FocusZone::Catalog(
                                                                                    catalog.len()
                                                                                        - 1,
                                                                                );
                                                                        }
                                                                        let row = match focus {
                                                                            FocusZone::Catalog(
                                                                                ci,
                                                                            ) => ci / CATALOG_COLS,
                                                                            _ => 0,
                                                                        };
                                                                        if row < scroll_row {
                                                                            scroll_row = row;
                                                                        }
                                                                    }
                                                                    glide.snap_to(focus_rect_for(
                                                                        focus, scroll_row,
                                                                    ));
                                                                    let mut st =
                                                                        shared.lock().unwrap();
                                                                    st.status = format!(
                                                                        "Removed {}",
                                                                        removed.repo
                                                                    );
                                                                    st.dirty = true;
                                                                }
                                                            }
                                                        }
                                                    }
                                                    needs_redraw = true;
                                                }
                                                _ => return InputStatus::Unhandled,
                                            }
                                            return InputStatus::Handled;
                                        }

                                        // 2) Add Repo QWERTY Modal
                                        if let Some(ref mut m) = add_modal {
                                            match code {
                                                Keycode::DpadLeft => {
                                                    if m.col > 0 {
                                                        m.col -= 1;
                                                        needs_redraw = true;
                                                    }
                                                }
                                                Keycode::DpadRight => {
                                                    let row = KB_ROWS[m.row];
                                                    if m.col + 1 < row.len()
                                                        && !row[m.col + 1].is_empty()
                                                    {
                                                        m.col += 1;
                                                        needs_redraw = true;
                                                    }
                                                }
                                                Keycode::DpadUp => {
                                                    if m.row > 0 {
                                                        m.row -= 1;
                                                        while m.col > 0
                                                            && KB_ROWS[m.row][m.col].is_empty()
                                                        {
                                                            m.col -= 1;
                                                        }
                                                        needs_redraw = true;
                                                    }
                                                }
                                                Keycode::DpadDown => {
                                                    if m.row + 1 < KB_ROWS.len() {
                                                        m.row += 1;
                                                        while m.col > 0
                                                            && KB_ROWS[m.row][m.col].is_empty()
                                                        {
                                                            m.col -= 1;
                                                        }
                                                        needs_redraw = true;
                                                    }
                                                }
                                                Keycode::Back => {
                                                    add_modal = None;
                                                    needs_redraw = true;
                                                }
                                                Keycode::DpadCenter
                                                | Keycode::Enter
                                                | Keycode::NumpadEnter => {
                                                    let key_lbl = KB_ROWS[m.row][m.col];
                                                    match key_lbl {
                                                        "DEL" => {
                                                            m.input.pop();
                                                        }
                                                        "CLR" => {
                                                            m.input.clear();
                                                        }
                                                        "CANCEL" => {
                                                            add_modal = None;
                                                        }
                                                        "ADD" => {
                                                            let repo = m.input.trim().to_string();
                                                            if repo.contains('/') && repo.len() >= 3
                                                            {
                                                                let dup = catalog.iter().any(|e| {
                                                                    e.custom
                                                                        && e.repo
                                                                            .eq_ignore_ascii_case(
                                                                                &repo,
                                                                            )
                                                                });
                                                                if !dup {
                                                                    let entry = make_custom_entry(
                                                                        repo, None,
                                                                    );
                                                                    let icon_jobs: Vec<_> = entry
                                                                        .icon_url
                                                                        .as_ref()
                                                                        .map(|u| {
                                                                            (
                                                                                entry.id.clone(),
                                                                                u.clone(),
                                                                            )
                                                                        })
                                                                        .into_iter()
                                                                        .collect();
                                                                    catalog.push(entry);
                                                                    if let Some(ref p) = custom_path
                                                                    {
                                                                        save_custom_repos(
                                                                            p, &catalog,
                                                                        );
                                                                    }
                                                                    spawn_fetch_icons(
                                                                        &app,
                                                                        icon_jobs,
                                                                        icon_cache_dir.clone(),
                                                                        shared.clone(),
                                                                    );
                                                                    spawn_check_updates(
                                                                        &app,
                                                                        &catalog,
                                                                        abi.clone(),
                                                                        shared.clone(),
                                                                    );
                                                                }
                                                            }
                                                            add_modal = None;
                                                        }
                                                        ch => {
                                                            if m.input.len() < 48 {
                                                                m.input.push_str(ch);
                                                            }
                                                        }
                                                    }
                                                    needs_redraw = true;
                                                }
                                                _ => return InputStatus::Unhandled,
                                            }
                                            return InputStatus::Handled;
                                        }

                                        // 3) Main Store D-pad Navigation
                                        if matches!(
                                            code,
                                            Keycode::DpadLeft
                                                | Keycode::DpadRight
                                                | Keycode::DpadUp
                                                | Keycode::DpadDown
                                                | Keycode::DpadCenter
                                                | Keycode::Enter
                                                | Keycode::NumpadEnter
                                                | Keycode::Menu
                                                | Keycode::Info
                                        ) {
                                            let old_focus = focus;
                                            match code {
                                                Keycode::DpadLeft => match focus {
                                                    FocusZone::TopBar(1) => {
                                                        focus = FocusZone::TopBar(0);
                                                    }
                                                    FocusZone::Catalog(i)
                                                        if i % CATALOG_COLS > 0 =>
                                                    {
                                                        focus = FocusZone::Catalog(i - 1);
                                                    }
                                                    _ => {}
                                                },
                                                Keycode::DpadRight => match focus {
                                                    FocusZone::TopBar(0) => {
                                                        focus = FocusZone::TopBar(1);
                                                    }
                                                    FocusZone::Catalog(i)
                                                        if i + 1 < catalog.len()
                                                            && (i % CATALOG_COLS) + 1
                                                                < CATALOG_COLS =>
                                                    {
                                                        focus = FocusZone::Catalog(i + 1);
                                                    }
                                                    _ => {}
                                                },
                                                Keycode::DpadDown => match focus {
                                                    FocusZone::TopBar(i) if !catalog.is_empty() => {
                                                        focus = FocusZone::Catalog(
                                                            i.min(catalog.len() - 1),
                                                        );
                                                    }
                                                    FocusZone::Catalog(i) => {
                                                        let next = i + CATALOG_COLS;
                                                        if next < catalog.len() {
                                                            focus = FocusZone::Catalog(next);
                                                        } else if (i / CATALOG_COLS)
                                                            < (catalog.len().saturating_sub(1)
                                                                / CATALOG_COLS)
                                                        {
                                                            focus =
                                                                FocusZone::Catalog(catalog.len() - 1);
                                                        }
                                                    }
                                                    _ => {}
                                                },
                                                Keycode::DpadUp => match focus {
                                                    FocusZone::Catalog(i) if i < CATALOG_COLS => {
                                                        focus = FocusZone::TopBar(i.min(1));
                                                    }
                                                    FocusZone::Catalog(i) => {
                                                        focus =
                                                            FocusZone::Catalog(i - CATALOG_COLS);
                                                    }
                                                    _ => {}
                                                },
                                                Keycode::Menu | Keycode::Info => {
                                                    if let FocusZone::Catalog(i) = focus {
                                                        if let Some(entry) = catalog.get(i) {
                                                            action_modal =
                                                                Some(build_app_action_modal(
                                                                    i, entry,
                                                                ));
                                                            needs_redraw = true;
                                                        }
                                                    }
                                                }
                                                Keycode::DpadCenter
                                                | Keycode::Enter
                                                | Keycode::NumpadEnter => match focus {
                                                    FocusZone::TopBar(0) => {
                                                        add_modal = Some(AddRepoModal {
                                                            input: String::new(),
                                                            row: 1,
                                                            col: 0,
                                                        });
                                                        needs_redraw = true;
                                                    }
                                                    FocusZone::TopBar(1) => {
                                                        refresh_installed_versions(
                                                            &app,
                                                            &mut catalog,
                                                        );
                                                        let missing_icons: Vec<(String, String)> =
                                                            catalog
                                                                .iter()
                                                                .filter(|e| {
                                                                    !gpu.as_ref()
                                                                        .map(|g| g.has_icon(&e.id))
                                                                        .unwrap_or(false)
                                                                })
                                                                .filter_map(|e| {
                                                                    e.icon_url.as_ref().map(|u| {
                                                                        (e.id.clone(), u.clone())
                                                                    })
                                                                })
                                                                .collect();
                                                        spawn_fetch_icons(
                                                            &app,
                                                            missing_icons,
                                                            icon_cache_dir.clone(),
                                                            shared.clone(),
                                                        );
                                                        spawn_check_updates(
                                                            &app,
                                                            &catalog,
                                                            abi.clone(),
                                                            shared.clone(),
                                                        );
                                                        needs_redraw = true;
                                                    }
                                                    FocusZone::Catalog(i) => {
                                                        if let Some(entry) = catalog.get(i) {
                                                            if entry.installed_version.is_some() {
                                                                action_modal =
                                                                    Some(build_app_action_modal(
                                                                        i, entry,
                                                                    ));
                                                            } else {
                                                                spawn_install_repo(
                                                                    &app,
                                                                    entry.clone_meta(),
                                                                    abi.clone(),
                                                                    cache_path.clone(),
                                                                    shared.clone(),
                                                                    cancel_flag.clone(),
                                                                    in_foreground.clone(),
                                                                );
                                                            }
                                                            needs_redraw = true;
                                                        }
                                                    }
                                                    _ => {}
                                                },
                                                _ => {}
                                            }

                                            if focus != old_focus {
                                                if let FocusZone::Catalog(i) = focus {
                                                    let row = i / CATALOG_COLS;
                                                    if row < scroll_row {
                                                        scroll_row = row;
                                                    } else if row >= scroll_row + 4 {
                                                        scroll_row = row - 3;
                                                    }
                                                }
                                                glide.move_to(focus_rect_for(focus, scroll_row));
                                                needs_redraw = true;
                                            }
                                            return InputStatus::Handled;
                                        }
                                    }
                                }
                                InputStatus::Unhandled
                            });
                            if !consumed {
                                break;
                            }
                        }
                    }
                }
                _ => {}
            },
            _ => {}
        });

        let can_upload_gpu = window_ready && gpu.is_some();
        let (status_msg, progress_opt, new_icons, should_save_cache) = {
            let mut st = shared.lock().unwrap();
            if !st.release_updates.is_empty() {
                for (entry_id, asset) in st.release_updates.drain(..) {
                    if let Some(entry) = catalog.iter_mut().find(|e| e.id == entry_id) {
                        entry.latest_tag = Some(asset.tag);
                        entry.apk_name = Some(asset.name);
                        entry.apk_url = Some(asset.url);
                        entry.apk_size = asset.size;
                    }
                }
            }
            let save_cache = st.save_cache_needed;
            st.save_cache_needed = false;

            if !st.learned_packages.is_empty() {
                let mut custom_changed = false;
                for (entry_id, pkg) in st.learned_packages.drain(..) {
                    if let Some(entry) = catalog.iter_mut().find(|e| e.id == entry_id) {
                        if !entry.packages.iter().any(|p| p == &pkg) {
                            entry.packages.insert(0, pkg);
                            if entry.custom {
                                custom_changed = true;
                            }
                        }
                    }
                }
                if custom_changed {
                    if let Some(ref p) = custom_path {
                        save_custom_repos(p, &catalog);
                    }
                }
                refresh_installed_versions(&app, &mut catalog);
            }
            let icons: Vec<(String, RgbaIcon)> = if can_upload_gpu {
                st.icon_updates.drain(..).collect()
            } else {
                Vec::new()
            };
            if !icons.is_empty() || st.dirty {
                needs_redraw = true;
                st.dirty = false;
            }
            (
                st.status.clone(),
                st.progress.as_ref().map(|p| DownloadProgress {
                    entry_id: p.entry_id.clone(),
                    stage: p.stage.clone(),
                    fraction: p.fraction,
                }),
                icons,
                save_cache,
            )
        };

        if should_save_cache {
            save_release_cache(&release_cache_path, &catalog);
        }

        if can_upload_gpu {
            if let Some(ref mut g) = gpu {
                for (entry_id, icon) in new_icons {
                    g.upload_repo_icon(entry_id, icon);
                }
            }
        }

        let gliding = glide.is_animating();
        if window_ready && (needs_redraw || gliding) {
            if let Some(ref mut g) = gpu {
                g.render(
                    &abi,
                    &catalog,
                    focus,
                    scroll_row,
                    glide.current(),
                    progress_opt.as_ref(),
                    &status_msg,
                    add_modal.as_ref(),
                    action_modal.as_ref(),
                );
                if !bg_cleared {
                    clear_window_background(&app);
                    bg_cleared = true;
                }
                needs_redraw = false;
            }
        }
    }
}

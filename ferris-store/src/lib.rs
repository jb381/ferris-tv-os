#![cfg(target_os = "android")]

mod android_net;
mod catalog;
mod gles;
mod store_ui;

use android_activity::input::{InputEvent, KeyAction, Keycode};
use android_activity::{
    AndroidApp, AndroidAppWaker, InputStatus, MainEvent, PollEvent, WindowManagerFlags,
};
use android_net::{
    check_and_forward_installer_intent, check_install_permission, decode_icon_bytes_via_android,
    finish_activity, get_app_dirs, get_installed_version, get_supported_abis,
    http_download_to_file, http_get_bytes, http_get_redirect_location, http_get_string,
    http_get_text, inspect_apk, install_apk_via_session, launch_package, make_activity_global_ref,
    open_app_info, recover_interrupted_installs, session_record, store_task, uninstall_package,
    InstallerResult,
};
use catalog::{
    default_catalog, load_custom_repos, load_release_cache, make_custom_entry, pick_best_apk,
    pick_best_apk_from_html, save_custom_repos, save_release_cache, valid_repo, CatalogEntry,
    ReleaseAsset, RgbaIcon,
};
use gles::{log_info, EGLNativeWindowType};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};
use store_ui::{
    focus_rect_for, AddRepoModal, AppAction, AppActionModal, AppActionOption, DownloadProgress,
    FocusRect, FocusZone, StoreRenderer, CATALOG_COLS, KB_ROWS,
};

const GLIDE_DURATION: Duration = Duration::from_millis(120);
const RELEASE_CACHE_TTL_SECS: u64 = 15 * 60; // 15 minutes

struct InstallFile(PathBuf);

impl InstallFile {
    fn new(dir: &std::path::Path) -> std::io::Result<Self> {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        loop {
            let number = NEXT.fetch_add(1, Ordering::Relaxed);
            let path = dir.join(format!("install-{}-{number}.apk", std::process::id()));
            match std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&path)
            {
                Ok(_) => return Ok(Self(path)),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e),
            }
        }
    }
}

impl Drop for InstallFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

struct PendingInstall {
    file: InstallFile,
    package: String,
    entry_id: String,
    app_name: String,
    tag: String,
    custom: bool,
}

enum InstallState {
    Idle,
    Downloading,
    Ready(PendingInstall),
    Staging,
    Confirming,
}

struct SharedWorker {
    waker: AndroidAppWaker,
    checking_updates: bool,
    refresh_requested: bool,
    focused: bool,
    closed: bool,
    install: InstallState,
    status: String,
    progress: Option<DownloadProgress>,
    release_updates: Vec<(String, Option<ReleaseAsset>)>,
    learned_packages: Vec<(String, String)>,
    refresh_installed: bool,
    icon_updates: Vec<(String, RgbaIcon)>,
    dirty: bool,
}

impl SharedWorker {
    fn changed(&mut self) {
        self.dirty = true;
        self.waker.wake();
    }

    fn install_active(&self) -> bool {
        !matches!(self.install, InstallState::Idle)
    }
}

struct InstallCallback {
    session_id: i32,
    shared: Weak<Mutex<SharedWorker>>,
    entry_id: String,
    name: String,
    package: String,
    custom: bool,
}

static INSTALL_CALLBACKS: Mutex<Vec<InstallCallback>> = Mutex::new(Vec::new());

fn handle_install_result(result: InstallerResult) {
    if result.status == -1 {
        return;
    }
    let mut callbacks = INSTALL_CALLBACKS.lock().unwrap();
    let Some(index) = callbacks
        .iter()
        .position(|callback| callback.session_id == result.session_id)
    else {
        return;
    };
    let callback = callbacks.swap_remove(index);
    drop(callbacks);

    if let Some(shared) = callback.shared.upgrade() {
        let mut state = shared.lock().unwrap();
        state.install = InstallState::Idle;
        state.progress = None;
        state.status = match result.status {
            0 => format!("Installed {}", callback.name),
            3 => format!("Install cancelled for {}", callback.name),
            _ => format!(
                "{}: {}",
                callback.name,
                result.message.as_deref().unwrap_or("Install failed")
            ),
        };
        if result.status == 0 {
            if callback.custom {
                state
                    .learned_packages
                    .push((callback.entry_id, callback.package));
            }
            state.refresh_installed = true;
        }
        state.changed();
    }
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
    use sha2::{Digest, Sha256};
    format!("{:x}", Sha256::digest(id))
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
            match entry.latest_tag() {
                Some(tag) => format!("Update to {}", tag),
                None => "Check & Update".into(),
            }
        } else {
            match entry.latest_tag() {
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
        let label = match entry.latest_tag() {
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

fn icon_jobs(catalog: &[CatalogEntry]) -> Vec<(String, String)> {
    catalog
        .iter()
        .filter_map(|entry| Some((entry.id.clone(), entry.icon_url.clone()?)))
        .collect()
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
        let workers = jobs.len().min(3);
        let jobs = Mutex::new(jobs.into_iter());
        std::thread::scope(|scope| {
            for _ in 0..workers {
                scope.spawn(|| loop {
                    let Some((entry_id, url)) = jobs.lock().unwrap().next() else {
                        break;
                    };
                    let cache_file =
                        icon_cache_dir.join(format!("{}.img", sanitize_filename(&entry_id)));

                    let mut decoded = std::fs::read(&cache_file)
                        .ok()
                        .and_then(|cached| decode_icon_bytes_via_android(vm_raw, &cached));
                    if decoded.is_none() {
                        if let Ok(raw) = http_get_bytes(vm_raw, &url) {
                            decoded = decode_icon_bytes_via_android(vm_raw, &raw);
                            if decoded.is_some() {
                                let _ = std::fs::write(&cache_file, &raw);
                            }
                        }
                    }
                    if let Some(icon) = decoded {
                        let mut st = shared.lock().unwrap();
                        st.icon_updates.push((entry_id, icon));
                        st.changed();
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
    let (canonical_repo, tag) = loc
        .strip_prefix("https://github.com/")
        .and_then(|path| path.split_once("/releases/tag/"))
        .filter(|(repo, tag)| valid_repo(repo) && !tag.is_empty())
        .ok_or_else(|| format!("Could not parse release tag from {loc}"))?;
    let tag = tag.split(['?', '#']).next().unwrap_or(tag).to_owned();
    let assets_url = format!("https://github.com/{canonical_repo}/releases/expanded_assets/{tag}");
    let html = http_get_text(vm_raw, &assets_url, "text/html")?;
    Ok(RepoReleaseData::WebHtml { tag, html })
}

fn select_asset_from_data(
    data: &RepoReleaseData,
    abis: &[String],
    hint: Option<&str>,
) -> Option<ReleaseAsset> {
    match data {
        RepoReleaseData::ApiJson(json) => pick_best_apk(json, abis, hint),
        RepoReleaseData::WebHtml { tag, html } => pick_best_apk_from_html(tag, html, abis, hint),
    }
}

fn spawn_check_updates(
    app: &AndroidApp,
    catalog: &[CatalogEntry],
    abis: Vec<String>,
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
            st.refresh_requested = true;
            return;
        }
        st.checking_updates = true;
        if !st.install_active() {
            st.status = format!("Refreshing {} GitHub releases...", jobs.len());
        }
        st.changed();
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
        let workers = unique_repos.len().min(4);
        let queue = Mutex::new(unique_repos.into_iter());
        std::thread::scope(|scope| {
            for _ in 0..workers {
                scope.spawn(|| loop {
                    let Some(repo) = queue.lock().unwrap().next() else {
                        break;
                    };
                    match fetch_repo_release_data(vm_raw, &repo) {
                        Ok(data) => {
                            repo_results.lock().unwrap().insert(repo, data);
                        }
                        Err(e) => log_info(&format!("Release fetch failed for {repo}: {e}")),
                    }
                });
            }
        });

        let map = repo_results.into_inner().unwrap();
        let mut found = 0usize;
        let mut updates = Vec::new();
        for (entry_id, repo, hint) in jobs {
            if let Some(data) = map.get(&repo) {
                let asset = select_asset_from_data(data, &abis, hint.as_deref());
                found += usize::from(asset.is_some());
                updates.push((entry_id, asset));
            }
        }

        let mut st = shared.lock().unwrap();
        st.release_updates.extend(updates);
        st.checking_updates = false;
        if st.status.starts_with("Refreshing ") {
            st.status = format!("{found} GitHub releases ready");
        }
        st.changed();
    });
}

fn spawn_commit_pending_install(
    app: &AndroidApp,
    pending: PendingInstall,
    shared: Arc<Mutex<SharedWorker>>,
) {
    let Some((vm_raw, act_ref)) = make_activity_global_ref(app) else {
        let mut st = shared.lock().unwrap();
        st.install = InstallState::Idle;
        st.status = "Could not access Android installer".into();
        st.changed();
        return;
    };
    std::thread::spawn(move || {
        let mut registered = None;
        let res = install_apk_via_session(
            vm_raw,
            &act_ref,
            &pending.file.0,
            &pending.package,
            |session_id| {
                let mut callbacks = INSTALL_CALLBACKS.lock().unwrap();
                let mut st = shared.lock().unwrap();
                if !st.focused || st.closed {
                    return false;
                }
                registered = Some(session_id);
                callbacks.retain(|callback| callback.shared.strong_count() > 0);
                callbacks.push(InstallCallback {
                    session_id,
                    shared: Arc::downgrade(&shared),
                    entry_id: pending.entry_id.clone(),
                    name: pending.app_name.clone(),
                    package: pending.package.clone(),
                    custom: pending.custom,
                });
                st.install = InstallState::Confirming;
                st.status = format!("Confirm install for {} ({})", pending.app_name, pending.tag);
                st.changed();
                true
            },
        );
        match res {
            Ok(true) => {}
            Ok(false) => {
                let mut st = shared.lock().unwrap();
                if !st.closed {
                    st.status = format!("Downloaded {}", pending.app_name);
                    st.install = InstallState::Ready(pending);
                    st.changed();
                }
            }
            Err(error) => {
                if let Some(id) = registered {
                    INSTALL_CALLBACKS
                        .lock()
                        .unwrap()
                        .retain(|callback| callback.session_id != id);
                }
                let mut st = shared.lock().unwrap();
                st.install = InstallState::Idle;
                st.status = error;
                st.changed();
            }
        }
    });
}

fn spawn_install_repo(
    app: &AndroidApp,
    entry: CatalogEntry,
    abis: Vec<String>,
    cache_dir: PathBuf,
    shared: Arc<Mutex<SharedWorker>>,
    cancel_flag: Arc<AtomicBool>,
) {
    if shared.lock().unwrap().install_active() {
        return;
    }
    let Some((vm_raw, act_ref)) = make_activity_global_ref(app) else {
        return;
    };
    {
        let status = match check_install_permission(app) {
            Ok(true) => None,
            Ok(false) => Some("Allow install permission, then choose the app again".into()),
            Err(error) => Some(error),
        };
        let mut st = shared.lock().unwrap();
        if let Some(status) = status {
            st.status = status;
            st.changed();
            return;
        }
        cancel_flag.store(false, Ordering::Relaxed);
        st.install = InstallState::Downloading;
        st.status = format!("Fetching latest release for {}...", entry.name);
        st.progress = Some(DownloadProgress {
            entry_id: entry.id.clone(),
            stage: "Querying GitHub Releases...".into(),
            fraction: 0.05,
        });
        st.changed();
    }

    std::thread::spawn(move || {
        let res: Result<PendingInstall, String> = (|| {
            let refresh_asset = || -> Result<ReleaseAsset, String> {
                let data = fetch_repo_release_data(vm_raw, &entry.repo)?;
                let asset = select_asset_from_data(&data, &abis, entry.asset_hint.as_deref());
                let mut st = shared.lock().unwrap();
                st.release_updates.push((entry.id.clone(), asset.clone()));
                st.changed();
                asset.ok_or_else(|| "No compatible APK in latest release".into())
            };
            let cached = entry
                .release
                .as_ref()
                .filter(|asset| asset.is_fresh(RELEASE_CACHE_TTL_SECS));
            let mut asset = match cached {
                Some(asset) => asset.clone(),
                None => refresh_asset()?,
            };

            let dest = InstallFile::new(&cache_dir).map_err(|e| format!("Create APK file: {e}"))?;
            let id_for_cb = entry.id.clone();
            let shared_cb = shared.clone();
            let mut last_tick = Instant::now();

            let mut download = |asset: &ReleaseAsset| {
                http_download_to_file(vm_raw, asset, &dest.0, &cancel_flag, |dl, tot| {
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
                        st.changed();
                    }
                })
            };
            if let Err(error) = download(&asset) {
                if cached.is_some()
                    && matches!(error.as_str(), "Download HTTP 404" | "Download HTTP 410")
                {
                    asset = refresh_asset()?;
                    download(&asset)?;
                } else {
                    return Err(error);
                }
            }
            let package = inspect_apk(
                vm_raw,
                &act_ref,
                &dest.0,
                &entry.packages,
                entry.installed_package.as_deref(),
                &abis,
            )?;
            if cancel_flag.load(Ordering::Relaxed) {
                return Err("Download cancelled".into());
            }

            Ok(PendingInstall {
                file: dest,
                package,
                entry_id: entry.id,
                app_name: entry.name,
                tag: asset.tag,
                custom: entry.custom,
            })
        })();

        let mut st = shared.lock().unwrap();
        st.progress = None;
        match res {
            Ok(pending) if !cancel_flag.load(Ordering::Relaxed) => {
                st.status = format!("Downloaded {}", pending.app_name);
                st.install = InstallState::Ready(pending);
            }
            Ok(_) => {
                st.install = InstallState::Idle;
                st.status = "Download cancelled".into();
            }
            Err(err) => {
                log_info(&format!("Install error: {err}"));
                st.install = InstallState::Idle;
                st.status = if cancel_flag.load(Ordering::Relaxed) {
                    "Download cancelled".into()
                } else {
                    err
                };
            }
        }
        st.changed();
    });
}

#[no_mangle]
fn android_main(app: AndroidApp) {
    if let Some(result) = check_and_forward_installer_intent(&app) {
        if result.status != -1 && result.session_id >= 0 {
            if let Some(cache) = get_app_dirs(&app).1 {
                let dir = PathBuf::from(cache).join("installs");
                let _ = std::fs::remove_file(session_record(&dir, result.session_id));
            }
        }
        handle_install_result(result);
        return;
    }

    // Android can launch an explicit intent on top of the existing Store task.
    // Keep its existing native loop, while allowing the private callback a fresh Activity.
    let task = store_task(&app);
    static STORE_TASKS: Mutex<Vec<i32>> = Mutex::new(Vec::new());
    if let Some(id) = task {
        let mut tasks = STORE_TASKS.lock().unwrap();
        if tasks.contains(&id) {
            drop(tasks);
            finish_activity(&app);
            return;
        }
        tasks.push(id);
    }

    let abis = get_supported_abis(&app);
    let abi = abis.first().map_or("Unknown ABI", String::as_str);
    let (files_dir, cache_dir) = get_app_dirs(&app);
    let custom_path = files_dir
        .map(PathBuf::from)
        .map(|p| p.join("custom_repos.txt"));
    let cache_path = cache_dir
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/data/local/tmp"));
    let install_dir = cache_path.join("installs");
    if std::fs::create_dir_all(&install_dir).is_ok() {
        recover_interrupted_installs(&app, &install_dir);
    }
    let icon_cache_dir = cache_path.join("icons");
    let release_cache_path = cache_path.join("releases_cache.json");

    let mut catalog = default_catalog();
    if let Some(ref p) = custom_path {
        catalog.extend(load_custom_repos(p));
    }
    refresh_installed_versions(&app, &mut catalog);

    let mut cached_releases = load_release_cache(&release_cache_path, &abis);
    for entry in &mut catalog {
        entry.release = cached_releases.remove(&entry.id);
    }
    let cached_hits = catalog
        .iter()
        .filter(|entry| {
            entry
                .release
                .as_ref()
                .is_some_and(|asset| asset.is_fresh(RELEASE_CACHE_TTL_SECS))
        })
        .count();
    let all_cached_fresh = cached_hits == catalog.len();

    let initial_status = if all_cached_fresh {
        format!("{} GitHub releases ready for {} (cached)", cached_hits, abi)
    } else {
        format!("Checking GitHub Releases for {}...", abi)
    };

    let shared = Arc::new(Mutex::new(SharedWorker {
        waker: app.create_waker(),
        checking_updates: false,
        refresh_requested: false,
        focused: false,
        closed: false,
        install: InstallState::Idle,
        status: initial_status,
        progress: None,
        release_updates: Vec::new(),
        learned_packages: Vec::new(),
        icon_updates: Vec::new(),
        refresh_installed: false,
        dirty: true,
    }));

    let cancel_flag = Arc::new(AtomicBool::new(false));

    spawn_fetch_icons(
        &app,
        icon_jobs(&catalog),
        icon_cache_dir.clone(),
        shared.clone(),
    );

    if !all_cached_fresh {
        spawn_check_updates(&app, &catalog, abis.clone(), shared.clone());
    }

    let mut gpu: Option<StoreRenderer> = None;
    let mut focus = FocusZone::Catalog(0);
    let mut scroll_row: usize = 0;
    let mut glide = FocusGlide::new(focus_rect_for(focus, scroll_row));
    let mut add_modal: Option<AddRepoModal> = None;
    let mut action_modal: Option<AppActionModal> = None;

    let mut window_ready = false;
    let mut retry_window: Option<Instant> = None;
    let mut keep_screen_on = false;
    let mut needs_redraw = true;
    let mut should_quit = false;

    while !should_quit {
        let keep_awake = {
            let state = shared.lock().unwrap();
            state.focused
                && matches!(
                    state.install,
                    InstallState::Downloading | InstallState::Staging
                )
        };
        if keep_awake != keep_screen_on {
            keep_screen_on = keep_awake;
            let flag = WindowManagerFlags::KEEP_SCREEN_ON;
            if keep_awake {
                app.set_window_flags(flag, WindowManagerFlags::empty());
            } else {
                app.set_window_flags(WindowManagerFlags::empty(), flag);
            }
        }
        let was_animating = glide.started_at.is_some();
        let timeout = if window_ready && was_animating {
            Some(Duration::from_millis(16))
        } else {
            retry_window.map(|at| at.saturating_duration_since(Instant::now()))
        };

        app.poll_events(timeout, |event| match event {
            PollEvent::Main(main_event) => match main_event {
                MainEvent::InitWindow { .. } => {
                    if let Some(win) = app.native_window() {
                        let ptr = win.ptr().as_ptr() as EGLNativeWindowType;
                        let w = win.width();
                        let h = win.height();
                        if !gpu.as_mut().is_some_and(|renderer| renderer.rebind_window(ptr, w, h)) {
                            let had_renderer = gpu.is_some();
                            gpu = None;
                            gpu = StoreRenderer::new(ptr, w, h);
                            if had_renderer && gpu.is_some() {
                                spawn_fetch_icons(&app, icon_jobs(&catalog), icon_cache_dir.clone(), shared.clone());
                            }
                        }
                        window_ready = gpu.is_some();
                        retry_window = (!window_ready).then(|| Instant::now() + Duration::from_secs(1));
                        needs_redraw = true;
                    }
                }
                MainEvent::TerminateWindow { .. } => {
                    if let Some(ref mut g) = gpu {
                        g.detach_window();
                    }
                    retry_window = None;
                    window_ready = false;
                }
                MainEvent::WindowResized { .. } | MainEvent::RedrawNeeded { .. } => {
                    if let (Some(win), Some(ref mut g)) = (app.native_window(), &mut gpu) {
                        g.resize(win.width(), win.height());
                    }
                    needs_redraw = true;
                }
                MainEvent::Pause | MainEvent::LostFocus => shared.lock().unwrap().focused = false,
                MainEvent::GainedFocus => {
                    shared.lock().unwrap().focused = true;
                    refresh_installed_versions(&app, &mut catalog);
                    needs_redraw = true;
                }
                MainEvent::Destroy => {
                    shared.lock().unwrap().closed = true;
                    cancel_flag.store(true, Ordering::Relaxed);
                    should_quit = true;
                }
                MainEvent::InputAvailable => {
                    if let Ok(mut iter) = app.input_events_iter() {
                        loop {
                            let consumed = iter.next(|input_event| {
                                if let InputEvent::KeyEvent(key) = input_event {
                                    if key.action() == KeyAction::Down {
                                        let code = key.key_code();
                                        if key.repeat_count() > 0 && matches!(code, Keycode::DpadCenter |
                                            Keycode::Enter | Keycode::NumpadEnter | Keycode::Back |
                                            Keycode::Menu | Keycode::Info) {
                                            return InputStatus::Handled;
                                        }

                                        // 0) BACK cancels an active download cleanly without exiting!
                                        if code == Keycode::Back
                                            && add_modal.is_none()
                                            && action_modal.is_none()
                                        {
                                            let mut st = shared.lock().unwrap();
                                            match st.install {
                                                InstallState::Downloading => {
                                                    cancel_flag.store(true, Ordering::Relaxed);
                                                    st.status = "Cancelling download...".into();
                                                    st.changed();
                                                    return InputStatus::Handled;
                                                }
                                                InstallState::Ready(_) => {
                                                    st.install = InstallState::Idle;
                                                    st.status = "Download cancelled".into();
                                                    st.changed();
                                                    return InputStatus::Handled;
                                                }
                                                InstallState::Staging | InstallState::Confirming => return InputStatus::Handled,
                                                InstallState::Idle => {}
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
                                                                    st.changed();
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
                                                                        abis.clone(),
                                                                        install_dir.clone(),
                                                                        shared.clone(),
                                                                        cancel_flag.clone(),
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
                                                                st.changed();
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
                                                                    if window_ready {
                                                                        if let Some(g) = &mut gpu {
                                                                            g.remove_icon(&removed.id);
                                                                        }
                                                                    }
                                                                    save_release_cache(&release_cache_path, &catalog, &abis);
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
                                                                    st.changed();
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
                                                        if KB_ROWS[m.row][m.col] == "CANCEL" {
                                                            m.col = 9;
                                                        }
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
                                                    m.error = None;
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
                                                            if valid_repo(&repo)
                                                            {
                                                                let dup = catalog.iter().any(|e| {
                                                                    e.repo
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
                                                                        abis.clone(),
                                                                        shared.clone(),
                                                                    );
                                                                    add_modal = None;
                                                                } else {
                                                                    m.error = Some("Repository is already in the catalog");
                                                                }
                                                            } else {
                                                                m.error = Some("Enter a valid owner/repo");
                                                            }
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
                                                            error: None,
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
                                                            abis.clone(),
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
                                                                    abis.clone(),
                                                                    install_dir.clone(),
                                                                    shared.clone(),
                                                                    cancel_flag.clone(),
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

        if should_quit {
            break;
        }
        if retry_window.is_some_and(|at| Instant::now() >= at) {
            if let Some(win) = app.native_window() {
                gpu = StoreRenderer::new(
                    win.ptr().as_ptr() as EGLNativeWindowType,
                    win.width(),
                    win.height(),
                );
                window_ready = gpu.is_some();
                retry_window = (!window_ready).then(|| Instant::now() + Duration::from_secs(1));
                needs_redraw = true;
                if window_ready {
                    spawn_fetch_icons(
                        &app,
                        icon_jobs(&catalog),
                        icon_cache_dir.clone(),
                        shared.clone(),
                    );
                }
            } else {
                retry_window = None;
            }
        }
        let pending = {
            let mut st = shared.lock().unwrap();
            if window_ready && st.focused && matches!(st.install, InstallState::Ready(_)) {
                let InstallState::Ready(pending) =
                    std::mem::replace(&mut st.install, InstallState::Staging)
                else {
                    unreachable!();
                };
                st.status = format!("Staging {}...", pending.app_name);
                st.changed();
                Some(pending)
            } else {
                None
            }
        };
        if let Some(pending) = pending {
            spawn_commit_pending_install(&app, pending, shared.clone());
        }
        let can_upload_gpu = window_ready && gpu.is_some();
        let (
            status_msg,
            progress_opt,
            new_icons,
            updates,
            learned,
            refresh_installed,
            refresh_again,
        ) = {
            let mut st = shared.lock().unwrap();
            if st.dirty {
                needs_redraw = true;
                st.dirty = false;
            }
            let refresh_again = !st.checking_updates && std::mem::take(&mut st.refresh_requested);
            (
                st.status.clone(),
                st.progress.clone(),
                if can_upload_gpu {
                    std::mem::take(&mut st.icon_updates)
                } else {
                    Vec::new()
                },
                std::mem::take(&mut st.release_updates),
                std::mem::take(&mut st.learned_packages),
                std::mem::take(&mut st.refresh_installed),
                refresh_again,
            )
        };
        if !updates.is_empty() {
            for (entry_id, asset) in updates {
                if let Some(entry) = catalog.iter_mut().find(|entry| entry.id == entry_id) {
                    entry.release = asset;
                }
            }
            save_release_cache(&release_cache_path, &catalog, &abis);
        }
        if !learned.is_empty() {
            for (entry_id, package) in learned {
                if let Some(entry) = catalog.iter_mut().find(|e| e.id == entry_id && e.custom) {
                    entry.packages = vec![package];
                }
            }
            if let Some(ref path) = custom_path {
                save_custom_repos(path, &catalog);
            }
        }
        if refresh_installed {
            refresh_installed_versions(&app, &mut catalog);
        }
        if refresh_again {
            spawn_check_updates(&app, &catalog, abis.clone(), shared.clone());
        }

        if can_upload_gpu {
            if let Some(ref mut g) = gpu {
                for (entry_id, icon) in new_icons {
                    if catalog.iter().any(|entry| entry.id == entry_id) {
                        g.upload_repo_icon(entry_id, icon);
                        needs_redraw = true;
                    }
                }
            }
        }

        let gliding = glide.is_animating();
        if window_ready && (needs_redraw || was_animating || gliding) {
            if let Some(ref mut g) = gpu {
                let rendered = g.render(
                    abi,
                    &catalog,
                    focus,
                    scroll_row,
                    glide.current(),
                    progress_opt.as_ref(),
                    &status_msg,
                    add_modal.as_ref(),
                    action_modal.as_ref(),
                );
                if let Err(error) = rendered {
                    log_info(&format!(
                        "EGL swap failed (0x{error:x}); recreating Store renderer"
                    ));
                    gpu = None;
                    window_ready = false;
                    retry_window = Some(Instant::now() + Duration::from_millis(100));
                }
                needs_redraw = false;
            }
        }
    }
    if let Some(id) = task {
        STORE_TASKS.lock().unwrap().retain(|task| *task != id);
    }
}

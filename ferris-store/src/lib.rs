mod android_net;
mod catalog;
mod gles;
mod store_ui;

use android_activity::input::{InputEvent, KeyAction, Keycode};
use android_activity::{AndroidApp, InputStatus, MainEvent, PollEvent};
use android_net::{
    check_and_forward_installer_intent, clear_window_background, decode_icon_bytes_via_android,
    get_app_dirs, get_installed_version, get_primary_abi, http_download_to_file, http_get_bytes,
    http_get_string, install_apk_via_session, make_activity_global_ref,
};
use catalog::{
    default_catalog, load_custom_repos, make_custom_entry, pick_best_apk, save_custom_repos,
    CatalogEntry, ReleaseAsset, RgbaIcon,
};
use gles::{log_info, EGLNativeWindowType};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use store_ui::{
    focus_rect_for, AddRepoModal, DownloadProgress, FocusRect, FocusZone, StoreRenderer,
    CATALOG_COLS, KB_ROWS,
};

const GLIDE_DURATION: Duration = Duration::from_millis(120);

struct SharedWorker {
    busy: bool,
    status: String,
    progress: Option<DownloadProgress>,
    release_updates: Vec<(String, ReleaseAsset)>,
    icon_updates: Vec<(String, RgbaIcon)>,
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
        entry.installed_version = entry
            .package
            .as_deref()
            .and_then(|pkg| get_installed_version(app, pkg));
    }
}

fn sanitize_filename(repo: &str) -> String {
    repo.chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect()
}

fn spawn_fetch_icons(
    app: &AndroidApp,
    catalog: &[CatalogEntry],
    icon_cache_dir: PathBuf,
    shared: Arc<Mutex<SharedWorker>>,
) {
    let Some((vm_raw, _gref)) = make_activity_global_ref(app) else {
        return;
    };
    let jobs: Vec<(String, String)> = catalog
        .iter()
        .filter_map(|e| e.icon_url.as_ref().map(|u| (e.repo.clone(), u.clone())))
        .collect();
    if jobs.is_empty() {
        return;
    }

    std::thread::spawn(move || {
        let _ = std::fs::create_dir_all(&icon_cache_dir);
        for (repo, url) in jobs {
            let cache_file = icon_cache_dir.join(format!("{}.img", sanitize_filename(&repo)));
            let bytes = if let Ok(b) = std::fs::read(&cache_file) {
                if !b.is_empty() {
                    Ok(b)
                } else {
                    http_get_bytes(vm_raw, &url)
                }
            } else {
                let res = http_get_bytes(vm_raw, &url);
                if let Ok(ref b) = res {
                    let _ = std::fs::write(&cache_file, b);
                }
                res
            };

            if let Ok(raw) = bytes {
                if let Some(icon) = decode_icon_bytes_via_android(vm_raw, &raw) {
                    let mut st = shared.lock().unwrap();
                    st.icon_updates.push((repo, icon));
                    st.dirty = true;
                }
            }
        }
    });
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
    let jobs: Vec<(String, Option<String>)> = catalog
        .iter()
        .map(|e| (e.repo.clone(), e.asset_hint.clone()))
        .collect();

    {
        let mut st = shared.lock().unwrap();
        if st.busy {
            return;
        }
        st.busy = true;
        st.status = format!("Checking {} GitHub repositories...", jobs.len());
        st.dirty = true;
    }

    std::thread::spawn(move || {
        let mut found = 0usize;
        for (repo, hint) in jobs {
            let api_url = format!("https://api.github.com/repos/{}/releases/latest", repo);
            if let Ok(json) = http_get_string(vm_raw, &api_url) {
                if let Some(asset) = pick_best_apk(&json, &abi, hint.as_deref()) {
                    found += 1;
                    let mut st = shared.lock().unwrap();
                    st.release_updates.push((repo, asset));
                    st.dirty = true;
                }
            }
        }
        let mut st = shared.lock().unwrap();
        st.busy = false;
        st.status = format!("{} GitHub releases ready for {}", found, abi);
        st.dirty = true;
    });
}

fn spawn_install_repo(
    app: &AndroidApp,
    entry: CatalogEntry,
    abi: String,
    cache_dir: PathBuf,
    shared: Arc<Mutex<SharedWorker>>,
) {
    let Some((vm_raw, act_ref)) = make_activity_global_ref(app) else {
        return;
    };
    {
        let mut st = shared.lock().unwrap();
        if st.busy {
            return;
        }
        st.busy = true;
        st.status = format!("Fetching latest release for {}...", entry.name);
        st.progress = Some(DownloadProgress {
            repo: entry.repo.clone(),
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
                let api_url = format!(
                    "https://api.github.com/repos/{}/releases/latest",
                    entry.repo
                );
                let json = http_get_string(vm_raw, &api_url)?;
                let a = pick_best_apk(&json, &abi, entry.asset_hint.as_deref())
                    .ok_or_else(|| format!("No compatible {} APK in latest release", abi))?;
                {
                    let mut st = shared.lock().unwrap();
                    st.release_updates.push((entry.repo.clone(), a.clone()));
                    st.dirty = true;
                }
                a
            };

            let dest = cache_dir.join("ferris_store_install.apk");
            let repo_for_cb = entry.repo.clone();
            let shared_cb = shared.clone();
            let mut last_tick = Instant::now();

            http_download_to_file(vm_raw, &asset.url, &dest, |dl, tot| {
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
                        repo: repo_for_cb.clone(),
                        stage: stage.clone(),
                        fraction: frac,
                    });
                    st.status = stage;
                    st.dirty = true;
                }
            })?;

            {
                let mut st = shared.lock().unwrap();
                st.progress = Some(DownloadProgress {
                    repo: entry.repo.clone(),
                    stage: "Opening installer...".into(),
                    fraction: 0.99,
                });
                st.status = format!("Staging {}...", asset.name);
                st.dirty = true;
            }

            install_apk_via_session(vm_raw, &act_ref, &dest)?;
            Ok(format!("Ready to install {} ({})", entry.name, asset.tag))
        })();

        let mut st = shared.lock().unwrap();
        st.busy = false;
        st.progress = None;
        match res {
            Ok(msg) => {
                log_info(&msg);
                st.status = msg;
            }
            Err(err) => {
                log_info(&format!("Install error: {}", err));
                st.status = format!("Error: {}", err);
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

    let mut catalog = default_catalog();
    if let Some(ref p) = custom_path {
        catalog.extend(load_custom_repos(p));
    }
    refresh_installed_versions(&app, &mut catalog);

    let shared = Arc::new(Mutex::new(SharedWorker {
        busy: false,
        status: format!("Checking GitHub Releases for {}...", abi),
        progress: None,
        release_updates: Vec::new(),
        icon_updates: Vec::new(),
        dirty: true,
    }));

    // Fetch real app icons & latest GitHub releases in parallel on startup!
    spawn_fetch_icons(&app, &catalog, icon_cache_dir.clone(), shared.clone());
    spawn_check_updates(&app, &catalog, abi.clone(), shared.clone());

    let mut gpu: Option<StoreRenderer> = None;
    let mut focus = FocusZone::Catalog(0);
    let mut scroll_row: usize = 0;
    let mut glide = FocusGlide::new(focus_rect_for(focus, scroll_row));
    let mut add_modal: Option<AddRepoModal> = None;

    let mut window_ready = false;
    let mut bg_cleared = false;
    let mut needs_redraw = true;
    let mut should_quit = false;

    while !should_quit {
        let worker_busy = shared.lock().unwrap().busy;
        let animating = window_ready && (glide.is_animating() || worker_busy);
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
                MainEvent::Resume { .. } | MainEvent::GainedFocus => {
                    refresh_installed_versions(&app, &mut catalog);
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
                                                            if repo.contains('/') && repo.len() >= 3 {
                                                                catalog.push(make_custom_entry(repo));
                                                                if let Some(ref p) = custom_path {
                                                                    save_custom_repos(p, &catalog);
                                                                }
                                                                spawn_fetch_icons(
                                                                    &app,
                                                                    &catalog,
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

                                        if matches!(
                                            code,
                                            Keycode::DpadLeft
                                                | Keycode::DpadRight
                                                | Keycode::DpadUp
                                                | Keycode::DpadDown
                                                | Keycode::DpadCenter
                                                | Keycode::Enter
                                                | Keycode::NumpadEnter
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
                                                        spawn_check_updates(
                                                            &app,
                                                            &catalog,
                                                            abi.clone(),
                                                            shared.clone(),
                                                        );
                                                        needs_redraw = true;
                                                    }
                                                    FocusZone::Catalog(i) => {
                                                        if let Some(entry) =
                                                            catalog.get(i).map(|e| e.clone_meta())
                                                        {
                                                            spawn_install_repo(
                                                                &app,
                                                                entry,
                                                                abi.clone(),
                                                                cache_path.clone(),
                                                                shared.clone(),
                                                            );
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

        let (status_msg, progress_opt, new_icons) = {
            let mut st = shared.lock().unwrap();
            if !st.release_updates.is_empty() {
                for (repo, asset) in st.release_updates.drain(..) {
                    if let Some(entry) = catalog.iter_mut().find(|e| e.repo == repo) {
                        entry.latest_tag = Some(asset.tag);
                        entry.apk_name = Some(asset.name);
                        entry.apk_url = Some(asset.url);
                        entry.apk_size = asset.size;
                    }
                }
            }
            let icons: Vec<(String, RgbaIcon)> = st.icon_updates.drain(..).collect();
            if !icons.is_empty() || st.dirty {
                needs_redraw = true;
                st.dirty = false;
            }
            (
                st.status.clone(),
                st.progress.as_ref().map(|p| DownloadProgress {
                    repo: p.repo.clone(),
                    stage: p.stage.clone(),
                    fraction: p.fraction,
                }),
                icons,
            )
        };

        if let Some(ref mut g) = gpu {
            for (repo, icon) in new_icons {
                g.upload_repo_icon(repo, icon);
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

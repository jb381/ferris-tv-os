mod android_bridge;
mod gles;
mod gpu_ui;

use android_activity::input::{InputEvent, KeyAction, Keycode};
use android_activity::{AndroidApp, InputStatus, MainEvent, PollEvent};
use android_bridge::{
    discover_hdmi_inputs, get_files_dir, launch_action, launch_component, launch_hdmi_input,
    load_app_artwork, load_apps, open_app_info, uninstall_package, HdmiInput, TvApp,
};
use gles::{log_info, EGLNativeWindowType};
use gpu_ui::{
    build_quick_items, focus_rect_for, FocusRect, FocusZone, GpuRenderer, ModalAction, ModalMenu,
    QuickAction, APP_COLS,
};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, Instant};

const GLIDE_DURATION: Duration = Duration::from_millis(120);

fn local_clock_and_date() -> (String, String, Duration) {
    unsafe {
        let mut now: libc::time_t = 0;
        libc::time(&mut now);
        let mut tm: libc::tm = std::mem::zeroed();
        libc::localtime_r(&now, &mut tm);

        let clock = format!("{:02}:{:02}", tm.tm_hour, tm.tm_min);
        let wdays = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
        let months = [
            "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
        ];
        let wday = wdays.get(tm.tm_wday as usize).copied().unwrap_or("Day");
        let mon = months.get(tm.tm_mon as usize).copied().unwrap_or("Mon");
        let date = format!("{}, {} {}", wday, mon, tm.tm_mday);
        (
            clock,
            date,
            Duration::from_secs((60 - tm.tm_sec.clamp(0, 59)) as u64),
        )
    }
}

fn read_status_badge() -> String {
    let mut avail_mb: u64 = 0;
    let mut total_gb: f32 = 0.0;
    if let Ok(content) = std::fs::read_to_string("/proc/meminfo") {
        let mut total_kb: u64 = 0;
        let mut avail_kb: u64 = 0;
        for line in content.lines() {
            if let Some(rest) = line.strip_prefix("MemTotal:") {
                total_kb = rest
                    .split_whitespace()
                    .next()
                    .and_then(|v| v.parse().ok())
                    .unwrap_or(0);
            } else if let Some(rest) = line.strip_prefix("MemAvailable:") {
                avail_kb = rest
                    .split_whitespace()
                    .next()
                    .and_then(|v| v.parse().ok())
                    .unwrap_or(0);
            }
        }
        avail_mb = avail_kb / 1024;
        total_gb = total_kb as f32 / (1024.0 * 1024.0);
    }

    let uptime_str = std::fs::read_to_string("/proc/uptime")
        .ok()
        .and_then(|s| s.split_whitespace().next()?.parse::<f64>().ok())
        .map(|secs| {
            let mins = (secs as u64) / 60;
            if mins >= 60 {
                format!("up {}h {}m", mins / 60, mins % 60)
            } else {
                format!("up {}m", mins)
            }
        });

    match (avail_mb > 0, uptime_str) {
        (true, Some(up)) => format!(
            "{} MB free / {:.1} GB  ·  {}  ·  GLES2",
            avail_mb, total_gb, up
        ),
        (true, None) => format!("{} MB free / {:.1} GB  ·  GLES2", avail_mb, total_gb),
        (false, _) => "Pure Rust  ·  GLES2  ·  Offline".to_string(),
    }
}

fn load_hidden_apps(path: Option<&PathBuf>) -> HashSet<String> {
    let Some(p) = path else {
        return HashSet::new();
    };
    let Ok(text) = std::fs::read_to_string(p) else {
        return HashSet::new();
    };
    text.lines()
        .map(|l| l.trim().to_string())
        .filter(|l| !l.is_empty())
        .collect()
}

fn save_hidden_apps(path: Option<&PathBuf>, hidden: &HashSet<String>) {
    let Some(p) = path else { return };
    let mut sorted: Vec<&str> = hidden.iter().map(|s| s.as_str()).collect();
    sorted.sort_unstable();
    save_preference(p, &sorted.join("\n"));
}

fn load_pinned_apps(path: Option<&PathBuf>) -> Vec<String> {
    let Some(p) = path else {
        return Vec::new();
    };
    let Ok(text) = std::fs::read_to_string(p) else {
        return Vec::new();
    };
    let mut seen = HashSet::new();
    text.lines()
        .map(|l| l.trim().to_string())
        .filter(|l| !l.is_empty() && seen.insert(l.clone()))
        .collect()
}

fn save_pinned_apps(path: Option<&PathBuf>, pinned: &[String]) {
    let Some(p) = path else { return };
    save_preference(p, &pinned.join("\n"));
}

fn save_preference(path: &Path, contents: &str) {
    let tmp = path.with_extension("tmp");
    if let Err(error) = std::fs::write(&tmp, contents).and_then(|_| std::fs::rename(&tmp, path)) {
        log_info(&format!("Could not save {}: {error}", path.display()));
    }
}

fn sort_apps_with_pins(apps: &mut [TvApp], pinned: &[String]) {
    apps.sort_by(|a, b| {
        let pa = pinned.iter().position(|p| p == &a.package);
        let pb = pinned.iter().position(|p| p == &b.package);
        match (pa, pb) {
            (Some(ia), Some(ib)) => ia.cmp(&ib),
            (Some(_), None) => std::cmp::Ordering::Less,
            (None, Some(_)) => std::cmp::Ordering::Greater,
            (None, None) => a.label.to_lowercase().cmp(&b.label.to_lowercase()),
        }
    });
}

fn hdmi_signature(inputs: &[HdmiInput]) -> Vec<(String, String, bool)> {
    inputs
        .iter()
        .map(|h| (h.id.clone(), h.label.clone(), h.connected))
        .collect()
}

fn build_context_modal(
    focus: FocusZone,
    apps: &[TvApp],
    pinned_apps: &[String],
    hidden_count: usize,
) -> ModalMenu {
    let mut options = Vec::new();
    let (title, subtitle) = match focus {
        FocusZone::Apps(idx) => {
            if let Some(app) = apps.get(idx) {
                options.push((format!("Open {}", app.label), ModalAction::LaunchApp(idx)));

                if let Some(pin_pos) = pinned_apps.iter().position(|p| p == &app.package) {
                    if pin_pos > 0 {
                        options.push((
                            "Move Earlier".to_string(),
                            ModalAction::MovePinned {
                                package: app.package.clone(),
                                delta: -1,
                            },
                        ));
                    }
                    if pin_pos + 1 < pinned_apps.len() {
                        options.push((
                            "Move Later".to_string(),
                            ModalAction::MovePinned {
                                package: app.package.clone(),
                                delta: 1,
                            },
                        ));
                    }
                    options.push((
                        format!("Unpin {}", app.label),
                        ModalAction::UnpinApp {
                            package: app.package.clone(),
                            label: app.label.clone(),
                        },
                    ));
                } else {
                    options.push((
                        format!("Pin {}", app.label),
                        ModalAction::PinApp {
                            package: app.package.clone(),
                            label: app.label.clone(),
                        },
                    ));
                }

                options.push((
                    format!("Uninstall {}", app.label),
                    ModalAction::UninstallApp {
                        package: app.package.clone(),
                        label: app.label.clone(),
                    },
                ));
                options.push((
                    "App Info / Force Stop".to_string(),
                    ModalAction::AppInfo(app.package.clone()),
                ));
                options.push((
                    format!("Hide {} from Home", app.label),
                    ModalAction::HideApp {
                        package: app.package.clone(),
                        label: app.label.clone(),
                    },
                ));
                (app.label.clone(), app.package.clone())
            } else {
                ("FerrisTV OS".to_string(), "Quick Actions".to_string())
            }
        }
        FocusZone::Quick(_) => ("FerrisTV OS".to_string(), "Launcher Options".to_string()),
    };

    if hidden_count > 0 {
        options.push((
            format!("Show All Hidden Apps ({})", hidden_count),
            ModalAction::UnhideAll,
        ));
    }
    options.push(("Reload Apps & HDMI Inputs".to_string(), ModalAction::Reload));

    ModalMenu {
        title,
        subtitle,
        options,
        selected: 0,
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

#[no_mangle]
fn android_main(app: AndroidApp) {
    let started = Instant::now();
    let files_dir = get_files_dir(&app).map(PathBuf::from);
    let hidden_path = files_dir.as_ref().map(|d| d.join("hidden_apps.txt"));
    let pinned_path = files_dir.as_ref().map(|d| d.join("pinned_apps.txt"));

    let mut hidden_apps = load_hidden_apps(hidden_path.as_ref());
    let mut pinned_apps = load_pinned_apps(pinned_path.as_ref());

    let mut hdmi_inputs = discover_hdmi_inputs(&app, 2);
    for h in &hdmi_inputs {
        log_info(&format!(
            "Discovered HDMI: {} ({}, connected={})",
            h.label, h.id, h.connected
        ));
    }
    let mut quick_items = build_quick_items(&hdmi_inputs);
    let mut apps = match load_apps(&app, &hidden_apps) {
        Some(apps) => {
            let old_len = pinned_apps.len();
            pinned_apps.retain(|pkg| apps.iter().any(|app| app.package == *pkg));
            if old_len != pinned_apps.len() {
                save_pinned_apps(pinned_path.as_ref(), &pinned_apps);
            }
            apps
        }
        None => Vec::new(),
    };
    let mut pinned_set: HashSet<String> = pinned_apps.iter().cloned().collect();
    sort_apps_with_pins(&mut apps, &pinned_apps);

    let (artwork_request, artwork_work) = mpsc::channel::<TvApp>();
    let (artwork_result, artwork_ready) = mpsc::channel();
    let artwork_app = app.clone();
    let waker = app.create_waker();
    std::thread::spawn(move || {
        while let Ok(item) = artwork_work.recv() {
            let image = load_app_artwork(&artwork_app, &item);
            if artwork_result.send((item, image)).is_err() {
                break;
            }
            waker.wake();
        }
    });
    let mut artwork_pending = HashSet::new();

    let mut gpu: Option<GpuRenderer> = None;
    let mut apps_dirty = true;
    let mut focus = FocusZone::Quick(0);
    let mut glide = FocusGlide::new(focus_rect_for(focus, quick_items.len()));
    let mut modal: Option<ModalMenu> = None;

    let mut window_ready = false;
    let mut needs_redraw = true;
    let mut should_quit = false;
    let (mut clock_str, mut date_str, next_minute) = local_clock_and_date();
    let mut clock_deadline = Instant::now() + next_minute;
    let mut retry_window: Option<Instant> = None;
    let mut first_frame = true;
    let mut status_badge = read_status_badge();
    let mut toast: Option<(String, Instant)> = None;
    while !should_quit {
        let was_animating = glide.started_at.is_some();
        let mut deadline = retry_window;
        if window_ready {
            deadline = Some(deadline.map_or(clock_deadline, |retry| retry.min(clock_deadline)));
            if let Some((_, since)) = &toast {
                deadline = deadline.map(|deadline| deadline.min(*since + Duration::from_secs(2)));
            }
            if was_animating {
                deadline = deadline
                    .map(|deadline| deadline.min(Instant::now() + Duration::from_millis(16)));
            }
        }
        let timeout = deadline.map(|deadline| deadline.saturating_duration_since(Instant::now()));

        app.poll_events(timeout, |event| match event {
            PollEvent::Main(main_event) => match main_event {
                MainEvent::InitWindow { .. } => {
                    if let Some(win) = app.native_window() {
                        let ptr = win.ptr().as_ptr() as EGLNativeWindowType;
                        if !gpu.as_mut().is_some_and(|g| g.rebind_window(ptr, win.width(), win.height())) {
                            gpu = None;
                            gpu = GpuRenderer::new(ptr, win.width(), win.height());
                            apps_dirty = true;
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
                MainEvent::GainedFocus => {
                    clock_deadline = Instant::now();
                    toast = None;

                    // Auto-refresh HDMI inputs when returning Home (e.g. plugged in console/laptop)
                    let fresh_hdmi = discover_hdmi_inputs(&app, 2);
                    if hdmi_signature(&fresh_hdmi) != hdmi_signature(&hdmi_inputs) {
                        hdmi_inputs = fresh_hdmi;
                        quick_items = build_quick_items(&hdmi_inputs);
                        if let FocusZone::Quick(i) = focus {
                            if i >= quick_items.len() {
                                focus = FocusZone::Quick(quick_items.len().saturating_sub(1));
                            }
                        }
                        glide.snap_to(focus_rect_for(focus, quick_items.len()));
                    }

                    if let Some(mut fresh) = load_apps(&app, &hidden_apps) {
                        sort_apps_with_pins(&mut fresh, &pinned_apps);
                        if fresh != apps {
                            if let FocusZone::Apps(index) = focus {
                                focus = if fresh.is_empty() {
                                    FocusZone::Quick(0)
                                } else {
                                    let new_index = apps.get(index)
                                        .and_then(|selected| fresh.iter().position(|a| a.package == selected.package))
                                        .unwrap_or_else(|| index.min(fresh.len() - 1));
                                    FocusZone::Apps(new_index)
                                };
                            }
                            let old_len = pinned_apps.len();
                            pinned_apps.retain(|pkg| fresh.iter().any(|app| app.package == *pkg));
                            if old_len != pinned_apps.len() {
                                pinned_set = pinned_apps.iter().cloned().collect();
                                save_pinned_apps(pinned_path.as_ref(), &pinned_apps);
                            }
                            apps = fresh;
                            apps_dirty = true;
                            modal = None;
                            glide.snap_to(focus_rect_for(focus, quick_items.len()));
                        }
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
                                                | Keycode::Back
                                        ) {
                                            if key.repeat_count() > 0 && !matches!(code, Keycode::DpadLeft |
                                                Keycode::DpadRight | Keycode::DpadUp | Keycode::DpadDown) {
                                                return InputStatus::Handled;
                                            }

                                            // Modal menu handling
                                            if let Some(ref mut m) = modal {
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
                                                        modal = None;
                                                        needs_redraw = true;
                                                    }
                                                    Keycode::DpadCenter
                                                    | Keycode::Enter
                                                    | Keycode::NumpadEnter => {
                                                        let chosen = m
                                                            .options
                                                            .get(m.selected)
                                                            .map(|(_, a)| a.clone());
                                                        modal = None;
                                                        if let Some(action) = chosen {
                                                            match action {
                                                                ModalAction::LaunchApp(idx) => {
                                                                    if let Some(t) = apps.get(idx) {
                                                                        toast = Some((
                                                                            format!(
                                                                                "Launching {}...",
                                                                                t.label
                                                                            ),
                                                                            Instant::now(),
                                                                        ));
                                                                        if !launch_component(&app, t) {
                                                                            toast = Some((format!("Could not open {}", t.label), Instant::now()));
                                                                        }
                                                                    }
                                                                }
                                                                ModalAction::PinApp {
                                                                    package,
                                                                    label,
                                                                } => {
                                                                    if !pinned_apps
                                                                        .iter()
                                                                        .any(|p| p == &package)
                                                                    {
                                                                        pinned_apps.push(package.clone());
                                                                        pinned_set.insert(package.clone());
                                                                        save_pinned_apps(
                                                                            pinned_path.as_ref(),
                                                                            &pinned_apps,
                                                                        );
                                                                        sort_apps_with_pins(
                                                                            &mut apps,
                                                                            &pinned_apps,
                                                                        );
                                                                        if let Some(new_idx) = apps
                                                                            .iter()
                                                                            .position(|a| {
                                                                                a.package == package
                                                                            })
                                                                        {
                                                                            focus = FocusZone::Apps(
                                                                                new_idx,
                                                                            );
                                                                            glide.snap_to(
                                                                                focus_rect_for(
                                                                                    focus,
                                                                                    quick_items
                                                                                        .len(),
                                                                                ),
                                                                            );
                                                                        }
                                                                        toast = Some((
                                                                            format!(
                                                                                "Pinned {}",
                                                                                label
                                                                            ),
                                                                            Instant::now(),
                                                                        ));
                                                                    }
                                                                }
                                                                ModalAction::UnpinApp {
                                                                    package,
                                                                    label,
                                                                } => {
                                                                    pinned_apps
                                                                        .retain(|p| p != &package);
                                                                    pinned_set.remove(&package);
                                                                    save_pinned_apps(
                                                                        pinned_path.as_ref(),
                                                                        &pinned_apps,
                                                                    );
                                                                    sort_apps_with_pins(
                                                                        &mut apps,
                                                                        &pinned_apps,
                                                                    );
                                                                    if let Some(new_idx) = apps
                                                                        .iter()
                                                                        .position(|a| {
                                                                            a.package == package
                                                                        })
                                                                    {
                                                                        focus = FocusZone::Apps(
                                                                            new_idx,
                                                                        );
                                                                        glide.snap_to(
                                                                            focus_rect_for(
                                                                                focus,
                                                                                quick_items.len(),
                                                                            ),
                                                                        );
                                                                    }
                                                                    toast = Some((
                                                                        format!(
                                                                            "Unpinned {}",
                                                                            label
                                                                        ),
                                                                        Instant::now(),
                                                                    ));
                                                                }
                                                                ModalAction::MovePinned {
                                                                    package,
                                                                    delta,
                                                                } => {
                                                                    if let Some(pos) = pinned_apps
                                                                        .iter()
                                                                        .position(|p| p == &package)
                                                                    {
                                                                        let target =
                                                                            pos as isize + delta;
                                                                        if target >= 0
                                                                            && (target as usize)
                                                                                < pinned_apps.len()
                                                                        {
                                                                            pinned_apps.swap(
                                                                                pos,
                                                                                target as usize,
                                                                            );
                                                                            save_pinned_apps(
                                                                                pinned_path.as_ref(),
                                                                                &pinned_apps,
                                                                            );
                                                                            sort_apps_with_pins(
                                                                                &mut apps,
                                                                                &pinned_apps,
                                                                            );
                                                                            if let Some(new_idx) =
                                                                                apps.iter().position(
                                                                                    |a| {
                                                                                        a.package
                                                                                            == package
                                                                                    },
                                                                                )
                                                                            {
                                                                                focus =
                                                                                    FocusZone::Apps(
                                                                                        new_idx,
                                                                                    );
                                                                                glide.snap_to(
                                                                                    focus_rect_for(
                                                                                        focus,
                                                                                        quick_items
                                                                                            .len(),
                                                                                    ),
                                                                                );
                                                                            }
                                                                        }
                                                                    }
                                                                }
                                                                ModalAction::UninstallApp {
                                                                    package,
                                                                    label,
                                                                } => {
                                                                    let message = if uninstall_package(&app, &package) {
                                                                        format!("Confirm uninstall for {label}")
                                                                    } else {
                                                                        format!("Could not uninstall {label}")
                                                                    };
                                                                    toast = Some((message, Instant::now()));
                                                                }
                                                                ModalAction::AppInfo(pkg) => {
                                                                    if !open_app_info(&app, &pkg) {
                                                                        toast = Some(("Could not open App Info".into(), Instant::now()));
                                                                    }
                                                                }
                                                                ModalAction::HideApp {
                                                                    package,
                                                                    label,
                                                                } => {
                                                                    if pinned_set.remove(&package) {
                                                                        pinned_apps.retain(|p| p != &package);
                                                                        save_pinned_apps(pinned_path.as_ref(), &pinned_apps);
                                                                    }
                                                                    apps.retain(|a| a.package != package);
                                                                    hidden_apps.insert(package);
                                                                    save_hidden_apps(
                                                                        hidden_path.as_ref(),
                                                                        &hidden_apps,
                                                                    );
                                                                    sort_apps_with_pins(
                                                                        &mut apps,
                                                                        &pinned_apps,
                                                                    );
                                                                    apps_dirty = true;
                                                                    if apps.is_empty() {
                                                                        focus = FocusZone::Quick(0);
                                                                    } else if let FocusZone::Apps(i) =
                                                                        focus
                                                                    {
                                                                        if i >= apps.len() {
                                                                            focus = FocusZone::Apps(
                                                                                apps.len() - 1,
                                                                            );
                                                                        }
                                                                    }
                                                                    glide.snap_to(focus_rect_for(
                                                                        focus,
                                                                        quick_items.len(),
                                                                    ));
                                                                    toast = Some((
                                                                        format!("Hidden {}", label),
                                                                        Instant::now(),
                                                                    ));
                                                                }
                                                                ModalAction::UnhideAll => {
                                                                    hidden_apps.clear();
                                                                    save_hidden_apps(
                                                                        hidden_path.as_ref(),
                                                                        &hidden_apps,
                                                                    );
                                                                    if let Some(fresh) = load_apps(&app, &hidden_apps) { apps = fresh; }
                                                                    sort_apps_with_pins(
                                                                        &mut apps,
                                                                        &pinned_apps,
                                                                    );
                                                                    apps_dirty = true;
                                                                    toast = Some((
                                                                        format!(
                                                                            "Showing all {} apps",
                                                                            apps.len()
                                                                        ),
                                                                        Instant::now(),
                                                                    ));
                                                                }
                                                                ModalAction::Reload => {
                                                                    hdmi_inputs =
                                                                        discover_hdmi_inputs(&app, 2);
                                                                    quick_items =
                                                                        build_quick_items(&hdmi_inputs);
                                                                    if let Some(fresh) = load_apps(&app, &hidden_apps) { apps = fresh; }
                                                                    sort_apps_with_pins(
                                                                        &mut apps,
                                                                        &pinned_apps,
                                                                    );
                                                                    apps_dirty = true;
                                                                    focus = FocusZone::Quick(0);
                                                                    glide.snap_to(focus_rect_for(
                                                                        focus,
                                                                        quick_items.len(),
                                                                    ));
                                                                    toast = Some((
                                                                        format!(
                                                                            "Reloaded {} apps",
                                                                            apps.len()
                                                                        ),
                                                                        Instant::now(),
                                                                    ));
                                                                }
                                                            }
                                                        }
                                                        needs_redraw = true;
                                                    }
                                                    _ => {}
                                                }
                                                return InputStatus::Handled;
                                            }

                                            // Main launcher D-pad handling
                                            let old_focus = focus;
                                            match code {
                                                Keycode::DpadLeft => match focus {
                                                    FocusZone::Quick(i) if i > 0 => {
                                                        focus = FocusZone::Quick(i - 1);
                                                    }
                                                    FocusZone::Apps(i) if i % APP_COLS > 0 => {
                                                        focus = FocusZone::Apps(i - 1);
                                                    }
                                                    _ => {}
                                                },
                                                Keycode::DpadRight => match focus {
                                                    FocusZone::Quick(i)
                                                        if i + 1 < quick_items.len() =>
                                                    {
                                                        focus = FocusZone::Quick(i + 1);
                                                    }
                                                    FocusZone::Apps(i)
                                                        if i + 1 < apps.len()
                                                            && (i % APP_COLS) + 1 < APP_COLS =>
                                                    {
                                                        focus = FocusZone::Apps(i + 1);
                                                    }
                                                    _ => {}
                                                },
                                                Keycode::DpadDown => match focus {
                                                    FocusZone::Quick(i) if !apps.is_empty() => {
                                                        focus =
                                                            FocusZone::Apps(i.min(APP_COLS - 1).min(apps.len() - 1));
                                                    }
                                                    FocusZone::Apps(i) => {
                                                        let next = i + APP_COLS;
                                                        if next < apps.len() {
                                                            focus = FocusZone::Apps(next);
                                                        } else if (i / APP_COLS)
                                                            < (apps.len().saturating_sub(1)
                                                                / APP_COLS)
                                                        {
                                                            focus = FocusZone::Apps(apps.len() - 1);
                                                        }
                                                    }
                                                    _ => {}
                                                },
                                                Keycode::DpadUp => match focus {
                                                    FocusZone::Apps(i) if i < APP_COLS => {
                                                        focus = FocusZone::Quick(
                                                            i.min(quick_items.len() - 1),
                                                        );
                                                    }
                                                    FocusZone::Apps(i) => {
                                                        focus = FocusZone::Apps(i - APP_COLS);
                                                    }
                                                    _ => {}
                                                },
                                                Keycode::DpadCenter
                                                | Keycode::Enter
                                                | Keycode::NumpadEnter => {
                                                    match focus {
                                                        FocusZone::Quick(i) => {
                                                            if let Some(item) = quick_items.get(i) {
                                                                toast = Some((
                                                                    format!(
                                                                        "Opening {}...",
                                                                        item.title
                                                                    ),
                                                                    Instant::now(),
                                                                ));
                                                                let opened = match &item.action {
                                                                    QuickAction::DirectHdmi { id, .. } => launch_hdmi_input(&app, id),
                                                                    QuickAction::Inputs => launch_action(&app, "com.android.tv.action.VIEW_INPUTS"),
                                                                    QuickAction::Picture => launch_action(&app, "android.settings.DISPLAY_SETTINGS"),
                                                                    QuickAction::Settings => launch_action(&app, "android.settings.SETTINGS"),
                                                                };
                                                                if !opened {
                                                                    toast = Some((format!("Could not open {}", item.title), Instant::now()));
                                                                }
                                                            }
                                                        }
                                                        FocusZone::Apps(i) => {
                                                            if let Some(target) = apps.get(i) {
                                                                toast = Some((
                                                                    format!(
                                                                        "Launching {}...",
                                                                        target.label
                                                                    ),
                                                                    Instant::now(),
                                                                ));
                                                                if !launch_component(&app, target) {
                                                                    toast = Some((format!("Could not open {}", target.label), Instant::now()));
                                                                }
                                                            }
                                                        }
                                                    }
                                                    needs_redraw = true;
                                                }
                                                Keycode::Menu | Keycode::Info => {
                                                    modal = Some(build_context_modal(
                                                        focus,
                                                        &apps,
                                                        &pinned_apps,
                                                        hidden_apps.len(),
                                                    ));
                                                    needs_redraw = true;
                                                }
                                                Keycode::Back => {
                                                    if focus != FocusZone::Quick(0) {
                                                        focus = FocusZone::Quick(0);
                                                    }
                                                }
                                                _ => {}
                                            }

                                            if focus != old_focus {
                                                glide.move_to(focus_rect_for(
                                                    focus,
                                                    quick_items.len(),
                                                ));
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
                gpu = GpuRenderer::new(
                    win.ptr().as_ptr() as EGLNativeWindowType,
                    win.width(),
                    win.height(),
                );
                window_ready = gpu.is_some();
                retry_window = (!window_ready).then(|| Instant::now() + Duration::from_secs(1));
                needs_redraw = true;
                apps_dirty = true;
            } else {
                retry_window = None;
            }
        }

        if Instant::now() >= clock_deadline {
            let (clock, date, next_minute) = local_clock_and_date();
            clock_str = clock;
            date_str = date;
            clock_deadline = Instant::now() + next_minute;
            status_badge = read_status_badge();
            needs_redraw = true;
        }
        if toast
            .as_ref()
            .is_some_and(|(_, since)| since.elapsed() >= Duration::from_secs(2))
        {
            toast = None;
            needs_redraw = true;
        }

        if window_ready {
            if let Some(ref mut renderer) = gpu {
                if apps_dirty {
                    renderer.retain_app_textures(&apps);
                    apps_dirty = false;
                }
                for (item, image) in artwork_ready.try_iter() {
                    artwork_pending.remove(&item);
                    if apps.contains(&item) {
                        renderer.upload_app_artwork(item, image);
                        needs_redraw = true;
                    }
                }
                let gliding = glide.is_animating();
                if needs_redraw || was_animating || gliding {
                    let rendered = renderer.render(
                        &quick_items,
                        &apps,
                        &pinned_set,
                        focus,
                        glide.current(),
                        &clock_str,
                        &date_str,
                        &status_badge,
                        toast.as_ref().map(|(message, _)| message.as_str()),
                        modal.as_ref(),
                    );
                    if let Err(error) = rendered {
                        log_info(&format!(
                            "EGL swap failed (0x{error:x}); recreating Home renderer"
                        ));
                        gpu = None;
                        window_ready = false;
                        retry_window = Some(Instant::now() + Duration::from_millis(100));
                        continue;
                    }
                    if first_frame {
                        log_info(&format!(
                            "First Home frame submitted in {} ms",
                            started.elapsed().as_millis()
                        ));
                        first_frame = false;
                    }
                    needs_redraw = false;
                }
                for item in &apps {
                    if !renderer.has_app_artwork(item) && artwork_pending.insert(item.clone()) {
                        let _ = artwork_request.send(item.clone());
                    }
                }
            }
        }
    }
}

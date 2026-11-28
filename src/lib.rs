mod android_bridge;
mod gles;
mod gpu_ui;

use android_activity::input::{InputEvent, KeyAction, Keycode};
use android_activity::{AndroidApp, InputStatus, MainEvent, PollEvent};
use android_bridge::{
    discover_primary_hdmi, launch_action, launch_component, launch_hdmi_input, load_apps, TvApp,
};
use gles::{log_info, EGLNativeWindowType};
use gpu_ui::{build_quick_items, FocusZone, GpuRenderer, QuickAction, QuickItem, APP_COLS};
use std::time::{Duration, Instant};

const SPLASH_DURATION: Duration = Duration::from_millis(1100);

fn local_clock_and_date() -> (String, String, i32) {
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
        (clock, date, tm.tm_min)
    }
}

fn read_mem_badge() -> String {
    let Ok(content) = std::fs::read_to_string("/proc/meminfo") else {
        return "GLES2 · ZERO TRACKING".to_string();
    };
    let mut avail_kb: u64 = 0;
    let mut total_kb: u64 = 0;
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
    if total_kb > 0 {
        let avail_mb = avail_kb / 1024;
        let total_gb = total_kb as f32 / (1024.0 * 1024.0);
        format!("{} MB FREE / {:.1} GB · GLES2", avail_mb, total_gb)
    } else {
        "GLES2 · ZERO TRACKING".to_string()
    }
}

fn handle_dpad(
    app: &AndroidApp,
    code: Keycode,
    quick_items: &mut Vec<QuickItem>,
    apps: &mut Vec<TvApp>,
    focus: &mut FocusZone,
    toast: &mut Option<(String, Instant)>,
    apps_dirty: &mut bool,
) -> bool {
    match code {
        Keycode::DpadLeft => {
            match *focus {
                FocusZone::Quick(i) if i > 0 => *focus = FocusZone::Quick(i - 1),
                FocusZone::Apps(i) if i % APP_COLS > 0 => *focus = FocusZone::Apps(i - 1),
                _ => return false,
            }
            true
        }
        Keycode::DpadRight => {
            match *focus {
                FocusZone::Quick(i) if i + 1 < quick_items.len() => {
                    *focus = FocusZone::Quick(i + 1)
                }
                FocusZone::Apps(i) if i + 1 < apps.len() && (i % APP_COLS) + 1 < APP_COLS => {
                    *focus = FocusZone::Apps(i + 1)
                }
                _ => return false,
            }
            true
        }
        Keycode::DpadDown => {
            match *focus {
                FocusZone::Quick(i) if !apps.is_empty() => {
                    *focus = FocusZone::Apps(i.min(apps.len() - 1));
                }
                FocusZone::Apps(i) => {
                    let next = i + APP_COLS;
                    if next < apps.len() {
                        *focus = FocusZone::Apps(next);
                    } else if (i / APP_COLS) < (apps.len().saturating_sub(1) / APP_COLS) {
                        *focus = FocusZone::Apps(apps.len() - 1);
                    } else {
                        return false;
                    }
                }
                _ => return false,
            }
            true
        }
        Keycode::DpadUp => {
            match *focus {
                FocusZone::Apps(i) if i < APP_COLS => {
                    *focus = FocusZone::Quick(i.min(quick_items.len().saturating_sub(1)));
                }
                FocusZone::Apps(i) => {
                    *focus = FocusZone::Apps(i - APP_COLS);
                }
                FocusZone::Quick(_) => return false,
            }
            true
        }
        Keycode::DpadCenter | Keycode::Enter | Keycode::NumpadEnter => {
            match *focus {
                FocusZone::Quick(i) => {
                    if let Some(item) = quick_items.get(i) {
                        *toast = Some((format!("Opening {}...", item.title), Instant::now()));
                        match &item.action {
                            QuickAction::DirectHdmi(id) => {
                                launch_hdmi_input(app, id);
                            }
                            QuickAction::Inputs => {
                                launch_action(app, "com.android.tv.action.VIEW_INPUTS");
                            }
                            QuickAction::Picture => {
                                launch_action(app, "android.settings.DISPLAY_SETTINGS");
                            }
                            QuickAction::Settings => {
                                launch_action(app, "android.settings.SETTINGS");
                            }
                        }
                    }
                }
                FocusZone::Apps(i) => {
                    if let Some(target) = apps.get(i) {
                        *toast = Some((format!("Launching {}...", target.label), Instant::now()));
                        launch_component(app, &target.package, &target.activity);
                    }
                }
            }
            true
        }
        Keycode::Menu => {
            let primary_hdmi = discover_primary_hdmi(app);
            *quick_items = build_quick_items(primary_hdmi.as_ref());
            *apps = load_apps(app);
            *apps_dirty = true;
            match *focus {
                FocusZone::Quick(i) if i >= quick_items.len() => {
                    *focus = FocusZone::Quick(0);
                }
                FocusZone::Apps(_) if apps.is_empty() => {
                    *focus = FocusZone::Quick(0);
                }
                FocusZone::Apps(i) if i >= apps.len() => {
                    *focus = FocusZone::Apps(apps.len() - 1);
                }
                _ => {}
            }
            *toast = Some((format!("Reloaded {} apps", apps.len()), Instant::now()));
            true
        }
        Keycode::Back => {
            if *focus != FocusZone::Quick(0) {
                *focus = FocusZone::Quick(0);
                return true;
            }
            false
        }
        _ => false,
    }
}

#[no_mangle]
fn android_main(app: AndroidApp) {
    let primary_hdmi = discover_primary_hdmi(&app);
    if let Some(ref h) = primary_hdmi {
        log_info(&format!("Discovered primary HDMI: {} ({})", h.label, h.id));
    }
    let mut quick_items = build_quick_items(primary_hdmi.as_ref());
    let mut apps = load_apps(&app);

    let mut gpu: Option<GpuRenderer> = None;
    let mut apps_dirty = true;
    let mut focus = FocusZone::Quick(0);
    let mut window_ready = false;
    let mut needs_redraw = true;
    let mut should_quit = false;
    let mut last_min: i32 = -1;
    let mut mem_badge = read_mem_badge();
    let mut toast: Option<(String, Instant)> = None;
    let mut splash_start: Option<Instant> = None;
    let mut splash_done = false;

    while !should_quit {
        let poll_timeout = if window_ready && !splash_done {
            Duration::from_millis(16)
        } else {
            Duration::from_millis(250)
        };

        app.poll_events(Some(poll_timeout), |event| match event {
            PollEvent::Main(main_event) => match main_event {
                MainEvent::InitWindow { .. } => {
                    if let Some(win) = app.native_window() {
                        let ptr = win.ptr().as_ptr() as EGLNativeWindowType;
                        let w = win.width();
                        let h = win.height();
                        if let Some(ref mut g) = gpu {
                            window_ready = g.rebind_window(ptr, w, h);
                        } else {
                            gpu = GpuRenderer::new(ptr, w, h);
                            window_ready = gpu.is_some();
                            apps_dirty = true;
                            splash_start = Some(Instant::now());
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
                    mem_badge = read_mem_badge();
                    toast = None;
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
                                                | Keycode::Back
                                        ) {
                                            if !splash_done {
                                                splash_done = true;
                                                needs_redraw = true;
                                                return InputStatus::Handled;
                                            }
                                            if handle_dpad(
                                                &app,
                                                code,
                                                &mut quick_items,
                                                &mut apps,
                                                &mut focus,
                                                &mut toast,
                                                &mut apps_dirty,
                                            ) {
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

        if window_ready && !splash_done {
            if let (Some(start), Some(ref mut g)) = (splash_start, &mut gpu) {
                let elapsed = start.elapsed();
                if elapsed < SPLASH_DURATION {
                    let progress =
                        (elapsed.as_secs_f32() / SPLASH_DURATION.as_secs_f32()).clamp(0.0, 1.0);
                    g.render_splash(progress);
                    continue;
                } else {
                    splash_done = true;
                    needs_redraw = true;
                }
            }
        }

        let (clock_str, date_str, cur_min) = local_clock_and_date();
        if cur_min != last_min {
            last_min = cur_min;
            mem_badge = read_mem_badge();
            needs_redraw = true;
        }
        if let Some((_, t0)) = &toast {
            if t0.elapsed() > Duration::from_secs(2) {
                toast = None;
                needs_redraw = true;
            }
        }

        if window_ready && splash_done && needs_redraw {
            if let Some(ref mut g) = gpu {
                if apps_dirty {
                    g.sync_app_textures(&apps);
                    apps_dirty = false;
                }
                let t0 = Instant::now();
                let toast_str = toast.as_ref().map(|(s, _)| s.as_str());
                g.render(
                    &quick_items,
                    &apps,
                    focus,
                    &clock_str,
                    &date_str,
                    &mem_badge,
                    toast_str,
                );
                let ms = t0.elapsed().as_secs_f32() * 1000.0;
                log_info(&format!("GPU frame rendered in {:.2} ms", ms));
                needs_redraw = false;
            }
        }
    }
}

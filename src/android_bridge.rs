use android_activity::AndroidApp;
use jni::objects::{JObject, JString, JValue};
use jni::{JNIEnv, JavaVM};
use std::collections::{HashMap, HashSet};

pub struct RgbaImage {
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
}

pub struct TvApp {
    pub label: String,
    pub package: String,
    pub activity: String,
    pub banner: Option<RgbaImage>,
    pub is_wide_banner: bool,
}

#[derive(Clone, Debug)]
pub struct HdmiInput {
    pub id: String,
    pub label: String,
    pub connected: bool,
}

const FLAG_ACTIVITY_NEW_TASK: i32 = 0x1000_0000;
const TV_INPUT_TYPE_HDMI: i32 = 1007;
const INPUT_STATE_CONNECTED: i32 = 0;

fn get_vm_and_activity(app: &AndroidApp) -> Option<(JavaVM, JObject<'static>)> {
    let vm_ptr = app.vm_as_ptr() as *mut jni::sys::JavaVM;
    let act_ptr = app.activity_as_ptr() as jni::sys::jobject;
    if vm_ptr.is_null() || act_ptr.is_null() {
        return None;
    }
    let vm = unsafe { JavaVM::from_raw(vm_ptr).ok()? };
    let act = unsafe { JObject::from_raw(act_ptr) };
    Some((vm, act))
}

fn jstring_to_rust(env: &mut JNIEnv, obj: JObject) -> Option<String> {
    if obj.is_null() {
        return None;
    }
    let cs = env
        .call_method(&obj, "toString", "()Ljava/lang/String;", &[])
        .ok()?
        .l()
        .ok()?;
    if cs.is_null() {
        return None;
    }
    let jstr = JString::from(cs);
    env.get_string(&jstr).ok().map(|s| s.into())
}

/// Drops Android's cold-start windowBackground splash drawable once EGL is rendering,
/// freeing the redundant DecorView bitmap from memory.
pub fn clear_window_background(app: &AndroidApp) {
    let Some((vm, activity)) = get_vm_and_activity(app) else {
        return;
    };
    let Ok(mut env) = vm.attach_current_thread() else {
        return;
    };
    let res = (|| -> jni::errors::Result<()> {
        let win = env
            .call_method(&activity, "getWindow", "()Landroid/view/Window;", &[])?
            .l()?;
        if !win.is_null() {
            let null_obj = JObject::null();
            env.call_method(
                &win,
                "setBackgroundDrawable",
                "(Landroid/graphics/drawable/Drawable;)V",
                &[JValue::Object(&null_obj)],
            )?;
        }
        Ok(())
    })();
    if res.is_err() {
        let _ = env.exception_clear();
    }
}

/// Returns the app's private files directory path (no storage permissions needed).
pub fn get_files_dir(app: &AndroidApp) -> Option<String> {
    let (vm, activity) = get_vm_and_activity(app)?;
    let mut env = vm.attach_current_thread().ok()?;
    let file_obj = env
        .call_method(&activity, "getFilesDir", "()Ljava/io/File;", &[])
        .ok()
        .and_then(|v| v.l().ok())?;
    if file_obj.is_null() {
        let _ = env.exception_clear();
        return None;
    }
    let path_obj = env
        .call_method(&file_obj, "getAbsolutePath", "()Ljava/lang/String;", &[])
        .ok()
        .and_then(|v| v.l().ok())?;
    let path = jstring_to_rust(&mut env, path_obj);
    let _ = env.exception_clear();
    path
}

fn drawable_to_rgba(env: &mut JNIEnv, drawable: &JObject, w: i32, h: i32) -> Option<RgbaImage> {
    if drawable.is_null() || w <= 0 || h <= 0 {
        return None;
    }
    let cfg_cls = env.find_class("android/graphics/Bitmap$Config").ok()?;
    let argb8888 = env
        .get_static_field(cfg_cls, "ARGB_8888", "Landroid/graphics/Bitmap$Config;")
        .ok()?
        .l()
        .ok()?;
    let bmp_cls = env.find_class("android/graphics/Bitmap").ok()?;
    let bitmap = env
        .call_static_method(
            bmp_cls,
            "createBitmap",
            "(IILandroid/graphics/Bitmap$Config;)Landroid/graphics/Bitmap;",
            &[JValue::Int(w), JValue::Int(h), JValue::Object(&argb8888)],
        )
        .ok()?
        .l()
        .ok()?;
    if bitmap.is_null() {
        return None;
    }

    let canvas = env
        .new_object(
            "android/graphics/Canvas",
            "(Landroid/graphics/Bitmap;)V",
            &[JValue::Object(&bitmap)],
        )
        .ok()?;

    let _ = env.call_method(
        drawable,
        "setBounds",
        "(IIII)V",
        &[
            JValue::Int(0),
            JValue::Int(0),
            JValue::Int(w),
            JValue::Int(h),
        ],
    );
    let _ = env.call_method(
        drawable,
        "draw",
        "(Landroid/graphics/Canvas;)V",
        &[JValue::Object(&canvas)],
    );

    let byte_len = (w as usize) * (h as usize) * 4;
    let mut pixels = vec![0u8; byte_len];
    let byte_buf = unsafe { env.new_direct_byte_buffer(pixels.as_mut_ptr(), byte_len).ok()? };
    let copy_res = env.call_method(
        &bitmap,
        "copyPixelsToBuffer",
        "(Ljava/nio/Buffer;)V",
        &[JValue::Object(&byte_buf)],
    );
    let _ = env.call_method(&bitmap, "recycle", "()V", &[]);
    if copy_res.is_err() {
        let _ = env.exception_clear();
        return None;
    }

    for px in pixels.chunks_exact_mut(4) {
        let a = px[3] as u16;
        if a > 0 && a < 255 {
            px[0] = ((px[0] as u16 * 255) / a).min(255) as u8;
            px[1] = ((px[1] as u16 * 255) / a).min(255) as u8;
            px[2] = ((px[2] as u16 * 255) / a).min(255) as u8;
        }
    }

    Some(RgbaImage {
        width: w as u32,
        height: h as u32,
        data: pixels,
    })
}

/// Dynamically discovers active HDMI passthrough inputs (up to `max_count`),
/// deduplicating CEC children against their parent physical HDMI port.
pub fn discover_hdmi_inputs(app: &AndroidApp, max_count: usize) -> Vec<HdmiInput> {
    let Some((vm, activity)) = get_vm_and_activity(app) else {
        return Vec::new();
    };
    let Ok(mut env) = vm.attach_current_thread() else {
        return Vec::new();
    };

    let Ok(svc_name) = env.new_string("tv_input") else {
        return Vec::new();
    };
    let Some(tv_mgr) = env
        .call_method(
            &activity,
            "getSystemService",
            "(Ljava/lang/String;)Ljava/lang/Object;",
            &[JValue::Object(&svc_name)],
        )
        .ok()
        .and_then(|v| v.l().ok())
    else {
        let _ = env.exception_clear();
        return Vec::new();
    };
    if tv_mgr.is_null() {
        return Vec::new();
    }

    let Some(list) = env
        .call_method(&tv_mgr, "getTvInputList", "()Ljava/util/List;", &[])
        .ok()
        .and_then(|v| v.l().ok())
    else {
        let _ = env.exception_clear();
        return Vec::new();
    };
    if list.is_null() {
        return Vec::new();
    }
    let Ok(size) = env.call_method(&list, "size", "()I", &[]).and_then(|v| v.i()) else {
        let _ = env.exception_clear();
        return Vec::new();
    };

    struct RawInput {
        id: String,
        parent_id: Option<String>,
        custom_label: Option<String>,
        label: Option<String>,
        connected: bool,
        is_cec_child: bool,
    }

    let mut labels_by_id: HashMap<String, String> = HashMap::new();
    let mut hdmi_candidates: Vec<RawInput> = Vec::new();

    for i in 0..size {
        let Ok(info) = env
            .call_method(&list, "get", "(I)Ljava/lang/Object;", &[JValue::Int(i)])
            .and_then(|v| v.l())
        else {
            let _ = env.exception_clear();
            continue;
        };
        if info.is_null() {
            continue;
        }

        let is_passthrough = env
            .call_method(&info, "isPassthroughInput", "()Z", &[])
            .ok()
            .and_then(|v| v.z().ok())
            .unwrap_or(false);
        if !is_passthrough {
            continue;
        }

        let input_type = env
            .call_method(&info, "getType", "()I", &[])
            .ok()
            .and_then(|v| v.i().ok())
            .unwrap_or(0);
        if input_type != TV_INPUT_TYPE_HDMI {
            continue;
        }

        let id = env
            .call_method(&info, "getId", "()Ljava/lang/String;", &[])
            .ok()
            .and_then(|v| v.l().ok())
            .and_then(|o| jstring_to_rust(&mut env, o));
        let Some(id) = id else {
            let _ = env.exception_clear();
            continue;
        };

        let parent_id = env
            .call_method(&info, "getParentId", "()Ljava/lang/String;", &[])
            .ok()
            .and_then(|v| v.l().ok())
            .and_then(|o| jstring_to_rust(&mut env, o))
            .filter(|s| !s.is_empty());

        let custom_label = env
            .call_method(
                &info,
                "loadCustomLabel",
                "(Landroid/content/Context;)Ljava/lang/CharSequence;",
                &[JValue::Object(&activity)],
            )
            .ok()
            .and_then(|v| v.l().ok())
            .and_then(|o| jstring_to_rust(&mut env, o))
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());

        let label = env
            .call_method(
                &info,
                "loadLabel",
                "(Landroid/content/Context;)Ljava/lang/CharSequence;",
                &[JValue::Object(&activity)],
            )
            .ok()
            .and_then(|v| v.l().ok())
            .and_then(|o| jstring_to_rust(&mut env, o))
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());

        if let Some(ref cl) = custom_label {
            labels_by_id.insert(id.clone(), cl.clone());
        } else if let Some(ref l) = label {
            labels_by_id.entry(id.clone()).or_insert_with(|| l.clone());
        }

        let state = env
            .new_string(&id)
            .ok()
            .and_then(|jid| {
                env.call_method(
                    &tv_mgr,
                    "getInputState",
                    "(Ljava/lang/String;)I",
                    &[JValue::Object(&jid)],
                )
                .ok()
                .and_then(|v| v.i().ok())
            })
            .unwrap_or(2);
        let _ = env.exception_clear();

        let is_cec_child = parent_id.is_some();
        hdmi_candidates.push(RawInput {
            id,
            parent_id,
            custom_label,
            label,
            connected: state == INPUT_STATE_CONNECTED,
            is_cec_child,
        });
    }

    let mut scored: Vec<(u8, String, HdmiInput)> = hdmi_candidates
        .into_iter()
        .map(|c| {
            let port_key = c.parent_id.clone().unwrap_or_else(|| c.id.clone());
            let parent_custom = c
                .parent_id
                .as_ref()
                .and_then(|pid| labels_by_id.get(pid))
                .cloned();
            let has_custom = c.custom_label.is_some() || parent_custom.is_some();
            let display_label = c
                .custom_label
                .or(parent_custom)
                .or(c.label)
                .unwrap_or_else(|| "HDMI".to_string());

            let score = (if c.connected { 4 } else { 0 })
                + (if has_custom { 2 } else { 0 })
                + (if c.is_cec_child { 1 } else { 0 });

            (
                score,
                port_key,
                HdmiInput {
                    id: c.id,
                    label: display_label,
                    connected: c.connected,
                },
            )
        })
        .collect();

    scored.sort_by(|a, b| b.0.cmp(&a.0));

    let mut seen_ports = HashSet::new();
    let mut results = Vec::new();
    for (_, port_key, item) in scored {
        if !seen_ports.insert(port_key) {
            continue;
        }
        // Only show extra HDMI tiles beyond the primary if they are actually connected
        if !results.is_empty() && !item.connected {
            continue;
        }
        results.push(item);
        if results.len() >= max_count {
            break;
        }
    }
    results
}

pub fn load_apps(app: &AndroidApp, hidden: &HashSet<String>) -> Vec<TvApp> {
    let mut out = Vec::new();
    let Some((vm, activity)) = get_vm_and_activity(app) else {
        return out;
    };
    let Ok(mut env) = vm.attach_current_thread() else {
        return out;
    };

    let Ok(pm_val) = env.call_method(
        &activity,
        "getPackageManager",
        "()Landroid/content/pm/PackageManager;",
        &[],
    ) else {
        let _ = env.exception_clear();
        return out;
    };
    let Ok(pm) = pm_val.l() else {
        return out;
    };

    let mut seen = HashSet::new();
    seen.insert("dev.ferristv.os".to_string());
    seen.insert("dev.rusthome.tv".to_string());
    seen.insert("com.tcl.initsetup".to_string());
    for pkg in hidden {
        seen.insert(pkg.clone());
    }

    let categories = [
        "android.intent.category.LEANBACK_LAUNCHER",
        "android.intent.category.LAUNCHER",
    ];

    for cat in categories {
        let Ok(action) = env.new_string("android.intent.action.MAIN") else {
            continue;
        };
        let Ok(intent) = env.new_object(
            "android/content/Intent",
            "(Ljava/lang/String;)V",
            &[JValue::Object(&action)],
        ) else {
            let _ = env.exception_clear();
            continue;
        };
        let Ok(jcat) = env.new_string(cat) else {
            continue;
        };
        let _ = env.call_method(
            &intent,
            "addCategory",
            "(Ljava/lang/String;)Landroid/content/Intent;",
            &[JValue::Object(&jcat)],
        );

        let Ok(list_val) = env.call_method(
            &pm,
            "queryIntentActivities",
            "(Landroid/content/Intent;I)Ljava/util/List;",
            &[JValue::Object(&intent), JValue::Int(0)],
        ) else {
            let _ = env.exception_clear();
            continue;
        };
        let Ok(list) = list_val.l() else { continue };
        let Ok(size) = env.call_method(&list, "size", "()I", &[]).and_then(|v| v.i()) else {
            let _ = env.exception_clear();
            continue;
        };

        for i in 0..size {
            let Ok(item) = env
                .call_method(&list, "get", "(I)Ljava/lang/Object;", &[JValue::Int(i)])
                .and_then(|v| v.l())
            else {
                let _ = env.exception_clear();
                continue;
            };
            let Ok(act_info) = env
                .get_field(&item, "activityInfo", "Landroid/content/pm/ActivityInfo;")
                .and_then(|v| v.l())
            else {
                let _ = env.exception_clear();
                continue;
            };
            let pkg_obj = match env
                .get_field(&act_info, "packageName", "Ljava/lang/String;")
                .and_then(|v| v.l())
            {
                Ok(o) => o,
                Err(_) => {
                    let _ = env.exception_clear();
                    continue;
                }
            };
            let cls_obj = match env
                .get_field(&act_info, "name", "Ljava/lang/String;")
                .and_then(|v| v.l())
            {
                Ok(o) => o,
                Err(_) => {
                    let _ = env.exception_clear();
                    continue;
                }
            };

            let Some(package) = jstring_to_rust(&mut env, pkg_obj) else {
                continue;
            };
            let Some(class_name) = jstring_to_rust(&mut env, cls_obj) else {
                continue;
            };

            if cat == "android.intent.category.LAUNCHER"
                && (package == "com.android.tv.settings" || package == "com.tcl.settings")
            {
                continue;
            }

            if !seen.insert(package.clone()) {
                continue;
            }

            let label = env
                .call_method(
                    &item,
                    "loadLabel",
                    "(Landroid/content/pm/PackageManager;)Ljava/lang/CharSequence;",
                    &[JValue::Object(&pm)],
                )
                .ok()
                .and_then(|v| v.l().ok())
                .and_then(|o| jstring_to_rust(&mut env, o))
                .unwrap_or_else(|| package.clone());

            let mut banner: Option<RgbaImage> = None;
            let mut is_wide_banner = false;

            if let Ok(b_val) = env.call_method(
                &act_info,
                "loadBanner",
                "(Landroid/content/pm/PackageManager;)Landroid/graphics/drawable/Drawable;",
                &[JValue::Object(&pm)],
            ) {
                if let Ok(b_obj) = b_val.l() {
                    if !b_obj.is_null() {
                        banner = drawable_to_rgba(&mut env, &b_obj, 320, 180);
                        is_wide_banner = banner.is_some();
                    }
                }
            } else {
                let _ = env.exception_clear();
            }

            if banner.is_none() {
                if let Ok(i_val) = env.call_method(
                    &item,
                    "loadIcon",
                    "(Landroid/content/pm/PackageManager;)Landroid/graphics/drawable/Drawable;",
                    &[JValue::Object(&pm)],
                ) {
                    if let Ok(i_obj) = i_val.l() {
                        if !i_obj.is_null() {
                            banner = drawable_to_rgba(&mut env, &i_obj, 128, 128);
                            is_wide_banner = false;
                        }
                    }
                } else {
                    let _ = env.exception_clear();
                }
            }

            out.push(TvApp {
                label,
                package,
                activity: class_name,
                banner,
                is_wide_banner,
            });
        }
    }

    out.sort_by(|a, b| a.label.to_lowercase().cmp(&b.label.to_lowercase()));
    out
}

/// Fast package-only check (no drawable/bitmap decoding) used on Resume/Focus
/// to detect whether any app was installed or uninstalled since the last load.
pub fn list_launcher_packages(app: &AndroidApp, hidden: &HashSet<String>) -> Vec<String> {
    let mut seen = HashSet::new();
    seen.insert("dev.ferristv.os".to_string());
    seen.insert("dev.rusthome.tv".to_string());
    seen.insert("com.tcl.initsetup".to_string());
    for pkg in hidden {
        seen.insert(pkg.clone());
    }

    let mut pkgs = Vec::new();
    let Some((vm, activity)) = get_vm_and_activity(app) else {
        return pkgs;
    };
    let Ok(mut env) = vm.attach_current_thread() else {
        return pkgs;
    };
    let Ok(pm) = env
        .call_method(
            &activity,
            "getPackageManager",
            "()Landroid/content/pm/PackageManager;",
            &[],
        )
        .and_then(|v| v.l())
    else {
        let _ = env.exception_clear();
        return pkgs;
    };

    for cat in [
        "android.intent.category.LEANBACK_LAUNCHER",
        "android.intent.category.LAUNCHER",
    ] {
        let Ok(action) = env.new_string("android.intent.action.MAIN") else {
            continue;
        };
        let Ok(intent) = env.new_object(
            "android/content/Intent",
            "(Ljava/lang/String;)V",
            &[JValue::Object(&action)],
        ) else {
            let _ = env.exception_clear();
            continue;
        };
        let Ok(jcat) = env.new_string(cat) else {
            continue;
        };
        let _ = env.call_method(
            &intent,
            "addCategory",
            "(Ljava/lang/String;)Landroid/content/Intent;",
            &[JValue::Object(&jcat)],
        );
        let Ok(list) = env
            .call_method(
                &pm,
                "queryIntentActivities",
                "(Landroid/content/Intent;I)Ljava/util/List;",
                &[JValue::Object(&intent), JValue::Int(0)],
            )
            .and_then(|v| v.l())
        else {
            let _ = env.exception_clear();
            continue;
        };
        let Ok(size) = env.call_method(&list, "size", "()I", &[]).and_then(|v| v.i()) else {
            let _ = env.exception_clear();
            continue;
        };
        for i in 0..size {
            let pkg = env
                .call_method(&list, "get", "(I)Ljava/lang/Object;", &[JValue::Int(i)])
                .ok()
                .and_then(|v| v.l().ok())
                .and_then(|item| {
                    env.get_field(&item, "activityInfo", "Landroid/content/pm/ActivityInfo;")
                        .ok()
                        .and_then(|v| v.l().ok())
                })
                .and_then(|ai| {
                    env.get_field(&ai, "packageName", "Ljava/lang/String;")
                        .ok()
                        .and_then(|v| v.l().ok())
                })
                .and_then(|o| jstring_to_rust(&mut env, o));
            let _ = env.exception_clear();
            let Some(package) = pkg else { continue };
            if cat == "android.intent.category.LAUNCHER"
                && (package == "com.android.tv.settings" || package == "com.tcl.settings")
            {
                continue;
            }
            if seen.insert(package.clone()) {
                pkgs.push(package);
            }
        }
    }
    pkgs.sort_unstable();
    pkgs
}

pub fn launch_component(app: &AndroidApp, package: &str, class_name: &str) -> bool {
    let Some((vm, activity)) = get_vm_and_activity(app) else {
        return false;
    };
    let Ok(mut env) = vm.attach_current_thread() else {
        return false;
    };

    let res = (|| -> jni::errors::Result<()> {
        let jpkg = env.new_string(package)?;
        let jcls = env.new_string(class_name)?;
        let comp = env.new_object(
            "android/content/ComponentName",
            "(Ljava/lang/String;Ljava/lang/String;)V",
            &[JValue::Object(&jpkg), JValue::Object(&jcls)],
        )?;
        let action = env.new_string("android.intent.action.MAIN")?;
        let intent = env.new_object(
            "android/content/Intent",
            "(Ljava/lang/String;)V",
            &[JValue::Object(&action)],
        )?;
        env.call_method(
            &intent,
            "setComponent",
            "(Landroid/content/ComponentName;)Landroid/content/Intent;",
            &[JValue::Object(&comp)],
        )?;
        env.call_method(
            &intent,
            "addFlags",
            "(I)Landroid/content/Intent;",
            &[JValue::Int(FLAG_ACTIVITY_NEW_TASK)],
        )?;
        env.call_method(
            &activity,
            "startActivity",
            "(Landroid/content/Intent;)V",
            &[JValue::Object(&intent)],
        )?;
        Ok(())
    })();

    if res.is_err() {
        let _ = env.exception_clear();
        return false;
    }
    true
}

pub fn launch_action(app: &AndroidApp, action_name: &str) -> bool {
    let Some((vm, activity)) = get_vm_and_activity(app) else {
        return false;
    };
    let Ok(mut env) = vm.attach_current_thread() else {
        return false;
    };

    let res = (|| -> jni::errors::Result<()> {
        let action = env.new_string(action_name)?;
        let intent = env.new_object(
            "android/content/Intent",
            "(Ljava/lang/String;)V",
            &[JValue::Object(&action)],
        )?;
        env.call_method(
            &intent,
            "addFlags",
            "(I)Landroid/content/Intent;",
            &[JValue::Int(FLAG_ACTIVITY_NEW_TASK)],
        )?;
        env.call_method(
            &activity,
            "startActivity",
            "(Landroid/content/Intent;)V",
            &[JValue::Object(&intent)],
        )?;
        Ok(())
    })();

    if res.is_err() {
        let _ = env.exception_clear();
        return false;
    }
    true
}

pub fn uninstall_package(app: &AndroidApp, package: &str) -> bool {
    let Some((vm, activity)) = get_vm_and_activity(app) else {
        return false;
    };
    let Ok(mut env) = vm.attach_current_thread() else {
        return false;
    };

    let res = (|| -> jni::errors::Result<()> {
        let uri_str = env.new_string(format!("package:{}", package))?;
        let uri = env
            .call_static_method(
                "android/net/Uri",
                "parse",
                "(Ljava/lang/String;)Landroid/net/Uri;",
                &[JValue::Object(&uri_str)],
            )?
            .l()?;
        let action = env.new_string("android.intent.action.DELETE")?;
        let intent = env.new_object(
            "android/content/Intent",
            "(Ljava/lang/String;Landroid/net/Uri;)V",
            &[JValue::Object(&action), JValue::Object(&uri)],
        )?;
        env.call_method(
            &intent,
            "addFlags",
            "(I)Landroid/content/Intent;",
            &[JValue::Int(FLAG_ACTIVITY_NEW_TASK)],
        )?;
        env.call_method(
            &activity,
            "startActivity",
            "(Landroid/content/Intent;)V",
            &[JValue::Object(&intent)],
        )?;
        Ok(())
    })();

    if res.is_err() {
        let _ = env.exception_clear();
        return false;
    }
    true
}

pub fn open_app_info(app: &AndroidApp, package: &str) -> bool {
    let Some((vm, activity)) = get_vm_and_activity(app) else {
        return false;
    };
    let Ok(mut env) = vm.attach_current_thread() else {
        return false;
    };

    let res = (|| -> jni::errors::Result<()> {
        let uri_str = env.new_string(format!("package:{}", package))?;
        let uri = env
            .call_static_method(
                "android/net/Uri",
                "parse",
                "(Ljava/lang/String;)Landroid/net/Uri;",
                &[JValue::Object(&uri_str)],
            )?
            .l()?;
        let action = env.new_string("android.settings.APPLICATION_DETAILS_SETTINGS")?;
        let intent = env.new_object(
            "android/content/Intent",
            "(Ljava/lang/String;Landroid/net/Uri;)V",
            &[JValue::Object(&action), JValue::Object(&uri)],
        )?;
        env.call_method(
            &intent,
            "addFlags",
            "(I)Landroid/content/Intent;",
            &[JValue::Int(FLAG_ACTIVITY_NEW_TASK)],
        )?;
        env.call_method(
            &activity,
            "startActivity",
            "(Landroid/content/Intent;)V",
            &[JValue::Object(&intent)],
        )?;
        Ok(())
    })();

    if res.is_err() {
        let _ = env.exception_clear();
        return false;
    }
    true
}

pub fn launch_hdmi_input(app: &AndroidApp, input_id: &str) -> bool {
    let Some((vm, activity)) = get_vm_and_activity(app) else {
        return false;
    };
    let Ok(mut env) = vm.attach_current_thread() else {
        return false;
    };

    let res = (|| -> jni::errors::Result<()> {
        let jid = env.new_string(input_id)?;
        let uri = env
            .call_static_method(
                "android/media/tv/TvContract",
                "buildChannelUriForPassthroughInput",
                "(Ljava/lang/String;)Landroid/net/Uri;",
                &[JValue::Object(&jid)],
            )?
            .l()?;
        let action = env.new_string("android.intent.action.VIEW")?;
        let intent = env.new_object(
            "android/content/Intent",
            "(Ljava/lang/String;Landroid/net/Uri;)V",
            &[JValue::Object(&action), JValue::Object(&uri)],
        )?;
        env.call_method(
            &intent,
            "addFlags",
            "(I)Landroid/content/Intent;",
            &[JValue::Int(FLAG_ACTIVITY_NEW_TASK)],
        )?;
        env.call_method(
            &activity,
            "startActivity",
            "(Landroid/content/Intent;)V",
            &[JValue::Object(&intent)],
        )?;
        Ok(())
    })();

    if res.is_err() {
        let _ = env.exception_clear();
        return launch_action(app, "com.android.tv.action.VIEW_INPUTS");
    }
    true
}

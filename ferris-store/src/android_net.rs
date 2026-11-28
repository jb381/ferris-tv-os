use crate::catalog::RgbaIcon;
use crate::gles::log_info;
use android_activity::AndroidApp;
use jni::objects::{GlobalRef, JByteArray, JObject, JObjectArray, JString, JValue};
use jni::{JNIEnv, JavaVM};
use std::io::{Read, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

const FLAG_ACTIVITY_NEW_TASK: i32 = 0x1000_0000;
const FLAG_ACTIVITY_MULTIPLE_TASK: i32 = 0x0800_0000;
const FLAG_UPDATE_CURRENT: i32 = 0x0800_0000;
const MODE_FULL_INSTALL: i32 = 1;

pub fn get_vm_and_activity(app: &AndroidApp) -> Option<(JavaVM, JObject<'static>)> {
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

/// Checks whether this NativeActivity instance was launched as a PackageInstaller
/// PendingIntent callback. If `EXTRA_INTENT` is present, forwards it to Android's
/// native PackageInstaller confirmation UI and finishes immediately (zero UI/EGL!).
pub fn check_and_forward_installer_intent(app: &AndroidApp) -> bool {
    let Some((vm, activity)) = get_vm_and_activity(app) else {
        return false;
    };
    let Ok(mut env) = vm.attach_current_thread() else {
        return false;
    };

    let Ok(intent) = env
        .call_method(&activity, "getIntent", "()Landroid/content/Intent;", &[])
        .and_then(|v| v.l())
    else {
        let _ = env.exception_clear();
        return false;
    };
    if intent.is_null() {
        return false;
    }

    // Check if PackageInstaller sent a STATUS extra
    let status_key = env.new_string("android.content.pm.extra.STATUS").ok();
    let status = status_key
        .and_then(|k| {
            env.call_method(
                &intent,
                "getIntExtra",
                "(Ljava/lang/String;I)I",
                &[JValue::Object(&k), JValue::Int(-999)],
            )
            .ok()
            .and_then(|v| v.i().ok())
        })
        .unwrap_or(-999);
    let _ = env.exception_clear();

    if status == -999 {
        return false;
    }

    log_info(&format!("PackageInstaller callback status={}", status));

    // STATUS_PENDING_USER_ACTION == -1: launch Android's native install confirmation dialog
    if status == -1 {
        if let Ok(key) = env.new_string("android.intent.extra.INTENT") {
            if let Ok(extra) = env
                .call_method(
                    &intent,
                    "getParcelableExtra",
                    "(Ljava/lang/String;)Landroid/os/Parcelable;",
                    &[JValue::Object(&key)],
                )
                .and_then(|v| v.l())
            {
                if !extra.is_null() {
                    let _ = env.call_method(
                        &extra,
                        "addFlags",
                        "(I)Landroid/content/Intent;",
                        &[JValue::Int(FLAG_ACTIVITY_NEW_TASK)],
                    );
                    let _ = env.call_method(
                        &activity,
                        "startActivity",
                        "(Landroid/content/Intent;)V",
                        &[JValue::Object(&extra)],
                    );
                }
            }
        }
        let _ = env.exception_clear();
    } else if status != 0 {
        if let Ok(mkey) = env.new_string("android.content.pm.extra.STATUS_MESSAGE") {
            if let Ok(msg) = env
                .call_method(
                    &intent,
                    "getStringExtra",
                    "(Ljava/lang/String;)Ljava/lang/String;",
                    &[JValue::Object(&mkey)],
                )
                .and_then(|v| v.l())
            {
                if let Some(s) = jstring_to_rust(&mut env, msg) {
                    log_info(&format!("PackageInstaller status msg: {}", s));
                }
            }
        }
        let _ = env.exception_clear();
    }

    let _ = env.call_method(&activity, "finish", "()V", &[]);
    let _ = env.exception_clear();
    true
}

pub fn clear_window_background(app: &AndroidApp) {
    let Some((vm, activity)) = get_vm_and_activity(app) else {
        return;
    };
    let Ok(mut env) = vm.attach_current_thread() else {
        return;
    };
    if let Ok(win) = env
        .call_method(&activity, "getWindow", "()Landroid/view/Window;", &[])
        .and_then(|v| v.l())
    {
        if !win.is_null() {
            let null_obj = JObject::null();
            let _ = env.call_method(
                &win,
                "setBackgroundDrawable",
                "(Landroid/graphics/drawable/Drawable;)V",
                &[JValue::Object(&null_obj)],
            );
        }
    }
    let _ = env.exception_clear();
}

pub fn get_primary_abi(app: &AndroidApp) -> String {
    let Some((vm, _)) = get_vm_and_activity(app) else {
        return "armeabi-v7a".into();
    };
    let Ok(mut env) = vm.attach_current_thread() else {
        return "armeabi-v7a".into();
    };
    let res = (|| -> Option<String> {
        let build_cls = env.find_class("android/os/Build").ok()?;
        let arr_obj = env
            .get_static_field(build_cls, "SUPPORTED_ABIS", "[Ljava/lang/String;")
            .ok()?
            .l()
            .ok()?;
        let arr = JObjectArray::from(arr_obj);
        let len = env.get_array_length(&arr).ok()?;
        if len > 0 {
            let first = env.get_object_array_element(&arr, 0).ok()?;
            return jstring_to_rust(&mut env, first);
        }
        None
    })();
    let _ = env.exception_clear();
    res.unwrap_or_else(|| "armeabi-v7a".into())
}

pub fn get_app_dirs(app: &AndroidApp) -> (Option<String>, Option<String>) {
    let Some((vm, activity)) = get_vm_and_activity(app) else {
        return (None, None);
    };
    let Ok(mut env) = vm.attach_current_thread() else {
        return (None, None);
    };
    let get_dir = |env: &mut JNIEnv, method: &str| -> Option<String> {
        let f = env
            .call_method(&activity, method, "()Ljava/io/File;", &[])
            .ok()?
            .l()
            .ok()?;
        if f.is_null() {
            return None;
        }
        let p = env
            .call_method(&f, "getAbsolutePath", "()Ljava/lang/String;", &[])
            .ok()?
            .l()
            .ok()?;
        jstring_to_rust(env, p)
    };
    let files = get_dir(&mut env, "getFilesDir");
    let cache = get_dir(&mut env, "getCacheDir");
    let _ = env.exception_clear();
    (files, cache)
}

pub fn get_installed_version(app: &AndroidApp, package: &str) -> Option<String> {
    let (vm, activity) = get_vm_and_activity(app)?;
    let mut env = vm.attach_current_thread().ok()?;
    let res = (|| -> Option<String> {
        let pm = env
            .call_method(
                &activity,
                "getPackageManager",
                "()Landroid/content/pm/PackageManager;",
                &[],
            )
            .ok()?
            .l()
            .ok()?;
        let jpkg = env.new_string(package).ok()?;
        let info = env
            .call_method(
                &pm,
                "getPackageInfo",
                "(Ljava/lang/String;I)Landroid/content/pm/PackageInfo;",
                &[JValue::Object(&jpkg), JValue::Int(0)],
            )
            .ok()?
            .l()
            .ok()?;
        if info.is_null() {
            return None;
        }
        let vname = env
            .get_field(&info, "versionName", "Ljava/lang/String;")
            .ok()?
            .l()
            .ok()?;
        jstring_to_rust(&mut env, vname)
    })();
    let _ = env.exception_clear();
    res
}

pub fn make_activity_global_ref(app: &AndroidApp) -> Option<(usize, GlobalRef)> {
    let (vm, activity) = get_vm_and_activity(app)?;
    let vm_raw = app.vm_as_ptr() as usize;
    let env = vm.attach_current_thread().ok()?;
    let gref = env.new_global_ref(&activity).ok()?;
    Some((vm_raw, gref))
}

fn open_http_connection<'a>(
    env: &mut JNIEnv<'a>,
    start_url: &str,
    accept: &str,
) -> Result<(JObject<'a>, i32, i64), String> {
    let mut current_url = start_url.to_string();
    for _ in 0..6 {
        let jurl = env.new_string(&current_url).map_err(|e| e.to_string())?;
        let url_obj = env
            .new_object(
                "java/net/URL",
                "(Ljava/lang/String;)V",
                &[JValue::Object(&jurl)],
            )
            .map_err(|e| {
                let _ = env.exception_clear();
                format!("URL init error: {}", e)
            })?;
        let conn = env
            .call_method(
                &url_obj,
                "openConnection",
                "()Ljava/net/URLConnection;",
                &[],
            )
            .and_then(|v| v.l())
            .map_err(|e| {
                let _ = env.exception_clear();
                format!("Connection error: {}", e)
            })?;

        let _ = env.call_method(&conn, "setConnectTimeout", "(I)V", &[JValue::Int(15000)]);
        let _ = env.call_method(&conn, "setReadTimeout", "(I)V", &[JValue::Int(25000)]);
        let _ = env.call_method(
            &conn,
            "setInstanceFollowRedirects",
            "(Z)V",
            &[JValue::Bool(0)],
        );

        let ua_k = env.new_string("User-Agent").unwrap();
        let ua_v = env.new_string("FerrisStore/0.7 (AndroidTV)").unwrap();
        let _ = env.call_method(
            &conn,
            "setRequestProperty",
            "(Ljava/lang/String;Ljava/lang/String;)V",
            &[JValue::Object(&ua_k), JValue::Object(&ua_v)],
        );
        let ac_k = env.new_string("Accept").unwrap();
        let ac_v = env.new_string(accept).unwrap();
        let _ = env.call_method(
            &conn,
            "setRequestProperty",
            "(Ljava/lang/String;Ljava/lang/String;)V",
            &[JValue::Object(&ac_k), JValue::Object(&ac_v)],
        );

        let code = env
            .call_method(&conn, "getResponseCode", "()I", &[])
            .and_then(|v| v.i())
            .map_err(|e| {
                let _ = env.exception_clear();
                format!("Network error: {}", e)
            })?;

        if matches!(code, 301 | 302 | 303 | 307 | 308) {
            let loc_k = env.new_string("Location").unwrap();
            let loc = env
                .call_method(
                    &conn,
                    "getHeaderField",
                    "(Ljava/lang/String;)Ljava/lang/String;",
                    &[JValue::Object(&loc_k)],
                )
                .ok()
                .and_then(|v| v.l().ok())
                .and_then(|o| jstring_to_rust(env, o));
            let _ = env.call_method(&conn, "disconnect", "()V", &[]);
            if let Some(next) = loc {
                current_url = next;
                continue;
            }
            return Err(format!("Redirect {} with no Location", code));
        }

        let len = env
            .call_method(&conn, "getContentLengthLong", "()J", &[])
            .ok()
            .and_then(|v| v.j().ok())
            .unwrap_or(-1);
        let _ = env.exception_clear();
        return Ok((conn, code, len));
    }
    Err("Too many redirects".into())
}

pub fn http_get_string(vm_raw: usize, url: &str) -> Result<String, String> {
    http_get_text(vm_raw, url, "application/vnd.github+json")
}

pub fn http_get_text(vm_raw: usize, url: &str, accept: &str) -> Result<String, String> {
    let vm = unsafe { JavaVM::from_raw(vm_raw as *mut jni::sys::JavaVM).map_err(|e| e.to_string())? };
    let mut env = vm.attach_current_thread().map_err(|e| e.to_string())?;
    let (conn, code, _) = open_http_connection(&mut env, url, accept)?;
    if code != 200 {
        let _ = env.call_method(&conn, "disconnect", "()V", &[]);
        return Err(format!("GitHub HTTP {}", code));
    }

    let stream = env
        .call_method(&conn, "getInputStream", "()Ljava/io/InputStream;", &[])
        .and_then(|v| v.l())
        .map_err(|e| {
            let _ = env.exception_clear();
            format!("Stream error: {}", e)
        })?;

    let jbuf = env.new_byte_array(16384).map_err(|e| e.to_string())?;
    let mut tmp = vec![0i8; 16384];
    let mut out = Vec::with_capacity(32768);

    loop {
        let n = env
            .call_method(
                &stream,
                "read",
                "([B)I",
                &[JValue::Object(&jbuf)],
            )
            .and_then(|v| v.i())
            .map_err(|e| {
                let _ = env.exception_clear();
                format!("Read error: {}", e)
            })?;
        if n <= 0 {
            break;
        }
        let count = n as usize;
        env.get_byte_array_region(&jbuf, 0, &mut tmp[..count])
            .map_err(|e| e.to_string())?;
        for &b in &tmp[..count] {
            out.push(b as u8);
        }
        if out.len() > 4 * 1024 * 1024 {
            break;
        }
    }

    let _ = env.call_method(&stream, "close", "()V", &[]);
    let _ = env.call_method(&conn, "disconnect", "()V", &[]);
    let _ = env.exception_clear();
    String::from_utf8(out).map_err(|e| e.to_string())
}

/// Resolves a single HTTP 301/302 redirect Location header (used for rate-limit-free
/// `github.com/<owner>/<repo>/releases/latest` -> `/releases/tag/<TAG>` lookup).
pub fn http_get_redirect_location(vm_raw: usize, url: &str) -> Result<String, String> {
    let vm = unsafe { JavaVM::from_raw(vm_raw as *mut jni::sys::JavaVM).map_err(|e| e.to_string())? };
    let mut env = vm.attach_current_thread().map_err(|e| e.to_string())?;
    let jurl = env.new_string(url).map_err(|e| e.to_string())?;
    let url_obj = env
        .new_object(
            "java/net/URL",
            "(Ljava/lang/String;)V",
            &[JValue::Object(&jurl)],
        )
        .map_err(|e| {
            let _ = env.exception_clear();
            format!("URL init error: {}", e)
        })?;
    let conn = env
        .call_method(&url_obj, "openConnection", "()Ljava/net/URLConnection;", &[])
        .and_then(|v| v.l())
        .map_err(|e| {
            let _ = env.exception_clear();
            format!("Connection error: {}", e)
        })?;
    let _ = env.call_method(&conn, "setConnectTimeout", "(I)V", &[JValue::Int(12000)]);
    let _ = env.call_method(&conn, "setReadTimeout", "(I)V", &[JValue::Int(12000)]);
    let _ = env.call_method(
        &conn,
        "setInstanceFollowRedirects",
        "(Z)V",
        &[JValue::Bool(0)],
    );
    let ua_k = env.new_string("User-Agent").unwrap();
    let ua_v = env.new_string("FerrisStore/0.7 (AndroidTV)").unwrap();
    let _ = env.call_method(
        &conn,
        "setRequestProperty",
        "(Ljava/lang/String;Ljava/lang/String;)V",
        &[JValue::Object(&ua_k), JValue::Object(&ua_v)],
    );
    let code = env
        .call_method(&conn, "getResponseCode", "()I", &[])
        .and_then(|v| v.i())
        .map_err(|e| {
            let _ = env.exception_clear();
            format!("Network error: {}", e)
        })?;
    let loc_k = env.new_string("Location").unwrap();
    let loc = env
        .call_method(
            &conn,
            "getHeaderField",
            "(Ljava/lang/String;)Ljava/lang/String;",
            &[JValue::Object(&loc_k)],
        )
        .ok()
        .and_then(|v| v.l().ok())
        .and_then(|o| jstring_to_rust(&mut env, o));
    let _ = env.call_method(&conn, "disconnect", "()V", &[]);
    let _ = env.exception_clear();
    if matches!(code, 301 | 302 | 303 | 307 | 308) {
        loc.ok_or_else(|| format!("Redirect {} without Location", code))
    } else {
        Err(format!("Expected redirect, got HTTP {}", code))
    }
}

pub fn http_get_bytes(vm_raw: usize, url: &str) -> Result<Vec<u8>, String> {
    let vm = unsafe { JavaVM::from_raw(vm_raw as *mut jni::sys::JavaVM).map_err(|e| e.to_string())? };
    let mut env = vm.attach_current_thread().map_err(|e| e.to_string())?;
    let (conn, code, _) = open_http_connection(&mut env, url, "image/*,*/*")?;
    if code != 200 {
        let _ = env.call_method(&conn, "disconnect", "()V", &[]);
        return Err(format!("HTTP {}", code));
    }

    let stream = env
        .call_method(&conn, "getInputStream", "()Ljava/io/InputStream;", &[])
        .and_then(|v| v.l())
        .map_err(|e| {
            let _ = env.exception_clear();
            format!("Stream error: {}", e)
        })?;

    let jbuf = env.new_byte_array(16384).map_err(|e| e.to_string())?;
    let mut tmp = vec![0i8; 16384];
    let mut out = Vec::with_capacity(32768);

    loop {
        let n = env
            .call_method(&stream, "read", "([B)I", &[JValue::Object(&jbuf)])
            .and_then(|v| v.i())
            .map_err(|e| {
                let _ = env.exception_clear();
                format!("Read error: {}", e)
            })?;
        if n <= 0 {
            break;
        }
        let count = n as usize;
        env.get_byte_array_region(&jbuf, 0, &mut tmp[..count])
            .map_err(|e| e.to_string())?;
        for &b in &tmp[..count] {
            out.push(b as u8);
        }
        if out.len() > 2 * 1024 * 1024 {
            break;
        }
    }

    let _ = env.call_method(&stream, "close", "()V", &[]);
    let _ = env.call_method(&conn, "disconnect", "()V", &[]);
    let _ = env.exception_clear();
    Ok(out)
}

/// Decodes any PNG, JPEG, or WebP byte buffer into a crisp 128x128 RGBA icon
/// using Android's built-in `BitmapFactory` (zero extra image crates!).
pub fn decode_icon_bytes_via_android(vm_raw: usize, bytes: &[u8]) -> Option<RgbaIcon> {
    if bytes.is_empty() {
        return None;
    }
    let vm = unsafe { JavaVM::from_raw(vm_raw as *mut jni::sys::JavaVM).ok()? };
    let mut env = vm.attach_current_thread().ok()?;

    let res = (|| -> Option<RgbaIcon> {
        let jarr = env.new_byte_array(bytes.len() as i32).ok()?;
        let signed: Vec<i8> = bytes.iter().map(|&b| b as i8).collect();
        env.set_byte_array_region(&jarr, 0, &signed).ok()?;

        let bf_cls = env.find_class("android/graphics/BitmapFactory").ok()?;
        let raw_bmp = env
            .call_static_method(
                bf_cls,
                "decodeByteArray",
                "([BII)Landroid/graphics/Bitmap;",
                &[
                    JValue::Object(&jarr),
                    JValue::Int(0),
                    JValue::Int(bytes.len() as i32),
                ],
            )
            .ok()?
            .l()
            .ok()?;
        if raw_bmp.is_null() {
            return None;
        }

        let target = 128i32;
        let bmp_cls = env.find_class("android/graphics/Bitmap").ok()?;
        let scaled = env
            .call_static_method(
                bmp_cls,
                "createScaledBitmap",
                "(Landroid/graphics/Bitmap;IIZ)Landroid/graphics/Bitmap;",
                &[
                    JValue::Object(&raw_bmp),
                    JValue::Int(target),
                    JValue::Int(target),
                    JValue::Bool(1),
                ],
            )
            .ok()?
            .l()
            .ok()?;
        if scaled.is_null() {
            let _ = env.call_method(&raw_bmp, "recycle", "()V", &[]);
            return None;
        }

        // Guarantee ARGB_8888 format before copyPixelsToBuffer
        let cfg_cls = env.find_class("android/graphics/Bitmap$Config").ok()?;
        let argb = env
            .get_static_field(cfg_cls, "ARGB_8888", "Landroid/graphics/Bitmap$Config;")
            .ok()?
            .l()
            .ok()?;
        let final_bmp = env
            .call_method(
                &scaled,
                "copy",
                "(Landroid/graphics/Bitmap$Config;Z)Landroid/graphics/Bitmap;",
                &[JValue::Object(&argb), JValue::Bool(0)],
            )
            .ok()?
            .l()
            .ok()?;

        let byte_len = (target * target * 4) as usize;
        let mut pixels = vec![0u8; byte_len];
        let copy_ok = if !final_bmp.is_null() {
            let bb = unsafe { env.new_direct_byte_buffer(pixels.as_mut_ptr(), byte_len).ok()? };
            env.call_method(
                &final_bmp,
                "copyPixelsToBuffer",
                "(Ljava/nio/Buffer;)V",
                &[JValue::Object(&bb)],
            )
            .is_ok()
        } else {
            false
        };

        if !final_bmp.is_null() {
            let _ = env.call_method(&final_bmp, "recycle", "()V", &[]);
        }
        let _ = env.call_method(&scaled, "recycle", "()V", &[]);
        let _ = env.call_method(&raw_bmp, "recycle", "()V", &[]);

        if !copy_ok {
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

        Some(RgbaIcon {
            width: target as u32,
            height: target as u32,
            data: pixels,
        })
    })();

    let _ = env.exception_clear();
    res
}

pub fn http_download_to_file<F>(
    vm_raw: usize,
    url: &str,
    dest: &Path,
    cancel: &AtomicBool,
    mut on_progress: F,
) -> Result<u64, String>
where
    F: FnMut(u64, u64),
{
    if cancel.load(Ordering::Relaxed) {
        return Err("Download cancelled".into());
    }
    let vm = unsafe { JavaVM::from_raw(vm_raw as *mut jni::sys::JavaVM).map_err(|e| e.to_string())? };
    let mut env = vm.attach_current_thread().map_err(|e| e.to_string())?;
    let (conn, code, content_len) =
        open_http_connection(&mut env, url, "application/octet-stream")?;
    if code != 200 {
        let _ = env.call_method(&conn, "disconnect", "()V", &[]);
        return Err(format!("Download HTTP {}", code));
    }

    let stream = env
        .call_method(&conn, "getInputStream", "()Ljava/io/InputStream;", &[])
        .and_then(|v| v.l())
        .map_err(|e| {
            let _ = env.exception_clear();
            format!("Download stream error: {}", e)
        })?;

    let mut file = std::fs::File::create(dest).map_err(|e| format!("File create: {}", e))?;
    let total = if content_len > 0 { content_len as u64 } else { 0 };
    let jbuf = env.new_byte_array(32768).map_err(|e| e.to_string())?;
    let mut tmp = vec![0i8; 32768];
    let mut u8buf = vec![0u8; 32768];
    let mut downloaded: u64 = 0;

    loop {
        if cancel.load(Ordering::Relaxed) {
            let _ = env.call_method(&stream, "close", "()V", &[]);
            let _ = env.call_method(&conn, "disconnect", "()V", &[]);
            let _ = env.exception_clear();
            drop(file);
            let _ = std::fs::remove_file(dest);
            return Err("Download cancelled".into());
        }
        let n = env
            .call_method(
                &stream,
                "read",
                "([B)I",
                &[JValue::Object(&jbuf)],
            )
            .and_then(|v| v.i())
            .map_err(|e| {
                let _ = env.exception_clear();
                format!("Read error: {}", e)
            })?;
        if n <= 0 {
            break;
        }
        let count = n as usize;
        env.get_byte_array_region(&jbuf, 0, &mut tmp[..count])
            .map_err(|e| e.to_string())?;
        for i in 0..count {
            u8buf[i] = tmp[i] as u8;
        }
        file.write_all(&u8buf[..count])
            .map_err(|e| format!("Write error: {}", e))?;
        downloaded += count as u64;
        on_progress(downloaded, total);
    }

    file.flush().map_err(|e| e.to_string())?;
    let _ = env.call_method(&stream, "close", "()V", &[]);
    let _ = env.call_method(&conn, "disconnect", "()V", &[]);
    let _ = env.exception_clear();
    Ok(downloaded)
}

/// Streams a downloaded APK into an Android `PackageInstaller.Session` and commits it,
/// invoking Android's native PackageInstaller confirmation UI via our zero-Java trampoline.
pub fn install_apk_via_session(
    vm_raw: usize,
    activity_ref: &GlobalRef,
    apk_path: &Path,
) -> Result<(), String> {
    let vm = unsafe { JavaVM::from_raw(vm_raw as *mut jni::sys::JavaVM).map_err(|e| e.to_string())? };
    let mut env = vm.attach_current_thread().map_err(|e| e.to_string())?;
    let activity = activity_ref.as_obj();

    let pm = env
        .call_method(
            activity,
            "getPackageManager",
            "()Landroid/content/pm/PackageManager;",
            &[],
        )
        .and_then(|v| v.l())
        .map_err(|e| {
            let _ = env.exception_clear();
            format!("PackageManager error: {}", e)
        })?;

    // Check unknown sources permission; if denied, guide user straight to system toggle
    let can_install = env
        .call_method(&pm, "canRequestPackageInstalls", "()Z", &[])
        .ok()
        .and_then(|v| v.z().ok())
        .unwrap_or(true);
    let _ = env.exception_clear();

    if !can_install {
        let uri_str = env.new_string("package:dev.ferristv.store").unwrap();
        if let Ok(uri) = env
            .call_static_method(
                "android/net/Uri",
                "parse",
                "(Ljava/lang/String;)Landroid/net/Uri;",
                &[JValue::Object(&uri_str)],
            )
            .and_then(|v| v.l())
        {
            let act_str = env
                .new_string("android.settings.MANAGE_UNKNOWN_APP_SOURCES")
                .unwrap();
            if let Ok(intent) = env.new_object(
                "android/content/Intent",
                "(Ljava/lang/String;Landroid/net/Uri;)V",
                &[JValue::Object(&act_str), JValue::Object(&uri)],
            ) {
                let _ = env.call_method(
                    &intent,
                    "addFlags",
                    "(I)Landroid/content/Intent;",
                    &[JValue::Int(FLAG_ACTIVITY_NEW_TASK)],
                );
                let _ = env.call_method(
                    activity,
                    "startActivity",
                    "(Landroid/content/Intent;)V",
                    &[JValue::Object(&intent)],
                );
            }
        }
        let _ = env.exception_clear();
        return Err("Allow 'Install unknown apps' for Ferris Store, then retry".into());
    }

    let mut file = std::fs::File::open(apk_path).map_err(|e| format!("Open APK: {}", e))?;
    let file_size = file.metadata().map_err(|e| e.to_string())?.len() as i64;

    let pi = env
        .call_method(
            &pm,
            "getPackageInstaller",
            "()Landroid/content/pm/PackageInstaller;",
            &[],
        )
        .and_then(|v| v.l())
        .map_err(|e| {
            let _ = env.exception_clear();
            format!("PackageInstaller error: {}", e)
        })?;

    let params = env
        .new_object(
            "android/content/pm/PackageInstaller$SessionParams",
            "(I)V",
            &[JValue::Int(MODE_FULL_INSTALL)],
        )
        .map_err(|e| {
            let _ = env.exception_clear();
            format!("SessionParams error: {}", e)
        })?;
    let _ = env.call_method(&params, "setSize", "(J)V", &[JValue::Long(file_size)]);

    let session_id = env
        .call_method(
            &pi,
            "createSession",
            "(Landroid/content/pm/PackageInstaller$SessionParams;)I",
            &[JValue::Object(&params)],
        )
        .and_then(|v| v.i())
        .map_err(|e| {
            let _ = env.exception_clear();
            format!("createSession error: {}", e)
        })?;

    let session = env
        .call_method(
            &pi,
            "openSession",
            "(I)Landroid/content/pm/PackageInstaller$Session;",
            &[JValue::Int(session_id)],
        )
        .and_then(|v| v.l())
        .map_err(|e| {
            let _ = env.exception_clear();
            format!("openSession error: {}", e)
        })?;

    let base_name = env.new_string("base.apk").unwrap();
    let out_stream = env
        .call_method(
            &session,
            "openWrite",
            "(Ljava/lang/String;JJ)Ljava/io/OutputStream;",
            &[
                JValue::Object(&base_name),
                JValue::Long(0),
                JValue::Long(file_size),
            ],
        )
        .and_then(|v| v.l())
        .map_err(|e| {
            let _ = env.exception_clear();
            format!("openWrite error: {}", e)
        })?;

    let chunk_size = 65536;
    let jbuf: JByteArray = env
        .new_byte_array(chunk_size as i32)
        .map_err(|e| e.to_string())?;
    let mut u8buf = vec![0u8; chunk_size];
    let mut i8buf = vec![0i8; chunk_size];

    loop {
        let n = file.read(&mut u8buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        for i in 0..n {
            i8buf[i] = u8buf[i] as i8;
        }
        env.set_byte_array_region(&jbuf, 0, &i8buf[..n])
            .map_err(|e| e.to_string())?;
        env.call_method(
            &out_stream,
            "write",
            "([BII)V",
            &[
                JValue::Object(&jbuf),
                JValue::Int(0),
                JValue::Int(n as i32),
            ],
        )
        .map_err(|e| {
            let _ = env.exception_clear();
            format!("Session write error: {}", e)
        })?;
    }

    let _ = env.call_method(
        &session,
        "fsync",
        "(Ljava/io/OutputStream;)V",
        &[JValue::Object(&out_stream)],
    );
    let _ = env.call_method(&out_stream, "close", "()V", &[]);

    // Build PendingIntent targeting a fresh NativeActivity instance (MULTIPLE_TASK forces onCreate!)
    let act_cls = env
        .find_class("android/app/NativeActivity")
        .map_err(|e| e.to_string())?;
    let cb_intent = env
        .new_object(
            "android/content/Intent",
            "(Landroid/content/Context;Ljava/lang/Class;)V",
            &[JValue::Object(activity), JValue::Object(&act_cls)],
        )
        .map_err(|e| {
            let _ = env.exception_clear();
            format!("Intent error: {}", e)
        })?;
    let _ = env.call_method(
        &cb_intent,
        "addFlags",
        "(I)Landroid/content/Intent;",
        &[JValue::Int(FLAG_ACTIVITY_NEW_TASK | FLAG_ACTIVITY_MULTIPLE_TASK)],
    );

    let pi_cls = env
        .find_class("android/app/PendingIntent")
        .map_err(|e| e.to_string())?;
    let pending = env
        .call_static_method(
            pi_cls,
            "getActivity",
            "(Landroid/content/Context;ILandroid/content/Intent;I)Landroid/app/PendingIntent;",
            &[
                JValue::Object(activity),
                JValue::Int(session_id),
                JValue::Object(&cb_intent),
                JValue::Int(FLAG_UPDATE_CURRENT),
            ],
        )
        .and_then(|v| v.l())
        .map_err(|e| {
            let _ = env.exception_clear();
            format!("PendingIntent error: {}", e)
        })?;

    let sender = env
        .call_method(&pending, "getIntentSender", "()Landroid/content/IntentSender;", &[])
        .and_then(|v| v.l())
        .map_err(|e| {
            let _ = env.exception_clear();
            format!("IntentSender error: {}", e)
        })?;

    env.call_method(
        &session,
        "commit",
        "(Landroid/content/IntentSender;)V",
        &[JValue::Object(&sender)],
    )
    .map_err(|e| {
        let _ = env.exception_clear();
        format!("commit error: {}", e)
    })?;

    let _ = env.call_method(&session, "close", "()V", &[]);
    let _ = env.exception_clear();
    let _ = std::fs::remove_file(apk_path);
    Ok(())
}

/// Reads the Android `packageName` directly out of a downloaded `.apk` archive so
/// custom GitHub repos automatically gain Installed detection, Open, and Uninstall.
pub fn inspect_apk_package_name(
    vm_raw: usize,
    activity_ref: &GlobalRef,
    apk_path: &Path,
) -> Option<String> {
    let path_str = apk_path.to_str()?;
    let vm = unsafe { JavaVM::from_raw(vm_raw as *mut jni::sys::JavaVM).ok()? };
    let mut env = vm.attach_current_thread().ok()?;
    let activity = activity_ref.as_obj();
    let res = (|| -> Option<String> {
        let pm = env
            .call_method(
                activity,
                "getPackageManager",
                "()Landroid/content/pm/PackageManager;",
                &[],
            )
            .ok()?
            .l()
            .ok()?;
        let jpath = env.new_string(path_str).ok()?;
        let info = env
            .call_method(
                &pm,
                "getPackageArchiveInfo",
                "(Ljava/lang/String;I)Landroid/content/pm/PackageInfo;",
                &[JValue::Object(&jpath), JValue::Int(0)],
            )
            .ok()?
            .l()
            .ok()?;
        if info.is_null() {
            return None;
        }
        let pkg = env
            .get_field(&info, "packageName", "Ljava/lang/String;")
            .ok()?
            .l()
            .ok()?;
        jstring_to_rust(&mut env, pkg)
    })();
    let _ = env.exception_clear();
    res
}

/// Launches an installed TV app (prefers Leanback TV intent, falls back to standard Launcher intent).
pub fn launch_package(app: &AndroidApp, package: &str) -> bool {
    let Some((vm, activity)) = get_vm_and_activity(app) else {
        return false;
    };
    let Ok(mut env) = vm.attach_current_thread() else {
        return false;
    };
    let ok = (|| -> Option<bool> {
        let pm = env
            .call_method(
                &activity,
                "getPackageManager",
                "()Landroid/content/pm/PackageManager;",
                &[],
            )
            .ok()?
            .l()
            .ok()?;
        let jpkg = env.new_string(package).ok()?;
        let mut intent = env
            .call_method(
                &pm,
                "getLeanbackLaunchIntentForPackage",
                "(Ljava/lang/String;)Landroid/content/Intent;",
                &[JValue::Object(&jpkg)],
            )
            .ok()
            .and_then(|v| v.l().ok())
            .filter(|o| !o.is_null());
        let _ = env.exception_clear();
        if intent.is_none() {
            intent = env
                .call_method(
                    &pm,
                    "getLaunchIntentForPackage",
                    "(Ljava/lang/String;)Landroid/content/Intent;",
                    &[JValue::Object(&jpkg)],
                )
                .ok()
                .and_then(|v| v.l().ok())
                .filter(|o| !o.is_null());
            let _ = env.exception_clear();
        }
        let Some(intent) = intent else {
            return Some(false);
        };
        let _ = env.call_method(
            &intent,
            "addFlags",
            "(I)Landroid/content/Intent;",
            &[JValue::Int(FLAG_ACTIVITY_NEW_TASK)],
        );
        env.call_method(
            &activity,
            "startActivity",
            "(Landroid/content/Intent;)V",
            &[JValue::Object(&intent)],
        )
        .ok()?;
        Some(true)
    })()
    .unwrap_or(false);
    let _ = env.exception_clear();
    ok
}

/// Opens Android TV's native 1-click uninstall confirmation dialog (`ACTION_DELETE`).
pub fn uninstall_package(app: &AndroidApp, package: &str) -> bool {
    let Some((vm, activity)) = get_vm_and_activity(app) else {
        return false;
    };
    let Ok(mut env) = vm.attach_current_thread() else {
        return false;
    };
    let ok = (|| -> Option<bool> {
        let uri_str = env.new_string(format!("package:{}", package)).ok()?;
        let uri = env
            .call_static_method(
                "android/net/Uri",
                "parse",
                "(Ljava/lang/String;)Landroid/net/Uri;",
                &[JValue::Object(&uri_str)],
            )
            .ok()?
            .l()
            .ok()?;
        let action = env.new_string("android.intent.action.DELETE").ok()?;
        let intent = env
            .new_object(
                "android/content/Intent",
                "(Ljava/lang/String;Landroid/net/Uri;)V",
                &[JValue::Object(&action), JValue::Object(&uri)],
            )
            .ok()?;
        let _ = env.call_method(
            &intent,
            "addFlags",
            "(I)Landroid/content/Intent;",
            &[JValue::Int(FLAG_ACTIVITY_NEW_TASK)],
        );
        env.call_method(
            &activity,
            "startActivity",
            "(Landroid/content/Intent;)V",
            &[JValue::Object(&intent)],
        )
        .ok()?;
        Some(true)
    })()
    .unwrap_or(false);
    let _ = env.exception_clear();
    ok
}

/// Opens Android TV Settings -> App Info for the package (Force Stop, Cache, Permissions).
pub fn open_app_info(app: &AndroidApp, package: &str) -> bool {
    let Some((vm, activity)) = get_vm_and_activity(app) else {
        return false;
    };
    let Ok(mut env) = vm.attach_current_thread() else {
        return false;
    };
    let ok = (|| -> Option<bool> {
        let uri_str = env.new_string(format!("package:{}", package)).ok()?;
        let uri = env
            .call_static_method(
                "android/net/Uri",
                "parse",
                "(Ljava/lang/String;)Landroid/net/Uri;",
                &[JValue::Object(&uri_str)],
            )
            .ok()?
            .l()
            .ok()?;
        let action = env
            .new_string("android.settings.APPLICATION_DETAILS_SETTINGS")
            .ok()?;
        let intent = env
            .new_object(
                "android/content/Intent",
                "(Ljava/lang/String;Landroid/net/Uri;)V",
                &[JValue::Object(&action), JValue::Object(&uri)],
            )
            .ok()?;
        let _ = env.call_method(
            &intent,
            "addFlags",
            "(I)Landroid/content/Intent;",
            &[JValue::Int(FLAG_ACTIVITY_NEW_TASK)],
        );
        env.call_method(
            &activity,
            "startActivity",
            "(Landroid/content/Intent;)V",
            &[JValue::Object(&intent)],
        )
        .ok()?;
        Some(true)
    })()
    .unwrap_or(false);
    let _ = env.exception_clear();
    ok
}

use crate::catalog::{ReleaseAsset, RgbaIcon};
use crate::gles::log_info;
use android_activity::AndroidApp;
use jni::objects::{GlobalRef, JObject, JObjectArray, JString, JValue};
use jni::{JNIEnv, JavaVM};
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

const FLAG_ACTIVITY_NEW_TASK: i32 = 0x1000_0000;
const FLAG_ACTIVITY_MULTIPLE_TASK: i32 = 0x0800_0000;
const FLAG_UPDATE_CURRENT: i32 = 0x0800_0000;
const FLAG_MUTABLE: i32 = 0x0200_0000;
const FLAG_ACTIVITY_EXCLUDE_FROM_RECENTS: i32 = 0x0080_0000;
const FLAG_ACTIVITY_NO_ANIMATION: i32 = 0x0001_0000;
const INSTALL_CALLBACK: &str = "dev.ferristv.store.InstallCallback";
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

pub struct InstallerResult {
    pub session_id: i32,
    pub status: i32,
    pub message: Option<String>,
}

/// Only the private alias can receive the mutable PackageInstaller callback.
pub fn check_and_forward_installer_intent(app: &AndroidApp) -> Option<InstallerResult> {
    let (vm, activity) = get_vm_and_activity(app)?;
    let mut env = vm.attach_current_thread().ok()?;
    scoped_jni(&mut env, |env| {
        let intent = env
            .call_method(&activity, "getIntent", "()Landroid/content/Intent;", &[])
            .ok()?
            .l()
            .ok()?;
        let component = env
            .call_method(
                &intent,
                "getComponent",
                "()Landroid/content/ComponentName;",
                &[],
            )
            .ok()?
            .l()
            .ok()?;
        let class = env
            .call_method(&component, "getClassName", "()Ljava/lang/String;", &[])
            .ok()?
            .l()
            .ok()?;
        if jstring_to_rust(env, class).as_deref() != Some(INSTALL_CALLBACK) {
            return None;
        }

        let extra_int = |env: &mut JNIEnv, name: &str| {
            let key = env.new_string(name).ok()?;
            env.call_method(
                &intent,
                "getIntExtra",
                "(Ljava/lang/String;I)I",
                &[JValue::Object(&key), JValue::Int(i32::MIN)],
            )
            .ok()?
            .i()
            .ok()
        };
        let session_id = extra_int(env, "android.content.pm.extra.SESSION_ID").unwrap_or(i32::MIN);
        let mut status = extra_int(env, "android.content.pm.extra.STATUS").unwrap_or(i32::MIN);
        let mut message = None;
        if status == -1 {
            let forward = (|| -> jni::errors::Result<()> {
                let key = env.new_string("android.intent.extra.INTENT")?;
                let confirmation = env
                    .call_method(
                        &intent,
                        "getParcelableExtra",
                        "(Ljava/lang/String;)Landroid/os/Parcelable;",
                        &[JValue::Object(&key)],
                    )?
                    .l()?;
                env.call_method(
                    &activity,
                    "startActivity",
                    "(Landroid/content/Intent;)V",
                    &[JValue::Object(&confirmation)],
                )?;
                Ok(())
            })();
            if forward.is_err() {
                let _ = env.exception_clear();
                status = 1;
                message = Some("Android could not open the install confirmation".into());
                if session_id >= 0 {
                    let _ = abandon_install_session(env, &activity, session_id);
                    let _ = env.exception_clear();
                }
            }
        } else if status != 0 {
            message = (|| {
                let key = env
                    .new_string("android.content.pm.extra.STATUS_MESSAGE")
                    .ok()?;
                let value = env
                    .call_method(
                        &intent,
                        "getStringExtra",
                        "(Ljava/lang/String;)Ljava/lang/String;",
                        &[JValue::Object(&key)],
                    )
                    .ok()?
                    .l()
                    .ok()?;
                jstring_to_rust(env, value)
            })();
        }
        let _ = env.exception_clear();
        let _ = env.call_method(&activity, "finish", "()V", &[]);
        log_info(&format!(
            "PackageInstaller session {session_id}, status {status}"
        ));
        Some(InstallerResult {
            session_id,
            status,
            message,
        })
    })
}

pub fn session_record(dir: &Path, session_id: i32) -> std::path::PathBuf {
    dir.join(format!("{session_id}.session"))
}

pub fn recover_interrupted_installs(app: &AndroidApp, dir: &Path) {
    use std::sync::Once;
    static RECOVER: Once = Once::new();
    RECOVER.call_once(|| {
        let Some((vm, activity)) = get_vm_and_activity(app) else {
            return;
        };
        let Ok(mut env) = vm.attach_current_thread() else {
            return;
        };
        let Ok(files) = std::fs::read_dir(dir) else {
            return;
        };
        for file in files.flatten() {
            let path = file.path();
            match path.extension().and_then(|ext| ext.to_str()) {
                Some("session") => {
                    if let Some(id) = path
                        .file_stem()
                        .and_then(|name| name.to_str())
                        .and_then(|name| name.parse::<i32>().ok())
                    {
                        scoped_jni(&mut env, |env| {
                            let _ = abandon_install_session(env, &activity, id);
                        });
                        let _ = std::fs::remove_file(path);
                    }
                }
                Some("apk") => {
                    let _ = std::fs::remove_file(path);
                }
                _ => {}
            }
        }
    });
}

fn abandon_install_session(
    env: &mut JNIEnv,
    activity: &JObject,
    session_id: i32,
) -> jni::errors::Result<()> {
    let pm = env
        .call_method(
            activity,
            "getPackageManager",
            "()Landroid/content/pm/PackageManager;",
            &[],
        )?
        .l()?;
    let installer = env
        .call_method(
            &pm,
            "getPackageInstaller",
            "()Landroid/content/pm/PackageInstaller;",
            &[],
        )?
        .l()?;
    env.call_method(
        &installer,
        "abandonSession",
        "(I)V",
        &[JValue::Int(session_id)],
    )?;
    Ok(())
}

fn scoped_jni<T>(env: &mut JNIEnv, f: impl FnOnce(&mut JNIEnv) -> T) -> T
where
    T: Default,
{
    env.with_local_frame(32, |env| {
        let result = f(env);
        let _ = env.exception_clear();
        Ok::<_, jni::errors::Error>(result)
    })
    .unwrap_or_default()
}

pub fn store_task(app: &AndroidApp) -> Option<i32> {
    let (vm, activity) = get_vm_and_activity(app)?;
    let mut env = vm.attach_current_thread().ok()?;
    scoped_jni(&mut env, |env| {
        env.call_method(&activity, "getTaskId", "()I", &[])
            .ok()?
            .i()
            .ok()
    })
}

pub fn finish_activity(app: &AndroidApp) {
    if let Some((vm, activity)) = get_vm_and_activity(app) {
        if let Ok(mut env) = vm.attach_current_thread() {
            scoped_jni(&mut env, |env| {
                let _ = env.call_method(&activity, "finish", "()V", &[]);
            });
        }
    }
}

pub fn get_supported_abis(app: &AndroidApp) -> Vec<String> {
    let Some((vm, _)) = get_vm_and_activity(app) else {
        return Vec::new();
    };
    let Ok(mut env) = vm.attach_current_thread() else {
        return Vec::new();
    };
    scoped_jni(&mut env, |env| supported_abis(env).unwrap_or_default())
}

fn supported_abis(env: &mut JNIEnv) -> jni::errors::Result<Vec<String>> {
    let build = env.find_class("android/os/Build")?;
    let array = JObjectArray::from(
        env.get_static_field(build, "SUPPORTED_ABIS", "[Ljava/lang/String;")?
            .l()?,
    );
    let mut abis = Vec::new();
    for i in 0..env.get_array_length(&array)? {
        let reference = env.get_object_array_element(&array, i)?;
        if let Some(abi) = jstring_to_rust(env, reference) {
            abis.push(abi);
        }
    }
    Ok(abis)
}

pub fn get_app_dirs(app: &AndroidApp) -> (Option<String>, Option<String>) {
    let Some((vm, activity)) = get_vm_and_activity(app) else {
        return (None, None);
    };
    let Ok(mut env) = vm.attach_current_thread() else {
        return (None, None);
    };
    scoped_jni(&mut env, |env| {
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
        let files = get_dir(env, "getFilesDir");
        let cache = get_dir(env, "getCacheDir");
        let _ = env.exception_clear();
        (files, cache)
    })
}

pub fn get_installed_version(app: &AndroidApp, package: &str) -> Option<String> {
    let (vm, activity) = get_vm_and_activity(app)?;
    let mut env = vm.attach_current_thread().ok()?;
    scoped_jni(&mut env, |env| {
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
            jstring_to_rust(env, vname)
        })();
        let _ = env.exception_clear();
        res
    })
}

pub fn make_activity_global_ref(app: &AndroidApp) -> Option<(usize, GlobalRef)> {
    let (vm, activity) = get_vm_and_activity(app)?;
    let vm_raw = app.vm_as_ptr() as usize;
    let env = vm.attach_current_thread().ok()?;
    let gref = env.new_global_ref(&activity).ok()?;
    Some((vm_raw, gref))
}

enum HttpResponse<'a> {
    Body(JObject<'a>, i32, u64),
    ReleaseLocation(String),
}

fn open_http_connection<'a>(
    env: &mut JNIEnv<'a>,
    start_url: &str,
    accept: &str,
    stop_at_release_tag: bool,
    cancel: Option<&AtomicBool>,
) -> Result<HttpResponse<'a>, String> {
    let start = env.new_string(start_url).map_err(|e| e.to_string())?;
    let mut url = env
        .new_object(
            "java/net/URL",
            "(Ljava/lang/String;)V",
            &[JValue::Object(&start)],
        )
        .map_err(|e| e.to_string())?;
    for _ in 0..6 {
        if cancel.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
            return Err("Download cancelled".into());
        }
        let protocol = env
            .call_method(&url, "getProtocol", "()Ljava/lang/String;", &[])
            .and_then(|v| v.l())
            .map_err(|e| e.to_string())?;
        let host = env
            .call_method(&url, "getHost", "()Ljava/lang/String;", &[])
            .and_then(|v| v.l())
            .map_err(|e| e.to_string())?;
        if jstring_to_rust(env, protocol).as_deref() != Some("https")
            || !jstring_to_rust(env, host).is_some_and(|host| {
                matches!(host.as_str(), "github.com" | "api.github.com")
                    || host.ends_with(".githubusercontent.com")
            })
        {
            return Err("Expected an HTTPS GitHub URL".into());
        }
        if stop_at_release_tag {
            let url = jstring_to_rust(env, env.new_local_ref(&url).map_err(|e| e.to_string())?)
                .ok_or("Could not read release redirect")?;
            if url.starts_with("https://github.com/") && url.contains("/releases/tag/") {
                return Ok(HttpResponse::ReleaseLocation(url));
            }
        }

        let conn = env
            .call_method(&url, "openConnection", "()Ljava/net/URLConnection;", &[])
            .and_then(|v| v.l())
            .map_err(|e| e.to_string())?;
        let result = (|| -> jni::errors::Result<_> {
            let connect_timeout = if cancel.is_some() { 5000 } else { 12000 };
            let read_timeout = if cancel.is_some() { 5000 } else { 15000 };
            env.call_method(
                &conn,
                "setConnectTimeout",
                "(I)V",
                &[JValue::Int(connect_timeout)],
            )?;
            env.call_method(
                &conn,
                "setReadTimeout",
                "(I)V",
                &[JValue::Int(read_timeout)],
            )?;
            env.call_method(
                &conn,
                "setInstanceFollowRedirects",
                "(Z)V",
                &[JValue::Bool(0)],
            )?;
            for (key, value) in [
                (
                    "User-Agent",
                    concat!("FerrisStore/", env!("CARGO_PKG_VERSION")),
                ),
                ("Accept", accept),
            ] {
                let key = env.new_string(key)?;
                let value = env.new_string(value)?;
                env.call_method(
                    &conn,
                    "setRequestProperty",
                    "(Ljava/lang/String;Ljava/lang/String;)V",
                    &[JValue::Object(&key), JValue::Object(&value)],
                )?;
            }
            let code = env.call_method(&conn, "getResponseCode", "()I", &[])?.i()?;
            if matches!(code, 301 | 302 | 303 | 307 | 308) {
                let key = env.new_string("Location")?;
                let loc = env
                    .call_method(
                        &conn,
                        "getHeaderField",
                        "(Ljava/lang/String;)Ljava/lang/String;",
                        &[JValue::Object(&key)],
                    )?
                    .l()?;
                let next = jstring_to_rust(env, loc)
                    .ok_or(jni::errors::Error::NullPtr("redirect Location"))?;
                let next = env.new_string(next)?;
                let resolved = env.new_object(
                    "java/net/URL",
                    "(Ljava/net/URL;Ljava/lang/String;)V",
                    &[JValue::Object(&url), JValue::Object(&next)],
                )?;
                return Ok((code, 0, Some(resolved)));
            }
            let size = env
                .call_method(&conn, "getContentLengthLong", "()J", &[])?
                .j()?
                .max(0) as u64;
            Ok((code, size, None))
        })();
        match result {
            Ok((code, size, None)) => return Ok(HttpResponse::Body(conn, code, size)),
            other => {
                let _ = env.exception_clear();
                let _ = env.call_method(&conn, "disconnect", "()V", &[]);
                let _ = env.exception_clear();
                match other {
                    Ok((_, _, Some(next))) => url = next,
                    Err(e) => return Err(format!("Network error: {e}")),
                    _ => unreachable!(),
                }
            }
        }
    }
    Err("Too many redirects".into())
}

fn read_http_body(
    env: &mut JNIEnv,
    conn: &JObject,
    mut consume: impl FnMut(&[u8]) -> Result<(), String>,
    cancel: Option<&AtomicBool>,
) -> Result<(), String> {
    let stream = env
        .call_method(conn, "getInputStream", "()Ljava/io/InputStream;", &[])
        .and_then(|v| v.l())
        .map_err(|e| format!("HTTP stream: {e}"))?;
    let result = (|| {
        let java_buffer = env.new_byte_array(32768).map_err(|e| e.to_string())?;
        let mut signed = vec![0i8; 32768];
        let mut buffer = vec![0u8; signed.len()];
        loop {
            if cancel.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
                return Err("Download cancelled".into());
            }
            let count = env
                .call_method(&stream, "read", "([B)I", &[JValue::Object(&java_buffer)])
                .and_then(|v| v.i())
                .map_err(|e| format!("HTTP read: {e}"))?;
            if count < 0 {
                return Ok(());
            }
            let count = count as usize;
            env.get_byte_array_region(&java_buffer, 0, &mut signed[..count])
                .map_err(|e| e.to_string())?;
            for (out, &byte) in buffer[..count].iter_mut().zip(&signed[..count]) {
                *out = byte as u8;
            }
            consume(&buffer[..count])?;
        }
    })();
    let _ = env.exception_clear();
    let _ = env.call_method(&stream, "close", "()V", &[]);
    let _ = env.exception_clear();
    result
}

fn buffered_http_get(
    vm_raw: usize,
    url: &str,
    accept: &str,
    limit: u64,
) -> Result<Vec<u8>, String> {
    let vm =
        unsafe { JavaVM::from_raw(vm_raw as *mut jni::sys::JavaVM).map_err(|e| e.to_string())? };
    let mut env = vm.attach_current_thread().map_err(|e| e.to_string())?;
    let HttpResponse::Body(conn, code, size) =
        open_http_connection(&mut env, url, accept, false, None)?
    else {
        unreachable!();
    };
    let mut bytes = Vec::new();
    let result = match (code, size) {
        (200, size) if size <= limit => read_http_body(
            &mut env,
            &conn,
            |chunk| {
                if bytes.len() as u64 + chunk.len() as u64 > limit {
                    return Err("HTTP response exceeds the size limit".into());
                }
                bytes.extend_from_slice(chunk);
                Ok(())
            },
            None,
        ),
        (200, _) => Err("HTTP response exceeds the size limit".into()),
        _ => Err(format!("GitHub HTTP {code}")),
    };
    let _ = env.exception_clear();
    let _ = env.call_method(&conn, "disconnect", "()V", &[]);
    let _ = env.exception_clear();
    result.map(|()| bytes)
}

pub fn http_get_string(vm_raw: usize, url: &str) -> Result<String, String> {
    http_get_text(vm_raw, url, "application/vnd.github+json")
}

pub fn http_get_text(vm_raw: usize, url: &str, accept: &str) -> Result<String, String> {
    let bytes = buffered_http_get(vm_raw, url, accept, 4 * 1024 * 1024)?;
    String::from_utf8(bytes).map_err(|e| e.to_string())
}

pub fn http_get_redirect_location(vm_raw: usize, url: &str) -> Result<String, String> {
    let vm =
        unsafe { JavaVM::from_raw(vm_raw as *mut jni::sys::JavaVM).map_err(|e| e.to_string())? };
    let mut env = vm.attach_current_thread().map_err(|e| e.to_string())?;
    match open_http_connection(&mut env, url, "text/html", true, None)? {
        HttpResponse::ReleaseLocation(url) => Ok(url),
        HttpResponse::Body(conn, code, _) => {
            let _ = env.call_method(&conn, "disconnect", "()V", &[]);
            let _ = env.exception_clear();
            Err(format!("GitHub returned HTTP {code} without a release tag"))
        }
    }
}

pub fn http_get_bytes(vm_raw: usize, url: &str) -> Result<Vec<u8>, String> {
    buffered_http_get(vm_raw, url, "image/*", 2 * 1024 * 1024)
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
        let opts = env
            .new_object("android/graphics/BitmapFactory$Options", "()V", &[])
            .ok()?;
        env.set_field(&opts, "inJustDecodeBounds", "Z", JValue::Bool(1))
            .ok()?;
        let args = [
            JValue::Object(&jarr),
            JValue::Int(0),
            JValue::Int(bytes.len() as i32),
            JValue::Object(&opts),
        ];
        let signature = "([BIILandroid/graphics/BitmapFactory$Options;)Landroid/graphics/Bitmap;";
        env.call_static_method(&bf_cls, "decodeByteArray", signature, &args)
            .ok()?;
        let width = env.get_field(&opts, "outWidth", "I").ok()?.i().ok()?;
        let height = env.get_field(&opts, "outHeight", "I").ok()?.i().ok()?;
        if width <= 0 || height <= 0 {
            return None;
        }
        let mut sample = 1;
        while width.max(height) / sample > 512 {
            sample *= 2;
        }
        env.set_field(&opts, "inJustDecodeBounds", "Z", JValue::Bool(0))
            .ok()?;
        env.set_field(&opts, "inSampleSize", "I", JValue::Int(sample))
            .ok()?;
        let raw_bmp = env
            .call_static_method(&bf_cls, "decodeByteArray", signature, &args)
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
            let bb = unsafe {
                env.new_direct_byte_buffer(pixels.as_mut_ptr(), byte_len)
                    .ok()?
            };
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

pub fn http_download_to_file(
    vm_raw: usize,
    asset: &ReleaseAsset,
    dest: &Path,
    cancel: &AtomicBool,
    mut on_progress: impl FnMut(u64, u64),
) -> Result<(), String> {
    let vm =
        unsafe { JavaVM::from_raw(vm_raw as *mut jni::sys::JavaVM).map_err(|e| e.to_string())? };
    let mut env = vm.attach_current_thread().map_err(|e| e.to_string())?;
    let HttpResponse::Body(conn, code, content_length) = open_http_connection(
        &mut env,
        &asset.url,
        "application/octet-stream",
        false,
        Some(cancel),
    )?
    else {
        unreachable!()
    };
    let result = (|| {
        if code != 200 {
            return Err(format!("Download HTTP {code}"));
        }
        if asset.size != 0 && content_length != 0 && content_length != asset.size {
            return Err("APK size differs from the release metadata".into());
        }
        let total = asset.size.max(content_length);
        let mut file = std::fs::File::create(dest).map_err(|e| format!("Open APK file: {e}"))?;
        let mut downloaded = 0u64;
        let expected_digest = asset
            .digest
            .as_deref()
            .and_then(|digest| digest.strip_prefix("sha256:"));
        let mut hash = expected_digest.map(|_| Sha256::new());
        read_http_body(
            &mut env,
            &conn,
            |chunk| {
                downloaded += chunk.len() as u64;
                if total != 0 && downloaded > total {
                    return Err("APK exceeds its expected size".into());
                }
                file.write_all(chunk)
                    .map_err(|e| format!("Write APK: {e}"))?;
                if let Some(hash) = &mut hash {
                    hash.update(chunk);
                }
                on_progress(downloaded, total);
                Ok(())
            },
            Some(cancel),
        )?;
        if cancel.load(Ordering::Relaxed) {
            return Err("Download cancelled".into());
        }
        if downloaded == 0 || (total != 0 && downloaded != total) {
            return Err("APK download ended before the expected size".into());
        }
        if let Some((expected, actual)) = expected_digest.zip(hash) {
            if !expected.eq_ignore_ascii_case(&format!("{:x}", actual.finalize())) {
                return Err("APK checksum differs from the release metadata".into());
            }
        }
        file.flush().map_err(|e| format!("Flush APK: {e}"))
    })();
    let _ = env.exception_clear();
    let _ = env.call_method(&conn, "disconnect", "()V", &[]);
    let _ = env.exception_clear();
    result
}

pub fn check_install_permission(app: &AndroidApp) -> Result<bool, String> {
    let (vm, activity) = get_vm_and_activity(app).ok_or("Could not access Android")?;
    let mut env = vm.attach_current_thread().map_err(|e| e.to_string())?;
    env.with_local_frame(16, |env| {
        let result = (|| -> jni::errors::Result<bool> {
            let pm = env
                .call_method(
                    &activity,
                    "getPackageManager",
                    "()Landroid/content/pm/PackageManager;",
                    &[],
                )?
                .l()?;
            if env
                .call_method(&pm, "canRequestPackageInstalls", "()Z", &[])?
                .z()?
            {
                return Ok(true);
            }
            let package = env.new_string("package:dev.ferristv.store")?;
            let uri = env
                .call_static_method(
                    "android/net/Uri",
                    "parse",
                    "(Ljava/lang/String;)Landroid/net/Uri;",
                    &[JValue::Object(&package)],
                )?
                .l()?;
            let action = env.new_string("android.settings.MANAGE_UNKNOWN_APP_SOURCES")?;
            let intent = env.new_object(
                "android/content/Intent",
                "(Ljava/lang/String;Landroid/net/Uri;)V",
                &[JValue::Object(&action), JValue::Object(&uri)],
            )?;
            env.call_method(
                &activity,
                "startActivity",
                "(Landroid/content/Intent;)V",
                &[JValue::Object(&intent)],
            )?;
            Ok(false)
        })();
        let _ = env.exception_clear();
        result
    })
    .map_err(|e| format!("Could not check install permission: {e}"))
}

/// Stage the verified APK and register the callback before committing the session.
pub fn install_apk_via_session(
    vm_raw: usize,
    activity_ref: &GlobalRef,
    apk_path: &Path,
    package: &str,
    register: impl FnOnce(i32) -> bool,
) -> Result<bool, String> {
    let vm =
        unsafe { JavaVM::from_raw(vm_raw as *mut jni::sys::JavaVM).map_err(|e| e.to_string())? };
    let mut env = vm.attach_current_thread().map_err(|e| e.to_string())?;
    let activity = activity_ref.as_obj();
    let session_dir = apk_path.parent().ok_or("Missing install directory")?;

    let mut file = std::fs::File::open(apk_path).map_err(|e| format!("Open APK: {e}"))?;
    let file_size = file.metadata().map_err(|e| e.to_string())?.len() as i64;

    let mut file_error = None;
    let res = (|| -> jni::errors::Result<bool> {
        let pm = env
            .call_method(
                activity,
                "getPackageManager",
                "()Landroid/content/pm/PackageManager;",
                &[],
            )?
            .l()?;
        let pi = env
            .call_method(
                &pm,
                "getPackageInstaller",
                "()Landroid/content/pm/PackageInstaller;",
                &[],
            )?
            .l()?;
        let params = env.new_object(
            "android/content/pm/PackageInstaller$SessionParams",
            "(I)V",
            &[JValue::Int(MODE_FULL_INSTALL)],
        )?;
        let pkg = env.new_string(package)?;
        env.call_method(
            &params,
            "setAppPackageName",
            "(Ljava/lang/String;)V",
            &[JValue::Object(&pkg)],
        )?;
        env.call_method(&params, "setSize", "(J)V", &[JValue::Long(file_size)])?;
        let session_id = env
            .call_method(
                &pi,
                "createSession",
                "(Landroid/content/pm/PackageInstaller$SessionParams;)I",
                &[JValue::Object(&params)],
            )?
            .i()?;

        let record = session_record(session_dir, session_id);
        let result = (|| -> jni::errors::Result<bool> {
            std::fs::write(&record, []).map_err(|error| {
                file_error = Some(format!("Record install session: {error}"));
                jni::errors::Error::NullPtr("recording install session")
            })?;
            let session = env
                .call_method(
                    &pi,
                    "openSession",
                    "(I)Landroid/content/pm/PackageInstaller$Session;",
                    &[JValue::Int(session_id)],
                )?
                .l()?;

            let result = (|| -> jni::errors::Result<bool> {
                let base_name = env.new_string("base.apk")?;
                let stream = env
                    .call_method(
                        &session,
                        "openWrite",
                        "(Ljava/lang/String;JJ)Ljava/io/OutputStream;",
                        &[
                            JValue::Object(&base_name),
                            JValue::Long(0),
                            JValue::Long(file_size),
                        ],
                    )?
                    .l()?;
                let write_result = (|| {
                    let mut buffer = vec![0u8; 65536];
                    let mut signed = vec![0i8; buffer.len()];
                    let java_buffer = env.new_byte_array(buffer.len() as i32)?;
                    loop {
                        let count = file.read(&mut buffer).map_err(|error| {
                            file_error = Some(format!("Read staged APK: {error}"));
                            jni::errors::Error::NullPtr("reading staged APK")
                        })?;
                        if count == 0 {
                            break;
                        }
                        for (out, &byte) in signed.iter_mut().zip(&buffer[..count]) {
                            *out = byte as i8;
                        }
                        env.set_byte_array_region(&java_buffer, 0, &signed[..count])?;
                        env.call_method(
                            &stream,
                            "write",
                            "([BII)V",
                            &[
                                JValue::Object(&java_buffer),
                                JValue::Int(0),
                                JValue::Int(count as i32),
                            ],
                        )?;
                    }
                    env.call_method(
                        &session,
                        "fsync",
                        "(Ljava/io/OutputStream;)V",
                        &[JValue::Object(&stream)],
                    )?;
                    Ok::<_, jni::errors::Error>(())
                })();
                let _ = env.exception_clear();
                let close_result = env.call_method(&stream, "close", "()V", &[]);
                write_result?;
                close_result?;

                let intent = env.new_object("android/content/Intent", "()V", &[])?;
                let app_package = env.new_string("dev.ferristv.store")?;
                let callback = env.new_string(INSTALL_CALLBACK)?;
                env.call_method(
                    &intent,
                    "setClassName",
                    "(Ljava/lang/String;Ljava/lang/String;)Landroid/content/Intent;",
                    &[JValue::Object(&app_package), JValue::Object(&callback)],
                )?;
                env.call_method(
                    &intent,
                    "addFlags",
                    "(I)Landroid/content/Intent;",
                    &[JValue::Int(
                        FLAG_ACTIVITY_NEW_TASK
                            | FLAG_ACTIVITY_MULTIPLE_TASK
                            | FLAG_ACTIVITY_EXCLUDE_FROM_RECENTS
                            | FLAG_ACTIVITY_NO_ANIMATION,
                    )],
                )?;
                let pending = env.call_static_method(
                    "android/app/PendingIntent", "getActivity",
                    "(Landroid/content/Context;ILandroid/content/Intent;I)Landroid/app/PendingIntent;",
                    &[JValue::Object(activity), JValue::Int(session_id), JValue::Object(&intent),
                        JValue::Int(FLAG_UPDATE_CURRENT | FLAG_MUTABLE)],
                )?.l()?;
                let sender = env
                    .call_method(
                        &pending,
                        "getIntentSender",
                        "()Landroid/content/IntentSender;",
                        &[],
                    )?
                    .l()?;

                if !register(session_id) {
                    return Ok(false);
                }
                env.call_method(
                    &session,
                    "commit",
                    "(Landroid/content/IntentSender;)V",
                    &[JValue::Object(&sender)],
                )?;
                Ok(true)
            })();
            let _ = env.exception_clear();
            let _ = env.call_method(&session, "close", "()V", &[]);
            let _ = env.exception_clear();
            result
        })();
        if !matches!(result, Ok(true)) {
            let _ = env.exception_clear();
            let _ = env.call_method(&pi, "abandonSession", "(I)V", &[JValue::Int(session_id)]);
            let _ = env.exception_clear();
            let _ = std::fs::remove_file(record);
        }
        result
    })();
    let _ = env.exception_clear();
    res.map_err(|e| file_error.unwrap_or_else(|| format!("Android install session failed: {e}")))
}

const GET_SIGNING_CERTIFICATES: i32 = 0x0800_0000;

fn signatures(env: &mut JNIEnv, info: &JObject, history: bool) -> jni::errors::Result<Vec<String>> {
    let signing = env
        .get_field(info, "signingInfo", "Landroid/content/pm/SigningInfo;")?
        .l()?;
    if signing.is_null() {
        return Ok(Vec::new());
    }
    let multiple = env
        .call_method(&signing, "hasMultipleSigners", "()Z", &[])?
        .z()?;
    let method = if history && !multiple {
        "getSigningCertificateHistory"
    } else {
        "getApkContentsSigners"
    };
    let array = JObjectArray::from(
        env.call_method(&signing, method, "()[Landroid/content/pm/Signature;", &[])?
            .l()?,
    );
    if array.is_null() {
        return Ok(Vec::new());
    }
    let mut result = Vec::new();
    for i in 0..env.get_array_length(&array)? {
        let signature = env.get_object_array_element(&array, i)?;
        let chars = env
            .call_method(&signature, "toCharsString", "()Ljava/lang/String;", &[])?
            .l()?;
        if let Some(cert) = jstring_to_rust(env, chars) {
            result.push(cert);
        }
    }
    result.sort_unstable();
    Ok(result)
}

pub fn inspect_apk(
    vm_raw: usize,
    activity_ref: &GlobalRef,
    apk_path: &Path,
    expected_packages: &[String],
    installed_package: Option<&str>,
    abis: &[String],
) -> Result<String, String> {
    let path = apk_path.to_str().ok_or("Invalid APK path")?;
    let vm =
        unsafe { JavaVM::from_raw(vm_raw as *mut jni::sys::JavaVM).map_err(|e| e.to_string())? };
    let mut env = vm.attach_current_thread().map_err(|e| e.to_string())?;
    let activity = activity_ref.as_obj();
    let result = (|| -> jni::errors::Result<_> {
        let pm = env
            .call_method(
                activity,
                "getPackageManager",
                "()Landroid/content/pm/PackageManager;",
                &[],
            )?
            .l()?;
        let path = env.new_string(path)?;
        let info = env
            .call_method(
                &pm,
                "getPackageArchiveInfo",
                "(Ljava/lang/String;I)Landroid/content/pm/PackageInfo;",
                &[JValue::Object(&path), JValue::Int(GET_SIGNING_CERTIFICATES)],
            )?
            .l()?;
        if info.is_null() {
            return Ok(Err("Android could not read the signed APK".into()));
        }
        let name = env
            .get_field(&info, "packageName", "Ljava/lang/String;")?
            .l()?;
        let Some(package) = jstring_to_rust(&mut env, name) else {
            return Ok(Err("APK package name is missing".into()));
        };
        if installed_package.is_some_and(|installed| installed != package)
            || (!expected_packages.is_empty() && !expected_packages.contains(&package))
        {
            return Ok(Err(format!("Wrong APK package: {package}")));
        }

        let signer = signatures(&mut env, &info, false)?;
        if signer.is_empty() {
            return Ok(Err("APK has no signing certificate".into()));
        }
        let pkg = env.new_string(&package)?;
        let previous = env.call_method(
            &pm,
            "getPackageInfo",
            "(Ljava/lang/String;I)Landroid/content/pm/PackageInfo;",
            &[JValue::Object(&pkg), JValue::Int(GET_SIGNING_CERTIFICATES)],
        );
        match previous {
            Ok(previous) => {
                let old = signatures(&mut env, &previous.l()?, false)?;
                let matches_lineage = signer.len() == 1
                    && old.len() == 1
                    && signatures(&mut env, &info, true)?.contains(&old[0]);
                if old != signer && !matches_lineage {
                    return Ok(Err("APK signer differs from the installed app".into()));
                }
            }
            Err(jni::errors::Error::JavaException) if installed_package.is_none() => {
                let exception = env.exception_occurred()?;
                env.exception_clear()?;
                if !env.is_instance_of(
                    &exception,
                    "android/content/pm/PackageManager$NameNotFoundException",
                )? {
                    return Ok(Err("Could not verify the installed package signer".into()));
                }
            }
            Err(e) => return Err(e),
        }

        // APKs without native libraries run on every ABI. Check the ZIP's actual
        // library paths for APKs with generic filenames.
        let zip = env.new_object(
            "java/util/zip/ZipFile",
            "(Ljava/lang/String;)V",
            &[JValue::Object(&path)],
        )?;
        let compatible = (|| -> jni::errors::Result<bool> {
            let entries = env
                .call_method(&zip, "entries", "()Ljava/util/Enumeration;", &[])?
                .l()?;
            let mut native = false;
            while env
                .call_method(&entries, "hasMoreElements", "()Z", &[])?
                .z()?
            {
                let abi = env.with_local_frame(8, |env| {
                    let entry = env
                        .call_method(&entries, "nextElement", "()Ljava/lang/Object;", &[])?
                        .l()?;
                    let name = env
                        .call_method(&entry, "getName", "()Ljava/lang/String;", &[])?
                        .l()?;
                    Ok::<_, jni::errors::Error>(jstring_to_rust(env, name).and_then(|name| {
                        let (abi, file) = name.strip_prefix("lib/")?.split_once('/')?;
                        (file.ends_with(".so") && !file.contains('/')).then(|| abi.to_owned())
                    }))
                })?;
                if let Some(abi) = abi {
                    native = true;
                    if abis.contains(&abi) {
                        return Ok(true);
                    }
                }
            }
            Ok(!native)
        })();
        let _ = env.exception_clear();
        let _ = env.call_method(&zip, "close", "()V", &[]);
        if !compatible? {
            return Ok(Err("APK does not support this TV's CPU ABI".into()));
        }
        Ok(Ok(package))
    })();
    let _ = env.exception_clear();
    result.map_err(|e| format!("APK inspection failed: {e}"))?
}

/// Launches an installed TV app (prefers Leanback TV intent, falls back to standard Launcher intent).
pub fn launch_package(app: &AndroidApp, package: &str) -> bool {
    let Some((vm, activity)) = get_vm_and_activity(app) else {
        return false;
    };
    let Ok(mut env) = vm.attach_current_thread() else {
        return false;
    };
    scoped_jni(&mut env, |env| {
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
    })
}

/// Opens Android TV's native 1-click uninstall confirmation dialog (`ACTION_DELETE`).
pub fn uninstall_package(app: &AndroidApp, package: &str) -> bool {
    let Some((vm, activity)) = get_vm_and_activity(app) else {
        return false;
    };
    let Ok(mut env) = vm.attach_current_thread() else {
        return false;
    };
    scoped_jni(&mut env, |env| {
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
    })
}

/// Opens Android TV Settings -> App Info for the package (Force Stop, Cache, Permissions).
pub fn open_app_info(app: &AndroidApp, package: &str) -> bool {
    let Some((vm, activity)) = get_vm_and_activity(app) else {
        return false;
    };
    let Ok(mut env) = vm.attach_current_thread() else {
        return false;
    };
    scoped_jni(&mut env, |env| {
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
    })
}

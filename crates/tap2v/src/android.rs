#![cfg(target_os = "android")]
mod backend;
mod jvm;
include!("launch.rs");

use jni_sys::{JNIEnv, jboolean, jbyteArray, jclass, jfloat, jint};
use std::ptr::null_mut;

/// All events arrive on Android's main looper. Text travels as UTF-8 byte arrays
/// to avoid JNI modified UTF-8 truncating NUL or surrogate pairs.
#[unsafe(no_mangle)]
unsafe extern "system" fn Java_app_tap2v_Bridge_dispatch(
    env: *mut JNIEnv,
    class: jclass,
    code: jint,
    a: jfloat,
    b: jfloat,
    c: jfloat,
    d: jfloat,
    raw: jbyteArray,
) -> jboolean {
    if unsafe { jvm::init(env, class) }.is_err() {
        return 0;
    }
    let result = match code {
        0 => {
            backend::resize(a, b, c, d > 0.);
            if backend::running() { Ok(()) } else { run() }
        }
        1 => {
            backend::frame();
            Ok(())
        }
        2 => {
            backend::step();
            Ok(())
        }
        3 => {
            backend::resize(a, b, c, d > 0.);
            Ok(())
        }
        4..=7 => {
            backend::touch(code, a, b, c as u64);
            Ok(())
        }
        8..=12 => {
            let text = unsafe { jvm::receive(env, raw) }
                .and_then(|raw| String::from_utf8(raw).ok())
                .unwrap_or_default();
            if code == 12 {
                platform::post(text);
            } else {
                backend::edit(code, &text);
            }
            Ok(())
        }
        13 => {
            backend::active(a > 0.);
            Ok(())
        }
        14 => {
            backend::select_text(a as usize, b as usize);
            Ok(())
        }
        #[cfg(feature = "qa")]
        15 => {
            ui::bench::committed(a as usize);
            Ok(())
        }
        _ => return 0,
    };
    result.is_ok() as jboolean
}

/// Called by the system input method service without constructing a GPUI window.
#[unsafe(no_mangle)]
unsafe extern "system" fn Java_app_tap2v_Bridge_recent(
    env: *mut JNIEnv,
    _class: jclass,
    root: jbyteArray,
    active: jbyteArray,
) -> jbyteArray {
    let Some(dir) = unsafe { jvm::receive(env, root) }.and_then(|v| String::from_utf8(v).ok())
    else {
        return null_mut();
    };
    let Some(list) = unsafe { jvm::receive(env, active) }.and_then(|v| String::from_utf8(v).ok())
    else {
        return null_mut();
    };
    let rows = Library::keyboard_page(std::path::Path::new(&dir), &list, 48).unwrap_or_default();
    let Ok(data) = serde_json::to_vec(&rows) else {
        return null_mut();
    };
    unsafe { jvm::bytes(env, &data) }
}

/// Only metadata arrives here. The ContentResolver opens streams after this
/// call, on the activity's worker. The completed clip is checked again on save.
#[unsafe(no_mangle)]
unsafe extern "system" fn Java_app_tap2v_Bridge_providerBudget(
    env: *mut JNIEnv,
    _class: jclass,
    root: jbyteArray,
    header: jbyteArray,
) -> jint {
    let Some(dir) = unsafe { jvm::receive(env, root) }.and_then(|v| String::from_utf8(v).ok())
    else {
        return 0;
    };
    let Some(data) = (unsafe { jvm::receive(env, header) }) else {
        return 0;
    };
    Library::provider_budget(std::path::Path::new(&dir), &data).unwrap_or(0) as jint
}

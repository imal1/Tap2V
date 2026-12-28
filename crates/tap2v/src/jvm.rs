//! One JNI boundary for Android. Global references live as long as the app's
//! Java classloader. No JNIEnv or Java view is ever stored between calls.
use anyhow::{Context as _, Result, ensure};
use jni_sys::*;
use std::{ffi::c_void, ptr::null_mut, sync::OnceLock};
struct Host {
    vm: usize,
    class: usize,
    method: usize,
}
static HOST: OnceLock<Host> = OnceLock::new();

pub unsafe fn init(env: *mut JNIEnv, class: jclass) -> Result<()> {
    if HOST.get().is_some() {
        return Ok(());
    }
    unsafe {
        let f = &**env;
        let mut vm = null_mut();
        ensure!(f.GetJavaVM.unwrap()(env, &mut vm) == JNI_OK, "JNI VM");
        let method =
            f.GetStaticMethodID.unwrap()(env, class, c"call".as_ptr(), c"(I[B)[B".as_ptr());
        ensure!(!method.is_null(), "JNI call method");
        let class = f.NewGlobalRef.unwrap()(env, class);
        ensure!(!class.is_null(), "JNI class reference");
        let _ = HOST.set(Host {
            vm: vm as usize,
            class: class as usize,
            method: method as usize,
        });
    }
    Ok(())
}
pub unsafe fn receive(env: *mut JNIEnv, array: jbyteArray) -> Option<Vec<u8>> {
    if array.is_null() {
        return None;
    }
    unsafe {
        let f = &**env;
        let n = f.GetArrayLength.unwrap()(env, array);
        if !(0..=192 * 1024 * 1024).contains(&n) {
            return None;
        }
        let mut bytes = vec![0u8; n as usize];
        if n > 0 {
            f.GetByteArrayRegion.unwrap()(env, array, 0, n, bytes.as_mut_ptr().cast());
        }
        Some(bytes)
    }
}
pub unsafe fn bytes(env: *mut JNIEnv, bytes: &[u8]) -> jbyteArray {
    unsafe {
        let f = &**env;
        let Ok(n) = jint::try_from(bytes.len()) else {
            return null_mut();
        };
        let array = f.NewByteArray.unwrap()(env, n);
        if n > 0 && !array.is_null() {
            f.SetByteArrayRegion.unwrap()(env, array, 0, n, bytes.as_ptr().cast());
        }
        array
    }
}
pub fn call(op: i32, data: &[u8]) -> Result<Vec<u8>> {
    let h = HOST.get().context("Android host not ready")?;
    // The only cross-thread native value is the VM pointer, which is process-wide.
    // A background image decode can attach for just this call.
    unsafe {
        let vm = h.vm as *mut JavaVM;
        let v = &**vm;
        let mut ptr: *mut c_void = null_mut();
        let state = v.GetEnv.unwrap()(vm, &mut ptr, JNI_VERSION_1_6);
        let attach = state == JNI_EDETACHED;
        if attach {
            ensure!(
                v.AttachCurrentThread.unwrap()(vm, &mut ptr, null_mut()) == JNI_OK,
                "JNI attach"
            );
        } else {
            ensure!(state == JNI_OK, "JNI thread");
        }
        let env = ptr.cast::<JNIEnv>();
        let f = &**env;
        let array = bytes(env, data);
        let result = if array.is_null() {
            None
        } else {
            let args = [jvalue { i: op }, jvalue { l: array }];
            let res = f.CallStaticObjectMethodA.unwrap()(
                env,
                h.class as jclass,
                h.method as jmethodID,
                args.as_ptr(),
            );
            let value = if f.ExceptionCheck.unwrap()(env) == JNI_FALSE {
                receive(env, res)
            } else {
                None
            };
            f.DeleteLocalRef.unwrap()(env, array);
            if !res.is_null() {
                f.DeleteLocalRef.unwrap()(env, res);
            }
            value
        };
        if f.ExceptionCheck.unwrap()(env) != JNI_FALSE {
            f.ExceptionClear.unwrap()(env);
        }
        if attach {
            v.DetachCurrentThread.unwrap()(vm);
        }
        result.context("Android operation failed")
    }
}
pub fn signal(code: i32) {
    let _ = call(code, &[]);
}

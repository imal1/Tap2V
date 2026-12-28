use anyhow::{Context as _, Result};
use std::{
    ffi::{CStr, CString, c_char},
    path::PathBuf,
};

unsafe extern "C" {
    fn tv_call(op: *const c_char, args: *const c_char) -> *mut c_char;
    fn tv_event() -> *mut c_char;
    fn tv_free(ptr: *mut c_char);
    fn tv_generation() -> i64;
    fn tv_cloud() -> *mut c_char;
    fn tv_cloud_allowed() -> bool;
}
// All non-null results from the Objective-C bridge are strdup-owned UTF-8 strings.
fn take(ptr: *mut c_char) -> Option<String> {
    if ptr.is_null() {
        return None;
    }
    unsafe {
        let result = CStr::from_ptr(ptr).to_str().ok().map(str::to_owned);
        tv_free(ptr);
        result
    }
}
pub(super) fn call(op: &str, json: &str) -> Result<String> {
    let op = CString::new(op)?;
    let json = CString::new(json)?;
    take(unsafe { tv_call(op.as_ptr(), json.as_ptr()) }).context("Apple platform operation failed")
}
pub(super) fn generation() -> i64 {
    unsafe { tv_generation() }
}
pub(super) fn event() -> Option<String> {
    take(unsafe { tv_event() })
}
pub(super) fn cloud_allowed() -> bool {
    unsafe { tv_cloud_allowed() }
}
pub(super) fn cloud_dir() -> Option<PathBuf> {
    take(unsafe { tv_cloud() }).map(Into::into)
}

#[cfg(target_os = "macos")]
#[unsafe(no_mangle)]
unsafe extern "C" fn tap2v_drop_allowed(bytes: *const u8, len: usize) -> bool {
    if bytes.is_null() || len > 10 * 1024 * 1024 {
        return false;
    }
    // AppKit passes an immutable NSData buffer for the duration of this call.
    let input = unsafe { std::slice::from_raw_parts(bytes, len) };
    let Ok((prefs, h)) = serde_json::from_slice::<(tap2v_core::Privacy, tap2v_core::Header)>(input)
    else {
        return false;
    };
    prefs
        .compile()
        .is_ok_and(|guard| guard.header_reason(&h).is_none())
}

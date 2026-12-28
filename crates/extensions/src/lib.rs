//! Minimal ABI shared by the system-hosted extensions. No UI or sync runtime is linked.
use std::{
    ffi::{CStr, CString, c_char},
    path::Path,
    ptr,
};
use tap2v_core::{Capture, Library};

/// # Safety
/// Both pointers must be valid for the call. The directory is a NUL-terminated
/// UTF-8 App Group path and bytes is a JSON buffer with exactly len readable bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tv_share(root: *const c_char, bytes: *const u8, len: usize) -> bool {
    if root.is_null() || bytes.is_null() || len > 64 * 1024 * 1024 {
        return false;
    }
    let Ok(directory) = unsafe { CStr::from_ptr(root) }.to_str() else {
        return false;
    };
    let raw = unsafe { std::slice::from_raw_parts(bytes, len) };
    let Ok(data) = serde_json::from_slice::<Capture>(raw) else {
        return false;
    };
    matches!(Library::share(Path::new(directory), data), Ok(Some(_)))
}

/// # Safety
/// root and selection must be NUL-terminated UTF-8 strings. Free the returned string once
/// using tv_keyboard_free.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tv_keyboard(root: *const c_char, selection: *const c_char) -> *mut c_char {
    if root.is_null() || selection.is_null() {
        return ptr::null_mut();
    }
    let Ok(directory) = unsafe { CStr::from_ptr(root) }.to_str() else {
        return ptr::null_mut();
    };
    let Ok(active) = unsafe { CStr::from_ptr(selection) }.to_str() else {
        return ptr::null_mut();
    };
    Library::keyboard_page(Path::new(directory), active, 48)
        .ok()
        .and_then(|rows| serde_json::to_vec(&rows).ok())
        .and_then(|json| CString::new(json).ok())
        .map_or(ptr::null_mut(), CString::into_raw)
}

/// # Safety
/// s must be null or an allocation returned by tv_keyboard that has not been freed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tv_keyboard_free(s: *mut c_char) {
    if !s.is_null() {
        drop(unsafe { CString::from_raw(s) })
    }
}

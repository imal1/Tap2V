//! Tap2V's platform-independent history, rules and replication model.
mod checkpoint;
mod clip;
mod index;
mod rules;
mod store;
pub use clip::*;
pub use index::*;
pub use rules::*;
pub use store::*;

use anyhow::Result;

pub trait ClipboardProvider {
    /// A provider must not materialise clipboard data until the caller accepts its header.
    fn header(&self) -> Result<Option<Header>>;
    fn read(&self, generation: i64) -> Result<Option<Capture>>;
    fn write(&self, capture: &Capture) -> Result<i64>;
    fn clear(&self) -> Result<i64>;
}
pub trait PasteTarget {
    fn remember(&self);
    /// Never post the shortcut if the clipboard changed while restoring focus.
    fn paste(&self, generation: i64) -> Result<bool>;
}
pub trait HotkeyProvider {
    fn register(&self, action: u32, key: &str) -> Result<()>;
}
pub trait SyncTransport {
    fn send(&mut self, data: &[u8]) -> Result<()>;
    fn receive(&mut self) -> Result<Vec<u8>>;
}

pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}

pub fn random_id() -> Result<String> {
    let mut id = [0u8; 16];
    getrandom::fill(&mut id).map_err(|_| anyhow::anyhow!("system random source unavailable"))?;
    Ok(hex(&id))
}

fn hex(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 16] = b"0123456789abcdef";
    let mut s = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        s.push(ALPHABET[(b >> 4) as usize] as char);
        s.push(ALPHABET[(b & 15) as usize] as char);
    }
    s
}

pub fn deep_link(id: &str) -> String {
    format!("tap2v://item/{id}")
}

pub fn item_from_link(url: &str) -> Option<&str> {
    let id = url.strip_prefix("tap2v://item/")?;
    valid_id(id).then_some(id)
}
pub(crate) fn valid_id(id: &str) -> bool {
    id.len() == 32 && id.bytes().all(|c| c.is_ascii_hexdigit())
}

/// # Safety
/// The app and its share extension pass an App Group or private app path
/// terminated by NUL, plus a header buffer valid for the duration of this call.
#[cfg(target_os = "ios")]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tv_provider_budget(
    root: *const std::ffi::c_char,
    bytes: *const u8,
    len: usize,
) -> usize {
    if root.is_null() || bytes.is_null() || len > 256 * 1024 {
        return 0;
    }
    let Ok(dir) = unsafe { std::ffi::CStr::from_ptr(root) }.to_str() else {
        return 0;
    };
    let raw = unsafe { std::slice::from_raw_parts(bytes, len) };
    Library::provider_budget(std::path::Path::new(dir), raw).unwrap_or(0)
}

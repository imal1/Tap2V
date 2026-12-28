use super::*;
pub(super) fn call(op: &str, raw: &str) -> Result<String> {
    let mut req = Vec::with_capacity(op.len() + raw.len() + 1);
    req.extend_from_slice(op.as_bytes());
    req.push(0);
    req.extend_from_slice(raw.as_bytes());
    Ok(String::from_utf8(crate::jvm::call(0, &req)?)?)
}
pub(super) fn generation() -> i64 {
    invoke("generation", &json!({})).unwrap_or(0)
}
pub(super) fn event() -> Option<String> {
    None
}
pub(super) fn cloud_dir() -> Option<PathBuf> {
    None
}

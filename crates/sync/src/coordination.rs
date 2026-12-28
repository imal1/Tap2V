//! Serialize access to individual iCloud documents with the system provider.
//! In particular, do not use a remote URL callback to redirect writes after an
//! account or directory change. All calls here are made by the cloud worker.
use anyhow::Result;
use std::path::Path;

#[cfg(target_vendor = "apple")]
pub fn access<T>(path: &Path, write: bool, run: impl FnOnce() -> Result<T>) -> Result<T> {
    use anyhow::{Context, ensure};
    use block2::StackBlock;
    use objc2::rc::autoreleasepool;
    use objc2_foundation::{
        NSFileCoordinator, NSFileCoordinatorReadingOptions as Reading,
        NSFileCoordinatorWritingOptions as Writing, NSURL,
    };
    use std::{cell::Cell, ptr::NonNull};

    autoreleasepool(|_| {
        let url = NSURL::from_file_path(path).context("invalid cloud path")?;
        let expected = url.to_file_path().context("not a cloud file")?;
        let coordinator = NSFileCoordinator::new();
        let mut error = None;
        let job = Cell::new(Some(run));
        let result = Cell::new(None);
        // Both coordinator methods run the accessor synchronously. Refuse a
        // moved file and let the next directory scan reconcile its new location.
        let accessor = StackBlock::new(|actual: NonNull<NSURL>| {
            // SAFETY: Foundation lends the accessor a valid file URL on this call.
            if unsafe { actual.as_ref() }.to_file_path().as_ref() == Some(&expected)
                && let Some(work) = job.take()
            {
                result.set(Some(work()));
            }
        });
        if write {
            coordinator.coordinateWritingItemAtURL_options_error_byAccessor(
                &url,
                Writing::ForReplacing,
                Some(&mut error),
                &accessor,
            );
        } else {
            coordinator.coordinateReadingItemAtURL_options_error_byAccessor(
                &url,
                Reading::WithoutChanges,
                Some(&mut error),
                &accessor,
            );
        }
        ensure!(error.is_none(), "cloud coordination failed");
        result.take().context("cloud file unavailable")?
    })
}

#[cfg(not(target_vendor = "apple"))]
pub fn access<T>(_: &Path, _: bool, run: impl FnOnce() -> Result<T>) -> Result<T> {
    run()
}

// Publish the initial key check without overwriting a concurrent initialization.
// A renamed file needs no additional hard link in an iCloud container.
#[cfg(target_vendor = "apple")]
pub fn publish_new(from: &Path, to: &Path) -> std::io::Result<()> {
    use std::{ffi::CString, os::unix::ffi::OsStrExt};
    let from = CString::new(from.as_os_str().as_bytes())?;
    let to = CString::new(to.as_os_str().as_bytes())?;
    // SAFETY: both paths are live, NUL-terminated and cannot be modified during rename.
    if unsafe { libc::renamex_np(from.as_ptr(), to.as_ptr(), libc::RENAME_EXCL) } != 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}
#[cfg(not(any(target_vendor = "apple", target_os = "android")))]
pub fn publish_new(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::hard_link(from, to)
}

#[cfg(target_os = "android")]
pub fn publish_new(from: &Path, to: &Path) -> std::io::Result<()> {
    // Android can deny hard links even within an app's private directory.
    // Publish atomically without replacing another initializer's marker.
    use rustix::fs::{CWD, RenameFlags, renameat_with};
    renameat_with(CWD, from, CWD, to, RenameFlags::NOREPLACE).map_err(Into::into)
}

#[cfg(test)]
#[test]
fn competing_initializer_cannot_replace_an_existing_marker() -> std::io::Result<()> {
    let dir = tempfile::tempdir()?;
    let first = dir.path().join("first");
    let second = dir.path().join("second");
    let marker = dir.path().join("key-check");
    std::fs::write(&first, b"first")?;
    std::fs::write(&second, b"second")?;
    publish_new(&first, &marker)?;
    assert_eq!(
        publish_new(&second, &marker).unwrap_err().kind(),
        std::io::ErrorKind::AlreadyExists
    );
    assert_eq!(std::fs::read(marker)?, b"first");
    assert_eq!(std::fs::read(second)?, b"second");
    Ok(())
}

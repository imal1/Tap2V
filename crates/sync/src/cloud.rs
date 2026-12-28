use super::*;
use chacha20poly1305::{KeyInit, XChaCha20Poly1305, XNonce, aead::Aead};
use std::{collections::HashMap, fs, path::PathBuf, time::SystemTime};

/// A previously verified container is now missing its key check. In particular,
/// treating a remote deletion as first use would silently republish the history.
#[derive(Debug)]
pub struct MissingCloudMarker;
impl std::fmt::Display for MissingCloudMarker {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("iCloud store missing; re-sync requires confirmation")
    }
}
impl std::error::Error for MissingCloudMarker {}

/// Call only after explicit consent to re-publish a cleared iCloud store.
pub fn reset_cloud(db: &Library) -> Result<()> {
    db.reset_cursor("icloud")?;
    db.set("icloud_initialized", &false)
}

pub fn cloud_key(db: &Library) -> Result<[u8; 32]> {
    if let Some(k) = db.get("icloud_key")? {
        return Ok(k);
    }
    let mut key = [0; 32];
    getrandom::fill(&mut key).map_err(|_| anyhow::anyhow!("no random source"))?;
    db.initialize("icloud_key", &key)
}
pub fn parse_cloud_key(value: &str) -> Result<[u8; 32]> {
    Ok(B64
        .decode(
            value
                .trim()
                .strip_prefix("tap2v-cloud:")
                .context("invalid key")?,
        )?
        .as_slice()
        .try_into()?)
}
pub fn format_key(key: &[u8; 32]) -> String {
    format!("tap2v-cloud:{}", B64.encode(key))
}

// Each publication replaces the file. A provider may preserve the old mtime,
// including for equal-length edits. Reuse a scan only with a file identity.
#[derive(PartialEq, Eq)]
struct FileRevision {
    modified: SystemTime,
    size: u64,
    #[cfg(unix)]
    identity: (u64, u64, i64, i64),
    #[cfg(not(unix))]
    nonce: [u8; 24],
}

impl FileRevision {
    fn read(entry: &fs::DirEntry) -> Result<Self> {
        #[cfg(unix)]
        use std::os::unix::fs::MetadataExt;
        let info = entry.metadata()?;
        Ok(Self {
            modified: info.modified()?,
            size: info.len(),
            #[cfg(unix)]
            identity: (info.dev(), info.ino(), info.ctime(), info.ctime_nsec()),
            #[cfg(not(unix))]
            nonce: {
                // Without a stable file ID, compare the per-write header.
                // New content still goes through the full authenticated read.
                let mut header = [0; 24];
                fs::File::open(entry.path())?.read_exact(&mut header)?;
                header
            },
        })
    }
}

/// Only authenticated ciphertext is written to the private ubiquity container.
/// Each device owns one directory, so simultaneous edits cannot overwrite a peer's file.
pub struct Cloud {
    dir: PathBuf,
    cipher: XChaCha20Poly1305,
    seen: HashMap<PathBuf, FileRevision>,
}
impl Cloud {
    pub fn new(dir: PathBuf, key: &[u8; 32]) -> Result<Self> {
        fs::create_dir_all(&dir)?;
        Ok(Self {
            dir,
            cipher: XChaCha20Poly1305::new(key.into()),
            seen: HashMap::new(),
        })
    }
    fn seal(&self, plain: &[u8]) -> Result<Vec<u8>> {
        let mut nonce = [0u8; 24];
        getrandom::fill(&mut nonce).map_err(|_| anyhow::anyhow!("no random source"))?;
        let encrypted = self
            .cipher
            .encrypt(&XNonce::from(nonce), plain)
            .map_err(|_| anyhow::anyhow!("encryption failed"))?;
        let mut bytes = Vec::with_capacity(24 + encrypted.len());
        bytes.extend_from_slice(&nonce);
        bytes.extend_from_slice(&encrypted);
        Ok(bytes)
    }
    fn read(&self, path: &std::path::Path, limit: usize) -> Result<Vec<u8>> {
        let bytes = crate::coordination::access(path, false, || {
            let info = fs::symlink_metadata(path)?;
            ensure!(
                info.is_file() && info.len() >= 40 && info.len() <= limit as u64,
                "invalid cloud attachment"
            );
            let mut bytes = Vec::with_capacity(info.len() as usize);
            fs::File::open(path)?
                .take(limit as u64 + 1)
                .read_to_end(&mut bytes)?;
            ensure!(
                bytes.len() >= 40 && bytes.len() <= limit,
                "incomplete cloud attachment"
            );
            Ok(bytes)
        })?;
        self.cipher
            .decrypt(&XNonce::try_from(&bytes[..24])?, &bytes[24..])
            .map_err(|_| anyhow::anyhow!("cloud key or content mismatch"))
    }
    fn write(
        &self,
        path: &std::path::Path,
        plain: &[u8],
        replace: bool,
        active: &dyn Fn() -> bool,
    ) -> Result<()> {
        let temp = path.with_file_name(format!(".{}", tap2v_core::random_id()?));
        let mut output = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp)?;
        let result = (|| -> Result<()> {
            output.write_all(&self.seal(plain)?)?;
            output.sync_all()?;
            drop(output);
            crate::coordination::access(path, true, || {
                // Coordinating with a provider may have blocked for a download.
                // Recheck the account and stop flag before publishing anything.
                ensure!(active(), "stopped");
                if replace {
                    if !self.dir.join("key-check").try_exists()? {
                        return Err(MissingCloudMarker.into());
                    }
                    fs::rename(&temp, path)?;
                } else {
                    // Publish the key check without replacing a concurrent initializer.
                    match crate::coordination::publish_new(&temp, path) {
                        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
                        Err(e) => return Err(e.into()),
                        Ok(()) => {}
                    }
                    if temp.try_exists()? {
                        fs::remove_file(&temp)?;
                    }
                }
                Ok(())
            })
        })();
        if result.is_err() {
            let _ = fs::remove_file(&temp);
        }
        result
    }
    pub fn sync(&mut self, db: &mut Library) -> Result<usize> {
        self.sync_while(db, true, || true)
    }
    pub(super) fn sync_while(
        &mut self,
        db: &mut Library,
        scan: bool,
        active: impl Fn() -> bool,
    ) -> Result<usize> {
        ensure!(active(), "stopped");
        const CHECK: &[u8] = b"Tap2V/iCloud/v1";
        let marker = self.dir.join("key-check");
        // Fail closed if the marker is pending download or a different recovery
        // key is configured. Never upload this device's backlog on key mismatch.
        ensure!(
            !self.dir.join(".key-check.icloud").try_exists()?,
            "waiting for iCloud"
        );
        let initializing = !marker.try_exists()?;
        let visited = db.get::<bool>("icloud_initialized")?.unwrap_or(false);
        if initializing && visited {
            return Err(MissingCloudMarker.into());
        }
        if !initializing {
            ensure!(self.read(&marker, 128)? == CHECK, "invalid recovery key");
        }
        let mut changes = 0;
        if scan || initializing {
            for entry in fs::read_dir(&self.dir)? {
                let folder = entry?;
                if !folder.file_type()?.is_dir() {
                    continue;
                }
                if !initializing && folder.file_name() == db.device() {
                    continue;
                }
                for entry in fs::read_dir(folder.path())? {
                    let file = entry?;
                    let path = file.path();
                    if initializing && path.extension().and_then(|v| v.to_str()) == Some("icloud") {
                        anyhow::bail!("waiting for iCloud");
                    }
                    if path.extension().and_then(|v| v.to_str()) != Some("tv")
                        || !file.file_type()?.is_file()
                    {
                        continue;
                    }
                    let revision = FileRevision::read(&file)?;
                    if !initializing && self.seen.get(&path) == Some(&revision) {
                        continue;
                    }
                    ensure!(active(), "stopped");
                    let raw = self.read(&path, LIMIT + 40)?;
                    let record: Change = serde_json::from_slice(&raw)?;
                    ensure!(
                        path.file_stem().and_then(|s| s.to_str()) == Some(record.id.as_str()),
                        "cloud path mismatch"
                    );
                    ensure!(active(), "stopped");
                    changes += db.merge_from(Some("icloud"), &[record])?;
                    self.seen.insert(path, revision);
                }
            }
        }
        ensure!(active(), "stopped");
        if initializing {
            self.write(&marker, CHECK, false, &active)?;
            ensure!(self.read(&marker, 128)? == CHECK, "invalid recovery key");
        }
        ensure!(active(), "stopped");
        if !visited {
            db.set("icloud_initialized", &true)?;
        }
        let home = self.dir.join(db.device());
        fs::create_dir_all(&home)?;
        ensure!(
            fs::symlink_metadata(&home)?.is_dir(),
            "invalid device directory"
        );
        for _ in 0..16 {
            ensure!(active(), "stopped");
            let Some((seq, record)) = db.next_for_sync("icloud")? else {
                break;
            };
            let data = serde_json::to_vec(&record)?;
            ensure!(data.len() <= LIMIT, "cloud record too large");
            ensure!(active(), "stopped");
            // A reset or account switch may race with a long attachment upload.
            if !marker.try_exists()? {
                return Err(MissingCloudMarker.into());
            }
            self.write(
                &home.join(format!("{}.tv", record.id)),
                &data,
                true,
                &active,
            )?;
            ensure!(active(), "stopped");
            db.acknowledge("icloud", seq)?;
            changes += 1;
        }
        Ok(changes)
    }
}

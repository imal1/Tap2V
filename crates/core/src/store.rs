use crate::checkpoint::Checkpoint;
use crate::{Capture, Guard, Index, List, Privacy, Summary, hex, now_ms, random_id, valid_id};
use anyhow::{Context, Result, ensure};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    fs,
    io::{BufReader, BufWriter, Read, Write},
    path::{Path, PathBuf},
    time::Duration,
};

const INLINE: usize = 32 * 1024;
pub const SCHEMA: i64 = 1;

#[derive(Debug)]
pub struct ResetOutcome {
    pub records: usize,
    pub cleaned: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialOrd, Ord, Eq, PartialEq)]
pub struct Version {
    pub clock: i64,
    pub device: String,
}

/// Values and revision read together when opening the editor. Leave large
/// attachment bytes on disk until they are needed to preview or save.
pub struct ClipRevision {
    id: String,
    version: Version,
    pub title: String,
    pub text: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Content {
    Clip {
        title: String,
        copied_ms: i64,
        data: Capture,
    },
    List {
        list: List,
    },
    Deleted,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Change {
    pub id: String,
    pub version: Version,
    pub content: Content,
}

mod backup;
mod undo;
pub use undo::Undo;

/// Compact, read-only snapshot for iOS and Android input methods.
#[derive(Debug, Default, Serialize)]
pub struct KeyboardPage {
    pub zh: bool,
    pub compact: bool,
    pub active: String,
    pub lists: Vec<(String, String)>,
    pub items: Vec<String>,
}

pub struct Library {
    db: Connection,
    checkpoints: std::sync::Arc<Checkpoint>,
    root: PathBuf,
    pub index: Index,
    device: String,
    pub guard: Guard,
    external_version: i64,
    indexed_seq: i64,
    reset_id: Option<String>,
    indexed: bool,
}

fn open_db(root: &Path) -> Result<Connection> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(root.join("blobs"))?;
    }
    #[cfg(not(unix))]
    fs::create_dir_all(root.join("blobs"))?;
    let db = Connection::open(root.join("tap2v.sqlite3"))?;
    db.busy_timeout(Duration::from_secs(3))?;
    let version: i64 = db.pragma_query_value(None, "user_version", |r| r.get(0))?;
    ensure!(version <= SCHEMA, "newer database version");
    db.execute_batch(
        "PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL; PRAGMA foreign_keys=ON;
        PRAGMA secure_delete=ON; PRAGMA temp_store=MEMORY; PRAGMA mmap_size=67108864;",
    )?;
    if version == 0 {
        db.execute_batch("BEGIN IMMEDIATE;
        CREATE TABLE IF NOT EXISTS records (
            seq INTEGER PRIMARY KEY AUTOINCREMENT,id TEXT UNIQUE NOT NULL,clock INTEGER NOT NULL,device TEXT NOT NULL,
            kind INTEGER NOT NULL,meta TEXT,digest TEXT,payload BLOB,external TEXT);
        CREATE INDEX IF NOT EXISTS by_digest ON records(digest) WHERE digest IS NOT NULL;
        CREATE INDEX IF NOT EXISTS by_clock ON records(clock);
        CREATE TABLE IF NOT EXISTS prefs (name TEXT PRIMARY KEY, value BLOB NOT NULL);
        CREATE TABLE IF NOT EXISTS cursors (peer TEXT PRIMARY KEY, sent INTEGER NOT NULL);
        PRAGMA user_version=1;
        COMMIT;")?;
    }
    // The keyboard and the initial panel need just the first page, including
    // on profiles where millions of later edits changed insertion order.
    db.execute_batch(
        "CREATE INDEX IF NOT EXISTS by_copy ON records(
        json_extract(meta,'$.copied_ms') DESC,clock DESC,id DESC) WHERE kind>0;
        CREATE INDEX IF NOT EXISTS by_list ON records(id) WHERE kind=2;",
    )?;
    Ok(db)
}

fn setting<T: DeserializeOwned>(db: &Connection, key: &str) -> Result<Option<T>> {
    let bytes: Option<Vec<u8>> = db
        .query_row("SELECT value FROM prefs WHERE name=?", [key], |r| r.get(0))
        .optional()?;
    bytes
        .map(|b| serde_json::from_slice(&b).map_err(Into::into))
        .transpose()
}
fn write_setting<T: Serialize>(db: &Connection, key: &str, value: &T) -> Result<()> {
    db.execute(
        "INSERT OR REPLACE INTO prefs VALUES (?,?)",
        params![key, serde_json::to_vec(value)?],
    )?;
    Ok(())
}

fn blob_matches(path: &Path, data: &[u8]) -> Result<bool> {
    let meta = match fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(e.into()),
    };
    ensure!(meta.is_file(), "invalid attachment destination");
    if meta.len() != data.len() as u64 {
        return Ok(false);
    }
    // The digest in the name identifies what should be here. A new copy
    // can repair a damaged file, even if its length has not changed.
    let mut file = fs::File::open(path)?;
    let mut buf = [0; 16384];
    for part in data.chunks(buf.len()) {
        file.read_exact(&mut buf[..part.len()])?;
        if &buf[..part.len()] != part {
            return Ok(false);
        }
    }
    Ok(true)
}

fn store_blob(root: &Path, data: &[u8]) -> Result<String> {
    let name = hex(&Sha256::digest(data));
    let dir = root.join("blobs");
    let dest = dir.join(&name);
    if !blob_matches(&dest, data)? {
        let tmp = dir.join(format!(".{}", random_id()?));
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)?;
        let written = file.write_all(data).and_then(|_| file.sync_all());
        drop(file);
        if let Err(e) = written.and_then(|_| fs::rename(&tmp, dest)) {
            let _ = fs::remove_file(&tmp);
            return Err(e.into());
        }
    }
    Ok(name)
}
fn read_record(db: &Connection, root: &Path, id: &str) -> Result<Change> {
    let (version, kind, meta, payload, external) = db.query_row(
        "SELECT clock,device,kind,meta,payload,external FROM records WHERE id=?",
        [id],
        |r| {
            Ok((
                Version {
                    clock: r.get(0)?,
                    device: r.get(1)?,
                },
                r.get::<_, i64>(2)?,
                r.get::<_, Option<String>>(3)?,
                r.get::<_, Option<Vec<u8>>>(4)?,
                r.get::<_, Option<String>>(5)?,
            ))
        },
    )?;
    let content = match kind {
        0 => Content::Deleted,
        1 => {
            let summary: Summary = serde_json::from_str(&meta.context("missing summary")?)?;
            let raw = if let Some(name) = external {
                ensure!(
                    name.len() == 64 && name.bytes().all(|b| b.is_ascii_hexdigit()),
                    "invalid attachment"
                );
                let data = fs::read(root.join("blobs").join(&name))?;
                ensure!(hex(&Sha256::digest(&data)) == name, "corrupt attachment");
                data
            } else {
                payload.context("missing payload")?
            };
            Content::Clip {
                title: summary.title,
                copied_ms: summary.copied_ms,
                data: serde_json::from_slice(&raw)?,
            }
        }
        2 => Content::List {
            list: serde_json::from_str(&meta.context("missing list")?)?,
        },
        _ => anyhow::bail!("unknown record"),
    };
    Ok(Change {
        id: id.to_owned(),
        version,
        content,
    })
}

fn valid_content(id: &str, content: &Content, guard: &Guard) -> Result<bool> {
    ensure!(valid_id(id), "invalid record identifier");
    match content {
        Content::Clip {
            data,
            title,
            copied_ms,
        } => {
            ensure!(
                *copied_ms >= 0 && title.len() <= 8192,
                "invalid title or date"
            );
            data.validate()?;
            Ok(guard.record_reason(data, title, *copied_ms).is_none())
        }
        Content::List { list } => {
            ensure!(id == list.id, "list identifier mismatch");
            list.validate()?;
            Ok(!list.has_recovery_key())
        }
        Content::Deleted => Ok(true),
    }
}
fn put(db: &Connection, root: &Path, id: &str, version: &Version, content: &Content) -> Result<()> {
    let mut inline = None;
    let mut external = None;
    let mut digest = None;
    let (kind, meta) = match content {
        Content::Clip {
            title,
            copied_ms,
            data,
        } => {
            let summary = Summary::of(id.to_string(), title.clone(), *copied_ms, data);
            let raw = serde_json::to_vec(data)?;
            if raw.len() > INLINE {
                external = Some(store_blob(root, &raw)?)
            } else {
                inline = Some(raw)
            }
            digest = Some(data.fingerprint());
            (1, Some(serde_json::to_string(&summary)?))
        }
        Content::List { list } => (2, Some(serde_json::to_string(list)?)),
        Content::Deleted => (0, None),
    };
    db.execute("INSERT OR REPLACE INTO records(id,clock,device,kind,meta,digest,payload,external) VALUES (?,?,?,?,?,?,?,?)",
        params![id,version.clock,version.device,kind,meta,digest,inline,external])?;
    Ok(())
}
fn data_version(db: &Connection) -> Result<i64> {
    Ok(db.pragma_query_value(None, "data_version", |r| r.get(0))?)
}
fn clock(db: &Connection) -> Result<i64> {
    let last: i64 = db.query_row("SELECT coalesce(max(clock),0) FROM records", [], |r| {
        r.get(0)
    })?;
    Ok(last.saturating_add(1).max(now_ms() * 1000))
}
fn update_index(index: &mut Index, id: &str, content: &Content, order: i64) {
    match content {
        Content::Deleted => index.remove(id),
        Content::List { list } => index.upsert_list(list.clone()),
        Content::Clip {
            title,
            copied_ms,
            data,
        } => {
            let mut summary = Summary::of(id.into(), title.clone(), *copied_ms, data);
            summary.order = order;
            index.insert(summary);
        }
    }
}

impl Library {
    pub fn open(root: impl AsRef<Path>) -> Result<Self> {
        let mut library = Self::connect(root.as_ref())?;
        library.reload()?;
        Ok(library)
    }
    /// Open a complete, writable store with a small initial view of history.
    /// The boolean tells the UI whether to load a full search snapshot in parallel.
    /// Deduplication, rule checks and cursor reads always query the entire store.
    pub fn open_panel(root: impl AsRef<Path>) -> Result<(Self, bool)> {
        let mut db = Self::connect(root.as_ref())?;
        let more = db.load_index(Some(96))?;
        Ok((db, more))
    }
    fn connect(root: &Path) -> Result<Self> {
        let root = root.to_path_buf();
        let db = open_db(&root)?;
        db.execute(
            "INSERT OR IGNORE INTO prefs VALUES ('device',?)",
            [serde_json::to_vec(&random_id()?)?],
        )?;
        let device = setting(&db, "device")?.context("device id")?;
        let external_version = data_version(&db)?;
        let guard = setting::<Privacy>(&db, "privacy")?
            .unwrap_or_default()
            .compile()?;
        let checkpoints = Checkpoint::shared(&root, &db);
        Ok(Self {
            root,
            db,
            checkpoints,
            index: Index::default(),
            device,
            guard,
            external_version,
            indexed_seq: 0,
            reset_id: None,
            indexed: false,
        })
    }
    /// Network workers stream changes directly from SQLite. Only the UI needs a search index.
    pub fn replica(root: &Path) -> Result<Self> {
        Self::connect(root)
    }
    /// Extensions are memory-constrained. They share the same validation and
    /// transaction logic as the app, without materialising a full search index.
    pub fn share(root: &Path, capture: Capture) -> Result<Option<String>> {
        Self::connect(root)?.capture(capture, now_ms())
    }
    /// Mobile share providers advertise their types before opening attachment
    /// streams. A zero budget means the entire operation is blocked. Read the
    /// current rules even when the system started the extension on its own.
    pub fn provider_budget(root: &Path, bytes: &[u8]) -> Result<usize> {
        ensure!(bytes.len() <= 256 * 1024, "invalid provider header");
        let header: crate::Header = serde_json::from_slice(bytes)?;
        ensure!(header.types.len() <= 4096, "too many provider types");
        let file = root.join("tap2v.sqlite3");
        let prefs = if file.try_exists()? {
            let db = Connection::open_with_flags(file, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
            db.busy_timeout(Duration::from_millis(30))?;
            setting::<Privacy>(&db, "privacy")?.unwrap_or_default()
        } else {
            // An extension can be the first launch. Do not create the
            // database until the user has chosen to save a permitted clip.
            Privacy::default()
        };
        if prefs.compile()?.header_reason(&header).is_some() {
            return Ok(0);
        }
        let limit = if prefs.max_bytes == 0 {
            crate::MAX_CAPTURE
        } else {
            prefs.max_bytes
        };
        Ok(limit.min(32 * 1024 * 1024))
    }

    pub fn keyboard(root: &Path, limit: usize) -> Result<Vec<String>> {
        Ok(Self::keyboard_page(root, "", limit)?.items)
    }
    pub fn keyboard_page(root: &Path, list_id: &str, limit: usize) -> Result<KeyboardPage> {
        let mut connection = Connection::open_with_flags(
            root.join("tap2v.sqlite3"),
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )?;
        connection.busy_timeout(Duration::from_millis(80))?;
        let db = connection.transaction()?;
        let prefs = setting::<serde_json::Value>(&db, "preferences")?.unwrap_or_default();
        let mut page = KeyboardPage {
            zh: prefs["zh"].as_bool().unwrap_or(true),
            compact: prefs["compact_keyboard"].as_bool().unwrap_or(false),
            ..KeyboardPage::default()
        };
        if !page.compact {
            let mut lists = db.prepare(
                "SELECT id,json_extract(meta,'$.name') FROM records WHERE kind=2
                ORDER BY json_extract(meta,'$.rank'),id",
            )?;
            page.lists = lists
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<rusqlite::Result<_>>()?;
            page.lists
                .retain(|(_, name)| !crate::rules::contains_recovery_key(name));
            if page.lists.iter().any(|(id, _)| id == list_id) {
                page.active = list_id.to_owned();
            }
        }
        let filter = if page.active.is_empty() {
            None
        } else {
            db.query_row(
                "SELECT json_extract(meta,'$.filter') FROM records WHERE id=? AND kind=2",
                [&page.active],
                |row| row.get::<_, Option<String>>(0),
            )?
            .map(|json| serde_json::from_str::<crate::Filter>(&json))
            .transpose()?
            .map(|filter| filter.compile())
            .transpose()?
        };
        let calendar = crate::Calendar::local(now_ms());
        let guard = setting::<Privacy>(&db, "privacy")?
            .unwrap_or_default()
            .compile()?;
        let manual = !page.active.is_empty() && filter.is_none();
        let mut stmt = db.prepare(if manual {
            "SELECT r.id,r.meta FROM json_each((SELECT meta FROM records WHERE id=?),'$.members') j
             JOIN records r ON r.id=j.value WHERE r.kind=1 AND r.external IS NULL ORDER BY j.key"
        } else {
            "SELECT id,meta FROM records WHERE kind>0 AND kind=1 AND external IS NULL
             ORDER BY json_extract(meta,'$.copied_ms') DESC,clock DESC,id DESC"
        })?;
        let mut rows = if manual {
            stmt.query([&page.active])?
        } else {
            stmt.query([])?
        };
        while page.items.len() < limit.min(64) {
            let Some(r) = rows.next()? else { break };
            if let Some(matcher) = &filter {
                let mut item: Summary = serde_json::from_str(&r.get::<_, String>(1)?)?;
                item.display_hex(prefs["recognize_hex"].as_bool().unwrap_or(true));
                if !matcher.matches(&item.facts(), &calendar) {
                    continue;
                }
            }
            let id: String = r.get(0)?;
            let Content::Clip {
                data,
                copied_ms,
                title,
            } = read_record(&db, root, &id)?.content
            else {
                continue;
            };
            if data.kind().textual()
                && data.items.iter().all(|i| !i.text.is_empty())
                && guard.record_reason(&data, &title, copied_ms).is_none()
            {
                let value = data
                    .items
                    .into_iter()
                    .map(|i| i.text)
                    .collect::<Vec<_>>()
                    .join("\n");
                if value.len() <= 8192 {
                    page.items.push(value);
                }
            }
        }
        Ok(page)
    }
    /// Wake the calling worker when this process commits a history mutation.
    /// Dropping the returned handle unregisters it. Other processes are detected
    /// by polling the durable cursor, so notifications may be coalesced.
    pub fn wake_on_commit(&self) -> std::sync::Arc<std::thread::Thread> {
        self.checkpoints.listen()
    }
    pub fn device(&self) -> &str {
        &self.device
    }
    pub fn dir(&self) -> &Path {
        &self.root
    }
    pub fn get<T: DeserializeOwned>(&self, key: &str) -> Result<Option<T>> {
        setting(&self.db, key)
    }
    pub fn set<T: Serialize>(&self, key: &str, value: &T) -> Result<()> {
        ensure!(!matches!(key, "device" | "privacy"), "reserved preference");
        write_setting(&self.db, key, value)
    }
    /// Multiple windows and the sync service can initialize an identity at
    /// the same time. Only the first committed value may become visible.
    pub fn initialize<T: Serialize + DeserializeOwned>(&self, key: &str, value: &T) -> Result<T> {
        ensure!(!matches!(key, "device" | "privacy"), "reserved preference");
        self.db.execute(
            "INSERT OR IGNORE INTO prefs VALUES (?,?)",
            params![key, serde_json::to_vec(value)?],
        )?;
        self.get(key)?.context("missing preference")
    }
    pub fn set_privacy(&mut self, p: &Privacy) -> Result<()> {
        p.check_rule_values()?;
        let guard = p.compile()?;
        write_setting(&self.db, "privacy", p)?;
        self.guard = guard;
        Ok(())
    }
    pub fn reload_if_needed(&mut self) -> Result<bool> {
        let before = data_version(&self.db)?;
        if before == self.external_version {
            return Ok(false);
        }
        if !self.indexed {
            self.guard
                .update_policy(setting::<Privacy>(&self.db, "privacy")?.unwrap_or_default())?;
            self.external_version = before;
            return Ok(false);
        }
        // Cursor acknowledgements from another connection do not touch the history.
        // A replace (including a deletion) always gets a new monotonically increasing seq.
        let tx = self.db.transaction()?;
        // A local reset removes rows without creating sync tombstones. Even
        // if an extension has added new rows since, discard the old snapshot.
        if setting::<String>(&tx, "reset_id")? != self.reset_id {
            tx.commit()?;
            self.reload()?;
            return Ok(true);
        }
        let mut seq = self.indexed_seq;
        let mut changes = Vec::new();
        {
            let mut stmt = tx.prepare(
                "SELECT seq,id,kind,meta,clock FROM records WHERE seq>? ORDER BY seq LIMIT 513",
            )?;
            let mut rows = stmt.query([seq])?;
            while let Some(row) = rows.next()? {
                seq = row.get(0)?;
                let id: String = row.get(1)?;
                match row.get::<_, i64>(2)? {
                    0 => changes.push((id, None, None)),
                    1 => {
                        let mut item: Summary = serde_json::from_str(&row.get::<_, String>(3)?)?;
                        item.order = row.get(4)?;
                        item.prepare();
                        changes.push((id, Some(item), None));
                    }
                    2 => changes.push((
                        id,
                        None,
                        Some(serde_json::from_str::<List>(&row.get::<_, String>(3)?)?),
                    )),
                    _ => anyhow::bail!("unknown record"),
                }
            }
        }
        let prefs = setting::<Privacy>(&tx, "privacy")?.unwrap_or_default();
        tx.commit()?;
        self.guard.update_policy(prefs)?;
        if changes.len() > 512 {
            self.reload()?;
            return Ok(true);
        }
        let changed = !changes.is_empty();
        for (id, clip, list) in changes {
            self.index.remove(&id);
            if let Some(entry) = clip {
                self.index.insert(entry);
            }
            if let Some(l) = list {
                self.index.upsert_list(l);
            }
        }
        self.indexed_seq = seq;
        self.external_version = before;
        Ok(changed)
    }
    pub fn reload(&mut self) -> Result<()> {
        self.load_index(None).map(|_| ())
    }
    fn load_index(&mut self, page: Option<usize>) -> Result<bool> {
        let tx = self.db.transaction()?;
        let before = data_version(&tx)?;
        let seq = tx.query_row("SELECT coalesce(max(seq),0) FROM records", [], |r| r.get(0))?;
        let reset_id = setting::<String>(&tx, "reset_id")?;
        let mut index = Index::default();
        let prefs = setting::<serde_json::Value>(&tx, "preferences")?.unwrap_or_default();
        index.recognize_hex(prefs["recognize_hex"].as_bool().unwrap_or(true));
        let mut more = false;
        {
            let mut stmt = tx.prepare(
                "SELECT meta,clock FROM records WHERE kind>0 AND kind=1
                ORDER BY json_extract(meta,'$.copied_ms') DESC,clock DESC,id DESC LIMIT ?",
            )?;
            let mut rows = stmt.query([page.map_or(-1, |size| size as i64 + 1)])?;
            while let Some(row) = rows.next()? {
                if page == Some(index.all().len()) {
                    more = true;
                    break;
                }
                let mut entry: Summary = serde_json::from_str(&row.get::<_, String>(0)?)?;
                entry.order = row.get(1)?;
                entry.prepare();
                index.insert(entry);
            }
            let mut lists = tx.prepare("SELECT meta FROM records WHERE kind=2")?;
            for json in lists.query_map([], |r| r.get::<_, String>(0))? {
                index.upsert_list(serde_json::from_str(&json?)?);
            }
        }
        self.guard
            .update_policy(setting::<Privacy>(&tx, "privacy")?.unwrap_or_default())?;
        tx.commit()?;
        self.index = index;
        self.reset_id = reset_id;
        self.indexed = true;
        self.indexed_seq = seq;
        self.external_version = before;
        Ok(more)
    }
    pub fn read(&self, id: &str) -> Result<Change> {
        read_record(&self.db, &self.root, id)
    }
    pub fn clip(&self, id: &str) -> Result<Capture> {
        match self.read(id)?.content {
            Content::Clip { data, .. } => Ok(data),
            _ => anyhow::bail!("clip not found"),
        }
    }
    pub fn clip_revision(&self, id: &str) -> Result<ClipRevision> {
        let (version, meta) = self
            .db
            .query_row(
                "SELECT clock,device,meta FROM records WHERE id=? AND kind=1",
                [id],
                |row| {
                    Ok((
                        Version {
                            clock: row.get(0)?,
                            device: row.get(1)?,
                        },
                        row.get::<_, String>(2)?,
                    ))
                },
            )
            .optional()?
            .context("clip changed during edit")?;
        let summary: Summary = serde_json::from_str(&meta)?;
        Ok(ClipRevision {
            id: id.to_owned(),
            version,
            title: summary.title,
            text: summary.text,
        })
    }
    fn local(&mut self, changes: &[(String, Content)]) -> Result<()> {
        self.local_at_version(changes, None)
    }
    fn local_at_version(
        &mut self,
        changes: &[(String, Content)],
        expected: Option<&Version>,
    ) -> Result<()> {
        if changes.is_empty() {
            return Ok(());
        }
        let tx = self
            .db
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        // Decoding the old payload or encoding an edited image can take time.
        // Check again while holding the write transaction so a concurrent
        // tombstone or newer payload cannot be overwritten by that snapshot.
        if let Some(version) = expected {
            ensure!(changes.len() == 1 && tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM records WHERE id=? AND clock=? AND device=? AND kind=1)",
                params![changes[0].0, version.clock, version.device],
                |row| row.get::<_, bool>(0),
            )?, "clip changed during edit");
        }
        let current = data_version(&tx)? == self.external_version;
        if !current {
            self.guard
                .update_policy(setting::<Privacy>(&tx, "privacy")?.unwrap_or_default())?;
        }
        let base = clock(&tx)?;
        for (i, (id, c)) in changes.iter().enumerate() {
            ensure!(
                valid_content(id, c, &self.guard)?,
                "blocked by privacy rules"
            );
            put(
                &tx,
                &self.root,
                id,
                &Version {
                    clock: base + i as i64,
                    device: self.device.clone(),
                },
                c,
            )?;
        }
        let last = tx.last_insert_rowid();
        tx.commit()?;
        self.checkpoints.written(changes.len());
        if current {
            self.indexed_seq = last;
        }
        if !self.indexed {
            return Ok(());
        }
        if changes.len() > 512 {
            self.reload()?
        } else {
            for (i, (id, c)) in changes.iter().enumerate() {
                update_index(&mut self.index, id, c, base + i as i64)
            }
        }
        Ok(())
    }
    pub fn capture(&mut self, data: Capture, ms: i64) -> Result<Option<String>> {
        self.capture_observed(data, ms, |_| {})
    }

    /// Measure the same write path in the benchmark without exposing any payload.
    pub fn capture_observed(
        &mut self,
        data: Capture,
        ms: i64,
        mut phase: impl FnMut(&'static str),
    ) -> Result<Option<String>> {
        data.validate()?;
        ensure!(ms >= 0, "invalid date");
        let multi = data.items.iter().all(|i| !i.files.is_empty())
            && data.items.iter().map(|i| i.files.len()).sum::<usize>() > 1;
        let digest = (!multi && !self.guard.reduce_excel(&data)).then(|| data.fingerprint());
        phase("validate");
        // Share extensions can capture concurrently. Claim the writer before the
        // digest lookup so an identical clip cannot be assigned two identities.
        let tx = self
            .db
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let current = data_version(&tx)? == self.external_version;
        if !current {
            self.guard
                .update_policy(setting::<Privacy>(&tx, "privacy")?.unwrap_or_default())?;
        }
        phase("begin");
        let split = multi
            && setting::<serde_json::Value>(&tx, "preferences")?
                .is_some_and(|p| p["group_files"] == false);
        let reduce = self.guard.reduce_excel(&data);
        // Check the complete clipboard *before* removing representations or
        // separating paths. One private file excludes the whole operation.
        if (split || reduce) && self.guard.record_reason(&data, "", ms).is_some() {
            return Ok(None);
        }
        let mut data = data;
        if reduce {
            for item in &mut data.items {
                item.formats.clear();
            }
        }
        let mut clips = if split {
            data.separate_files()?
        } else {
            vec![data]
        };
        let mut changes = Vec::with_capacity(clips.len());
        let mut seen = HashSet::new();
        let mut cached = if reduce || split { None } else { digest };
        for data in clips.drain(..) {
            let digest = cached.take().unwrap_or_else(|| data.fingerprint());
            if split && !seen.insert(digest.clone()) {
                continue;
            }
            let existing:Option<(String,String)>=tx.query_row(
                "SELECT id, json_extract(meta,'$.title') FROM records WHERE digest=? ORDER BY clock DESC LIMIT 1",
                [&digest],|r|Ok((r.get(0)?,r.get(1)?))).optional()?;
            let (id, title) = match existing {
                Some(pair) => pair,
                None => (random_id()?, String::new()),
            };
            if self.guard.record_reason(&data, &title, ms).is_some() {
                return Ok(None);
            }
            changes.push((
                id,
                Content::Clip {
                    title,
                    copied_ms: ms,
                    data,
                },
            ));
        }
        let first = changes.first().context("empty clipboard")?.0.clone();
        let base = clock(&tx)?;
        phase("digest");
        // Reverse the write order so the original first file appears first.
        for (i, (id, content)) in changes.iter().rev().enumerate() {
            put(
                &tx,
                &self.root,
                id,
                &Version {
                    clock: base + i as i64,
                    device: self.device.clone(),
                },
                content,
            )?;
        }
        let last = tx.last_insert_rowid();
        phase("insert");
        tx.commit()?;
        phase("commit");
        self.checkpoints.written(changes.len());
        if current {
            self.indexed_seq = last;
        }
        if self.indexed {
            for (i, (id, content)) in changes.iter().rev().enumerate() {
                update_index(&mut self.index, id, content, base + i as i64)
            }
        }
        phase("index");
        Ok(Some(first))
    }
    pub fn edit(
        &mut self,
        id: &str,
        title: Option<String>,
        data: Option<Capture>,
        when: Option<i64>,
    ) -> Result<()> {
        self.edit_guarded(id, title, data, when, None)
    }
    pub fn save_draft(
        &mut self,
        opened: &ClipRevision,
        title: Option<String>,
        data: Option<Capture>,
    ) -> Result<()> {
        self.edit_guarded(&opened.id, title, data, None, Some(&opened.version))
    }
    fn edit_guarded(
        &mut self,
        id: &str,
        title: Option<String>,
        data: Option<Capture>,
        when: Option<i64>,
        expected: Option<&Version>,
    ) -> Result<()> {
        let record = self.read(id)?;
        ensure!(
            expected.is_none_or(|v| *v == record.version),
            "clip changed during edit"
        );
        let Content::Clip {
            title: old_title,
            copied_ms,
            data: old,
        } = record.content
        else {
            anyhow::bail!("clip not found")
        };
        let body = Content::Clip {
            title: title.unwrap_or(old_title),
            copied_ms: when.unwrap_or(copied_ms),
            data: data.unwrap_or(old),
        };
        self.local_at_version(&[(id.into(), body)], Some(&record.version))
    }
    pub fn save_list(&mut self, list: List) -> Result<()> {
        ensure!(
            !self
                .index
                .lists
                .iter()
                .any(|l| l.name.eq_ignore_ascii_case(&list.name) && l.id != list.id),
            "duplicate list"
        );
        ensure!(self.index.get(&list.id).is_none(), "invalid list id");
        self.local(&[(list.id.clone(), Content::List { list })])
    }
    pub fn sort_by_time(&mut self, id: &str) -> Result<()> {
        let mut list = self.index.list(id).context("list not found")?.clone();
        ensure!(list.filter.is_none(), "smart list is read-only");
        // Leave unresolved members intact in case a peer has yet to send them.
        list.members.sort_by_cached_key(|key| {
            std::cmp::Reverse(self.index.get(key).map(|row| (row.copied_ms, row.order)))
        });
        self.save_list(list)
    }
    pub fn reorder_lists(&mut self, ids: &[String]) -> Result<()> {
        ensure!(
            ids.len() == self.index.lists.len()
                && ids.iter().collect::<HashSet<_>>().len() == ids.len(),
            "invalid order"
        );
        let mut changes = Vec::new();
        for (i, id) in ids.iter().enumerate() {
            let mut list = self.index.list(id).context("list not found")?.clone();
            list.rank = i as i64;
            changes.push((id.clone(), Content::List { list }));
        }
        self.local(&changes)
    }
    pub fn expire(&mut self, before_ms: i64) -> Result<usize> {
        self.purge(self.index.expired(before_ms))
    }
    /// Permanent cleanup does not allocate copies of the deleted payloads.
    pub fn purge(&mut self, ids: Vec<String>) -> Result<usize> {
        let changes: Vec<_> = ids.into_iter().map(|id| (id, Content::Deleted)).collect();
        self.local(&changes)?;
        self.collect_blobs()?;
        Ok(changes.len())
    }
    pub fn collect_blobs(&mut self) -> Result<()> {
        let tx = self
            .db
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        // A short-lived undo snapshot may still reference deleted attachments.
        if self
            .checkpoints
            .snapshots
            .load(std::sync::atomic::Ordering::Acquire)
            != 0
        {
            return Ok(());
        }
        let refs: HashSet<String> = tx
            .prepare("SELECT external FROM records WHERE external IS NOT NULL")?
            .query_map([], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        for entry in fs::read_dir(self.root.join("blobs"))? {
            let entry = entry?;
            let name = entry.file_name().to_string_lossy().into_owned();
            if !refs.contains(&name)
                && ((name.len() == 64 && name.bytes().all(|c| c.is_ascii_hexdigit()))
                    || name.strip_prefix('.').is_some_and(valid_id))
                && entry.file_type()?.is_file()
            {
                fs::remove_file(entry.path())?;
            }
        }
        tx.commit()?;
        Ok(())
    }
    /// Forget this device's content only. Never generate deletion changes or
    /// discard privacy preferences, device keys or cloud identity checks.
    /// The caller must warn that a subsequent sync may bring remote data back.
    pub fn reset_local(&mut self) -> Result<ResetOutcome> {
        let tx = self
            .db
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        ensure!(
            self.checkpoints
                .snapshots
                .load(std::sync::atomic::Ordering::Acquire)
                == 0,
            "wait for undo window"
        );
        if let Some(settings) = setting::<serde_json::Value>(&tx, "network")? {
            ensure!(
                settings["lan"] == false && settings["cloud"] == false,
                "disable sync before reset"
            );
        }
        let records = tx.execute("DELETE FROM records", [])?;
        tx.execute("DELETE FROM cursors", [])?;
        write_setting(&tx, "last_sync", &0i64)?;
        write_setting(&tx, "reset_id", &random_id()?)?;
        tx.commit()?;
        if self.indexed {
            self.reload()?;
        }
        // An attachment cleanup failure cannot roll back the committed reset.
        let cleaned = self.collect_blobs().is_ok();
        if cleaned {
            let _ = self.db.execute_batch("PRAGMA wal_checkpoint(PASSIVE);");
        }
        Ok(ResetOutcome { records, cleaned })
    }

    pub fn maintain(&mut self) -> Result<()> {
        ensure!(!self.snapshots_active(), "wait for undo window");
        self.collect_blobs()?;
        self.db
            .execute_batch("PRAGMA wal_checkpoint(TRUNCATE); VACUUM; PRAGMA optimize;")?;
        Ok(())
    }
    pub fn size(&self) -> u64 {
        [&self.root, &self.root.join("blobs")]
            .iter()
            .filter_map(|d| fs::read_dir(d).ok())
            .flatten()
            .filter_map(Result::ok)
            .filter_map(|e| e.metadata().ok())
            .filter(|m| m.is_file())
            .map(|m| m.len())
            .sum()
    }
    pub fn changes_since(&self, seq: i64, limit: usize) -> Result<Vec<(i64, Change)>> {
        let mut stmt = self
            .db
            .prepare("SELECT seq,id FROM records WHERE seq>? ORDER BY seq LIMIT ?")?;
        let mut rows = stmt.query(params![seq, limit.min(1024)])?;
        let mut out = Vec::new();
        while let Some(row) = rows.next()? {
            let id: String = row.get(1)?;
            out.push((row.get(0)?, self.read(&id)?));
        }
        Ok(out)
    }
    /// Re-check the current policy even when history predates it. Advance past
    /// suppressed rows locally, without transmitting their contents or metadata.
    pub fn next_for_sync(&mut self, peer: &str) -> Result<Option<(i64, Change)>> {
        let mut cursor = self.cursor(peer)?;
        for _ in 0..64 {
            let Some((seq, record)) = self.changes_since(cursor, 1)?.pop() else {
                return Ok(None);
            };
            // Loading an attachment may take time. Recheck privacy after the
            // read, including preferences committed by another app connection.
            self.reload_if_needed()?;
            if valid_content(&record.id, &record.content, &self.guard)? {
                return Ok(Some((seq, record)));
            }
            self.acknowledge(peer, seq)?;
            cursor = seq;
        }
        Ok(None)
    }
    pub fn cursor(&self, peer: &str) -> Result<i64> {
        Ok(self
            .db
            .query_row("SELECT sent FROM cursors WHERE peer=?", [peer], |r| {
                r.get(0)
            })
            .optional()?
            .unwrap_or(0))
    }
    pub fn acknowledge(&self, peer: &str, sent: i64) -> Result<()> {
        self.db.execute("INSERT INTO cursors VALUES (?,?) ON CONFLICT(peer) DO UPDATE SET sent=max(excluded.sent,cursors.sent)",params![peer,sent])?;
        Ok(())
    }
    pub fn reset_cursor(&self, peer: &str) -> Result<()> {
        self.db
            .execute("DELETE FROM cursors WHERE peer=?", [peer])?;
        Ok(())
    }
    pub fn merge(&mut self, changes: &[Change]) -> Result<usize> {
        self.merge_from(None, changes)
    }
    /// A peer already has the changes it supplied. When the outbound queue was
    /// empty, advance *that peer's* cursor atomically with the incoming changes.
    /// Never skip pending local edits or advance cursors for other peers.
    pub fn merge_from(&mut self, peer: Option<&str>, changes: &[Change]) -> Result<usize> {
        self.merge_observed(peer, changes, &mut |_| {})
    }
    /// Only fixed phase labels reach the QA observer.
    pub fn merge_observed(
        &mut self,
        peer: Option<&str>,
        changes: &[Change],
        phase: &mut dyn FnMut(&'static str),
    ) -> Result<usize> {
        let tx = self
            .db
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let current = data_version(&tx)? == self.external_version;
        if !current {
            self.guard
                .update_policy(setting::<Privacy>(&tx, "privacy")?.unwrap_or_default())?;
        }
        phase("receive_begin");
        let caught_up = if let Some(peer) = peer {
            let pending = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM records WHERE seq>
                coalesce((SELECT sent FROM cursors WHERE peer=?),0))",
                [peer],
                |r| r.get::<_, bool>(0),
            )?;
            (!pending).then_some(peer)
        } else {
            None
        };
        let mut applied = Vec::new();
        for change in changes {
            let v = &change.version;
            ensure!(
                valid_id(&v.device) && v.clock > 0 && v.clock < i64::MAX / 2,
                "invalid change version"
            );
            if !valid_content(&change.id, &change.content, &self.guard)? {
                continue;
            }
            let previous = tx
                .query_row(
                    "SELECT clock,device FROM records WHERE id=?",
                    [&change.id],
                    |r| {
                        Ok(Version {
                            clock: r.get(0)?,
                            device: r.get(1)?,
                        })
                    },
                )
                .optional()?;
            if previous.is_some_and(|old| old >= *v) {
                continue;
            }
            put(&tx, &self.root, &change.id, v, &change.content)?;
            applied.push(change);
        }
        phase("receive_store");
        let last = tx.last_insert_rowid();
        if let Some(peer) = caught_up
            && !applied.is_empty()
        {
            tx.execute("INSERT INTO cursors VALUES (?,?) ON CONFLICT(peer) DO UPDATE SET sent=max(excluded.sent,cursors.sent)",params![peer,last])?;
        }
        tx.commit()?;
        phase("receive_commit");
        self.checkpoints.written(applied.len());
        if current && !applied.is_empty() {
            self.indexed_seq = last;
        }
        if !self.indexed {
            return Ok(applied.len());
        }
        for change in &applied {
            self.index.remove(&change.id);
            update_index(
                &mut self.index,
                &change.id,
                &change.content,
                change.version.clock,
            );
        }
        Ok(applied.len())
    }
    pub fn export(&self, path: &Path) -> Result<()> {
        let mut f = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            f.set_permissions(fs::Permissions::from_mode(0o600))?;
        }
        let result = (|| -> Result<()> {
            let mut w = BufWriter::new(&mut f);
            w.write_all(b"{\"schema\":1,\"records\":[")?;
            let mut stmt = self
                .db
                .prepare("SELECT id FROM records WHERE kind>0 ORDER BY seq")?;
            let mut rows = stmt.query([])?;
            let mut first = true;
            while let Some(row) = rows.next()? {
                let id: String = row.get(0)?;
                let record = self.read(&id)?;
                // Older profiles may already contain the key in a secondary
                // representation. Do not emit it or modify the local history.
                match &record.content {
                    Content::Clip { title, data, .. } if data.has_recovery_key(title) => continue,
                    Content::List { list } if list.has_recovery_key() => continue,
                    _ => {}
                }
                if !first {
                    w.write_all(b",")?;
                }
                first = false;
                serde_json::to_writer(&mut w, &record)?;
            }
            w.write_all(b"]}")?;
            w.flush()?;
            w.get_ref().sync_all()?;
            Ok(())
        })();
        if result.is_err() {
            let _ = fs::remove_file(path);
        }
        result
    }
}

/// Read one payload without constructing the search index. Used by thumbnail workers.
pub fn read_clip(root: &Path, id: &str) -> Result<Capture> {
    let db = Connection::open_with_flags(
        root.join("tap2v.sqlite3"),
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )?;
    match read_record(&db, root, id)?.content {
        Content::Clip { data, .. } => Ok(data),
        _ => anyhow::bail!("clip not found"),
    }
}

/// Explicit allow-list for diagnostics. Never serialize a database row, a
/// hostname, a preference value, a file path, a rule or clipboard data here.
#[derive(Debug, Clone, Serialize)]
pub struct StorageReport {
    pub schema: i64,
    pub history: usize,
    pub lists: usize,
    pub smart_lists: usize,
    pub attachments: usize,
    pub tombstones: usize,
    pub stale_members: usize,
    pub bytes: u64,
    pub quick_check: bool,
}

impl Library {
    pub fn report(&self) -> Result<StorageReport> {
        let (history, lists, attachments, tombstones) = self.db.query_row(
            "SELECT count(*) FILTER (WHERE kind=1),count(*) FILTER (WHERE kind=2),
            count(external),count(*) FILTER (WHERE kind=0) FROM records",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )?;
        let smart_lists=self.db.query_row("SELECT count(*) FROM records WHERE kind=2 AND json_extract(meta,'$.filter') IS NOT NULL",[],|r|r.get(0))?;
        let stale_members = self.stale_members()?.iter().map(|(_, n)| *n).sum();
        let quick_check = self
            .db
            .query_row("PRAGMA quick_check(1)", [], |r| r.get::<_, String>(0))?
            == "ok";
        Ok(StorageReport {
            schema: SCHEMA,
            history,
            lists,
            smart_lists,
            attachments,
            tombstones,
            stale_members,
            bytes: self.size(),
            quick_check,
        })
    }
    // Keep unknown remote IDs. A list can arrive before its member clips.
    fn stale_members(&self) -> Result<Vec<(List, usize)>> {
        let mut removed = HashSet::new();
        let mut stmt = self.db.prepare("SELECT id FROM records WHERE kind=0")?;
        for id in stmt.query_map([], |r| r.get::<_, String>(0))? {
            removed.insert(id?);
        }
        let mut repairs = Vec::new();
        let mut lists = self.db.prepare("SELECT meta FROM records WHERE kind=2")?;
        for meta in lists.query_map([], |r| r.get::<_, String>(0))? {
            let list: List = serde_json::from_str(&meta?)?;
            if list.filter.is_some() {
                continue;
            }
            let mut clean = list.clone();
            clean.members.retain(|id| !removed.contains(id));
            let count = list.members.len() - clean.members.len();
            if count > 0 {
                repairs.push((clean, count));
            }
        }
        Ok(repairs)
    }
    pub fn repair_members(&mut self) -> Result<usize> {
        self.reload_if_needed()?;
        let repairs = self.stale_members()?;
        let total = repairs.iter().map(|(_, n)| *n).sum();
        let changes: Vec<_> = repairs
            .into_iter()
            .map(|(list, _)| (list.id.clone(), Content::List { list }))
            .collect();
        self.local(&changes)?;
        Ok(total)
    }
    /// Only call after the platform's save panel has approved replacement.
    pub fn export_confirmed(&self, path: &Path) -> Result<()> {
        self.replace_confirmed(path, |temp| self.export(temp))
    }

    /// A system save dialog may replace a file, but must never overwrite this
    /// profile, follow a file symlink or expose a partial clipboard payload.
    pub fn save_confirmed(&self, path: &Path, data: &[u8]) -> Result<()> {
        self.replace_confirmed(path, |temp| {
            let mut opts = fs::OpenOptions::new();
            opts.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                opts.mode(0o600);
            }
            let mut file = opts.open(temp)?;
            if let Err(e) = file.write_all(data).and_then(|()| file.sync_all()) {
                drop(file);
                let _ = fs::remove_file(temp);
                return Err(e.into());
            }
            Ok(())
        })
    }
    fn replace_confirmed(
        &self,
        path: &Path,
        create: impl FnOnce(&Path) -> Result<()>,
    ) -> Result<()> {
        let parent = path.parent().context("missing folder")?;
        let parent = parent.canonicalize()?;
        ensure!(
            !parent.starts_with(self.root.canonicalize()?),
            "choose a location outside the app database"
        );
        let temp = parent.join(format!(".tap2v-{}.tmp", random_id()?));
        create(&temp)?;
        if let Err(e) = fs::rename(&temp, path) {
            let _ = fs::remove_file(&temp);
            return Err(e.into());
        }
        Ok(())
    }
}

#[cfg(test)]
mod write_faults {
    use super::*;
    use rusqlite::ErrorCode;

    fn freeze_file(db: &Library) -> Result<i64> {
        let old: i64 = db
            .db
            .pragma_query_value(None, "max_page_count", |r| r.get(0))?;
        let pages: i64 = db.db.pragma_query_value(None, "page_count", |r| r.get(0))?;
        let fixed: i64 = db
            .db
            .pragma_update_and_check(None, "max_page_count", pages, |r| r.get(0))?;
        assert_eq!(fixed, pages);
        Ok(old)
    }

    fn check_full(error: anyhow::Error) {
        assert_eq!(
            error
                .downcast_ref::<rusqlite::Error>()
                .and_then(|e| e.sqlite_error_code()),
            Some(ErrorCode::DiskFull)
        );
    }

    #[test]
    fn full_database_keeps_revision_and_index_until_the_user_can_retry() -> Result<()> {
        let root = tempfile::tempdir()?;
        let mut db = Library::open(root.path())?;
        let old = Capture::text("original");
        let id = db.capture(old.clone(), 1)?.unwrap();
        let draft = db.clip_revision(&id)?;
        let limit = freeze_file(&db)?;
        let large = Capture::text("x".repeat(28 * 1024));
        check_full(db.capture(large.clone(), 2).unwrap_err());
        check_full(
            db.save_draft(&draft, Some("new".into()), Some(large.clone()))
                .unwrap_err(),
        );
        assert_eq!(db.clip(&id)?, old);
        assert_eq!(db.index.all().len(), 1);
        assert_eq!(db.index.get(&id).unwrap().title, "");
        assert_eq!(db.changes_since(0, 4)?.len(), 1);
        assert!(db.db.is_autocommit());
        db.db.pragma_update(None, "max_page_count", limit)?;
        db.save_draft(&draft, Some("new".into()), Some(large.clone()))?;
        drop(db);
        let reopened = Library::open(root.path())?;
        assert_eq!(reopened.clip(&id)?, large);
        assert_eq!(reopened.index.get(&id).unwrap().title, "new");
        Ok(())
    }

    #[test]
    fn full_receiver_rolls_back_the_entire_batch_and_peer_cursor() -> Result<()> {
        let source = tempfile::tempdir()?;
        let target = tempfile::tempdir()?;
        let mut sender = Library::open(source.path())?;
        sender.capture(Capture::text("first"), 1)?;
        sender.capture(Capture::text("x".repeat(28 * 1024)), 2)?;
        let items: Vec<_> = sender
            .changes_since(0, 2)?
            .into_iter()
            .map(|(_, c)| c)
            .collect();
        assert_eq!(items.len(), 2);
        let mut receiver = Library::open(target.path())?;
        let limit = freeze_file(&receiver)?;
        let peer = sender.device();
        check_full(receiver.merge_from(Some(peer), &items).unwrap_err());
        assert!(receiver.index.all().is_empty());
        assert!(receiver.changes_since(0, 2)?.is_empty());
        assert_eq!(receiver.cursor(peer)?, 0);
        receiver.db.pragma_update(None, "max_page_count", limit)?;
        assert_eq!(receiver.merge_from(Some(peer), &items)?, 2);
        assert_eq!(receiver.merge_from(Some(peer), &items)?, 0);
        drop(receiver);
        let receiver = Library::open(target.path())?;
        assert_eq!(receiver.index.all().len(), 2);
        assert!(receiver.cursor(peer)? > 0);
        for item in items {
            assert_eq!(receiver.read(&item.id)?, item);
        }
        Ok(())
    }
}

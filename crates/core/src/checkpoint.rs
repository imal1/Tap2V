//! Keep WAL checkpoint I/O off the clipboard and acknowledgment paths. SQLite's
//! own auto-checkpoint remains a safety net if the background worker falls behind.
use rusqlite::{Connection, OpenFlags};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, OnceLock, Weak,
        atomic::{AtomicUsize, Ordering},
        mpsc::{RecvTimeoutError, SyncSender, sync_channel},
    },
    thread::{self, JoinHandle},
};

fn catch_up_after_pass(appended: usize) -> bool {
    // On macOS a WAL write can stall behind a concurrent checkpoint sync.
    // Catch up a short tail, but return a continuing stream to the regular
    // worker threshold instead of issuing three syncs back to back. Keep the
    // same SQLite safety limit, journal size and durability settings.
    appended != 0 && (!cfg!(target_os = "macos") || appended < 8)
}

#[derive(Default)]
pub(crate) struct Checkpoint {
    pending: Arc<AtomicUsize>,
    listeners: Mutex<Vec<Weak<thread::Thread>>>,
    pub(crate) snapshots: AtomicUsize,
    wake: Option<SyncSender<()>>,
    task: Option<JoinHandle<()>>,
}

impl Checkpoint {
    pub(crate) fn shared(root: &Path, db: &Connection) -> Arc<Self> {
        static WORKERS: OnceLock<Mutex<HashMap<PathBuf, Weak<Checkpoint>>>> = OnceLock::new();
        let mut workers = WORKERS
            .get_or_init(Default::default)
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        workers.retain(|_, v| v.strong_count() != 0);
        let worker = if let Some(w) = workers.get(root).and_then(Weak::upgrade) {
            w
        } else {
            let path = root.join("tap2v.sqlite3");
            let (tx, rx) = sync_channel(1);
            let pending = Arc::new(AtomicUsize::new(0));
            let backlog = pending.clone();
            let task = thread::Builder::new()
                .name("tap2v-checkpoint".into())
                .spawn(move || {
                    let Ok(conn) =
                        Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_WRITE)
                    else {
                        return;
                    };
                    let _ = conn.execute_batch("PRAGMA synchronous=NORMAL; PRAGMA busy_timeout=0;");
                    let mut queued = false;
                    while std::mem::take(&mut queued) || rx.recv().is_ok() {
                        // In WAL/NORMAL, the writer which restarts a fully checkpointed
                        // log can have to sync its header. Prefer a quiet interval to
                        // restarting the log during an interactive burst. Bound the
                        // delay for a continuous backlog and cap pages in SQLite too.
                        // A short scheduling gap isn't necessarily the end of
                        // a sync burst. Keep page headroom for the records table,
                        // indexes and cursor (about 16 frames per small change).
                        let mut quiet = 0;
                        for _ in 0..128 {
                            let writes = backlog.load(Ordering::Acquire);
                            if writes >= 128 {
                                break;
                            }
                            if let Err(RecvTimeoutError::Disconnected) =
                                rx.recv_timeout(std::time::Duration::from_millis(64))
                            {
                                return;
                            }
                            if backlog.load(Ordering::Acquire) == writes {
                                quiet += 1;
                                if quiet == 2 {
                                    break;
                                }
                            } else {
                                quiet = 0;
                            }
                        }
                        backlog.swap(0, Ordering::AcqRel);
                        // A passive checkpoint sees a snapshot. During sustained
                        // sync a writer can append new pages as that snapshot is
                        // being flushed. Catch up in bounded passes before the
                        // SQLite limit puts the bulk of this I/O on a writer.
                        // Stop immediately for a pinned reader (e.g. undo).
                        for _ in 0..3 {
                            let before = backlog.load(Ordering::Acquire);
                            let flushed =
                                conn.query_row("PRAGMA wal_checkpoint(PASSIVE)", [], |row| {
                                    let busy: i32 = row.get(0)?;
                                    let pages: i32 = row.get(1)?;
                                    let done: i32 = row.get(2)?;
                                    Ok(busy == 0 && pages > 0 && pages == done)
                                });
                            let appended = backlog.load(Ordering::Acquire).saturating_sub(before);
                            if !matches!(flushed, Ok(true)) || !catch_up_after_pass(appended) {
                                break;
                            }
                        }
                        // A bounded catch-up pass may have stopped on a reader.
                        // Recheck once, only if the write count and database
                        // version remain unchanged throughout a quiet interval.
                        #[cfg(target_os = "android")]
                        {
                            let before = backlog.load(Ordering::Acquire);
                            if before < 64
                                && let Ok(version) =
                                    conn.pragma_query_value(None, "data_version", |row| row.get(0))
                            {
                                match rx.recv_timeout(std::time::Duration::from_millis(256)) {
                                    Ok(()) => queued = true,
                                    Err(RecvTimeoutError::Timeout) => {
                                        let _ = prepare_wal(&conn, &backlog, before, version);
                                    }
                                    Err(RecvTimeoutError::Disconnected) => return,
                                }
                            }
                        }
                    }
                });
            let Ok(task) = task else {
                return Arc::new(Self::default());
            };
            let w = Arc::new(Self {
                listeners: Mutex::default(),
                wake: Some(tx),
                task: Some(task),
                pending,
                snapshots: AtomicUsize::new(0),
            });
            workers.insert(root.to_owned(), Arc::downgrade(&w));
            w
        };
        // Leave room for a busy import or re-sync while a passive checkpoint
        // is flushing the previous burst. The SQLite fallback is in pages,
        // not records (128 MiB with the usual 4 KiB pages).
        let _ = db.execute_batch("PRAGMA wal_autocheckpoint=32768;");
        worker
    }

    pub(crate) fn listen(&self) -> Arc<thread::Thread> {
        let thread = Arc::new(thread::current());
        let mut listeners = self.listeners.lock().unwrap_or_else(|e| e.into_inner());
        listeners.retain(|w| w.strong_count() > 0);
        listeners.push(Arc::downgrade(&thread));
        thread
    }

    pub(crate) fn written(&self, n: usize) {
        if n == 0 {
            return;
        }
        // The commit is visible to other connections now. Coalesce consecutive
        // notifications with Thread::unpark; no record data crosses this boundary.
        for listener in self
            .listeners
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
        {
            if let Some(worker) = listener.upgrade() {
                worker.unpark();
            }
        }
        if let Some(wake) = &self.wake {
            let previous = self.pending.fetch_add(n, Ordering::AcqRel);
            if previous < 64 && previous + n >= 64 {
                let _ = wake.try_send(());
            }
        }
    }
}

impl Drop for Checkpoint {
    fn drop(&mut self) {
        self.wake.take();
        if let Some(task) = self.task.take() {
            let _ = task.join();
        }
    }
}

// With WAL/NORMAL, the first commit after a complete checkpoint can have
// to sync the new WAL header. On Android move that work into an idle period.
// Rewriting the existing SQLite application ID marks only the header page.
// Never change any preference, application identifier or history sequence.
#[cfg(any(target_os = "android", test))]
fn prepare_wal(
    conn: &Connection,
    pending: &AtomicUsize,
    expected: usize,
    version: i64,
) -> rusqlite::Result<bool> {
    use rusqlite::{Transaction, TransactionBehavior};
    if pending.load(Ordering::Acquire) != expected {
        return Ok(false);
    }
    let current: i64 = conn.pragma_query_value(None, "data_version", |row| row.get(0))?;
    if version != current {
        return Ok(false);
    }
    let (busy, pages, done) = conn.query_row("PRAGMA wal_checkpoint(PASSIVE)", [], |row| {
        Ok((
            row.get::<_, i32>(0)?,
            row.get::<_, i32>(1)?,
            row.get::<_, i32>(2)?,
        ))
    })?;
    if busy != 0 || pages < 0 || pages != done {
        return Ok(false);
    }
    // This connection has zero busy timeout. Yield immediately to a writer,
    // including one in a different process, and recheck the snapshot in-lock.
    let tx = Transaction::new_unchecked(conn, TransactionBehavior::Immediate)?;
    let current: i64 = tx.pragma_query_value(None, "data_version", |row| row.get(0))?;
    if version != current || pending.load(Ordering::Acquire) != expected {
        return Ok(false);
    }
    let id: i32 = tx.pragma_query_value(None, "application_id", |row| row.get(0))?;
    tx.pragma_update(None, "application_id", id)?;
    tx.commit()?;
    Ok(true)
}

#[cfg(test)]
#[test]
fn only_busy_mac_checkpoints_yield_their_immediate_retry() {
    assert!(!catch_up_after_pass(0));
    assert!(catch_up_after_pass(1));
    assert!(catch_up_after_pass(7));
    assert_eq!(catch_up_after_pass(8), !cfg!(target_os = "macos"));
    assert_eq!(catch_up_after_pass(1024), !cfg!(target_os = "macos"));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Capture, Library};
    use anyhow::Result;
    use tempfile::tempdir;

    fn version(db: &Connection) -> rusqlite::Result<i64> {
        db.pragma_query_value(None, "data_version", |row| row.get(0))
    }

    #[test]
    fn preparing_idle_wal_preserves_the_library_and_header() -> Result<()> {
        let dir = tempdir()?;
        let path = dir.path().join("tap2v.sqlite3");
        let mut db = Library::open(dir.path())?;
        let identity = db.device().to_owned();
        let item = db.capture(Capture::text("fixture"), 55)?.unwrap();
        db.acknowledge("test", 41)?;
        let original = db.changes_since(0, 100)?;
        let worker = Connection::open(&path)?;
        worker.pragma_update(None, "application_id", 0x54325631)?;
        let observer = Connection::open(&path)?;
        let v = version(&observer)?;
        let schema: i32 = observer.pragma_query_value(None, "user_version", |row| row.get(0))?;
        assert!(prepare_wal(
            &worker,
            &AtomicUsize::new(31),
            31,
            version(&worker)?
        )?);
        assert_ne!(version(&observer)?, v);
        assert_eq!(
            observer.pragma_query_value(None, "application_id", |row| row.get::<_, i32>(0))?,
            0x54325631
        );
        assert_eq!(
            observer.pragma_query_value(None, "user_version", |row| row.get::<_, i32>(0))?,
            schema
        );
        assert!(!db.reload_if_needed()?);
        drop(db);
        drop(worker);
        drop(observer);
        let reopened = Library::open(dir.path())?;
        assert_eq!(reopened.device(), identity);
        assert_eq!(reopened.cursor("test")?, 41);
        assert_eq!(reopened.clip(&item)?, Capture::text("fixture"));
        assert_eq!(
            serde_json::to_vec(&reopened.changes_since(0, 100)?)?,
            serde_json::to_vec(&original)?
        );
        Ok(())
    }

    #[test]
    fn preparing_idle_wal_skips_pending_writes_and_yields_to_other_writers() -> Result<()> {
        let dir = tempdir()?;
        let path = dir.path().join("tap2v.sqlite3");
        let writer = Library::open(dir.path())?;
        let worker = Connection::open(&path)?;
        worker.busy_timeout(std::time::Duration::ZERO)?;
        let mut observer = Connection::open(&path)?;
        let old = version(&worker)?;
        writer.set("changed", &true)?;
        let before = version(&observer)?;
        assert!(!prepare_wal(&worker, &AtomicUsize::new(0), 0, old)?);
        assert!(!prepare_wal(
            &worker,
            &AtomicUsize::new(1),
            0,
            version(&worker)?
        )?);
        assert_eq!(version(&observer)?, before);
        let tx = observer.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let err = prepare_wal(&worker, &AtomicUsize::new(0), 0, version(&worker)?).unwrap_err();
        assert_eq!(
            err.sqlite_error_code(),
            Some(rusqlite::ErrorCode::DatabaseBusy)
        );
        tx.rollback()?;
        assert_eq!(version(&observer)?, before);
        Ok(())
    }

    #[test]
    fn idle_checkpoint_does_not_wait_for_a_reader() -> Result<()> {
        let dir = tempdir()?;
        let path = dir.path().join("tap2v.sqlite3");
        let mut db = Library::open(dir.path())?;
        db.capture(Capture::text("first"), 1)?;
        let mut reader = Connection::open(&path)?;
        let worker = Connection::open(&path)?;
        worker.busy_timeout(std::time::Duration::ZERO)?;
        let snapshot = reader.transaction()?;
        let count = |db: &Connection| {
            db.query_row("SELECT count(*) FROM records", [], |row| {
                row.get::<_, i32>(0)
            })
        };
        assert_eq!(count(&snapshot)?, 1);
        db.capture(Capture::text("next"), 2)?;
        let previous = version(&worker)?;
        let pending = AtomicUsize::new(2);
        assert!(!prepare_wal(&worker, &pending, 2, previous)?);
        assert_eq!(count(&snapshot)?, 1);
        snapshot.commit()?;
        assert!(prepare_wal(&worker, &pending, 2, previous)?);
        assert_eq!(count(&reader)?, 2);
        Ok(())
    }
}

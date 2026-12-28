//! A read transaction pins the pre-delete WAL snapshot for the undo interval.
//! A bulk delete only retains identifiers, even when every item is an image.
use super::*;
use rusqlite::{OpenFlags, TransactionBehavior};
use std::sync::{Arc, atomic::Ordering};

pub struct Undo {
    snapshot: Connection,
    checkpoints: Arc<Checkpoint>,
    device: String,
    entries: Vec<(String, i64)>,
}
impl Drop for Undo {
    fn drop(&mut self) {
        self.checkpoints.snapshots.fetch_sub(1, Ordering::Release);
    }
}
impl Undo {
    pub fn needs_worker(&self) -> bool {
        self.entries.len() > 32
            || self.entries.iter().any(|(id, _)| {
                self.snapshot
                    .query_row(
                        "SELECT external IS NOT NULL FROM records WHERE id=?",
                        [id],
                        |r| r.get::<_, bool>(0),
                    )
                    .unwrap_or(true)
            })
    }
    pub fn count(&self) -> usize {
        self.entries.len()
    }
}

impl Library {
    pub(super) fn snapshots_active(&self) -> bool {
        self.checkpoints.snapshots.load(Ordering::Acquire) != 0
    }
    pub fn remove(&mut self, ids: &[String]) -> Result<Undo> {
        let snapshot = Connection::open_with_flags(
            self.root.join("tap2v.sqlite3"),
            OpenFlags::SQLITE_OPEN_READ_ONLY,
        )?;
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        // Acquire the read snapshot while holding the writer lock. A concurrent
        // edit cannot slip between the snapshot and its deletion.
        snapshot.execute_batch("BEGIN; SELECT max(seq) FROM records;")?;
        let current = data_version(&tx)? == self.external_version;
        let base = clock(&tx)?;
        let mut entries = Vec::new();
        {
            let mut stmt = tx.prepare(
                "INSERT OR REPLACE INTO records(id,clock,device,kind)
                SELECT id,?,?,0 FROM records WHERE id=? AND kind<>0",
            )?;
            for id in ids {
                ensure!(valid_id(id), "invalid record identifier");
                let tick = base + entries.len() as i64;
                if stmt.execute(params![tick, self.device, id])? != 0 {
                    entries.push((id.clone(), tick));
                }
            }
        }
        let last = tx.last_insert_rowid();
        self.checkpoints.snapshots.fetch_add(1, Ordering::AcqRel);
        let undo = Undo {
            snapshot,
            checkpoints: self.checkpoints.clone(),
            device: self.device.clone(),
            entries,
        };
        tx.commit()?;
        self.checkpoints.written(undo.count());
        if current && undo.count() > 0 {
            self.indexed_seq = last;
        }
        if self.indexed {
            if undo.count() > 512 {
                self.reload()?;
            } else {
                for (id, _) in &undo.entries {
                    self.index.remove(id);
                }
            }
        }
        Ok(undo)
    }

    pub fn undo(&mut self, undo: Undo) -> Result<()> {
        ensure!(
            self.device == undo.device && Arc::ptr_eq(&self.checkpoints, &undo.checkpoints),
            "different library"
        );
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let current = data_version(&tx)? == self.external_version;
        if !current {
            self.guard
                .update_policy(setting::<Privacy>(&tx, "privacy")?.unwrap_or_default())?;
        }
        let base = clock(&tx)?;
        let mut count = 0;
        let mut refresh = Vec::new();
        let reload = self.indexed && undo.count() > 512;
        {
            let mut check = tx.prepare(
                "SELECT EXISTS(SELECT 1 FROM records WHERE id=? AND kind=0 AND clock=? AND device=?)")?;
            for (id, deleted_at) in &undo.entries {
                // A newer deletion or edit from a peer takes precedence.
                if !check.query_row(params![id, deleted_at, self.device], |r| {
                    r.get::<_, bool>(0)
                })? {
                    continue;
                }
                let old = read_record(&undo.snapshot, &self.root, id)?.content;
                ensure!(
                    valid_content(id, &old, &self.guard)?,
                    "blocked by privacy rules"
                );
                let next = base + count as i64;
                put(
                    &tx,
                    &self.root,
                    id,
                    &Version {
                        clock: next,
                        device: self.device.clone(),
                    },
                    &old,
                )?;
                count += 1;
                if self.indexed && !reload {
                    match old {
                        Content::Clip {
                            title,
                            copied_ms,
                            data,
                        } => {
                            let mut row = Summary::of(id.clone(), title, copied_ms, &data);
                            row.order = next;
                            refresh.push((Some(row), None));
                        }
                        Content::List { list } => refresh.push((None, Some(list))),
                        Content::Deleted => unreachable!(),
                    }
                }
            }
        }
        let last = tx.last_insert_rowid();
        tx.commit()?;
        self.checkpoints.written(count);
        if current && count > 0 {
            self.indexed_seq = last;
        }
        if reload {
            self.reload()?;
        } else {
            for (row, list) in refresh {
                if let Some(row) = row {
                    self.index.insert(row);
                }
                if let Some(list) = list {
                    self.index.upsert_list(list);
                }
            }
        }
        Ok(())
    }
}

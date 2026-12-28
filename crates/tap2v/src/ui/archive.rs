//! Run backup I/O and search index construction on the executor. The visible
//! panel can search and copy from its existing snapshot throughout a restore.
use super::*;
use std::{collections::VecDeque, fs, path::Path};

#[derive(Default)]
pub(super) struct Transfer {
    pub loading: bool,
    pub load_failed: bool,
    pub pending_link: Option<String>,
    pub importing: bool,
    pub exporting: bool,
    pub maintenance: bool,
    pub save_monitor: bool,
    queued: VecDeque<(Capture, i64)>,
    bytes: usize,
}
impl Transfer {
    pub fn active(&self) -> bool {
        self.importing || self.exporting || self.loading
    }
    pub fn buffering(&self) -> bool {
        self.importing || !self.queued.is_empty()
    }
    pub fn enqueue(&mut self, clip: Capture, time: i64) -> Result<()> {
        clip.validate()?;
        let size = clip.size();
        ensure!(
            self.queued.len() < 256 && self.bytes + size <= tap2v_core::MAX_CAPTURE,
            "import queue is full"
        );
        self.bytes += size;
        self.queued.push_back((clip, time));
        Ok(())
    }
    pub fn poll(&mut self) -> Option<(Capture, i64)> {
        if self.importing {
            return None;
        }
        let item = self.queued.pop_front()?;
        self.bytes -= item.0.size();
        Some(item)
    }
}
fn restore(root: &Path, path: &Path) -> Result<(Library, usize)> {
    let mut db = Library::replica(root)?;
    let n = db.import(path)?;
    db.reload()?;
    Ok((db, n))
}
impl Panel {
    pub(super) fn load_history(&mut self, cx: &mut Context<Self>) {
        self.transfer.loading = true;
        self.transfer.load_failed = false;
        let root = self.db.dir().to_owned();
        let full = cx.background_spawn(async move {
            let mut db = Library::open(&root)?;
            db.reload_if_needed()?;
            Ok::<_, anyhow::Error>(db)
        });
        cx.spawn(async move |this, cx| {
            let snapshot = full.await;
            let _ = this.update(cx, |panel, cx| {
                // The first page remains writable during loading. Reconcile
                // captures, edits and remote deletes made since the snapshot.
                if let Ok(mut db) = snapshot
                    && db.reload_if_needed().is_ok()
                {
                    db.index.recognize_hex(panel.prefs.recognize_hex);
                    let old = std::mem::replace(&mut panel.db, db);
                    cx.background_spawn(async move { drop(old) }).detach();
                    panel.transfer.loading = false;
                    panel.refresh(false);
                    if let Some(url) = panel.transfer.pending_link.take() {
                        platform::post(url);
                    }
                } else {
                    panel.transfer.load_failed = true;
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn import_archive(&mut self, path: PathBuf, cx: &mut Context<Self>) -> Result<()> {
        if self.transfer.active() {
            if platform::MOBILE {
                let _ = fs::remove_file(&path);
            }
            anyhow::bail!("transfer in progress")
        }
        #[cfg(target_os = "macos")]
        self.finish_accepted_copies()?;
        self.transfer.importing = true;
        let root = self.db.dir().to_owned();
        let task = cx.background_spawn(async move {
            let result = restore(&root, &path);
            if platform::MOBILE {
                let _ = fs::remove_file(path);
            }
            result
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |panel, cx| {
                panel.transfer.importing = false;
                match result {
                    Ok((mut db, count)) => {
                        // Release the old index on the worker too. Dropping 100k
                        // previously allocated rows on the UI thread can stall it.
                        db.index.recognize_hex(panel.prefs.recognize_hex);
                        let old = std::mem::replace(&mut panel.db, db);
                        let rows = std::mem::take(&mut panel.rows);
                        cx.background_spawn(async move { drop((old, rows)) })
                            .detach();
                        panel.thumbs.clear();
                        panel.undo = None;
                        panel.report = None;
                        if panel.editing_draft() {
                            panel.refresh(true);
                        } else {
                            panel.reset();
                        }
                        panel.say(format!("{} · {count}", panel.t("已导入", "Imported")));
                    }
                    Err(_) => panel.say(panel.t(
                        "无法导入，请检查备份文件",
                        "Could not import. Check the backup file.",
                    )),
                }
                cx.notify();
            });
        })
        .detach();
        Ok(())
    }
    pub(super) fn export_archive(
        &mut self,
        destination: Option<PathBuf>,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        ensure!(!self.transfer.active(), "transfer in progress");
        let root = self.db.dir().to_owned();
        #[cfg(target_os = "macos")]
        self.finish_accepted_copies()?;
        let name = "Tap2V-backup.json";
        let path = if let Some(path) = destination {
            path
        } else {
            ensure!(platform::MOBILE, "missing destination");
            let dir = platform::mobile_home()?.join("transfer");
            fs::create_dir_all(&dir)?;
            dir.join(format!("{}-{name}", tap2v_core::random_id()?))
        };
        self.transfer.exporting = true;
        let task = cx.background_spawn(async move {
            let db = Library::replica(&root)?;
            if platform::MOBILE {
                db.export(&path)?;
            } else {
                db.export_confirmed(&path)?;
            }
            Ok::<_, anyhow::Error>(path)
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |panel, cx| {
                panel.transfer.exporting = false;
                let ok = result.is_ok_and(|path| {
                    if !platform::MOBILE {
                        return true;
                    }
                    let presented =
                        platform::invoke::<bool>("export-file", &json!({"path":path,"name":name}))
                            .unwrap_or(false);
                    if !presented {
                        let _ = fs::remove_file(path);
                    }
                    presented
                });
                if !ok {
                    panel.say(panel.t("无法导出备份", "Could not export backup"));
                } else if !platform::MOBILE {
                    panel.say(panel.t("备份已导出", "Backup exported"));
                }
                cx.notify();
            });
        })
        .detach();
        Ok(())
    }
}

pub(super) enum Batch {
    Delete(Vec<String>),
    Restore(Undo),
    Purge(Vec<String>),
    ResetLocal,
}

impl Panel {
    pub(super) fn apply_batch(&mut self, batch: Batch, cx: &mut Context<Self>) -> Result<()> {
        ensure!(!self.transfer.active(), "transfer in progress");
        let root = self.db.dir().to_owned();
        #[cfg(target_os = "macos")]
        self.finish_accepted_copies()?;
        let restoring = matches!(&batch, Batch::Restore(_));
        let resetting = matches!(&batch, Batch::ResetLocal);
        self.transfer.importing = true;
        self.transfer.maintenance = true;
        self.undo = None;
        let job = cx.background_spawn(async move {
            let mut db = Library::replica(&root)?;
            let mut undo = None;
            let mut cleaned = true;
            let n = match batch {
                Batch::Delete(ids) => {
                    let result = db.remove(&ids)?;
                    let count = result.count();
                    undo = Some(result);
                    count
                }
                Batch::Restore(token) => {
                    let count = token.count();
                    db.undo(token)?;
                    count
                }
                Batch::Purge(ids) => db.purge(ids)?,
                Batch::ResetLocal => {
                    let result = db.reset_local()?;
                    cleaned = result.cleaned;
                    result.records
                }
            };
            db.reload()?;
            Ok::<_, anyhow::Error>((db, undo, n, cleaned))
        });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |panel, cx| {
                panel.transfer.importing = false;
                panel.transfer.maintenance = false;
                match result {
                    Ok((db, undo, n, cleaned)) => {
                        let previous = std::mem::replace(&mut panel.db, db);
                        let rows = std::mem::take(&mut panel.rows);
                        cx.background_spawn(async move { drop((previous, rows)) })
                            .detach();
                        panel.undo = undo.map(|u| (u, Instant::now() + Duration::from_secs(9)));
                        panel.report = None;
                        panel.thumbs.clear();
                        panel.refresh(true);
                        if resetting {
                            panel.network.log.clear();
                            panel.network.last_sync = 0;
                            if !panel.editing_draft() {
                                panel.reset();
                            }
                            panel.say(if cleaned {
                                panel.t("本机数据库已重置", "Local database reset")
                            } else {
                                panel.t(
                                    "已重置，请使用整理数据库清理残留附件",
                                    "Reset finished. Optimize storage to clean up remaining files.",
                                )
                            });
                        } else if restoring {
                            panel.say(panel.t("已完成撤销", "Undo finished"));
                        } else {
                            panel.say(format!("{} · {n}", panel.t("已删除", "Deleted")));
                        }
                    }
                    Err(_) => panel.say(panel.t(
                        "无法更新历史记录，请检查存储和隐私设置",
                        "Check storage and privacy settings",
                    )),
                }
                cx.notify();
            });
        })
        .detach();
        Ok(())
    }
}

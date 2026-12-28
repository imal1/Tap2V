//! macOS pasteboard APIs belong on the main thread. WAL writes do not.
//! One ordered consumer holds a second connection, without a second search index.
use super::*;
use std::{
    path::Path,
    sync::mpsc::{self, Receiver, Sender, TryRecvError},
    thread::{self, JoinHandle},
};

const MAX_PENDING: usize = 256;
struct Job {
    clip: Capture,
    time: i64,
    bytes: usize,
}

struct Receipt {
    result: Result<Option<String>>,
    bytes: usize,
    #[cfg(feature = "qa")]
    steps: Vec<(&'static str, Instant)>,
}

pub(super) struct Writer {
    submit: Option<Sender<Job>>,
    results: Receiver<Receipt>,
    thread: Option<JoinHandle<()>>,
    pending: usize,
    bytes: usize,
}

impl Writer {
    pub(super) fn open(dir: &Path) -> Result<Self> {
        let db = Library::replica(dir)?;
        Self::start(db, || {})
    }

    // Hold the writer without locking SQLite. If the panel ever waits for a
    // receipt during a normal tick, it won't reach the second submission.
    #[cfg(any(test, feature = "qa"))]
    pub(super) fn stalled(dir: &Path) -> Result<(Writer, Sender<()>)> {
        let (release, gate) = mpsc::channel();
        let mut gate = Some(gate);
        let writer = Writer::start(Library::replica(dir)?, move || {
            if let Some(rx) = gate.take() {
                let _ = rx.recv_timeout(Duration::from_secs(10));
            }
        })?;
        Ok((writer, release))
    }

    fn start(mut db: Library, mut before_write: impl FnMut() + Send + 'static) -> Result<Self> {
        let (submit, jobs) = mpsc::channel::<Job>();
        let (done, results) = mpsc::channel();
        let thread = thread::Builder::new()
            .name("tap2v-capture".into())
            .spawn(move || {
                for job in jobs {
                    before_write();
                    // Library re-reads changed privacy settings inside the write transaction.
                    #[cfg(feature = "qa")]
                    let mut steps = Vec::with_capacity(5);
                    #[cfg(feature = "qa")]
                    let result = db.capture_observed(job.clip, job.time, |phase| {
                        if phase != "index" {
                            steps.push((phase, Instant::now()));
                        }
                    });
                    #[cfg(not(feature = "qa"))]
                    let result = db.capture(job.clip, job.time);
                    let _ = done.send(Receipt {
                        result,
                        bytes: job.bytes,
                        #[cfg(feature = "qa")]
                        steps,
                    });
                    platform::tap2v_wake();
                }
            })?;
        Ok(Self {
            submit: Some(submit),
            results,
            thread: Some(thread),
            pending: 0,
            bytes: 0,
        })
    }
    // Count submissions until their receipts are consumed. This bounds both
    // queues together, even if the UI is busy or the disk stops responding.
    fn push(&mut self, clip: Capture, time: i64) -> Result<()> {
        clip.validate()?;
        let bytes = clip.size();
        ensure!(
            self.pending < MAX_PENDING && bytes <= tap2v_core::MAX_CAPTURE - self.bytes,
            "clipboard write queue full"
        );
        self.submit
            .as_ref()
            .context("writer stopped")?
            .send(Job { clip, time, bytes })
            .map_err(|_| anyhow::anyhow!("clipboard writer stopped"))?;
        self.pending += 1;
        self.bytes += bytes;
        Ok(())
    }
    fn take(&mut self, wait: bool) -> Result<Option<Receipt>> {
        if self.pending == 0 {
            return Ok(None);
        }
        let receipt = if wait {
            self.results.recv().context("clipboard writer stopped")?
        } else {
            match self.results.try_recv() {
                Ok(receipt) => receipt,
                Err(TryRecvError::Empty) => return Ok(None),
                Err(TryRecvError::Disconnected) => anyhow::bail!("clipboard writer stopped"),
            }
        };
        self.bytes -= receipt.bytes;
        self.pending -= 1;
        Ok(Some(receipt))
    }
}

impl Drop for Writer {
    fn drop(&mut self) {
        self.submit.take();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Panel {
    pub(super) fn capturing(&self) -> bool {
        self.writer.as_ref().is_some_and(|w| w.pending > 0)
    }

    pub(super) fn send_capture(&mut self, data: Capture, time: i64) -> Result<bool> {
        if let Some(writer) = &mut self.writer {
            #[cfg(feature = "qa")]
            if let Some(b) = &mut self.bench {
                b.capture_step("decoded");
            }
            if self.db.guard.record_reason(&data, "", time).is_none() {
                writer.push(data, time)?;
            }
            return Ok(false);
        }
        // Keep monitoring available if this machine cannot start another thread.
        self.record_capture(data, time)
    }

    // Archive and deletion commands must see copies accepted before the
    // command. The transfer buffer can still hold items from a previous import
    // when a user confirms the next operation. New copies during the operation
    // go into the transfer buffer after its snapshot, as usual.
    pub(super) fn finish_accepted_copies(&mut self) -> Result<()> {
        self.collect_captures(true)?;
        while let Some((data, time)) = self.transfer.poll() {
            self.record_capture(data, time)?;
        }
        Ok(())
    }

    /// Drain already committed work. Only an explicit archive/database
    /// operation or a synchronous UI assertion asks to wait for prior copies.
    pub(super) fn collect_captures(&mut self, wait: bool) -> Result<bool> {
        let Some(writer) = &mut self.writer else {
            return Ok(false);
        };
        let mut ids = Vec::new();
        let mut failure = None;
        loop {
            let receipt = match writer.take(wait) {
                Ok(Some(r)) => r,
                Ok(None) => break,
                Err(e) => {
                    self.writer = None;
                    failure = Some(e);
                    break;
                }
            };
            #[cfg(feature = "qa")]
            if let Some(b) = &mut self.bench {
                for (phase, at) in receipt.steps {
                    b.capture_at(phase, at);
                }
            }
            match receipt.result {
                Ok(Some(id)) => ids.push(id),
                Ok(None) => (),
                Err(e) => failure = Some(e),
            }
        }
        let mut changed = false;
        if !ids.is_empty() {
            self.db.reload_if_needed()?;
            #[cfg(feature = "qa")]
            if let Some(b) = &mut self.bench {
                b.capture_step("index");
            }
            for id in &ids {
                self.capture_effects(id);
            }
            if let Some(id) = ids.pop() {
                self.update_capture_rows(id);
            }
            changed = true;
        }
        if let Some(e) = failure {
            return Err(e);
        }
        Ok(changed)
    }
}

#[cfg(test)]
mod tests {
    use super::{MAX_PENDING, Writer};
    use anyhow::Result;
    use tap2v_core::{Capture, Clause, Exclusion, Field, Library, Match, Privacy};
    use tempfile::tempdir;

    #[test]
    fn slow_storage_does_not_hold_up_next_capture_or_search() -> Result<()> {
        let dir = tempdir()?;
        let mut ui = Library::open(dir.path())?;
        ui.capture(Capture::text("saved"), 1)?;
        let (mut writer, release) = Writer::stalled(dir.path())?;
        writer.push(Capture::text("first"), 2)?;
        assert!(writer.take(false)?.is_none());
        writer.push(Capture::text("second"), 3)?;
        assert_eq!(ui.index.search(None, "save", 3)?[0].text, "saved");
        assert_eq!(ui.index.all().len(), 1);
        assert!(!ui.reload_if_needed()?);
        release.send(())?;
        let first = writer.take(true)?.unwrap().result?.unwrap();
        let second = writer.take(true)?.unwrap().result?.unwrap();
        assert_eq!((writer.pending, writer.bytes), (0, 0));
        assert!(ui.reload_if_needed()?);
        assert_eq!(ui.index.all()[0].id, second);
        assert_eq!(ui.index.all()[1].id, first);
        assert_eq!(ui.clip(&second)?, Capture::text("second"));
        Ok(())
    }

    #[test]
    fn recheck_exclusions_at_commit_after_queueing() -> Result<()> {
        let dir = tempdir()?;
        let mut ui = Library::open(dir.path())?;
        let (mut writer, release) = Writer::stalled(dir.path())?;
        writer.push(Capture::text("skip"), 10)?;
        writer.push(Capture::text("keep"), 11)?;
        let mut privacy = Privacy::default();
        privacy.exclusions.push(Exclusion {
            enabled: true,
            name: "private".into(),
            rule: Clause::new(Field::Text, Match::Equals, "skip"),
        });
        ui.set_privacy(&privacy)?;
        release.send(())?;
        assert!(writer.take(true)?.unwrap().result?.is_none());
        let saved = writer.take(true)?.unwrap().result?.unwrap();
        assert!(ui.reload_if_needed()?);
        assert_eq!(ui.index.all().len(), 1);
        assert_eq!(ui.clip(&saved)?, Capture::text("keep"));
        assert_eq!(ui.changes_since(0, 10)?.len(), 1);
        Ok(())
    }

    #[test]
    fn ordered_shutdown_drains_pending_writes_and_preserves_deduplication() -> Result<()> {
        let dir = tempdir()?;
        let mut writer = Writer::open(dir.path())?;
        for (idx, s) in ["a", "b", "a"].into_iter().enumerate() {
            writer.push(Capture::text(s), idx as i64 + 1)?;
        }
        drop(writer);
        let ui = Library::open(dir.path())?;
        let rows = ui.index.all();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].text, "a");
        assert_eq!(rows[0].copied_ms, 3);
        assert_eq!(rows[1].text, "b");
        Ok(())
    }

    #[test]
    fn backpressure_covers_both_accepted_jobs_and_unread_receipts() -> Result<()> {
        let dir = tempdir()?;
        let (mut writer, release) = Writer::stalled(dir.path())?;
        writer.bytes = tap2v_core::MAX_CAPTURE - 1;
        assert!(writer.push(Capture::text("ab"), 1).is_err());
        writer.bytes = 0;
        for i in 0..MAX_PENDING {
            writer.push(Capture::text("fixture"), i as i64)?;
        }
        assert!(writer.push(Capture::text("overflow"), 123).is_err());
        assert_eq!(writer.bytes, 7 * MAX_PENDING);
        release.send(())?;
        writer.take(true)?.unwrap().result?;
        writer.push(Capture::text("resumed"), 500)?;
        while let Some(r) = writer.take(true)? {
            r.result?;
        }
        assert_eq!((writer.pending, writer.bytes), (0, 0));
        Ok(())
    }
}

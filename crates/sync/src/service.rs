use super::*;
use std::{
    net::TcpListener,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, SyncSender},
    },
    thread,
};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Status {
    Listening,
    Connected,
    Retry,
    CloudReady,
    CloudError,
    CloudAccountChanged,
    CloudReset,
    Changed(usize),
    BindError,
}
#[derive(Clone)]
struct Events {
    send: SyncSender<Status>,
    wake: fn(),
}
impl Events {
    fn post(&self, status: Status) {
        if self.send.try_send(status).is_ok() {
            (self.wake)();
        }
    }
}
pub struct Service {
    stop: Arc<AtomicBool>,
    events: Receiver<Status>,
    threads: Vec<thread::JoinHandle<()>>,
}
impl Drop for Service {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        for task in self.threads.drain(..) {
            task.thread().unpark();
        }
    }
}
impl Service {
    /// Drive an already paired connection with exactly the same store and idle
    /// scheduling as the app. The QA caller supplies an isolated profile.
    #[cfg(feature = "qa")]
    pub fn connected(
        root: PathBuf,
        id: Identity,
        channel: Channel,
        trace: impl FnMut(usize, &'static str) + Send + 'static,
    ) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let (send, events) = mpsc::sync_channel(64);
        let worker = ContextData {
            root,
            id,
            stop: stop.clone(),
            tx: Events { send, wake: || {} },
        };
        let task = thread::spawn(move || worker.trace_session(channel, trace));
        Self {
            stop,
            events,
            threads: vec![task],
        }
    }

    #[cfg(feature = "qa")]
    pub fn wait(&self) -> Result<Status> {
        Ok(self.events.recv_timeout(Duration::from_secs(12))?)
    }

    pub fn poll(&self) -> Option<Status> {
        self.events.try_recv().ok()
    }
    pub fn start(
        root: PathBuf,
        id: Identity,
        settings: Settings,
        cloud_path: fn() -> Option<PathBuf>,
        cloud_allowed: fn() -> bool,
        wake: fn(),
    ) -> Self {
        Self::start_on(
            root,
            id,
            settings,
            cloud_path,
            cloud_allowed,
            wake,
            ([0, 0, 0, 0], PORT).into(),
        )
    }
    fn start_on(
        root: PathBuf,
        id: Identity,
        settings: Settings,
        cloud_path: fn() -> Option<PathBuf>,
        cloud_allowed: fn() -> bool,
        wake: fn(),
        address: std::net::SocketAddr,
    ) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let (send, events) = mpsc::sync_channel(64);
        let tx = Events { send, wake };
        let mut service = Self {
            stop: stop.clone(),
            events,
            threads: vec![],
        };
        if settings.lan {
            let server = ContextData {
                root: root.clone(),
                id: id.clone(),
                tx: tx.clone(),
                stop: stop.clone(),
            };
            for peer in settings.peers.iter().filter(|p| id.public < p.key).cloned() {
                let client = server.clone();
                service.threads.push(thread::spawn(move || {
                    while client.running() {
                        let stream =
                            TcpStream::connect_timeout(&peer.address, Duration::from_secs(2));
                        if let Ok(stream) = stream
                            && let Ok(channel) = Channel::connect(stream, &client.id, &peer)
                        {
                            client.session(channel);
                        }
                        client.tx.post(Status::Retry);
                        thread::park_timeout(Duration::from_secs(3));
                    }
                }));
            }
            service.threads.push(thread::spawn(move || {
                let clients = Arc::new(std::sync::Mutex::new(std::collections::HashSet::new()));
                let mut listener = None;
                while server.running() {
                    if listener.is_none() {
                        match TcpListener::bind(address) {
                            Ok(l) if l.set_nonblocking(true).is_ok() => {
                                listener = Some(l);
                                server.tx.post(Status::Listening);
                            }
                            _ => {
                                server.tx.post(Status::BindError);
                                thread::park_timeout(Duration::from_secs(2));
                                continue;
                            }
                        }
                    }
                    if let Some(l) = &listener
                        && let Ok((io, addr)) = l.accept()
                        && is_local(addr)
                        && !settings.peers.is_empty()
                        && let Ok(channel) = Channel::accept(io, &server.id, &settings.peers)
                    {
                        let key = channel.peer;
                        if !clients
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .insert(key)
                        {
                            continue;
                        }
                        let set = clients.clone();
                        let worker = server.clone();
                        thread::spawn(move || {
                            worker.session(channel);
                            set.lock().unwrap_or_else(|e| e.into_inner()).remove(&key);
                        });
                    }
                    thread::park_timeout(Duration::from_millis(100));
                }
            }));
        }
        if settings.cloud {
            service.threads.push(thread::spawn(move || {
                while !stop.load(Ordering::Acquire) {
                    let run = || -> Result<()> {
                        ensure!(cloud_allowed(), "cloud account unavailable");
                        let dir = cloud_path().context("unavailable container")?;
                        let mut db = Library::replica(&root)?;
                        let mut cloud = Cloud::new(dir.clone(), &cloud_key(&db)?)?;
                        let mut ready = false;
                        // Push immediately on a local commit. Remote directory
                        // traversal and iCloud downloads keep a separate clock.
                        let _changes = db.wake_on_commit();
                        let mut scan_due = std::time::Instant::now();
                        while !stop.load(Ordering::Acquire) {
                            let scan = !ready || std::time::Instant::now() >= scan_due;
                            if scan && ready {
                                ensure!(cloud_path().as_ref() == Some(&dir), "iCloud unavailable");
                            }
                            db.reload_if_needed()?;
                            let n = cloud.sync_while(&mut db, scan, || {
                                !stop.load(Ordering::Acquire) && cloud_allowed()
                            })?;
                            if scan {
                                scan_due = std::time::Instant::now() + Duration::from_secs(8);
                            }
                            if !ready {
                                tx.post(Status::CloudReady);
                                ready = true;
                            }
                            if n > 0 {
                                tx.post(Status::Changed(n));
                            }
                            // A full batch can have more local records waiting.
                            // Yield to other users of the storage between batches.
                            if n >= 16 {
                                thread::yield_now();
                            } else {
                                thread::park_timeout(
                                    scan_due.saturating_duration_since(std::time::Instant::now()),
                                );
                            }
                        }
                        Ok(())
                    };
                    if let Err(error) = run() {
                        if !cloud_allowed() {
                            tx.post(Status::CloudAccountChanged);
                            break;
                        }
                        tx.post(if error.is::<MissingCloudMarker>() {
                            Status::CloudReset
                        } else {
                            Status::CloudError
                        });
                        thread::park_timeout(Duration::from_secs(15));
                    }
                }
            }));
        }
        service
    }
}
#[derive(Clone)]
struct ContextData {
    root: PathBuf,
    id: Identity,
    tx: Events,
    stop: Arc<AtomicBool>,
}
impl ContextData {
    fn running(&self) -> bool {
        !self.stop.load(Ordering::Acquire)
    }
    fn session(&self, channel: Channel) {
        self.trace_session(channel, |_, _| {});
    }
    fn trace_session(&self, mut channel: Channel, trace: impl FnMut(usize, &'static str)) {
        if !self.running() {
            return;
        }
        let Ok(mut db) = Library::replica(&self.root) else {
            return;
        };
        let Ok(mut reader) = channel.reader() else {
            return;
        };
        // The reader keeps draining the socket during a simultaneous large
        // upload. A bounded queue prevents arbitrarily large receive backlogs.
        let (deliver, incoming) = mpsc::sync_channel(1);
        let worker = db.wake_on_commit();
        let Ok(task) = thread::Builder::new()
            .name("tap2v-peer-read".into())
            .spawn(move || {
                while let Ok(bytes) = reader.receive() {
                    if deliver.send(bytes).is_err() {
                        break;
                    }
                    worker.unpark();
                }
                drop(deliver);
                worker.unpark();
            })
        else {
            return;
        };
        let _ = self.replicate(&mut channel, &mut db, &incoming, trace);
        let _ = channel.io.shutdown(std::net::Shutdown::Both);
        drop(incoming);
        let _ = task.join();
    }

    fn replicate(
        &self,
        channel: &mut Channel,
        db: &mut Library,
        incoming: &Receiver<Vec<u8>>,
        mut trace: impl FnMut(usize, &'static str),
    ) -> Result<()> {
        use std::time::Instant;
        let peer = format!("lan:{}", B64.encode(channel.peer));
        let mut pending: Option<(i64, Instant)> = None;
        let mut active = Instant::now();
        let mut delivered = 0;
        trace(delivered, "open");
        self.tx.post(Status::Connected);
        while self.running() {
            trace(delivered, "scheduled");
            match incoming.try_recv() {
                Ok(bytes) => {
                    let n = match bytes.as_slice() {
                        [] => 0, // Liveness heartbeat. No history or reply needed.
                        b"ok" => {
                            let (seq, _) = pending.take().context("unexpected acknowledgement")?;
                            ensure!(self.running(), "stopped");
                            db.acknowledge(&peer, seq)?;
                            trace(delivered, "cursor");
                            1
                        }
                        _ => {
                            let change: Change = serde_json::from_slice(&bytes)?;
                            ensure!(self.running(), "stopped");
                            let n = db.merge_observed(Some(&peer), &[change], &mut |phase| {
                                trace(delivered, phase)
                            })?;
                            // The reply is only emitted after SQLite has committed.
                            channel.send(b"ok")?;
                            active = Instant::now();
                            trace(delivered, "ack");
                            n
                        }
                    };
                    if n > 0 {
                        delivered += n;
                        self.tx.post(Status::Changed(n));
                    }
                }
                Err(mpsc::TryRecvError::Disconnected) => break,
                Err(mpsc::TryRecvError::Empty) => {}
            }
            // One outstanding record in each direction. A later local edit can
            // change the sequence number, so acknowledge only the sent snapshot.
            if let Some((_, since)) = pending {
                ensure!(
                    since.elapsed() < Duration::from_secs(15),
                    "missing acknowledgement"
                );
            } else if let Some((seq, record)) = db.next_for_sync(&peer)? {
                let bytes = serde_json::to_vec(&record)?;
                trace(delivered, "encode");
                ensure!(self.running(), "stopped");
                channel.send(&bytes)?;
                active = Instant::now();
                pending = Some((seq, active));
                trace(delivered, "send");
            }
            if active.elapsed() >= Duration::from_secs(1) {
                channel.send(&[])?;
                active = Instant::now();
            }
            // Either a database commit or an authenticated incoming message
            // wakes this worker. Periodic checks also pick up other processes
            // such as the iOS share extension.
            trace(delivered, "idle");
            thread::park_timeout(Duration::from_millis(10));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;
    use tap2v_core::{Capture, Content};
    static WAKE: AtomicUsize = AtomicUsize::new(0);
    fn wake() {
        WAKE.fetch_add(1, Ordering::Release);
    }
    fn wait(service: &Service, mut accepts: impl FnMut(Status) -> bool) -> Result<()> {
        let end = std::time::Instant::now() + Duration::from_secs(12);
        let mut states = Vec::new();
        while std::time::Instant::now() < end {
            if let Some(s) = service.poll() {
                states.push(s);
                if accepts(s) {
                    return Ok(());
                }
            }
            thread::sleep(Duration::from_millis(2));
        }
        anyhow::bail!("sync status timeout after {states:?}")
    }
    #[test]
    fn local_change_wakes_cloud_worker_and_downloads_are_not_echoed() -> Result<()> {
        static CONTAINER: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
        let dir = tempfile::tempdir()?;
        let local = tempfile::tempdir()?;
        let remote = tempfile::tempdir()?;
        CONTAINER.set(dir.path().into()).unwrap();
        let mut publisher = Library::open(local.path())?;
        let key = cloud_key(&publisher)?;
        let mut other = Library::open(remote.path())?;
        let mut receiving = Cloud::new(dir.path().into(), &key)?;
        let service = Service::start(
            local.path().into(),
            Identity::create()?,
            Settings {
                cloud: true,
                lan: false,
                peers: vec![],
            },
            || CONTAINER.get().cloned(),
            || true,
            || {},
        );
        wait(&service, |s| s == Status::CloudReady)?;
        let id = publisher
            .capture(Capture::text("cloud fixture"), 1)?
            .unwrap();
        ensure!(service.events.recv_timeout(Duration::from_secs(2))? == Status::Changed(1));
        ensure!(receiving.sync(&mut other)? == 1);
        ensure!(other.clip(&id)?.label() == "cloud fixture");
        ensure!(
            !dir.path()
                .join(other.device())
                .join(format!("{id}.tv"))
                .exists()
        );
        publisher.remove(std::slice::from_ref(&id))?;
        ensure!(service.events.recv_timeout(Duration::from_secs(2))? == Status::Changed(1));
        ensure!(receiving.sync(&mut other)? == 1);
        ensure!(other.clip(&id).is_err());
        for i in 0..37 {
            publisher.capture(Capture::text(format!("batch {i}")), 10 + i)?;
        }
        let end = std::time::Instant::now() + Duration::from_secs(4);
        let mut published = 0;
        while published < 37 {
            let s = service
                .events
                .recv_timeout(end.saturating_duration_since(std::time::Instant::now()))?;
            if let Status::Changed(n) = s {
                published += n;
            }
        }
        ensure!(receiving.sync(&mut other)? == 37);
        ensure!(other.index.all().len() == 37);
        Ok(())
    }

    #[test]
    fn services_notify_foreground_retry_offline_and_replicate_both_directions() -> Result<()> {
        let a = tempfile::tempdir()?;
        let b = tempfile::tempdir()?;
        let mut from = Library::open(a.path())?;
        let mut to = Library::open(b.path())?;
        let (mut left, mut right) = (Identity::create()?, Identity::create()?);
        if left.public > right.public {
            std::mem::swap(&mut left, &mut right);
        }
        let local = SocketAddr::from(([127, 0, 0, 1], 0));
        let address = TcpListener::bind(local)?.local_addr()?;
        let options = |key| Settings {
            lan: true,
            cloud: false,
            peers: vec![Peer { key, address }],
        };
        let reverse = options(left.public);
        let client = Service::start_on(
            a.path().into(),
            left,
            options(right.public),
            || None,
            || false,
            wake,
            local,
        );
        wait(&client, |s| s == Status::Retry).context("offline")?;
        let clip = Capture::text("offline queued");
        let id = from.capture(clip.clone(), 100)?.unwrap();
        let before = WAKE.load(Ordering::Acquire);
        let server = Service::start_on(
            b.path().into(),
            right,
            reverse,
            || None,
            || false,
            wake,
            address,
        );
        wait(&server, |s| matches!(s, Status::Changed(_))).context("initial sync")?;
        ensure!(WAKE.load(Ordering::Acquire) > before);
        ensure!(to.reload_if_needed()? && to.clip(&id)? == clip);
        let undo = to.remove(std::slice::from_ref(&id))?;
        wait(&client, |s| {
            matches!(s, Status::Changed(_))
                && from.read(&id).is_ok_and(|c| c.content == Content::Deleted)
        })
        .context("deletion")?;
        ensure!(from.reload_if_needed()? && from.index.all().is_empty());
        to.undo(undo)?;
        wait(&client, |s| {
            matches!(s, Status::Changed(_)) && from.clip(&id).is_ok_and(|c| c == clip)
        })
        .context("undo")?;
        ensure!(from.reload_if_needed()? && from.index.all().len() == 1);
        drop(client);
        drop(server);
        Ok(())
    }
}

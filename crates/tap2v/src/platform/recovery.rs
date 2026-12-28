//! Opt-in crash recovery for this login session only. No login items are created.
//! The monitor observes only its own parent, never opens a pasteboard or history,
//! and cannot restart a clean exit, logout, user force-quit or disabled session.
use anyhow::{Context as _, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    cell::RefCell,
    env,
    fs::{File, OpenOptions},
    io::{Read, Seek, Write},
    os::unix::{
        fs::{MetadataExt, OpenOptionsExt},
        io::{AsRawFd, FromRawFd, OwnedFd},
    },
    path::Path,
    process::{Child, Command, Stdio},
};
use tap2v_core::{now_ms, random_id};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub(crate) enum Notice {
    Suggest,
    Frequent,
    Memory,
    Disk,
    Unavailable,
}

#[derive(Default, Serialize, Deserialize)]
struct State {
    enabled: bool,
    quiet: bool,
    session: Option<String>,
    crashes: Vec<i64>,
    paused: Option<Notice>,
}
impl State {
    fn crash(&mut self, now: i64, memory: bool, disk: bool) -> bool {
        self.session = None;
        self.crashes
            .retain(|t| (0..3_600_000).contains(&now.saturating_sub(*t)));
        self.crashes.push(now);
        let rapid = self
            .crashes
            .iter()
            .filter(|&&t| now.saturating_sub(t) < 300_000)
            .count();
        self.paused = if memory {
            Some(Notice::Memory)
        } else if disk {
            Some(Notice::Disk)
        } else if rapid >= 3 || self.crashes.len() >= 5 {
            Some(Notice::Frequent)
        } else {
            None
        };
        self.enabled &= self.paused.is_none();
        self.enabled
    }
}

struct Slot {
    file: File,
    state: State,
}
impl Slot {
    fn lock(root: &Path) -> Result<Self> {
        let mut file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(root.join("recovery.json"))?;
        let meta = file.metadata()?;
        ensure!(
            meta.is_file() && meta.nlink() == 1 && meta.len() < 4096,
            "invalid recovery file"
        );
        file.try_lock()?;
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes)?;
        // A truncated update must never enable recovery by accident.
        let state = serde_json::from_slice(&bytes).unwrap_or_default();
        Ok(Self { file, state })
    }
    fn store(&mut self) -> Result<()> {
        let data = serde_json::to_vec(&self.state)?;
        self.file.rewind()?;
        self.file.set_len(0)?;
        self.file.write_all(&data)?;
        Ok(())
    }
}
impl Drop for Slot {
    fn drop(&mut self) {
        // A concurrent spawn can briefly hold another descriptor for the
        // same open file. End the session lock here, not at the last close.
        let _ = self.file.unlock();
    }
}

struct Session {
    root: std::path::PathBuf,
    slot: Slot,
    notice: Option<Notice>,
    child: Option<Child>,
}
thread_local! {
    static SESSION:RefCell<Option<Session>>=const { RefCell::new(None) };
}

impl Session {
    fn begin(root: &Path) -> Result<Self> {
        let mut slot = Slot::lock(root)?;
        let previous = slot.state.session.take().is_some();
        let mut notice = slot.state.paused.take();
        if previous && !slot.state.enabled && !slot.state.quiet && notice.is_none() {
            notice = Some(Notice::Suggest);
        }
        slot.state.session = Some(random_id()?);
        let mut this = Self {
            root: root.to_owned(),
            slot,
            notice,
            child: None,
        };
        if this.slot.state.enabled && this.arm().is_err() {
            this.slot.state.enabled = false;
            this.notice = Some(Notice::Unavailable);
        }
        this.slot.store()?;
        Ok(this)
    }
    fn arm(&mut self) -> Result<()> {
        let id = self.slot.state.session.as_deref().context("no session")?;
        let mut child = Command::new(env::current_exe()?)
            .args(["--recovery-monitor", &std::process::id().to_string(), id])
            .env("TAP2V_HOME", &self.root)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let mut ready = [0u8];
        let mut pipe = child.stdout.take().context("no pipe")?;
        let mut poll = libc::pollfd {
            fd: pipe.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        if unsafe { libc::poll(&mut poll, 1, 2000) } != 1
            || pipe.read_exact(&mut ready).is_err()
            || ready != [1]
        {
            let _ = child.kill();
            let _ = child.wait();
            anyhow::bail!("could not start recovery");
        }
        self.child = Some(child);
        Ok(())
    }
    fn disarm(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        self.slot.state.enabled = false;
    }
    fn change(&mut self, key: &str) -> Result<()> {
        match key {
            "recover" if !self.slot.state.enabled => {
                self.arm()?;
                self.slot.state.enabled = true;
                self.slot.state.crashes.clear();
            }
            "recover" => self.disarm(),
            "recovery-quiet" => self.slot.state.quiet = true,
            "recovery-later" => {}
            _ => anyhow::bail!("unknown recovery setting"),
        }
        self.notice = None;
        if let Err(e) = self.slot.store() {
            self.disarm();
            self.notice = Some(Notice::Unavailable);
            return Err(e);
        }
        Ok(())
    }
    fn finish(&mut self) {
        // Keep the saved preference, but prevent this session from ever relaunching.
        self.slot.state.session = None;
        let _ = self.slot.store();
        self.disarm();
    }
}
impl Drop for Session {
    fn drop(&mut self) {
        self.disarm();
    }
}

pub(crate) fn start(root: &Path) {
    SESSION.with_borrow_mut(|s| *s = Session::begin(root).ok());
}
pub(crate) fn finish() {
    if let Some(mut session) = SESSION.take() {
        session.finish();
    }
}
pub(crate) fn status() -> Option<(bool, Option<Notice>)> {
    SESSION.with_borrow(|s| s.as_ref().map(|v| (v.slot.state.enabled, v.notice)))
}
pub(crate) fn change(key: &str) -> Result<()> {
    SESSION.with_borrow_mut(|s| s.as_mut().context("no normal session")?.change(key))
}

fn watch(pid: libc::pid_t) -> Result<OwnedFd> {
    use libc::*;
    // One kernel event, no polling. The parent PID is checked again after
    // installing the one-shot event to rule out reparenting during setup.
    unsafe {
        let fd = kqueue();
        if fd < 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        let queue = OwnedFd::from_raw_fd(fd);
        let event = kevent {
            ident: pid as usize,
            filter: EVFILT_PROC,
            flags: EV_ADD | EV_ONESHOT,
            fflags: NOTE_EXIT | NOTE_EXIT_DETAIL | NOTE_EXITSTATUS,
            data: 0,
            udata: std::ptr::null_mut(),
        };
        if kevent(fd, &event, 1, std::ptr::null_mut(), 0, std::ptr::null()) < 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        Ok(queue)
    }
}
fn exit_status(queue: OwnedFd) -> Result<Option<bool>> {
    use libc::*;
    let mut event = std::mem::MaybeUninit::<kevent>::uninit();
    loop {
        let rc = unsafe {
            kevent(
                queue.as_raw_fd(),
                std::ptr::null(),
                0,
                event.as_mut_ptr(),
                1,
                std::ptr::null(),
            )
        };
        if rc == 1 {
            break;
        }
        let error = std::io::Error::last_os_error();
        if error.kind() != std::io::ErrorKind::Interrupted {
            return Err(error.into());
        }
    }
    let event = unsafe { event.assume_init() };
    ensure!(
        event.flags & EV_ERROR == 0 && event.fflags & NOTE_EXITSTATUS != 0,
        "missing exit status"
    );
    let code = event.data as i32;
    if event.data as u32 & NOTE_EXIT_MEMORY != 0 {
        return Ok(Some(true));
    }
    // Respect normal quits, logout and user termination, including SIGKILL.
    let crashed = (WIFEXITED(code) && WEXITSTATUS(code) != 0)
        || (WIFSIGNALED(code)
            && matches!(
                WTERMSIG(code),
                SIGSEGV | SIGILL | SIGBUS | SIGABRT | SIGFPE | SIGTRAP | SIGSYS
            ));
    Ok(crashed.then_some(false))
}
fn prepare_restart(root: &Path, id: &str, memory: bool) -> Result<bool> {
    let mut slot = Slot::lock(root)?;
    if !slot.state.enabled || slot.state.session.as_deref() != Some(id) {
        return Ok(false);
    }
    let mut volume = std::mem::MaybeUninit::<libc::statfs>::uninit();
    let disk = unsafe {
        ensure!(
            libc::fstatfs(slot.file.as_raw_fd(), volume.as_mut_ptr()) == 0,
            "unable to check disk"
        );
        let volume = volume.assume_init();
        volume.f_bavail.saturating_mul(volume.f_bsize as u64) < 128 * 1024 * 1024
    };
    let restart = slot.state.crash(now_ms(), memory, disk);
    slot.store()?;
    Ok(restart)
}

pub(crate) fn monitor(root: &Path, args: &[String]) -> Result<()> {
    ensure!(args.len() == 3, "missing recovery session");
    let parent = args[1].parse::<libc::pid_t>()?;
    ensure!(
        parent > 1 && parent == unsafe { libc::getppid() },
        "not the parent"
    );
    let queue = watch(parent)?;
    ensure!(parent == unsafe { libc::getppid() }, "parent exited");
    let executable = env::current_exe()?;
    let meta = executable.metadata()?;
    let mut output = std::io::stdout().lock();
    output.write_all(&[1])?;
    output.flush()?;
    drop(output);
    if let Some(memory) = exit_status(queue)?
        && prepare_restart(root, &args[2], memory)?
        && executable.metadata()?.ino() == meta.ino()
    {
        // Replace this monitor, keeping at most one live helper per session.
        use std::os::unix::process::CommandExt;
        return Err(Command::new(executable)
            .arg("--background")
            .stdout(Stdio::null())
            .exec()
            .into());
    }
    Ok(())
}

pub(crate) fn smoke(root: &Path) -> Result<()> {
    let mut session = Session::begin(root)?;
    ensure!(!session.slot.state.enabled && session.child.is_none());
    session.change("recover")?;
    ensure!(
        session
            .child
            .as_mut()
            .context("monitor")?
            .try_wait()?
            .is_none()
    );
    session.change("recover")?;
    ensure!(session.child.is_none() && !session.slot.state.enabled);
    session.finish();
    drop(session);
    ensure!(Slot::lock(root)?.state.session.is_none());
    println!("test recovery_register_and_stop_private_helper ... ok");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn throttles_repeated_crashes_and_low_resources() {
        let enabled = || State {
            enabled: true,
            ..Default::default()
        };
        let mut s = enabled();
        assert!(s.crash(1, false, false));
        assert!(s.crash(10_001, false, false));
        assert!(!s.crash(20_001, false, false));
        assert_eq!(s.paused, Some(Notice::Frequent));
        let mut s = enabled();
        for i in 0..4 {
            assert!(s.crash(400_000 * i, false, false));
        }
        assert!(!s.crash(1_600_000, false, false));
        let mut s = enabled();
        for i in 0..12 {
            assert!(s.crash(1_200_000 * i, false, false));
        }
        for (memory, disk, why) in [(true, false, Notice::Memory), (false, true, Notice::Disk)] {
            let mut s = enabled();
            assert!(!s.crash(42, memory, disk));
            assert_eq!(s.paused, Some(why));
            assert!(!s.enabled);
        }
    }
    #[test]
    fn only_current_opted_in_session_can_restart() -> Result<()> {
        let root = tempfile::tempdir()?;
        let session = Session::begin(root.path())?;
        let id = session.slot.state.session.clone().unwrap();
        assert!(session.child.is_none());
        assert!(Session::begin(root.path()).is_err());
        let inherited = session.slot.file.try_clone()?;
        drop(session);
        assert!(!prepare_restart(root.path(), &id, false)?);
        drop(inherited);
        let mut session = Session::begin(root.path())?;
        assert_eq!(session.notice, Some(Notice::Suggest));
        session.change("recovery-quiet")?;
        drop(session);
        let mut session = Session::begin(root.path())?;
        assert_eq!(session.notice, None);
        let next = session.slot.state.session.clone().unwrap();
        session.slot.state.enabled = true;
        session.slot.store()?;
        drop(session);
        assert!(!prepare_restart(root.path(), &id, false)?);
        assert!(prepare_restart(root.path(), &next, false)?);
        assert!(!prepare_restart(root.path(), &next, false)?);
        Ok(())
    }
    #[test]
    fn clean_exit_and_damaged_file_fail_closed() -> Result<()> {
        let root = tempfile::tempdir()?;
        let mut s = Session::begin(root.path())?;
        s.finish();
        drop(s);
        assert!(Session::begin(root.path())?.notice.is_none());
        std::fs::write(
            root.path().join("recovery.json"),
            r#"{"enabled":true,"session":"#,
        )?;
        let s = Session::begin(root.path())?;
        assert!(s.child.is_none());
        assert!(!s.slot.state.enabled);
        Ok(())
    }
    #[test]
    fn kernel_exit_filter_respects_user_termination() -> Result<()> {
        for (code, kill, expected) in [(0, false, None), (22, false, Some(false)), (0, true, None)]
        {
            // Only wait on a disposable child blocked on its private pipe.
            let mut p = Command::new("/bin/sh")
                .args(["-c", &format!("read x; exit {code}")])
                .stdin(Stdio::piped())
                .spawn()?;
            let q = watch(p.id() as i32)?;
            if kill {
                p.kill()?;
            } else {
                p.stdin.take().unwrap().write_all(b"ok\n")?;
            }
            p.wait()?;
            assert_eq!(exit_status(q)?, expected);
        }
        Ok(())
    }
}

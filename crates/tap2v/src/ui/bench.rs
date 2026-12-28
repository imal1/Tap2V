//! Diagnostics are compiled only with --features qa. Never use the general pasteboard here.
#[path = "../../../core/tests/fixtures/mixed.rs"]
mod mixed;
use super::*;
use std::sync::atomic::{AtomicBool, Ordering};
static COMPLETE: AtomicBool = AtomicBool::new(false);
#[cfg(not(target_os = "android"))]
pub(crate) fn complete() -> bool {
    COMPLETE.load(Ordering::Acquire)
}

const N: usize = 1000;
const TOTAL: usize = N * 4;

#[cfg(target_os = "macos")]
struct AppKitPeer(Option<std::process::Child>);

#[cfg(target_os = "macos")]
impl AppKitPeer {
    fn open() -> Result<Self> {
        use std::process::{Command, Stdio};
        // Called only on GPUI's main thread using a disposable profile.
        let name = unsafe { exercise::tv_qa_destination_name() };
        ensure!(!name.is_null(), "private destination is unavailable");
        let mut peer = Self(None);
        let name = unsafe { std::ffi::CStr::from_ptr(name) }.to_str()?;
        ensure!(name.starts_with("app.tap2v.qa."));
        peer.0 = Some(
            Command::new(concat!(env!("OUT_DIR"), "/tap2v-appkit-reader"))
                .args([name, "--stream", "1"])
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()?,
        );
        peer.request(0)?;
        Ok(peer)
    }

    fn request(&mut self, id: usize) -> Result<()> {
        use std::io::{Read, Write};
        use std::os::fd::AsRawFd;
        let child = self.0.as_mut().context("missing AppKit peer")?;
        let token = u32::try_from(id)?.to_le_bytes();
        child
            .stdin
            .as_mut()
            .context("missing peer input")?
            .write_all(&token)?;
        let stdout = child.stdout.as_mut().context("missing peer output")?;
        let mut poll = libc::pollfd {
            fd: stdout.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        // The child's only stdout write is an atomic four-byte acknowledgment.
        ensure!(
            unsafe { libc::poll(&mut poll, 1, 5_000) } == 1,
            "AppKit timeout at {id}"
        );
        let mut ack = [0; 4];
        if let Err(err) = stdout.read_exact(&mut ack) {
            let status = child.try_wait()?;
            return Err(err)
                .with_context(|| format!("AppKit rejected token {id}, status {status:?}"));
        }
        ensure!(token == ack, "unexpected AppKit acknowledgment at {id}");
        Ok(())
    }
}

#[cfg(target_os = "macos")]
impl Drop for AppKitPeer {
    fn drop(&mut self) {
        if let Some(child) = self.0.as_mut() {
            if matches!(child.try_wait(), Ok(None)) {
                let _ = child.kill();
            }
            let _ = child.wait();
        }
        unsafe { exercise::tv_qa_end_destination() };
    }
}

#[cfg(target_os = "android")]
static ANDROID_ROWS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
#[cfg(target_os = "android")]
pub(crate) fn android_args(mut args: Vec<String>) -> Vec<String> {
    if let Ok(rows @ (10_000 | 100_000)) = platform::invoke::<usize>("qa-rows", &json!({})) {
        ANDROID_ROWS.store(rows, Ordering::Release);
        args.push("--benchmark-ui".to_owned());
    }
    args
}
fn count() -> usize {
    #[cfg(target_os = "android")]
    if ANDROID_ROWS.load(Ordering::Acquire) == 100_000 {
        return 100_000;
    }
    if std::env::var("TAP2V_BENCH_SIZE").as_deref() == Ok("100000") {
        100_000
    } else {
        10_000
    }
}
pub(crate) fn seed(db: &mut Library) -> Result<()> {
    let t = now_ms();
    for i in db.index.all().len()..count() {
        let c = mixed::sample(i);
        db.capture(c, t - 1_000_000 + i as i64)?;
    }
    if platform::MOBILE {
        db.reload()?;
    }
    ensure!(db.index.all().len() == count(), "wrong benchmark fixture");
    Ok(())
}
// Keep Android's swap-chain callback independent of GPUI's CPU paint callback.
// Only sample IDs and monotonic timestamps cross this boundary.
#[cfg(target_os = "android")]
static COMMITS: std::sync::Mutex<Vec<(Instant, Option<f64>)>> = std::sync::Mutex::new(Vec::new());
#[cfg(target_os = "android")]
pub(crate) fn committed(id: usize) {
    let now = Instant::now();
    if let Ok(mut frames) = COMMITS.lock()
        && let Some((start, result)) = frames.get_mut(id)
        && result.is_none()
    {
        *result = Some(now.duration_since(*start).as_secs_f64() * 1000.);
    }
}
pub(super) struct Sample {
    #[cfg(target_os = "macos")]
    peer: Option<AppKitPeer>,
    results: [Vec<f64>; 4],
    // Keep end-to-end timings intact and expose the work completed before
    // requesting the GPUI paint pass, including the native clipboard write.
    before_frame: [Vec<f64>; 3],
    clipboard_write: Vec<f64>,
    clipboard_stages: std::collections::BTreeMap<&'static str, Vec<f64>>,
    #[cfg(target_os = "ios")]
    focus_first: bool,
    #[cfg(target_os = "ios")]
    keyboard_start: Option<Instant>,
    #[cfg(target_os = "ios")]
    keyboard_inset_ms: Option<f64>,
    started: Instant,
    pending: bool,
    paint: bool,
    id: usize,
    armed: bool,
    scene_only: bool,
    pub(super) readback: bool,
    #[cfg(target_os = "android")]
    settled: bool,
}
impl Sample {
    pub fn new() -> Self {
        let mode = std::env::var("TAP2V_BENCH_MODE").unwrap_or_default();
        let readback = (cfg!(all(target_os = "macos", feature = "metal-qa")) && mode == "metal")
            || (cfg!(all(target_os = "windows", feature = "d3d-qa")) && mode == "d3d");
        Self {
            #[cfg(target_os = "macos")]
            peer: None,
            results: Default::default(),
            before_frame: std::array::from_fn(|_| Vec::with_capacity(N)),
            clipboard_write: Vec::with_capacity(N),
            clipboard_stages: Default::default(),
            #[cfg(target_os = "ios")]
            focus_first: std::env::var("TAP2V_INPUT_CADENCE").as_deref() == Ok("focused"),
            #[cfg(target_os = "ios")]
            keyboard_start: None,
            #[cfg(target_os = "ios")]
            keyboard_inset_ms: None,
            started: Instant::now(),
            pending: false,
            paint: false,
            id: 0,
            armed: false,
            #[cfg(target_os = "android")]
            settled: platform::flag("qa-settled"),
            scene_only: readback || mode == "scene",
            readback,
        }
    }
    /// Monotonic offsets since the private clipboard write began. These timestamps
    /// never contain clipboard content and do not replace the end-to-end clock.
    pub(super) fn capture_step(&mut self, stage: &'static str) {
        self.capture_at(stage, Instant::now());
    }
    pub(super) fn capture_at(&mut self, stage: &'static str, at: Instant) {
        if self.pending && !self.paint && self.id / N == 1 {
            let t = at.duration_since(self.started).as_secs_f64() * 1000.;
            self.clipboard_stages
                .entry(stage)
                .or_insert_with(|| Vec::with_capacity(N))
                .push(t);
        }
    }
    fn await_frame(&mut self) -> Result<()> {
        self.before_frame[self.id / N].push(self.started.elapsed().as_secs_f64() * 1000.);
        self.paint = true;
        #[cfg(target_os = "android")]
        {
            let mut frames = COMMITS.lock().unwrap();
            if self.id == 0 {
                frames.clear();
            }
            ensure!(frames.len() == self.id, "out of order frame");
            frames.push((self.started, None));
        }
        Ok(())
    }
    pub fn paint_id(&self) -> Option<usize> {
        (self.pending && self.paint).then_some(self.id)
    }
    pub fn finish(&mut self, token: usize) {
        if token == self.id && self.pending {
            self.results[self.id / N].push(self.started.elapsed().as_secs_f64() * 1000.);
            self.id += 1;
            self.pending = false;
            self.paint = false;
        }
    }
    fn output(&self) -> Result<()> {
        #[cfg(target_os = "macos")]
        let external = self.peer.is_some();
        #[cfg(not(target_os = "macos"))]
        let external = false;
        let names = [
            if cfg!(target_os = "macos") {
                "Carbon 唤起隐藏面板"
            } else {
                if platform::MOBILE {
                    "前台面板刷新"
                } else {
                    "窗口唤起事件"
                }
            },
            if external {
                "独立 AppKit 进程写入私有剪贴板"
            } else if cfg!(target_os = "android") {
                "进程内 ClipData 写入"
            } else {
                "私有剪贴板写入"
            },
            "搜索输入",
            if external {
                "选中至独立 NSTextView 插入并确认"
            } else if cfg!(target_os = "macos") {
                "选中至 Cmd+V 事件准备完成"
            } else {
                if cfg!(target_os = "android") {
                    "选中至写入进程内 ClipData"
                } else {
                    "选中至写入私有剪贴板"
                }
            },
        ];
        let summarize = |i: usize, t: &[f64], target: &str| {
            let mut times = t.to_vec();
            times.sort_by(f64::total_cmp);
            let q = |v: usize| (times[(v * times.len()).div_ceil(N) - 1] * 1000.).round() / 1000.;
            let boundary = match (i, self.scene_only) {
                (3, _) => " ",
                (_, true) if self.readback && cfg!(target_os = "windows") => {
                    " → D3D11 离屏像素回读"
                }
                (_, true) if self.readback => " → Metal 离屏像素回读",
                (_, true) => " → GPUI 场景生成",
                _ => target,
            };
            json!({"name":format!("{} · {}{}",count(),names[i],boundary.trim_end()),"mode":if self.readback{if cfg!(target_os="windows"){"d3d"}else{"metal"}}else if self.scene_only{"scene"}else{"window"},"n":t.len(),"p50":q(500),"p95":q(950),"p99":q(990),
                "max":q(1000),"over":times.iter().filter(|x|**x>30.).count(),"samples":t})
        };
        let summary: Vec<_> = self
            .results
            .iter()
            .enumerate()
            .filter(|(_, t)| !t.is_empty())
            .map(|(i, t)| {
                let mut row = summarize(i, t, " → GPUI 帧提交");
                if external {
                    row["appkit_peer"] = json!(true);
                }
                if let Some(times) = self.before_frame.get(i) {
                    row["before_frame_ms"] = json!(times);
                }
                if i == 1 {
                    row["native_write_ms"] = json!(self.clipboard_write);
                    if platform::MOBILE {
                        row["capture_offsets_ms"] = json!(self.clipboard_stages);
                    } else if cfg!(target_os = "macos") {
                        row["mac_capture_offsets_ms"] = json!(self.clipboard_stages);
                    }
                }
                #[cfg(target_os = "ios")]
                {
                    row["cadence"] = json!(if self.focus_first { "focused" } else { "burst" });
                    if i == 2 {
                        row["keyboard_inset_ms"] = json!(self.keyboard_inset_ms);
                    }
                }
                row
            })
            .collect();
        #[cfg(target_os = "android")]
        let summary = {
            let mut summary = summary;
            let frames = COMMITS.lock().unwrap();
            for (i, group) in frames.chunks(N).enumerate() {
                let samples = group.iter().filter_map(|(_, v)| *v).collect::<Vec<_>>();
                if !samples.is_empty() {
                    summary.push(summarize(i, &samples, " → Android 帧提交回调"));
                }
            }
            for row in &mut summary {
                row["cadence"] = json!(if self.settled { "settled" } else { "burst" });
            }
            summary
        };
        if platform::MOBILE {
            #[cfg(target_os = "android")]
            let home = PathBuf::from(platform::invoke::<String>("qa-home", &json!({}))?);
            #[cfg(not(target_os = "android"))]
            let home = std::env::temp_dir();
            let partial = home.join("qa-result.tmp");
            std::fs::write(&partial, serde_json::to_vec(&summary)?)?;
            std::fs::rename(partial, home.join("qa-result.json"))?;
        } else {
            println!("{}", serde_json::to_string(&summary)?);
        }
        Ok(())
    }
}
impl Panel {
    pub(super) fn prepare_mobile_bench(&mut self, cx: &mut Context<Self>) {
        self.bench = None;
        let dir = self.db.dir().to_owned();
        self.say(format!("Preparing {} QA rows", count()));
        let task = cx.background_spawn(async move {
            let mut db = Library::replica(&dir)?;
            seed(&mut db)?;
            Ok::<_, anyhow::Error>(db)
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |p, cx| {
                match result {
                    Ok(db) => {
                        p.db = db;
                        p.reset();
                        p.bench = Some(Sample::new());
                    }
                    Err(_) => p.say("QA fixture error"),
                }
                cx.notify();
            });
        })
        .detach();
    }
    pub(super) fn run_bench(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        // Keep Sample attached during desktop scan so the real clipboard and
        // SQLite paths can record offsets on the same clock as the UI frame.
        #[cfg(target_os = "macos")]
        let captured = if self
            .bench
            .as_ref()
            .is_some_and(|b| b.pending && !b.paint && b.id / N == 1)
        {
            let waiting = self.capturing();
            let b = self.bench.as_mut().expect("capture sample");
            if b.started.elapsed() > Duration::from_secs(8) {
                Err(anyhow::anyhow!("private clipboard write timed out"))
            } else {
                let result = if waiting {
                    self.collect_captures(false)
                } else {
                    b.capture_step("scan");
                    self.scan()
                };
                if matches!(result, Ok(false)) && self.capturing() {
                    return;
                }
                result
            }
        } else {
            Ok(true)
        };
        #[cfg(not(target_os = "macos"))]
        let captured: Result<bool> = Ok(true);
        let Some(mut sample) = self.bench.take() else {
            return;
        };
        match captured.and_then(|ok| {
            ensure!(ok, "missed private clipboard capture");
            self.step_bench(&mut sample, w, cx)
        }) {
            Ok(()) if sample.id < TOTAL => {
                if sample.scene_only && sample.paint_id().is_some() {
                    // Trigger drawing without relying on display refresh. The readback
                    // variant additionally requires a full offscreen texture readback.
                    w.defer(cx, |w, cx| {
                        w.draw(cx).clear(cx);
                    });
                }
                self.bench = Some(sample);
                return;
            }
            Ok(()) => COMPLETE.store(true, Ordering::Release),
            Err(e) => eprintln!("Benchmark stopped after {} samples: {e}", sample.id),
        }
        if sample.output().is_err() {
            COMPLETE.store(false, Ordering::Release);
        }
        // Restore the initial private board before native shutdown releases it.
        drop(sample);
        if self.demo && platform::MOBILE {
            let _ = std::fs::remove_dir_all(self.db.dir());
        }
        platform::action("shutdown");
        cx.quit();
    }
    fn step_bench(
        &mut self,
        sample: &mut Sample,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        ensure!(self.demo, "requires a disposable profile");
        if !sample.armed {
            if sample.started.elapsed() < Duration::from_millis(500) {
                return Ok(());
            }
            if !sample.scene_only && !w.is_visible() {
                ensure!(
                    sample.started.elapsed() < Duration::from_secs(3),
                    "window occluded, a visible desktop is required"
                );
                return Ok(());
            }
            #[cfg(target_os = "macos")]
            if std::env::var("TAP2V_BENCH_APPKIT").as_deref() == Ok("1") {
                ensure!(sample.readback, "AppKit probe requires Metal readback");
                sample.peer = Some(AppKitPeer::open()?);
                self.last = platform::generation();
            }
            sample.armed = true;
            self.prefs.reset = 0;
        }
        let id = sample.id;
        #[cfg(target_os = "android")]
        if sample.settled && !sample.pending && (1..=N * 3).contains(&id) {
            let frames = COMMITS.lock().unwrap();
            let (started, finish) = frames.get(id - 1).context("missing frame token")?;
            if finish.is_none() {
                ensure!(
                    started.elapsed() < Duration::from_secs(5),
                    "commit timed out"
                );
                return Ok(());
            }
        }
        // The default iOS run includes first-responder startup. The optional
        // focused run first requests the software keyboard as a tap would.
        // Report the first nonzero IME inset separately in both modes.
        #[cfg(target_os = "ios")]
        if let Some(start) = sample.keyboard_start
            && sample.keyboard_inset_ms.is_none()
        {
            if w.insets().ime.bottom > px(0.) {
                sample.keyboard_inset_ms = Some(start.elapsed().as_secs_f64() * 1000.);
            } else if sample.focus_first {
                ensure!(
                    start.elapsed() < Duration::from_secs(5),
                    "keyboard inset missing"
                );
                return Ok(());
            }
        }
        if sample.pending {
            ensure!(
                sample.started.elapsed() < Duration::from_secs(5),
                "frame timeout, visible={}",
                w.is_visible()
            );
            if sample.paint && sample.started.elapsed() > Duration::from_millis(100) {
                w.refresh();
            }
            if !sample.paint {
                if id / N == 0 {
                    ensure!(
                        platform::flag("visible"),
                        "activation did not show the panel"
                    );
                }
                if id / N == 1 {
                    if platform::MOBILE {
                        ensure!(
                            self.rows
                                .first()
                                .is_some_and(|r| r.text.starts_with(&format!("fixture {id:07}"))),
                            "missing mobile fixture"
                        );
                    } else {
                        #[cfg(not(target_os = "macos"))]
                        ensure!(self.scan()?, "missed private clipboard capture");
                        #[cfg(target_os = "macos")]
                        if sample.peer.is_some() {
                            ensure!(
                                self.rows
                                    .first()
                                    .is_some_and(|r| r.text
                                        == format!("fixture {id:07}{}", "x".repeat(1009))),
                                "wrong AppKit fixture"
                            );
                        }
                    }
                }
                sample.await_frame()?;
                cx.notify();
            }
            return Ok(());
        }
        if id.is_multiple_of(N) {
            eprintln!("UI stage {} / 4", id / N + 1);
            #[cfg(target_os = "ios")]
            if id == 2 * N {
                if sample.keyboard_start.is_none() {
                    self.reset();
                    sample.keyboard_start = Some(Instant::now());
                    if sample.focus_first {
                        self.typing = true;
                        w.focus(&self.focus, cx);
                        w.request_virtual_keyboard();
                        cx.notify();
                        return Ok(());
                    }
                }
            } else {
                self.reset();
            }
            #[cfg(not(target_os = "ios"))]
            self.reset();
        }
        sample.pending = true;
        match id / N {
            0 => {
                #[cfg(target_os = "macos")]
                {
                    platform::action("hide");
                    ensure!(!platform::flag("visible"), "panel did not hide");
                    sample.started = Instant::now();
                    ensure!(platform::flag("test-activation"), "Carbon event rejected");
                }
                #[cfg(not(target_os = "macos"))]
                {
                    sample.started = Instant::now();
                    platform::post("show");
                }
            }
            1 => {
                let c = Capture::text(format!("fixture {id:07}{}", "x".repeat(1009)));
                sample.started = Instant::now();
                #[cfg(target_os = "macos")]
                let generation = if let Some(peer) = &mut sample.peer {
                    peer.request(id)?;
                    platform::generation()
                } else {
                    self.native.write(&c)?
                };
                #[cfg(not(target_os = "macos"))]
                let generation = self.native.write(&c)?;
                sample
                    .clipboard_write
                    .push(sample.started.elapsed().as_secs_f64() * 1000.);
                if platform::MOBILE {
                    let clip = self
                        .native
                        .read(generation)?
                        .context("missing mobile private clipboard")?;
                    sample.capture_step("read");
                    platform::post(format!("incoming:{}", serde_json::to_string(&clip)?));
                    sample.capture_step("post");
                }
            }
            2 => {
                let term = match id % 4 {
                    0 => "项目 release",
                    1 => "fixture 000",
                    2 => "example.org/1",
                    _ => "missing-needle",
                };
                self.editor.select_all();
                sample.started = Instant::now();
                self.replace_text_in_range(None, term, w, cx);
                sample.await_frame()?;
            }
            _ => {
                sample.started = Instant::now();
                self.select(id % 9, false, false);
                let c = self.payload(PasteMode::Original)?;
                self.last = self.native.write(&c)?;
                #[cfg(target_os = "macos")]
                ensure!(
                    platform::flag("test-paste-events"),
                    "private event preparation failed"
                );
                #[cfg(target_os = "macos")]
                if let Some(peer) = &mut sample.peer {
                    peer.request(id)?;
                }
                sample.finish(id);
            }
        }
        Ok(())
    }
}

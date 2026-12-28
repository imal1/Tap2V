mod actions;
mod archive;
#[cfg(feature = "qa")]
pub(crate) mod bench;
#[cfg(target_os = "macos")]
mod capture_writer;
#[cfg(feature = "qa")]
mod exercise;
mod icons;
mod input;
mod markup;
mod pinned;
mod rich;
mod sheets;
mod sync;
mod text_tools;
mod view;
#[cfg(target_os = "macos")]
mod writing;

// Only panel activation, monitoring, last plain paste and clear are system-wide.
pub(crate) const GLOBAL_KEYS: usize = 4;

use crate::platform::{self, Native};
use anyhow::{Context as _, Result, ensure};
use gpui::{prelude::*, *};
use icons::{brand, icon};
use input::Editor;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};
use tap2v_core::{
    Capture, Clause, ClipboardProvider, Exclusion, Field, Filter, HotkeyProvider, Item, Kind,
    Library, List, Match, PasteMode, PasteTarget, Privacy, Summary, Undo, color_hex, compose,
    deep_link, item_from_link, now_ms,
};
use text_tools::{FindSession, TextTool};

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
enum View {
    List,
    Split,
    Grid,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
struct Prefs {
    zh: bool,
    theme: String,
    layout: View,
    placement: String,
    compact: bool,
    pinned: bool,
    paused: bool,
    plain: bool,
    vim: bool,
    sound: bool,
    quiet_focus: bool,
    dvorak: bool,
    bump: bool,
    interval: u64,
    #[cfg(target_os = "macos")]
    fast_display: bool,
    keep: i64,
    adaptive: bool,
    zoom: i8,
    monospaced: bool,
    status_icon: bool,
    reset: u8,
    keys: Vec<String>,
    quick: String,
    plain_key: String,
    fetch_titles: bool,
    direct_paste: bool,
    save_on_open: bool,
    tap_copy: bool,
    compact_keyboard: bool,
    group_files: bool,
    recognize_hex: bool,
}
impl Default for Prefs {
    fn default() -> Self {
        Self {
            zh: true,
            theme: "system".into(),
            layout: View::Split,
            placement: "remember".into(),
            compact: false,
            pinned: false,
            paused: false,
            plain: false,
            vim: false,
            sound: false,
            quiet_focus: false,
            dvorak: false,
            bump: true,
            adaptive: true,
            zoom: 0,
            monospaced: false,
            status_icon: true,
            interval: 4,
            #[cfg(target_os = "macos")]
            fast_display: true,
            keep: 0,
            reset: 1,
            keys: vec![if cfg!(target_os = "windows") {
                "ctrl-shift-v".into()
            } else {
                "cmd-shift-v".into()
            }],
            quick: if cfg!(target_os = "windows") {
                "ctrl".into()
            } else {
                "cmd".into()
            },
            plain_key: "alt".into(),
            fetch_titles: false,
            direct_paste: true,
            save_on_open: false,
            tap_copy: false,
            compact_keyboard: false,
            group_files: true,
            recognize_hex: true,
        }
    }
}

#[derive(Clone, Copy)]
struct Palette {
    dark: bool,
    bg: u32,
    pane: u32,
    card: u32,
    hover: u32,
    selected: u32,
    accent: u32,
    ink: u32,
    sub: u32,
    muted: u32,
    line: u32,
    good: u32,
    bad: u32,
}
impl Palette {
    fn new(dark: bool) -> Self {
        if dark {
            Self {
                dark,
                bg: 0x1d2026,
                pane: 0x21252d,
                card: 0x292e37,
                hover: 0x323944,
                selected: 0x283e68,
                accent: 0x8aafff,
                ink: 0xf4f5f7,
                sub: 0xb1bbcc,
                muted: 0x8e9aaf,
                line: 0x353b47,
                good: 0x51d3a0,
                bad: 0xff847f,
            }
        } else {
            Self {
                dark,
                bg: 0xffffff,
                pane: 0xf7f8fb,
                card: 0xffffff,
                hover: 0xeff2f7,
                selected: 0xe8efff,
                accent: 0x355fda,
                ink: 0x1b2335,
                sub: 0x576477,
                muted: 0x758196,
                line: 0xe4e8ef,
                good: 0x109a72,
                bad: 0xd84549,
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Form {
    NewText,
    Find,
    Body(String),
    Title(String),
    ListName(Option<String>),
    SmartName,
    Condition(Option<usize>),
    Rule(Option<usize>),
    RuleName(usize),
    Image(String),
    Hotkey(usize),
    Limit,
    Peer,
    CloudKey,
}
#[derive(Debug, Clone, PartialEq, Eq)]
enum Removal {
    #[cfg(target_os = "macos")]
    EnableDvorak,
    EnableCloud,
    Resync,
    Repair,
    ResetLocal,
    Selection(Vec<String>),
    Collection(String),
    History,
    All,
    Rule(usize),
}
#[derive(Debug, Clone, PartialEq, Eq)]
enum Sheet {
    Guide,
    Storage,
    Home,
    Preview,
    Actions,
    AddTo,
    Lists,
    Settings(u8),
    Edit(Form),
    Unsaved(Form, Box<Act>),
    Smart,
    Confirm(Removal),
    Inspector,
}
#[derive(Debug, Clone, PartialEq, Eq)]
enum Act {
    Text(TextTool),
    Zoom(i8),
    Show,
    Hide,
    Quit,
    Pause,
    Import,
    ExampleClips,
    ExampleLists,
    ClearBoard,
    Undo,
    Reset,
    SelectAll,
    ToggleSelection,
    Pin,
    Float,
    Compact,
    Layout(View),
    Tab(String),
    Open(Sheet),
    Back,
    Next(i32),
    Paste(PasteMode),
    Copy(PasteMode),
    LastPlain,
    New,
    Title,
    Body,
    Link,
    Share,
    Save,
    Reveal,
    Launch,
    Add(String),
    RemoveFrom,
    Delete,
    Confirm,
    DiscardDraft,
    SaveTextCopy,
    Follow(String),
    Submit,
    Edit(Form),
    NewSmart,
    EditSmart(String),
    SaveSmart,
    DropClause(usize),
    Any,
    Field,
    Op,
    Sensitive,
    BrowseRule,
    RuleValue(&'static str),
    Preset(Field, Match, &'static str),
    RuleFor(Field),
    ToggleRule(usize),
    Test,
    Change(&'static str),
    Rules(bool),
    Archive(bool),
    Maintain,
    Permission,
    #[cfg(target_os = "macos")]
    TargetAccess(String),
    Crop(usize, i32),
    ForgetPeer(usize),
    Sync,
    ResetSync,
    RetryIndex,
    ClearLog,
    CopyLog,
    Diagnostics(bool),
    CopyCode,
    CopyCloud,
    ReorderList(usize, i32),
    SortByTime(String),
    Inspect(usize),
    InspectCopy,
    InspectSave,
    InspectHex,
    InspectPlist,
}

// Display only. The native paste path revalidates the actual destination
// both before activation and just before sending the key events.
#[cfg(target_os = "macos")]
#[derive(Default, Deserialize, PartialEq, Eq)]
struct PasteScope {
    scoped: bool,
    full: bool,
    limited: bool,
    bundle: String,
    name: String,
    allowed: bool,
}

struct Thumbnail {
    source: std::sync::Weak<Summary>,
    image: Option<Arc<Image>>,
}

pub(crate) struct Panel {
    #[cfg(feature = "qa")]
    bench: Option<bench::Sample>,
    transfer: archive::Transfer,
    #[cfg(target_os = "macos")]
    writer: Option<capture_writer::Writer>,
    db: Library,
    native: Native,
    demo: bool,
    prefs: Prefs,
    privacy: Privacy,
    colors: Palette,
    focus: FocusHandle,
    editor: Editor,
    find: Option<Box<FindSession>>,
    original: Option<tap2v_core::ClipRevision>,
    typing: bool,
    query: String,
    sheet: Sheet,
    active: String,
    rows: Vec<Arc<Summary>>,
    selected: HashSet<String>,
    selecting: bool,
    at: usize,
    anchor: usize,
    scroll: UniformListScrollHandle,
    tabs_scroll: ScrollHandle,
    active_tab: Option<(usize, bool)>,
    columns: usize,
    narrow: bool,
    drag_origin: Option<Point<Pixels>>,
    notice: Option<(String, Instant)>,
    undo: Option<(Undo, Instant)>,
    retry: Option<(i64, u8)>,
    last: i64,
    pending_move: Option<(i64, String)>,
    last_scan: Instant,
    #[cfg(target_os = "macos")]
    first_paint_due: Option<Instant>,
    refresh_due: Instant,
    cleanup_due: Instant,
    changed: bool,
    draft: Option<List>,
    add_on_create: bool,
    condition: Clause,
    crop: [i32; 4],
    markup: markup::Markup,
    inspected: Option<Capture>,
    drop_armed: bool,
    inspect_at: usize,
    inspect_hex: bool,
    inspect_plist: Option<String>,
    thumbs: HashMap<String, Thumbnail>,

    login: bool,
    #[cfg(not(target_os = "macos"))]
    trusted: bool,
    #[cfg(target_os = "macos")]
    paste_scope: PasteScope,
    board_access: i32,
    hotkey: String,
    rich: Option<(Arc<Summary>, Option<Vec<rich::Span>>)>,
    report: Option<tap2v_core::StorageReport>,
    network: sync::Network,
}

pub(crate) fn samples(db: &mut Library) -> Result<()> {
    let time = now_ms();
    for (mins, app, content, title) in [
        (
            2880,
            "Safari",
            "https://www.rust-lang.org/learn",
            "Rust 语言学习资料",
        ),
        (
            1152,
            "备忘录",
            "周五前确认交互稿，准备中英文两套示例数据。",
            "本周清单",
        ),
        (240, "Xcode", "let selection = history.search(query);", ""),
        (
            140,
            "邮件",
            "在新版本发布前，和设计同事一起过一遍交互细节。",
            "",
        ),
        (
            81,
            "Safari",
            "https://developer.apple.com/design/",
            "Apple Design Resources",
        ),
        (46, "Figma", "#456BE9", "品牌蓝"),
        (25, "访达", "/tmp/Tap2V/交互规范.pdf", ""),
        (
            12,
            "Safari",
            "https://github.com/longbridge/gpui-fast",
            "GPUI Fast",
        ),
        (
            3,
            "备忘录",
            "今天的任务\n\n梳理本周的产品反馈，更新设计稿和交互说明，下午和开发同事一起确认细节。\n\n•  优化搜索体验\n•  补充快捷键说明\n•  检查浅色与深色模式",
            "迭代计划",
        ),
    ] {
        let mut c = Capture::text(content);
        if app == "访达" {
            c.items = vec![Item {
                files: vec![content.into()],
                ..Default::default()
            }];
        }
        c.app = app.into();
        c.source = format!("demo.{app}");
        if let Some(id) = db.capture(c, time - mins * 60_000)?
            && !title.is_empty()
        {
            db.edit(&id, Some(title.into()), None, None)?;
        }
    }
    let mut favorites = List::new("常用", 0, None)?;
    favorites.add(db.index.all().iter().take(3).map(|r| r.id.clone()))?;
    db.save_list(favorites)?;
    Ok(())
}

impl Panel {
    pub(crate) fn new(
        db: Library,
        demo: bool,
        loading: bool,
        args: &[String],
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut prefs: Prefs = db.get("preferences").ok().flatten().unwrap_or_default();
        if args.iter().any(|s| s == "--english") {
            prefs.zh = false;
        }
        if args.iter().any(|s| s == "--dark") {
            prefs.theme = "dark".into();
        }
        if args.iter().any(|s| s == "--grid") {
            prefs.layout = View::Grid;
        }
        prefs
            .keys
            .resize(if platform::MOBILE { 0 } else { 9 }, String::new());
        prefs.zoom = prefs.zoom.clamp(-3, 12);
        let privacy: Privacy = db.get("privacy").ok().flatten().unwrap_or_default();
        let focus = cx.focus_handle();
        w.focus(&focus, cx);
        // GPUI updates the window appearance independently of panel input and data.
        cx.observe_window_appearance(w, |panel, _, cx| {
            if panel.prefs.theme == "system" {
                cx.notify();
            }
        })
        .detach();
        let now = Instant::now();
        let network = sync::Network::load(&db, demo);
        #[cfg(target_os = "macos")]
        let writer = if !demo
            || args
                .iter()
                .any(|s| matches!(s.as_str(), "--benchmark-ui" | "--exercise-ui"))
        {
            // AppKit may terminate before dropping the Panel. Close the queue on
            // normal quit so already accepted clips are written in order.
            cx.on_app_quit(|panel, _| {
                panel.writer.take();
                std::future::ready(())
            })
            .detach();
            capture_writer::Writer::open(db.dir()).ok()
        } else {
            None
        };
        let mut panel = Self {
            #[cfg(feature = "qa")]
            bench: args
                .iter()
                .any(|a| a == "--benchmark-ui")
                .then(bench::Sample::new),
            transfer: Default::default(),
            #[cfg(target_os = "macos")]
            writer,
            db,
            native: Native {
                max_bytes: privacy.max_bytes,
            },
            demo,
            privacy,
            prefs,
            colors: Palette::new(false),
            focus,
            editor: Editor::default(),
            find: None,
            original: None,
            typing: false,
            query: String::new(),
            sheet: Sheet::Home,
            active: String::new(),
            rows: vec![],
            selected: HashSet::new(),
            selecting: false,
            at: 0,
            anchor: 0,
            scroll: UniformListScrollHandle::new(),
            tabs_scroll: ScrollHandle::new(),
            active_tab: None,
            columns: 1,
            narrow: false,
            drag_origin: None,
            notice: None,
            undo: None,
            retry: None,
            last: 0,
            pending_move: None,
            last_scan: now,
            #[cfg(target_os = "macos")]
            first_paint_due: None,
            refresh_due: now,
            cleanup_due: now,
            changed: false,
            draft: None,
            add_on_create: false,
            condition: Clause::new(Field::Text, Match::Contains, ""),
            crop: [0; 4],
            markup: markup::Markup::default(),
            inspected: None,
            drop_armed: false,
            inspect_at: 0,
            inspect_hex: false,
            inspect_plist: None,
            thumbs: HashMap::new(),
            login: false,
            #[cfg(not(target_os = "macos"))]
            trusted: false,
            #[cfg(target_os = "macos")]
            paste_scope: PasteScope::default(),
            board_access: -1,
            hotkey: String::new(),
            rich: None,
            report: None,
            network,
        };
        panel.refresh(true);
        if loading {
            panel.load_history(cx);
        }
        #[cfg(feature = "qa")]
        if platform::MOBILE && panel.bench.is_some() {
            panel.prepare_mobile_bench(cx);
        }
        let smoke = args.iter().any(|s| s == "--smoke-ui");
        let hidden = args.iter().any(|s| s == "--background");
        let detached = demo && args.iter().any(|s| s == "--pinned");
        #[cfg(feature = "qa")]
        let exercise = demo && args.iter().any(|s| s == "--exercise-ui");
        let launch = if args.iter().any(|s| s == "--settings") {
            Some(Sheet::Settings(0))
        } else {
            None
        };
        let weak = cx.weak_entity();
        let initialize = move |w: &mut Window, cx: &mut App| {
            let _ = weak.update(cx, |this, cx| {
                #[cfg(target_os = "macos")]
                if hidden && smoke {
                    assert!(!platform::flag("visible"), "background window flashed");
                }
                this.start(hidden);
                #[cfg(target_os = "macos")]
                if hidden && smoke {
                    assert!(platform::flag("test-hidden-panel"));
                }
                if let Some(s) = launch {
                    this.sheet = s;
                }
                if detached {
                    this.act(Act::Float, w, cx);
                }
                #[cfg(feature = "qa")]
                if exercise {
                    this.exercise(w, cx).expect("UI regression");
                }
                if smoke {
                    #[cfg(all(feature = "qa", target_os = "ios"))]
                    this.exercise_ios(w, cx).expect("iOS pasteboard regression");
                    #[cfg(any(
                        all(target_os = "macos", feature = "metal-qa"),
                        all(target_os = "windows", feature = "d3d-qa")
                    ))]
                    this.render_fixture(w, cx).expect("GPUI fixture");
                    println!("Tap2V panel ready · {} rows", this.rows.len());
                }
                w.focus(&this.focus, cx);
                cx.notify();
            });
        };
        // An ordered-out AppKit window need not receive a display callback.
        if cfg!(target_os = "macos") && hidden {
            w.defer(cx, initialize);
        } else {
            w.on_next_frame(initialize);
        }
        cx.spawn_in(w, async move |this, cx| {
            #[cfg(feature = "qa")]
            let mut batch_step = 0;
            loop {
                let frequency = if platform::MOBILE { 80 } else { 4 };
                #[cfg(feature = "qa")]
                let frequency = if platform::MOBILE && demo {
                    8
                } else {
                    frequency
                };
                platform::wait_or_event(
                    cx.background_executor()
                        .timer(Duration::from_millis(frequency)),
                )
                .await;
                // A pinned window also reads this entity. Resolve the window from
                // spawn_in, since looking up the entity can select that note instead.
                let Some(panel) = this.upgrade() else {
                    break;
                };
                if cx
                    .update(|w, app| {
                        panel.update(app, |this, cx| {
                            this.tick(w, cx);
                            #[cfg(feature = "qa")]
                            if this.bench.is_some() {
                                this.run_bench(w, cx);
                            }
                            #[cfg(feature = "qa")]
                            if exercise && now.elapsed() > Duration::from_millis(1500) {
                                let busy = this.transfer.buffering() || this.transfer.loading;
                                #[cfg(target_os = "macos")]
                                let busy = busy || this.capturing();
                                if busy && now.elapsed() < Duration::from_secs(10) {
                                    return;
                                }
                                assert!(!busy, "history not ready");
                                if batch_step < 4 {
                                    assert!(
                                        this.db.index.all().iter().any(|r| r.kind == Kind::Image),
                                        "missing restored image"
                                    );
                                    assert!(
                                        this.db
                                            .index
                                            .all()
                                            .iter()
                                            .any(|r| r.text == "captured during restore")
                                    );
                                    assert!(
                                        !this
                                            .db
                                            .index
                                            .all()
                                            .iter()
                                            .any(|r| r.text == "blocked during restore")
                                    );
                                }
                                if batch_step == 0 {
                                    println!(
                                        "test background_restore_buffers_and_filters_new_copies ... ok"
                                    );
                                }
                                if !this
                                    .exercise_batch(&mut batch_step, w, cx)
                                    .expect("background history updates")
                                {
                                    return;
                                }
                                assert!(platform::flag("note-visible"), "missing pinned window");
                                println!("test independent_pinned_window ... ok");
                                platform::action("shutdown");
                                cx.quit();
                            }
                            if smoke && now.elapsed() > Duration::from_millis(1100) {
                                #[cfg(target_os = "macos")]
                                if hidden {
                                    assert!(platform::flag("test-hidden-panel"));
                                    println!("test background_panel_stays_hidden ... ok");
                                }
                                platform::action("shutdown");
                                cx.quit();
                            }
                        })
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        panel
    }
    fn t(&self, zh: &'static str, en: &'static str) -> &'static str {
        if self.prefs.zh { zh } else { en }
    }
    #[cfg(target_os = "macos")]
    fn refresh_paste_scope(&mut self) -> bool {
        let scope = platform::invoke("paste-scope", &json!({})).unwrap_or_default();
        if self.paste_scope == scope {
            return false;
        }
        self.paste_scope = scope;
        true
    }
    fn multiline(&self) -> bool {
        matches!(self.sheet, Sheet::Edit(Form::NewText | Form::Body(_)))
    }
    fn say(&mut self, s: impl Into<String>) {
        self.notice = Some((s.into(), Instant::now() + Duration::from_secs(3)));
    }
    fn sync_native(&self, init: bool) -> Result<()> {
        let frame: Option<[i32; 4]> = if init && cfg!(target_os = "windows") {
            self.db.get("frame")?
        } else {
            None
        };
        let _: bool = platform::invoke(
            if init { "init" } else { "config" },
            &json!({
                "testing":self.demo,"zh":self.prefs.zh,"pinned":self.prefs.pinned,"placement":self.prefs.placement,"frame":frame,
                "paused":self.prefs.paused,"theme":self.prefs.theme,"status":self.prefs.status_icon,
                "quietFocus":self.prefs.quiet_focus,"dvorak":self.prefs.dvorak,
                "directory": if platform::MOBILE { Some(self.db.dir()) } else { None }
            }),
        )?;
        #[cfg(target_os = "macos")]
        let _: bool =
            platform::invoke("fast-display", &json!({"enabled": self.prefs.fast_display}))?;
        Ok(())
    }
    fn start(&mut self, hidden: bool) {
        if self.sync_native(true).is_err() {
            self.say(self.t("无法连接系统剪贴板", "Clipboard unavailable"));
            return;
        }
        if platform::MOBILE {
            return;
        }
        self.last = if self.prefs.save_on_open && !self.prefs.paused && !self.demo {
            -1
        } else {
            platform::generation()
        };
        self.login = platform::flag("login");
        #[cfg(not(target_os = "macos"))]
        {
            self.trusted = platform::flag("trusted");
        }
        #[cfg(target_os = "macos")]
        self.refresh_paste_scope();
        if cfg!(target_os = "macos") {
            self.board_access = platform::invoke("board-access", &json!({})).unwrap_or(-1);
        }
        self.hotkey = self.prefs.keys[0].clone();
        for (i, k) in self.prefs.keys.clone().iter().take(GLOBAL_KEYS).enumerate() {
            if k.is_empty() {
                continue;
            }
            if self.native.register(i as u32, k).is_err() {
                let backup = if cfg!(target_os = "windows") {
                    "ctrl-alt-v"
                } else {
                    "cmd-alt-v"
                };
                if i == 0 && self.native.register(0, backup).is_ok() {
                    self.hotkey = backup.into();
                    self.say(format!(
                        "{} {}",
                        self.t("快捷键已占用，暂用", "Shortcut in use. Using"),
                        backup
                    ));
                } else {
                    if i == 0 {
                        self.hotkey.clear();
                        self.prefs.status_icon = true;
                        let _ = self.sync_native(false);
                    }
                    self.say(self.t(
                        "快捷键已占用，请在设置中更换",
                        "Shortcut in use. Change it in Settings.",
                    ));
                }
            }
        }
        #[cfg(target_os = "macos")]
        if matches!(platform::recovery::status(), Some((_, Some(_)))) {
            self.sheet = Sheet::Settings(0);
            platform::action("show");
            return;
        }
        platform::action(if hidden { "hide" } else { "show" });
    }
    fn save_prefs(&self) -> Result<()> {
        self.db.set("preferences", &self.prefs)?;
        self.sync_native(false)
    }
    fn tick(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        #[cfg(all(feature = "qa", target_os = "macos"))]
        if !self.capturing()
            && let Some(b) = self.bench.as_mut()
        {
            b.capture_step("tick");
        }
        let now = Instant::now();
        // On a rapid hide/show AppKit may still be restarting the view's
        // display link. Wake it once if the first frame hasn't started drawing.
        #[cfg(target_os = "macos")]
        if self.first_paint_due.is_some_and(|due| due <= now) {
            self.first_paint_due = None;
            if w.is_visible() {
                w.on_next_frame(|_, _| {});
                platform::action("retry-display");
            }
        }
        #[cfg(target_os = "macos")]
        if self.multiline() && self.editor.tools.expired(now) {
            self.say(self.t("系统检查超时，请重试", "System check timed out. Try again."));
            cx.notify();
        }
        // A signal from the writer bypasses the scan timer. QA samples use
        // the same drain below in run_bench, with a per-frame stopwatch.
        #[cfg(target_os = "macos")]
        if self.capturing() {
            #[cfg(feature = "qa")]
            let drain = self.bench.is_none();
            #[cfg(not(feature = "qa"))]
            let drain = true;
            if drain {
                match self.collect_captures(false) {
                    Ok(true) => cx.notify(),
                    Err(_) => {
                        self.say(self.t(
                            "剪贴板写入或刷新失败",
                            "Could not save or refresh clipboard",
                        ));
                        cx.notify();
                    }
                    Ok(false) => {}
                }
            }
        }
        for n in 0..24 {
            let Some(event) = platform::pop() else { break };
            if n == 23 {
                platform::tap2v_wake();
            }
            if event == "foreground" {
                // A share extension can commit while the UI process is suspended.
                // Refresh the index on this tick even when auto-import is disabled.
                self.refresh_due = now;
                if platform::MOBILE
                    && !self.demo
                    && self.prefs.save_on_open
                    && !self.prefs.paused
                    && platform::flag("visible")
                    && let Ok(Some(header)) = self.native.header()
                    && !header.types.is_empty()
                    && self.db.guard.header_reason(&header).is_none()
                {
                    let _: Result<bool> =
                        platform::invoke("import-active", &json!({"generation":header.generation}));
                }
                continue;
            }
            if platform::MOBILE
                && let Some(raw) = event.strip_prefix("automatic:")
            {
                if !self.demo
                    && self.prefs.save_on_open
                    && !self.prefs.paused
                    && let Ok(data) = serde_json::from_str::<Capture>(raw)
                    && self.db.guard.reason(&data).is_none()
                {
                    if self.transfer.buffering() {
                        if self.transfer.enqueue(data, now_ms()).is_err() {
                            self.say(self.t("暂存已满", "Buffer full"));
                        }
                    } else if self.record_capture(data, now_ms()).is_err() {
                        self.say(self.t("无法保存剪贴板内容", "Could not save clipboard"));
                    }
                    cx.notify();
                }
                continue;
            }
            if platform::MOBILE
                && (event.starts_with("incoming:")
                    || event.starts_with("import-")
                    || event == "cannot-import")
            {
                #[cfg(feature = "qa")]
                if let Some(bench) = &mut self.bench {
                    bench.capture_step("delivery");
                }
                if self.mobile_event(&event, cx).is_err() {
                    self.say(self.t(
                        "导入失败或内容被隐私规则拦截",
                        "Import failed or blocked by privacy settings",
                    ));
                }
                cx.notify();
                continue;
            }
            #[cfg(target_os = "windows")]
            if let Some(raw) = event.strip_prefix("frame:") {
                if let Ok(frame) = serde_json::from_str::<[i32; 4]>(raw) {
                    let _ = self.db.set("frame", &frame);
                }
                continue;
            }
            #[cfg(target_os = "macos")]
            if let Some(raw) = event.strip_prefix("writing:") {
                self.writing_event(raw, w, cx);
                continue;
            }
            if let Some(raw) = event.strip_prefix("title:") {
                if self.prefs.fetch_titles
                    && !self.demo
                    && !self.prefs.paused
                    && let Ok((id, link, title)) =
                        serde_json::from_str::<(String, String, String)>(raw)
                    && let Some(row) = self.db.index.get(&id)
                    && row.kind == Kind::Link
                    && row.title.is_empty()
                    && row.text.trim() == link
                    && self.db.guard.reason(&Capture::text(&title)).is_none()
                    && self.db.edit(&id, Some(title), None, None).is_ok()
                {
                    self.refresh(false);
                    cx.notify();
                }
                continue;
            }
            let action = match event.as_str() {
                "cloud-account-changed" => {
                    self.stop_cloud();
                    cx.notify();
                    continue;
                }
                "new" => {
                    self.show(w, cx);
                    Act::New
                }
                "back" => Act::Back,
                "toggle" => {
                    if platform::flag("visible") {
                        Act::Hide
                    } else {
                        Act::Show
                    }
                }
                "show" => Act::Show,
                "hide" => Act::Hide,
                "quit" => Act::Quit,
                "blur" if !self.prefs.pinned && self.sheet == Sheet::Home => Act::Hide,
                "pause" => Act::Pause,
                "clear" => Act::ClearBoard,
                "plain" => Act::LastPlain,
                "settings" => {
                    self.show(w, cx);
                    Act::Open(Sheet::Settings(0))
                }
                "inspect-drop" if self.sheet == Sheet::Inspector => {
                    let content = platform::invoke::<Option<Capture>>("read-drop", &json!({}))
                        .ok()
                        .flatten();
                    if let Some(c) = content.filter(|c| self.db.guard.reason(c).is_none()) {
                        self.inspected = Some(c);
                        self.inspect_at = 0;
                        self.inspect_hex = false;
                        self.inspect_plist = None;
                    } else {
                        self.say(self.t(
                            "拖入的内容受保护或不可用",
                            "Drop is protected or unavailable",
                        ));
                    }
                    cx.notify();
                    continue;
                }
                "inspector" => {
                    self.show(w, cx);
                    Act::Open(Sheet::Inspector)
                }
                "focus-granted" if !self.prefs.quiet_focus => Act::Change("quiet-focus"),
                "focus-denied" => {
                    self.say(self.t(
                        "请在系统设置中允许访问专注模式状态",
                        "Allow Focus access in System Settings",
                    ));
                    cx.notify();
                    continue;
                }
                _ if event.starts_with("paste-posted:")
                    || event.starts_with("paste-cancelled:") =>
                {
                    if let Some((kind, generation)) = event.split_once(':')
                        && let Ok(generation) = generation.parse()
                    {
                        self.paste_finished(generation, kind == "paste-posted");
                        cx.notify();
                    }
                    continue;
                }
                "pause-monitoring" if !self.prefs.paused => Act::Pause,
                "resume-monitoring" if self.prefs.paused => Act::Pause,
                _ => {
                    if let Some(id) = item_from_link(&event) {
                        self.show(w, cx);
                        self.act(Act::Follow(id.to_owned()), w, cx);
                    }
                    continue;
                }
            };
            self.act(action, w, cx);
        }
        if !platform::MOBILE
            && !self.prefs.paused
            && !self.demo
            && now.duration_since(self.last_scan)
                >= Duration::from_millis(self.prefs.interval.saturating_sub(1))
        {
            self.last_scan = now;
            if self.scan().unwrap_or(self.notice.is_some()) {
                cx.notify();
            }
        }
        if !self.transfer.importing && self.transfer.save_monitor {
            self.transfer.save_monitor = false;
            if self.save_prefs().is_err() {
                self.say(self.t("未能保存监控状态", "Could not save monitoring status"));
                cx.notify();
            }
        }
        if let Some((clip, time)) = self.transfer.poll() {
            match self.monitor_capture(clip, time) {
                Ok(true) => cx.notify(),
                Err(_) => {
                    self.say(self.t(
                        "历史更新期间的复制记录未保存",
                        "Could not save a queued copy",
                    ));
                    cx.notify();
                }
                _ => {}
            }
        }
        if self.network.poll() {
            if self.network.account_lost {
                self.stop_cloud();
                cx.notify();
            }
            if !self.transfer.importing && self.db.reload_if_needed().unwrap_or(false) {
                self.refresh(false);
            }
            if matches!(self.sheet, Sheet::Settings(3)) || self.network.changed {
                cx.notify();
            }
        }
        if now >= self.refresh_due {
            self.refresh_due = now + Duration::from_millis(500);
            if !self.transfer.importing {
                self.network.persist_status(&self.db);
            }
            if !self.transfer.importing && self.db.reload_if_needed().unwrap_or(false) {
                self.refresh(false);
                cx.notify();
            }
            if cfg!(target_os = "macos")
                && (self.board_access == 3 || matches!(self.sheet, Sheet::Settings(_)))
            {
                let access = platform::invoke("board-access", &json!({})).unwrap_or(-1);
                if self.board_access != access {
                    self.board_access = access;
                    cx.notify();
                }
            }
            #[cfg(target_os = "macos")]
            if matches!(self.sheet, Sheet::Guide | Sheet::Settings(0)) && self.refresh_paste_scope()
            {
                cx.notify();
            }
            #[cfg(not(target_os = "macos"))]
            if !platform::MOBILE && matches!(self.sheet, Sheet::Settings(_)) {
                let trusted = platform::flag("trusted");
                if self.trusted != trusted {
                    self.trusted = trusted;
                    cx.notify();
                }
            }
        }
        if self.notice.as_ref().is_some_and(|(_, due)| now >= *due) {
            self.notice = None;
            cx.notify();
        }
        if !self.transfer.importing && self.undo.as_ref().is_some_and(|(_, due)| now >= *due) {
            let previous = self.undo.take();
            let dir = self.db.dir().to_owned();
            cx.background_spawn(async move {
                drop(previous);
                if let Ok(mut db) = Library::replica(&dir) {
                    let _ = db.collect_blobs();
                }
            })
            .detach();
            cx.notify();
        }
        if !self.transfer.active() && now >= self.cleanup_due && self.undo.is_none() {
            self.cleanup_due = now + Duration::from_secs(3600);
            if self.prefs.keep > 0 {
                let cutoff = now_ms().saturating_sub(self.prefs.keep.saturating_mul(86400000));
                let ids = self.db.index.expired(cutoff);
                if !ids.is_empty() && self.apply_batch(archive::Batch::Purge(ids), cx).is_ok() {
                    cx.notify();
                }
            }
        }
    }
    fn update_drop_zone(&mut self) {
        let show = self.sheet == Sheet::Inspector;
        if cfg!(target_os = "macos") && self.drop_armed != show {
            self.drop_armed = show;
            let _: Result<bool> = platform::invoke(
                "inspect-zone",
                &json!({
                    "visible":show, "rules":self.privacy, "max":self.native.max_bytes
                }),
            );
        }
    }
    fn scan(&mut self) -> Result<bool> {
        let generation = platform::generation();
        if generation == self.last {
            return Ok(false);
        }
        if self.board_access == 3 {
            self.last = generation;
            return Ok(false);
        }
        let attempts = self
            .retry
            .filter(|p| p.0 == generation)
            .map_or(1, |(_, n)| n + 1);
        self.retry = Some((generation, attempts));
        if attempts >= 4 {
            self.last = generation;
            self.retry = None;
        }
        let Some(header) = self.native.header()? else {
            return Ok(false);
        };
        #[cfg(all(feature = "qa", target_os = "macos"))]
        if let Some(b) = self.bench.as_mut() {
            b.capture_step("header");
        }
        if self.db.guard.header_reason(&header).is_some() {
            self.last = header.generation;
            return Ok(false);
        }
        if header.types.is_empty() {
            if cfg!(target_os = "macos") {
                let access = platform::invoke("board-access", &json!({})).unwrap_or(-1);
                self.board_access = access;
                if matches!(access, 1 | 3) {
                    self.last = generation;
                    self.retry = None;
                }
            }
            return Ok(false);
        }
        let Some(data) = self.native.read(header.generation)? else {
            return Ok(false);
        };
        let captured = now_ms();
        let changed = if self.transfer.buffering() {
            if self.db.guard.reason(&data).is_none()
                && self.transfer.enqueue(data, captured).is_err()
            {
                self.say(self.t("复制过于频繁，暂存已满", "Too many copies. Buffer full."));
            }
            false
        } else {
            self.monitor_capture(data, captured)?
        };
        self.last = header.generation;
        self.retry = None;
        Ok(changed)
    }
    fn monitor_capture(&mut self, data: Capture, time: i64) -> Result<bool> {
        #[cfg(target_os = "macos")]
        {
            self.send_capture(data, time).inspect_err(|_| {
                self.say(self.t("无法暂存剪贴板内容", "Could not queue clipboard item"));
            })
        }
        #[cfg(not(target_os = "macos"))]
        self.record_capture(data, time)
    }
    fn record_capture(&mut self, data: Capture, time: i64) -> Result<bool> {
        #[cfg(feature = "qa")]
        let saved = if let Some(bench) = &mut self.bench {
            bench.capture_step("decoded");
            self.db
                .capture_observed(data, time, |stage| bench.capture_step(stage))?
        } else {
            self.db.capture(data, time)?
        };
        #[cfg(not(feature = "qa"))]
        let saved = self.db.capture(data, time)?;
        if let Some(id) = saved {
            self.capture_effects(&id);
            self.update_capture_rows(id);
            return Ok(true);
        }
        Ok(false)
    }
    fn capture_effects(&mut self, id: &str) {
        if self.prefs.fetch_titles
            && !self.demo
            && !self.prefs.paused
            && let Some(row) = self.db.index.get(id)
            && row.kind == Kind::Link
            && row.title.is_empty()
        {
            let _: Result<bool> =
                platform::invoke("fetch-title", &json!({"link":row.text.trim(),"id":id}));
        }
        if self.prefs.sound {
            platform::action("notify");
        }
        self.changed = true;
        self.thumbs.remove(id);
    }
    fn update_capture_rows(&mut self, id: String) {
        if self.active.is_empty()
            && self.query.is_empty()
            && self.rows.len() + 1 == self.db.index.all().len()
            && let Some(first) = self.db.index.all().first().filter(|r| r.id == id)
        {
            self.rows.insert(0, first.clone());
            if self.rows.len() == 1 || self.at == 0 && self.selected.len() <= 1 {
                self.selected.clear();
                self.selected.insert(id);
                self.at = 0;
                self.anchor = 0;
            } else {
                self.at += 1;
                self.anchor += 1;
            }
        } else {
            self.refresh(false);
        }
        #[cfg(target_os = "macos")]
        if self.prefs.fast_display {
            platform::action("capture-frame");
        }
        #[cfg(target_os = "windows")]
        platform::request_repaint();
    }
    fn refresh(&mut self, reset: bool) {
        let current = if reset {
            None
        } else {
            self.rows.get(self.at).map(|r| r.id.clone())
        };
        // The active list can disappear through sync while a panel is open.
        if self.active.len() == 32 && self.db.index.list(&self.active).is_none() {
            self.active.clear();
        }
        let list = (self.active.len() == 32).then_some(self.active.as_str());
        self.rows = self
            .db
            .index
            .search(list, &self.query, now_ms())
            .unwrap_or_default();
        if list.is_none() && !self.active.is_empty() {
            self.rows.retain(|r| match self.active.as_str() {
                "text" => matches!(r.kind, Kind::Text | Kind::Rich),
                "file" => matches!(r.kind, Kind::File | Kind::Pdf),
                _ => r.kind.key() == self.active,
            });
        }
        self.at = current
            .and_then(|key| self.rows.iter().position(|r| r.id == key))
            .unwrap_or(0);
        if reset || (!self.selecting && self.selected.len() <= 1) {
            self.selected.clear();
            if let Some(row) = self.rows.get(self.at) {
                self.selected.insert(row.id.clone());
            }
            self.anchor = self.at;
        } else {
            let visible: HashSet<_> = self.rows.iter().map(|r| r.id.as_str()).collect();
            self.selected.retain(|id| visible.contains(id.as_str()));
            if self.selected.is_empty()
                && let Some(row) = self.rows.get(self.at)
            {
                self.selected.insert(row.id.clone());
            }
            if self
                .rows
                .get(self.at)
                .is_some_and(|r| !self.selected.contains(&r.id))
            {
                self.at = self
                    .rows
                    .iter()
                    .position(|r| self.selected.contains(&r.id))
                    .unwrap_or(0);
            }
            self.anchor = self.at;
        }
        if reset {
            self.scroll.scroll_to_item(0, ScrollStrategy::Top);
        }
    }
    fn reset(&mut self) {
        self.selecting = false;
        self.active.clear();
        self.query.clear();
        self.home();
        self.refresh(true);
    }
    fn home(&mut self) {
        self.original = None;
        self.find = None;
        self.sheet = Sheet::Home;
        self.editor = Editor::new(self.query.clone());
        self.typing = false;
        self.inspected = None;
        self.inspect_plist = None;
    }
    fn show(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.native.remember();
        if self.sheet == Sheet::Home
            && (self.prefs.reset == 2 || (self.prefs.reset == 1 && self.changed))
        {
            self.reset();
        }
        self.changed = false;
        platform::action("show");
        #[cfg(target_os = "macos")]
        {
            self.first_paint_due = self
                .prefs
                .fast_display
                .then(|| Instant::now() + Duration::from_millis(24));
        }
        w.focus(&self.focus, cx);
        w.refresh();
        cx.notify();
        #[cfg(target_os = "windows")]
        platform::request_repaint();
    }
    fn select(&mut self, i: usize, toggle: bool, extend: bool) {
        if i >= self.rows.len() {
            return;
        }
        self.typing = false;
        if !toggle {
            self.selected.clear();
        }
        if extend {
            for row in &self.rows[self.anchor.min(i)..=self.anchor.max(i).min(self.rows.len() - 1)]
            {
                self.selected.insert(row.id.clone());
            }
        } else {
            let id = &self.rows[i].id;
            if !(toggle && self.selected.remove(id)) {
                self.selected.insert(id.clone());
            }
            self.anchor = i;
        }
        self.at = i;
        self.scroll
            .scroll_to_item(i / self.columns.max(1), ScrollStrategy::Nearest);
    }
    fn current(&self) -> Result<&Summary> {
        self.rows
            .get(self.at)
            .map(AsRef::as_ref)
            .context("no current item")
    }
    fn ids(&self) -> Vec<String> {
        if self.selected.len() == 1
            && let Some(row) = self.rows.get(self.at)
            && self.selected.contains(&row.id)
        {
            return vec![row.id.clone()];
        }
        self.rows
            .iter()
            .filter(|r| self.selected.contains(&r.id))
            .map(|r| r.id.clone())
            .collect()
    }
    fn payload(&self, mode: PasteMode) -> Result<Capture> {
        let clips = self
            .ids()
            .iter()
            .map(|id| self.db.clip(id))
            .collect::<Result<Vec<_>>>()?;
        compose(&clips, mode)
    }
}

//! Native GPUI host for Android. Android owns the main looper and the surface.
//! GPUI remains responsible for layout, retained state, hit testing and input.
mod render;
mod window;
use crate::{jvm, platform as native};
use anyhow::{Result, anyhow};
use futures::channel::oneshot;
use gpui::*;
use std::{
    cell::{Cell, RefCell},
    ffi::OsString,
    path::{Path, PathBuf},
    rc::Rc,
    sync::{Arc, Mutex, mpsc},
    thread,
    time::{Duration, Instant},
};
use tap2v_core::{Capture, ClipboardProvider};
use uuid::Uuid;
use window::{HostWindow, State};

thread_local! {
    static APP:RefCell<Option<ApplicationHandle>>=const{RefCell::new(None)};
    static VIEW:RefCell<Option<Rc<State>>>=const{RefCell::new(None)};
    static SCREEN:Cell<Screen>=const{Cell::new(Screen{width:360.,height:720.,density:1.,dark:false})};
}
static TASKS: Mutex<Vec<(Instant, RunnableVariant)>> = Mutex::new(Vec::new());

pub fn retain(app: ApplicationHandle) {
    APP.with(|a| *a.borrow_mut() = Some(app));
}
pub fn running() -> bool {
    APP.with(|x| x.borrow().is_some())
}
fn view() -> Option<Rc<State>> {
    VIEW.with(|v| v.borrow().clone())
}
pub fn resize(w: f32, h: f32, density: f32, dark: bool) {
    if w <= 0. || h <= 0. || density <= 0. {
        return;
    }
    let latest = Screen {
        width: w / density,
        height: h / density,
        density,
        dark,
    };
    let old = SCREEN.replace(latest);
    if let Some(window) = view() {
        if old.dark != dark {
            window.theme.invoke(());
        }
        window.resize.invoke((latest.size(), density));
        jvm::signal(2);
    }
}
pub fn active(value: bool) {
    if let Some(w) = view() {
        if w.active.replace(value) == value {
            return;
        }
        w.activity.invoke(value);
        w.visibility.invoke(if value {
            WindowVisibility::Visible
        } else {
            WindowVisibility::Hidden
        });
        if value {
            jvm::signal(2)
        }
    }
}
pub fn frame() {
    if let Some(window) = view().filter(|w| w.active.get()) {
        window.frame.invoke(RequestFrameOptions::default());
    }
}
pub fn touch(code: i32, x: f32, y: f32, id: u64) {
    let Some(w) = view() else { return };
    let phase = match code {
        4 => TouchPhase::Started,
        5 => TouchPhase::Moved,
        6 => TouchPhase::Ended,
        _ => TouchPhase::Cancelled,
    };
    let density = SCREEN.get().density;
    let position = point(px(x / density), px(y / density));
    w.position.set(position);
    w.input.invoke(PlatformInput::Touch(TouchEvent {
        id: TouchId(id),
        phase,
        position,
        ..Default::default()
    }));
    jvm::signal(2);
}
pub fn select_text(start: usize, end: usize) {
    let Some(w) = view() else { return };
    if let Some(mut h) = w.editor.take() {
        h.set_selected_text_range(start.min(end)..start.max(end));
        if w.editor.borrow().is_none() {
            w.editor.replace(Some(h));
        }
    }
    jvm::signal(2);
}
pub fn edit(code: i32, text: &str) {
    let Some(w) = view() else { return };
    if code == 11 {
        w.input.invoke(PlatformInput::KeyDown(KeyDownEvent {
            keystroke: Keystroke {
                key: text.into(),
                key_char: None,
                modifiers: Modifiers::default(),
            },
            is_held: false,
            prefer_character_input: false,
        }));
    } else if let Some(mut h) = w.editor.take() {
        match code {
            8 => h.replace_text_in_range(None, text),
            9 => {
                let end = text.encode_utf16().count();
                h.replace_and_mark_text_in_range(None, text, Some(end..end));
            }
            _ => h.unmark_text(),
        }
        if w.editor.borrow().is_none() {
            w.editor.replace(Some(h));
        }
    }
    jvm::signal(2);
}
pub fn step() {
    let due = Instant::now();
    // Remove ready jobs before running them. A callback may enqueue another job.
    let mut ready = Vec::new();
    {
        let mut tasks = TASKS.lock().unwrap();
        let mut i = 0;
        while i < tasks.len() {
            if tasks[i].0 <= due {
                ready.push(tasks.remove(i).1);
            } else {
                i += 1;
            }
        }
    }
    for job in ready {
        job.run();
    }
}
struct Dispatcher {
    main: thread::ThreadId,
    workers: mpsc::Sender<RunnableVariant>,
}
impl Dispatcher {
    fn new() -> Self {
        let (workers, rx) = mpsc::channel::<RunnableVariant>();
        let inbox = Arc::new(Mutex::new(rx));
        for _ in 0..2 {
            let queue = inbox.clone();
            thread::spawn(move || {
                loop {
                    let job = queue.lock().unwrap().recv();
                    let Ok(job) = job else { break };
                    job.run();
                }
            });
        }
        Self {
            main: thread::current().id(),
            workers,
        }
    }
    fn later(&self, duration: Duration, r: RunnableVariant) {
        let delay = duration.as_millis().min(i32::MAX as u128) as i32;
        TASKS.lock().unwrap().push((Instant::now() + duration, r));
        // Handler uses millisecond uptime. Round up non-zero delays to avoid waking too soon.
        let _ = jvm::call(
            1,
            &delay
                .saturating_add(i32::from(!duration.is_zero()))
                .to_le_bytes(),
        );
    }
}
impl PlatformDispatcher for Dispatcher {
    fn is_main_thread(&self) -> bool {
        thread::current().id() == self.main
    }
    fn dispatch(&self, r: RunnableVariant, _: Priority) {
        let _ = self.workers.send(r);
    }
    fn dispatch_on_main_thread(&self, r: RunnableVariant, _: Priority) {
        self.later(Duration::ZERO, r);
    }
    fn dispatch_after(&self, d: Duration, r: RunnableVariant) {
        self.later(d, r);
    }
    fn spawn_realtime(&self, task: Box<dyn FnOnce() + Send>) {
        thread::spawn(task);
    }
}

#[derive(Debug, Clone, Copy)]
struct Screen {
    width: f32,
    height: f32,
    density: f32,
    dark: bool,
}
impl Screen {
    fn size(self) -> Size<Pixels> {
        size(px(self.width), px(self.height))
    }
    fn appearance(self) -> WindowAppearance {
        if self.dark {
            WindowAppearance::Dark
        } else {
            WindowAppearance::Light
        }
    }
}
impl PlatformDisplay for Screen {
    fn id(&self) -> DisplayId {
        DisplayId::new(1)
    }
    fn uuid(&self) -> Result<Uuid> {
        Ok(Uuid::from_u128(1))
    }
    fn bounds(&self) -> Bounds<Pixels> {
        Bounds::new(Point::default(), self.size())
    }
    fn refresh_interval(&self) -> Option<Duration> {
        None
    }
}
struct Keyboard;
impl PlatformKeyboardLayout for Keyboard {
    fn id(&self) -> &str {
        "android-ime"
    }
    fn name(&self) -> &str {
        "Android"
    }
}

struct Android {
    executor: ForegroundExecutor,
    text: Arc<render::Text>,
    handle: Cell<Option<AnyWindowHandle>>,
}
pub fn platform() -> Rc<dyn Platform> {
    Rc::new(Android {
        executor: ForegroundExecutor::new(Arc::new(Dispatcher::new())),
        text: Arc::new(render::Text::default()),
        handle: Cell::new(None),
    })
}
fn cancelled<T>() -> oneshot::Receiver<Result<Option<T>>> {
    let (tx, rx) = oneshot::channel();
    let _ = tx.send(Ok(None));
    rx
}
impl Platform for Android {
    fn platform_info(&self) -> PlatformInfo {
        PlatformInfo {
            os: OperatingSystem::Android,
            target: PlatformTarget::Native,
        }
    }
    fn foreground_executor(&self) -> ForegroundExecutor {
        self.executor.clone()
    }
    fn text_system(&self) -> Arc<dyn PlatformTextSystem> {
        self.text.clone()
    }
    fn run(&self, launch: Box<dyn 'static + FnOnce()>) {
        launch();
        jvm::signal(2);
    }
    fn quit(&self) {
        native::action("hide");
    }
    fn restart(&self, _: Option<PathBuf>, _: Vec<OsString>) {
        native::action("restart");
    }
    fn activate(&self, _: bool) {
        jvm::signal(2)
    }
    fn hide(&self) {
        native::action("hide")
    }
    fn hide_other_apps(&self) {}
    fn unhide_other_apps(&self) {}
    fn displays(&self) -> Vec<Rc<dyn PlatformDisplay>> {
        vec![Rc::new(SCREEN.get())]
    }
    fn primary_display(&self) -> Option<Rc<dyn PlatformDisplay>> {
        Some(Rc::new(SCREEN.get()))
    }
    fn on_displays_changed(&self, _: Box<dyn FnMut()>) {}
    fn active_window(&self) -> Option<AnyWindowHandle> {
        self.handle.get()
    }
    fn open_window(&self, h: AnyWindowHandle, _: WindowParams) -> Result<Box<dyn PlatformWindow>> {
        let state = Rc::new(State::new(self.text.clone()));
        self.handle.set(Some(h));
        VIEW.with(|w| w.replace(Some(state.clone())));
        Ok(Box::new(HostWindow(state)))
    }
    fn window_appearance(&self) -> WindowAppearance {
        SCREEN.get().appearance()
    }
    fn open_url(&self, url: &str) {
        let _: Result<bool> = native::invoke("open-url", &serde_json::json!({"url":url}));
    }
    fn on_open_urls(&self, _: Box<dyn FnMut(Vec<String>)>) {}
    fn register_url_scheme(&self, url: &str) -> Task<Result<()>> {
        Task::ready(if url == "tap2v" {
            Ok(())
        } else {
            Err(anyhow!("requires Android manifest"))
        })
    }
    // Document pickers are asynchronous and launched with the shared app's import/export actions.
    fn prompt_for_paths(
        &self,
        _: PathPromptOptions,
    ) -> oneshot::Receiver<Result<Option<Vec<PathBuf>>>> {
        cancelled()
    }
    fn prompt_for_new_path(
        &self,
        _: &Path,
        _: Option<&str>,
    ) -> oneshot::Receiver<Result<Option<PathBuf>>> {
        cancelled()
    }
    fn can_select_mixed_files_and_dirs(&self) -> bool {
        false
    }
    fn reveal_path(&self, _: &Path) {}
    fn open_with_system(&self, _: &Path) {}
    fn on_quit(&self, _: Box<dyn FnMut() -> bool>) {}
    fn on_reopen(&self, _: Box<dyn FnMut()>) {}
    fn on_system_sleep(&self, _: Box<dyn FnMut()>) {}
    fn on_system_wake(&self, _: Box<dyn FnMut()>) {}
    fn set_menus(&self, _: Vec<Menu>, _: &Keymap) {}
    fn set_dock_menu(&self, _: Vec<MenuItem>, _: &Keymap) {}
    fn on_app_menu_action(&self, _: Box<dyn FnMut(&dyn Action)>) {}
    fn on_will_open_app_menu(&self, _: Box<dyn FnMut()>) {}
    fn on_validate_app_menu_command(&self, _: Box<dyn FnMut(&dyn Action) -> bool>) {}
    fn thermal_state(&self) -> ThermalState {
        ThermalState::Nominal
    }
    fn on_thermal_state_change(&self, _: Box<dyn FnMut()>) {}
    fn prevent_idle_sleep(&self, _: &str) -> Task<Result<ActivityGuard>> {
        Task::ready(Ok(ActivityGuard::noop()))
    }
    fn app_path(&self) -> Result<PathBuf> {
        native::mobile_home()
    }
    fn path_for_auxiliary_executable(&self, _: &str) -> Result<PathBuf> {
        Err(anyhow!("app sandbox"))
    }
    fn set_cursor_style(&self, _: CursorStyle) {}
    fn hide_cursor_until_mouse_moves(&self) {}
    fn is_cursor_visible(&self) -> bool {
        false
    }
    fn should_auto_hide_scrollbars(&self) -> bool {
        true
    }
    fn read_from_clipboard(&self) -> Option<ClipboardItem> {
        let bridge = native::Native {
            max_bytes: 1_048_576,
        };
        let h = bridge.header().ok()??;
        Some(ClipboardItem::new_string(
            bridge.read(h.generation).ok()??.label(),
        ))
    }
    fn write_to_clipboard(&self, item: ClipboardItem) {
        if let Some(text) = item.text() {
            let _ = native::Native { max_bytes: 0 }.write(&Capture::text(text));
        }
    }
    fn write_credentials(&self, _: &str, _: &str, _: &[u8]) -> Task<Result<()>> {
        Task::ready(Err(anyhow!("not available")))
    }
    fn read_credentials(&self, _: &str) -> Task<Result<Option<(String, Vec<u8>)>>> {
        Task::ready(Ok(None))
    }
    fn delete_credentials(&self, _: &str) -> Task<Result<()>> {
        Task::ready(Err(anyhow!("not available")))
    }
    fn keyboard_layout(&self) -> Box<dyn PlatformKeyboardLayout> {
        Box::new(Keyboard)
    }
    fn keyboard_mapper(&self) -> Rc<dyn PlatformKeyboardMapper> {
        Rc::new(DummyKeyboardMapper)
    }
    fn on_keyboard_layout_change(&self, _: Box<dyn FnMut()>) {}
}

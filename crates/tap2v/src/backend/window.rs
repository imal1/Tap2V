use super::*;
use raw_window_handle::{
    DisplayHandle, HandleError, HasDisplayHandle, HasWindowHandle, WindowHandle,
};

type Callback<T> = Box<dyn FnMut(T)>;
pub(super) struct Handler<T>(RefCell<Option<Callback<T>>>);
impl<T> Default for Handler<T> {
    fn default() -> Self {
        Self(RefCell::new(None))
    }
}
impl<T> Handler<T> {
    fn set(&self, f: impl 'static + FnMut(T)) {
        self.0.replace(Some(Box::new(f)));
    }
    pub fn invoke(&self, t: T) {
        if let Some(mut f) = self.0.take() {
            f(t);
            if self.0.borrow().is_none() {
                self.0.replace(Some(f));
            }
        }
    }
}
#[derive(Default)]
pub(super) struct State {
    pub position: Cell<Point<Pixels>>,
    pub editor: RefCell<Option<PlatformInputHandler>>,
    pub frame: Handler<RequestFrameOptions>,
    pub input: Handler<PlatformInput>,
    pub resize: Handler<(Size<Pixels>, f32)>,
    pub theme: Handler<()>,
    pub active: Cell<bool>,
    pub activity: Handler<bool>,
    pub visibility: Handler<WindowVisibility>,
    atlas: Arc<render::Atlas>,
}
impl State {
    #[expect(
        clippy::arc_with_non_send_sync,
        reason = "PlatformWindow::sprite_atlas requires Arc. The Canvas atlas stays on Android's UI looper."
    )]
    pub fn new(text: Arc<render::Text>) -> Self {
        Self {
            atlas: Arc::new(render::Atlas::new(text)),
            active: Cell::new(true),
            ..Default::default()
        }
    }
}
pub(super) struct HostWindow(pub Rc<State>);
// Android's View supplies a hardware Canvas. It never owns an ANativeWindow.
impl HasWindowHandle for HostWindow {
    fn window_handle(&self) -> std::result::Result<WindowHandle<'_>, HandleError> {
        Err(HandleError::Unavailable)
    }
}
impl HasDisplayHandle for HostWindow {
    fn display_handle(&self) -> std::result::Result<DisplayHandle<'_>, HandleError> {
        Err(HandleError::Unavailable)
    }
}
impl PlatformWindow for HostWindow {
    fn bounds(&self) -> Bounds<Pixels> {
        SCREEN.get().bounds()
    }
    fn is_maximized(&self) -> bool {
        true
    }
    fn window_bounds(&self) -> WindowBounds {
        WindowBounds::Fullscreen(self.bounds())
    }
    fn content_size(&self) -> Size<Pixels> {
        SCREEN.get().size()
    }
    fn resize(&mut self, _: Size<Pixels>) {}
    fn scale_factor(&self) -> f32 {
        SCREEN.get().density
    }
    fn appearance(&self) -> WindowAppearance {
        SCREEN.get().appearance()
    }
    fn display(&self) -> Option<Rc<dyn PlatformDisplay>> {
        Some(Rc::new(SCREEN.get()))
    }
    fn mouse_position(&self) -> Point<Pixels> {
        self.0.position.get()
    }
    fn modifiers(&self) -> Modifiers {
        Modifiers::default()
    }
    fn capslock(&self) -> Capslock {
        Capslock::default()
    }
    fn set_input_handler(&mut self, h: PlatformInputHandler) {
        self.0.editor.replace(Some(h));
    }
    fn take_input_handler(&mut self) -> Option<PlatformInputHandler> {
        self.0.editor.take()
    }
    fn prompt(
        &self,
        _: PromptLevel,
        _: &str,
        _: Option<&str>,
        _: &[PromptButton],
    ) -> Option<oneshot::Receiver<usize>> {
        None
    }
    fn activate(&self) {
        jvm::signal(2)
    }
    fn is_active(&self) -> bool {
        self.0.active.get()
    }
    fn visibility(&self) -> WindowVisibility {
        if self.is_active() {
            WindowVisibility::Visible
        } else {
            WindowVisibility::Hidden
        }
    }
    fn is_hovered(&self) -> bool {
        false
    }
    fn background_appearance(&self) -> WindowBackgroundAppearance {
        WindowBackgroundAppearance::Opaque
    }
    fn set_title(&mut self, _: &str) {}
    fn set_background_appearance(&self, _: WindowBackgroundAppearance) {}
    fn minimize(&self) {
        native::action("hide")
    }
    fn zoom(&self) {}
    fn toggle_fullscreen(&self) {}
    fn is_fullscreen(&self) -> bool {
        true
    }
    fn frame_waker(&self) -> Option<Rc<dyn Fn()>> {
        Some(Rc::new(|| jvm::signal(2)))
    }
    fn schedule_frame(&self) {
        jvm::signal(2)
    }
    fn on_request_frame(&self, f: Box<dyn FnMut(RequestFrameOptions)>) {
        self.0.frame.set(f);
    }
    fn on_input(&self, mut f: Box<dyn FnMut(PlatformInput) -> DispatchEventResult>) {
        self.0.input.set(move |e| {
            f(e);
        });
    }
    fn on_active_status_change(&self, f: Box<dyn FnMut(bool)>) {
        self.0.activity.set(f);
    }
    fn on_visibility_change(&self, f: Box<dyn FnMut(WindowVisibility)>) {
        self.0.visibility.set(f);
    }
    fn on_hover_status_change(&self, _: Box<dyn FnMut(bool)>) {}
    fn on_resize(&self, mut f: Box<dyn FnMut(Size<Pixels>, f32)>) {
        self.0.resize.set(move |(size, scale)| f(size, scale));
    }
    fn on_moved(&self, _: Box<dyn FnMut()>) {}
    fn on_display_changed(&self, _: Box<dyn FnMut()>) {}
    fn on_should_close(&self, _: Box<dyn FnMut() -> bool>) {}
    fn on_hit_test_window_control(&self, _: Box<dyn FnMut() -> Option<WindowControlArea>>) {}
    fn on_close(&self, _: Box<dyn FnOnce()>) {}
    fn on_appearance_changed(&self, mut f: Box<dyn FnMut()>) {
        self.0.theme.set(move |_| f());
    }
    fn draw(&self, scene: &Scene) {
        self.0.atlas.draw(scene)
    }
    fn sprite_atlas(&self) -> Arc<dyn PlatformAtlas> {
        self.0.atlas.clone()
    }
    fn is_subpixel_rendering_supported(&self) -> bool {
        false
    }
    fn gpu_specs(&self) -> Option<GpuSpecs> {
        None
    }
    fn update_ime_position(&self, _: Bounds<Pixels>) {}
    fn show_soft_keyboard(&self) {
        jvm::signal(7)
    }
    fn hide_soft_keyboard(&self) {
        jvm::signal(8)
    }
}

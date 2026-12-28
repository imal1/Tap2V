//! Standalone window for sizing gpui-fast with Tap2V's shipping build profile.
//! The draw checks layout. Screen presentation is measured in the separate QA build.
#[cfg(target_os = "macos")]
fn main() {
    use gpui::{prelude::*, *};

    struct Probe;
    impl Render for Probe {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .child("Tap2V · 剪贴板")
        }
    }

    gpui_platform::application().run(|cx| {
        cx.set_activation_policy(ActivationPolicy::Accessory);
        let opening = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::centered(None, size(px(280.), px(150.)), cx)),
                // This probe draws explicitly. Sizing it must not interrupt the desktop.
                focus: false,
                show: false,
                ..Default::default()
            },
            |_, cx| cx.new(|_| Probe),
        );
        cx.spawn(async move |cx| {
            let handle = opening.await.expect("window");
            cx.update_window(handle.into(), |_, w, cx| {
                w.draw(cx).clear(cx);
                println!("layout completed");
            })
            .expect("layout");
            cx.update(|cx| cx.quit());
        })
        .detach();
    });
}

#[cfg(not(target_os = "macos"))]
fn main() {
    eprintln!("This sizing example requires macOS.");
    std::process::exit(2);
}

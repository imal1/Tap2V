use super::view::snippet;
use super::*;
use gpui::prelude::*;

struct Note {
    id: String,
    owner: WeakEntity<Panel>,
    focus: FocusHandle,
    copied: bool,
}

impl Panel {
    pub(super) fn pin_current(&mut self, cx: &mut Context<Self>) -> Result<()> {
        let id = self.current()?.id.clone();
        if let Some(row) = self.db.index.get(&id).cloned() {
            self.thumbnail(&row, cx);
        }
        let owner = cx.weak_entity();
        let title = format!("Tap2V · {id}");
        let bounds = WindowBounds::centered(None, size(px(378.), px(292.)), cx);
        let opts = WindowOptions {
            window_bounds: Some(bounds),
            window_min_size: Some(size(px(210.), px(126.))),
            titlebar: None,
            is_minimizable: false,
            kind: WindowKind::PopUp,
            ..Default::default()
        };
        self.home();
        let open = cx.open_window(opts, move |window, cx| {
            window.set_window_title(&title);
            window.on_next_frame(move |_, _| {
                let _: Result<bool> = platform::invoke("float", &json!({"title":title}));
            });
            cx.new(|cx| {
                let focus = cx.focus_handle();
                window.focus(&focus, cx);
                if let Some(parent) = owner.upgrade() {
                    cx.observe(&parent, |_, _, cx| cx.notify()).detach();
                }
                Note {
                    id,
                    owner,
                    focus,
                    copied: false,
                }
            })
        });
        cx.spawn(async move |panel, cx| {
            if open.await.is_err() {
                let _ = panel.update(cx, |p, cx| {
                    p.say(p.t("无法打开置顶窗口", "Could not open pinned window"));
                    cx.notify();
                });
            }
        })
        .detach();
        Ok(())
    }
}
impl Note {
    fn copy(&mut self, cx: &mut Context<Self>) {
        self.copied = self
            .owner
            .update(cx, |panel, _| {
                let content = panel.db.clip(&self.id)?;
                panel.last = panel.native.write(&content)?;
                Ok::<_, anyhow::Error>(())
            })
            .is_ok_and(|v| v.is_ok());
        cx.notify();
    }
}
impl Render for Note {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(owner) = self.owner.upgrade() else {
            w.remove_window();
            return div();
        };
        let parent = owner.read(cx);
        let p = parent.colors;
        let Some(row) = parent.db.index.get(&self.id).cloned() else {
            // Deletion can race creation of this window. Avoid removing a GPUI
            // window during its first paint. Show no stale content and let an
            // undo or a completed restore update the same note.
            return div()
                .size_full()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap_3()
                .bg(rgb(p.bg))
                .text_color(rgb(p.sub))
                .child(parent.t("条目已移除", "Item removed"))
                .child(
                    div()
                        .id("close-missing")
                        .px_3()
                        .py_1()
                        .rounded_md()
                        .bg(rgb(p.pane))
                        .cursor_pointer()
                        .child(parent.t("关闭", "Close"))
                        .on_click(|_, w, _| w.remove_window()),
                );
        };
        let entry = parent
            .thumbs
            .get(&self.id)
            .filter(|e| e.source.ptr_eq(&Arc::downgrade(&row)));
        let photo = entry.and_then(|e| e.image.clone());
        let title = if row.title.is_empty() {
            parent.kind(row.kind).0.into()
        } else {
            row.title.clone()
        };
        if entry.is_none()
            && (row.kind == Kind::Image || row.kind == Kind::Pdf && cfg!(target_vendor = "apple"))
        {
            let row = row.clone();
            let owner = self.owner.clone();
            cx.defer(move |cx| {
                let _ = owner.update(cx, |s, cx| {
                    s.thumbnail(&row, cx);
                });
            });
        }
        let header = div()
            .w_full()
            .flex_none()
            .flex()
            .items_center()
            .px_3()
            .gap_2()
            .h(px(44.))
            .bg(rgb(p.pane))
            .border_b_1()
            .border_color(rgb(p.line))
            .child(icon("pin", p.accent, 15.))
            .child(
                div()
                    .id("caption")
                    .min_w_0()
                    .flex_1()
                    .h_full()
                    .flex()
                    .items_center()
                    .overflow_hidden()
                    .on_mouse_down(MouseButton::Left, |_, w, _| w.start_window_move())
                    .child(
                        div()
                            .truncate()
                            .text_size(px(13.))
                            .font_weight(FontWeight::MEDIUM)
                            .child(title),
                    ),
            )
            .child(
                div()
                    .id("copy-note")
                    .size(px(27.))
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_md()
                    .hover(move |d| d.bg(rgb(p.hover)))
                    .child(icon(
                        if self.copied { "check" } else { "copy" },
                        p.accent,
                        16.,
                    ))
                    .on_click(cx.listener(|s, _, _, cx| s.copy(cx))),
            )
            .child(
                div()
                    .id("close-note")
                    .size(px(27.))
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_md()
                    .hover(move |d| d.bg(rgb(p.hover)))
                    .child(icon("close", p.sub, 16.))
                    .on_click(|_, w, _| w.remove_window()),
            );
        let mut body = div()
            .id("note")
            .min_h_0()
            .flex_1()
            .overflow_y_scroll()
            .p_4()
            .line_height(px(23.))
            .text_size(px(14.));
        if let Some(image) = photo {
            body = body.child(
                img(image)
                    .w_full()
                    .min_w(relative(1.))
                    .max_w(relative(1.))
                    .h(px((f32::from(w.viewport_size().height) - 80.).max(80.)))
                    .object_fit(ObjectFit::Contain),
            );
        } else {
            if row.kind == Kind::Color
                && let Some(hex) = color_hex(&row.text)
            {
                body = body.child(div().mb_2().h(px(110.)).w_full().rounded_lg().bg(rgb(hex)));
            }
            body = body.child(if row.files.is_empty() {
                snippet(&row.text, 500_000)
            } else {
                row.files.join("\n")
            });
        }
        div()
            .size_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .bg(rgb(p.bg))
            .text_color(rgb(p.ink))
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|s, event: &KeyDownEvent, w, cx| {
                if event.keystroke.key == "escape"
                    || event.keystroke.modifiers.platform && event.keystroke.key == "w"
                {
                    w.remove_window();
                }
                if event.keystroke.modifiers.platform && event.keystroke.key == "c" {
                    s.copy(cx);
                }
            }))
            .child(header)
            .child(body)
    }
}

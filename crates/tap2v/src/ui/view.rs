use super::*;
use base64::{Engine as _, engine::general_purpose::STANDARD};

#[derive(Clone)]
struct DragClip {
    id: String,
    files: Vec<String>,
}
#[derive(Clone)]
struct DragTab {
    id: String,
    title: String,
}
struct Ghost(String);
impl Render for Ghost {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .rounded_md()
            .px_3()
            .py_2()
            .bg(rgb(0x3864dc))
            .text_color(gpui::white())
            .text_sm()
            .child(self.0.clone())
    }
}
pub(super) fn size_label(n: usize) -> String {
    if n >= 1_048_576 {
        format!("{:.1} MB", n as f64 / 1_048_576.)
    } else if n >= 1024 {
        format!("{:.1} KB", n as f64 / 1024.)
    } else {
        format!("{n} B")
    }
}
pub(super) fn snippet(s: &str, n: usize) -> String {
    let mut chars = s.chars();
    let mut out = chars.by_ref().take(n).collect::<String>();
    if chars.next().is_some() {
        out.push('…');
    }
    out
}
impl Panel {
    pub(super) fn accept_file_drop(&mut self, clip: Capture) {
        if self.db.guard.reason(&clip).is_some() {
            self.say(self.t("已被隐私规则拦截", "Blocked by privacy settings"));
        } else if self.sheet == Sheet::Inspector {
            self.inspected = Some(clip);
            self.inspect_at = 0;
            self.inspect_hex = false;
            self.inspect_plist = None;
        } else if self.transfer.buffering() {
            if self.transfer.enqueue(clip, now_ms()).is_err() {
                self.say(self.t("暂存已满", "Import queue full"));
            }
        } else if let Ok(Some(_)) = self.db.capture(clip, now_ms()) {
            if self.editing_draft() {
                self.refresh(false);
            } else {
                self.reset();
            }
        } else {
            self.say(self.t("未能保存拖入的文件", "Could not save dropped files"));
        }
    }
    pub(super) fn tabs(&self) -> Vec<(String, String, &'static str)> {
        let mut tabs = vec![
            ("".into(), self.t("全部", "All").into(), "history"),
            ("text".into(), self.t("文本", "Text").into(), "text"),
            ("image".into(), self.t("图片", "Images").into(), "image"),
            ("link".into(), self.t("链接", "Links").into(), "link"),
            ("file".into(), self.t("文件", "Files").into(), "file"),
            ("color".into(), self.t("颜色", "Colors").into(), "color"),
        ];
        for l in &self.db.index.lists {
            tabs.push((
                l.id.clone(),
                l.name.clone(),
                if l.filter.is_some() {
                    "filter"
                } else {
                    "folder"
                },
            ));
        }
        tabs
    }
    pub(super) fn kind(&self, k: Kind) -> (&'static str, u32) {
        match k {
            Kind::Text => (self.t("文本", "Text"), 0x426bdb),
            Kind::Rich => (self.t("富文本", "Rich text"), 0x9762cf),
            Kind::File => (self.t("文件", "File"), 0xe29e27),
            Kind::Pdf => ("PDF", 0xdd5a4b),
            Kind::Image => (self.t("图片", "Image"), 0x20a68a),
            Kind::Link => (self.t("链接", "Link"), 0x7862d8),
            Kind::Color => (self.t("颜色", "Color"), 0xe57778),
            Kind::Mixed => (self.t("混合", "Mixed"), 0x4998aa),
            Kind::Data => (self.t("数据", "Data"), 0x8a92a3),
        }
    }
    pub(super) fn time(&self, ms: i64) -> String {
        let secs = (now_ms() - ms).max(0) / 1000;
        let (n, unit) = match secs {
            0..=59 => return self.t("刚刚", "Just now").into(),
            60..=3599 => (secs / 60, self.t("分钟前", "min ago")),
            3600..=86399 => (secs / 3600, self.t("小时前", "h ago")),
            _ => (secs / 86400, self.t("天前", "d ago")),
        };
        format!("{n} {unit}")
    }
    pub(super) fn tool(
        &self,
        id: &'static str,
        symbol: &'static str,
        action: Act,
        on: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let p = self.colors;
        div()
            .id(id)
            .flex_none()
            .size(px(30.))
            .rounded(px(7.))
            .flex()
            .items_center()
            .justify_center()
            .when(on, |d| d.bg(rgb(p.selected)))
            .when(!on, |d| d.hover(move |d| d.bg(rgb(p.hover))))
            .cursor_pointer()
            .child(icon(symbol, if on { p.accent } else { p.sub }, 16.))
            .on_click(cx.listener(move |s, _, w, cx| s.act(action.clone(), w, cx)))
    }
    pub(super) fn button(
        &self,
        id: &'static str,
        title: &'static str,
        symbol: &'static str,
        action: Act,
        primary: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let p = self.colors;
        let fg = if primary { 0xffffff } else { p.sub };
        let danger = action == Act::Confirm;
        div()
            .id(id)
            .flex_none()
            .h(px(30.))
            .px(px(11.))
            .rounded(px(8.))
            .flex()
            .items_center()
            .justify_center()
            .gap(px(6.))
            .text_size(px(12.5))
            .font_weight(FontWeight::MEDIUM)
            .text_color(rgb(fg))
            .when(primary, |d| {
                d.bg(rgb(if danger { p.bad } else { 0x3966e4 }))
                    .hover(move |d| d.bg(rgb(if danger { 0xc13940 } else { 0x2855cd })))
            })
            .when(!primary, |d| {
                d.border_1()
                    .border_color(rgb(p.line))
                    .bg(rgb(p.card))
                    .hover(move |d| d.bg(rgb(p.hover)))
            })
            .when(!symbol.is_empty(), |d| d.child(icon(symbol, fg, 14.)))
            .cursor_pointer()
            .child(title)
            .on_click(cx.listener(move |s, _, w, cx| s.act(action.clone(), w, cx)))
    }
    fn header(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.colors;
        let mut head = div()
            .flex()
            .items_center()
            .flex_none()
            .w_full()
            .h(px(58.))
            .px_4()
            .gap(px(12.))
            .border_b_1()
            .border_color(rgb(p.line));
        if !self.narrow {
            head = head
                .child(
                    div()
                        .id("brand")
                        .h_full()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(brand())
                        .child(
                            div()
                                .text_size(px(17.))
                                .font_weight(FontWeight::BOLD)
                                .child("Tap2V"),
                        )
                        .on_mouse_down(MouseButton::Left, |_, w, _| w.start_window_move()),
                )
                .child(div().h(px(21.)).w(px(1.)).bg(rgb(p.line)));
        }
        let input = div()
            .flex()
            .min_w_0()
            .flex_1()
            .items_center()
            .gap_2()
            .h(px(35.))
            .child(icon("search", p.muted, 17.))
            .child(div().h_full().min_w_0().flex_1().child(self.input(
                self.t("搜索剪贴板…", "Search clipboard…"),
                false,
                cx,
            )))
            .when(!self.query.is_empty(), |d| {
                d.child(self.tool("clear", "close", Act::Back, false, cx))
            });
        head = head.child(input);
        if !self.narrow {
            let mut group = div()
                .flex()
                .gap(px(2.))
                .p(px(3.))
                .rounded(px(9.))
                .bg(rgb(p.pane))
                .border_1()
                .border_color(rgb(p.line));
            for (v, name) in [
                (View::List, "list"),
                (View::Split, "split"),
                (View::Grid, "grid"),
            ] {
                let active = v == self.prefs.layout;
                group = group.child(
                    div()
                        .id(name)
                        .w(px(31.))
                        .h(px(25.))
                        .rounded(px(6.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .when(active, |d| d.bg(rgb(p.card)).shadow_sm())
                        .when(!active, |d| d.hover(move |d| d.bg(rgb(p.hover))))
                        .child(icon(name, if active { p.accent } else { p.muted }, 15.))
                        .on_click(cx.listener(move |s, _, w, cx| s.act(Act::Layout(v), w, cx))),
                );
            }
            head = head.child(group);
            if !platform::MOBILE {
                head = head.child(self.tool("pin", "pin", Act::Pin, self.prefs.pinned, cx));
            }
        } else if platform::MOBILE {
            let next = if self.prefs.layout == View::Grid {
                View::List
            } else {
                View::Grid
            };
            head = head.child(self.tool(
                "switch",
                if next == View::Grid { "grid" } else { "list" },
                Act::Layout(next),
                false,
                cx,
            ));
        }
        head = head.child(self.tool(
            "settings",
            "settings",
            Act::Open(Sheet::Settings(0)),
            false,
            cx,
        ));
        if !platform::MOBILE {
            head = head.child(self.tool("dismiss", "close", Act::Hide, false, cx));
        }
        head
    }
    fn tab_bar(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.colors;
        let tight = self.narrow && !self.prefs.zh;
        let mut items = div()
            .id("tabs")
            .flex()
            .items_center()
            .min_w_0()
            .flex_1()
            .gap(px(if tight { 4. } else { 5. }))
            .overflow_x_scroll()
            .track_scroll(&self.tabs_scroll);
        for (n, (key, title, glyph)) in self.tabs().into_iter().enumerate() {
            let on = key == self.active;
            if on && self.active_tab != Some((n, self.narrow)) {
                self.tabs_scroll.scroll_to_item(n);
                self.active_tab = Some((n, self.narrow));
            }
            let fg = if on { p.accent } else { p.sub };
            let dest = key.clone();
            let reorder = key.clone();
            let tab = div()
                .id(("tab", n))
                .px(px(if tight {
                    5.
                } else if self.narrow {
                    7.
                } else {
                    11.
                }))
                .h(px(28.))
                .flex_none()
                .flex()
                .gap(px(6.))
                .items_center()
                .rounded(px(8.))
                .text_size(px(12.5))
                .font_weight(if on {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::NORMAL
                })
                .text_color(rgb(fg))
                .when(on, |d| d.bg(rgb(p.selected)))
                .when(!on, |d| d.hover(move |d| d.bg(rgb(p.hover))))
                .cursor_pointer()
                .when(!self.narrow || on || n >= 6, |d| {
                    d.child(icon(glyph, fg, 14.))
                })
                .child(snippet(&title, 15))
                .on_click(cx.listener(move |s, _, w, cx| s.act(Act::Tab(key.clone()), w, cx)))
                .on_drop(cx.listener(move |s, drag: &DragClip, w, cx| {
                    if s.db.index.list(&dest).is_some_and(|l| l.filter.is_none()) {
                        if !s.selected.contains(&drag.id) {
                            s.selected.clear();
                            s.selected.insert(drag.id.clone());
                        }
                        s.act(Act::Add(dest.clone()), w, cx)
                    }
                }));
            let tab = if self.db.index.list(&reorder).is_some() {
                tab.on_drag(
                    DragTab {
                        id: reorder.clone(),
                        title: title.clone(),
                    },
                    |d, _, _, cx| cx.new(|_| Ghost(snippet(&d.title, 22))),
                )
                .on_drop(cx.listener(move |s, drag: &DragTab, w, cx| {
                    let lists = &s.db.index.lists;
                    if let Some(start) = lists.iter().position(|l| l.id == drag.id)
                        && let Some(end) = lists.iter().position(|l| l.id == reorder)
                        && start != end
                    {
                        s.act(Act::ReorderList(start, end as i32 - start as i32), w, cx);
                    }
                }))
            } else {
                tab
            };
            items = items.child(tab);
        }
        div()
            .h(px(46.))
            .flex_none()
            .flex()
            .items_center()
            .px(px(12.))
            .gap_1()
            .border_b_1()
            .border_color(rgb(p.line))
            .child(items)
            .child(self.tool("manage", "down", Act::Open(Sheet::Lists), false, cx))
            .child(self.tool("new", "plus", Act::New, false, cx))
    }
    pub(super) fn thumbnail(
        &mut self,
        row: &Arc<Summary>,
        cx: &mut Context<Self>,
    ) -> Option<Arc<Image>> {
        let pdf = row.kind == Kind::Pdf;
        if row.kind != Kind::Image && !(pdf && cfg!(target_vendor = "apple")) {
            return None;
        }
        let source = Arc::downgrade(row);
        if let Some(cached) = self.thumbs.get(&row.id)
            && cached.source.ptr_eq(&source)
        {
            return cached.image.clone();
        }
        if self.thumbs.len() > 64 {
            self.thumbs.clear();
        }
        self.thumbs.insert(
            row.id.clone(),
            Thumbnail {
                source: source.clone(),
                image: None,
            },
        );
        let root = self.db.dir().to_path_buf();
        let id = row.id.clone();
        let key = id.clone();
        let task = cx.background_spawn(async move {
            let clip = tap2v_core::read_clip(&root, &key).ok()?;
            let s: String = if pdf {
                let f = clip
                    .items
                    .iter()
                    .flat_map(|i| &i.formats)
                    .find(|f| matches!(f.uti.as_str(), "com.adobe.pdf" | "application/pdf"))?;
                platform::invoke("pdf-preview", f).ok()?
            } else {
                platform::invoke("edit-image", &json!({"clip":clip,"max":980})).ok()?
            };
            let bytes = STANDARD.decode(s).ok()?;
            Some(Arc::new(Image::from_bytes(ImageFormat::Png, bytes)))
        });
        cx.spawn(async move |this, cx| {
            let image = task.await;
            let _ = this.update(cx, |s, cx| {
                if let Some(cached) = s.thumbs.get_mut(&id)
                    && cached.source.ptr_eq(&source)
                {
                    cached.image = image;
                    cx.notify();
                }
            });
        })
        .detach();
        None
    }
    fn badge(&self, row: &Summary, side: f32) -> Div {
        let (_, tone) = self.kind(row.kind);
        let base = div()
            .flex_none()
            .size(px(side))
            .rounded(px(9.))
            .flex()
            .items_center()
            .justify_center();
        if row.kind == Kind::Color
            && let Some(hex) = color_hex(&row.text)
        {
            base.bg(rgb(hex))
                .border_1()
                .border_color(rgb(self.colors.line))
        } else {
            base.bg(rgba((tone << 8) | if self.colors.dark { 50 } else { 23 }))
                .child(icon(row.kind.key(), tone, side * 0.54))
        }
    }
    fn tile(&mut self, ix: usize, cx: &mut Context<Self>) -> Stateful<Div> {
        let row = self.rows[ix].clone();
        let p = self.colors;
        let selected = self.selected.contains(&row.id);
        let grid = self.prefs.layout == View::Grid;
        let simple = self.prefs.layout == View::List || self.prefs.compact;
        let title = if row.title.is_empty() {
            row.text.trim()
        } else {
            &row.title
        };
        let (kind, _) = self.kind(row.kind);
        let label = if row.title.is_empty()
            && matches!(row.kind, Kind::Image | Kind::Pdf)
            && row.types.iter().any(|t| t == title)
        {
            format!("{} · {}", kind, size_label(row.bytes))
        } else {
            snippet(title, 120).replace(['\n', '\r', '\t'], " ")
        };
        let app = if row.app.is_empty() { kind } else { &row.app };
        let age = self.time(row.copied_ms);
        let thumb = self.thumbnail(&row, cx);
        let drag = DragClip {
            id: row.id.clone(),
            files: row.files.clone(),
        };
        let target = row.id.clone();
        let mut tile = div()
            .id(("item", ix))
            .min_w_0()
            .flex_1()
            .h_full()
            // D3D11 drivers can reuse the final rounded clip across every list
            // row. Keep the rounded background and clip the inset children.
            .when(!cfg!(windows), |d| d.overflow_hidden())
            .flex()
            .rounded(px(10.))
            .when(grid, |d| {
                d.flex_col()
                    .p(px(11.))
                    .gap_2()
                    .border_1()
                    .border_color(rgb(if selected { p.accent } else { p.line }))
            })
            .when(!grid, |d| d.items_center().px(px(10.)).gap(px(11.)))
            .when(selected, |d| d.bg(rgb(p.selected)))
            .when(!selected, |d| {
                d.bg(rgb(p.bg)).hover(move |d| d.bg(rgb(p.hover)))
            })
            .cursor_pointer()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |s, e: &MouseDownEvent, w, cx| {
                    if platform::MOBILE {
                        w.dismiss_virtual_keyboard();
                        return;
                    }
                    if e.modifiers.control && cfg!(target_os = "macos") {
                        s.select(ix, false, false);
                        s.act(Act::Open(Sheet::Actions), w, cx);
                        return;
                    }
                    let multi = e.modifiers.platform || e.modifiers.control;
                    if !(s.selected.len() > 1
                        && s.rows.get(ix).is_some_and(|r| s.selected.contains(&r.id))
                        && !multi
                        && !e.modifiers.shift)
                    {
                        s.select(ix, multi, e.modifiers.shift);
                    }
                    if e.click_count == 2 {
                        s.act(
                            Act::Paste(s.mode(actions::combo(e.modifiers, &s.prefs.plain_key))),
                            w,
                            cx,
                        );
                    }
                    cx.notify();
                }),
            )
            .on_click(cx.listener(move |s, e: &ClickEvent, w, cx| {
                if platform::MOBILE {
                    s.select(ix, s.selecting, false);
                    if s.selecting {
                        if !s.selected.is_empty()
                            && !s
                                .rows
                                .get(ix)
                                .is_some_and(|row| s.selected.contains(&row.id))
                        {
                            s.at = s
                                .rows
                                .iter()
                                .position(|row| s.selected.contains(&row.id))
                                .unwrap_or(0);
                        }
                        cx.notify();
                    } else if s.prefs.tap_copy {
                        s.act(Act::Copy(s.mode(false)), w, cx);
                    } else {
                        s.act(Act::Open(Sheet::Preview), w, cx);
                    }
                } else if s.selected.len() > 1
                    && !e.modifiers().shift
                    && !e.modifiers().platform
                    && !e.modifiers().control
                {
                    s.select(ix, false, false);
                    cx.notify();
                }
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |s, _, w, cx| {
                    if !s.rows.get(ix).is_some_and(|r| s.selected.contains(&r.id)) {
                        s.select(ix, false, false);
                    }
                    s.act(Act::Open(Sheet::Actions), w, cx);
                }),
            )
            .on_drag(drag, |_, _, _, cx| cx.new(|_| Ghost("Tap2V".into())))
            .external_drag_payload(|d: &DragClip, _, _| {
                (!d.files.is_empty()).then(|| {
                    ExternalDragPayload::Files(FileDragPaths::new(d.files.iter().map(|s| {
                        let p = PathBuf::from(s);
                        let dir = p.is_dir();
                        (p, dir)
                    })))
                })
            })
            .on_drop(cx.listener(move |s, d: &DragClip, _, cx| {
                if !s.transfer.importing
                    && let Some(mut l) = s.db.index.list(&s.active).cloned()
                    && l.move_before(&d.id, &target)
                    && s.db.save_list(l).is_ok()
                {
                    s.refresh(false);
                    cx.notify();
                }
            }));
        if grid {
            let preview = div()
                .min_h_0()
                .flex_1()
                .w_full()
                .overflow_hidden()
                .when(!cfg!(windows), |d| d.rounded_md())
                .text_size(px(13.))
                .line_height(px(20.));
            tile = tile
                .child(if let Some(image) = thumb {
                    preview.flex().items_center().justify_center().child(
                        img(image)
                            .w_full()
                            .min_w(relative(1.))
                            .max_w(relative(1.))
                            .h(px(90.))
                            .min_h(px(90.))
                            .max_h(px(90.))
                            .object_fit(ObjectFit::Contain),
                    )
                } else if row.kind == Kind::Color
                    && let Some(hex) = color_hex(&row.text)
                {
                    preview.bg(rgb(hex))
                } else {
                    // A fifth line would intersect the metadata below the preview.
                    preview
                        .text_ellipsis()
                        .line_clamp(4)
                        .child(snippet(&row.text, 160))
                })
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(self.badge(&row, 22.))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(px(12.))
                                .text_color(rgb(p.sub))
                                .child(if row.title.is_empty() {
                                    app.to_string()
                                } else {
                                    label.clone()
                                }),
                        )
                        .child(div().text_size(px(11.)).text_color(rgb(p.muted)).child(age)),
                );
        } else {
            let badge = if let Some(image) = thumb {
                div()
                    .size(px(36.))
                    .flex_none()
                    .overflow_hidden()
                    .when(!cfg!(windows), |d| d.rounded_md())
                    .child(img(image).size(px(36.)).object_fit(ObjectFit::Cover))
            } else {
                self.badge(&row, if simple { 27. } else { 36. })
            };
            let mut text = div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(4.))
                .overflow_hidden()
                .child(
                    div()
                        .truncate()
                        .text_size(px(13.5))
                        .font_weight(FontWeight::MEDIUM)
                        .child(label),
                );
            if !simple {
                text = text.child(
                    div()
                        .truncate()
                        .text_size(px(11.5))
                        .text_color(rgb(p.muted))
                        .child(format!("{app}  ·  {age}")),
                );
            }
            tile = tile.child(badge).child(text);
            if simple {
                tile = tile.child(
                    div()
                        .text_size(px(11.5))
                        .text_color(rgb(p.muted))
                        .child(age),
                );
            }
            if (self.selecting || self.selected.len() > 1) && selected {
                tile = tile.child(icon("check", p.accent, 16.));
            } else if ix < 9 && !platform::MOBILE {
                tile = tile.child(
                    div()
                        .text_size(px(11.))
                        .text_color(rgb(if selected { p.accent } else { p.muted }))
                        .child(format!("{}{}", self.mod_name(&self.prefs.quick), ix + 1)),
                );
            }
        }
        tile
    }
    fn list(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let grid = self.prefs.layout == View::Grid;
        let simple = self.prefs.layout == View::List || self.prefs.compact;
        let columns = self.columns;
        let count = self.rows.len().div_ceil(columns);
        let this = cx.entity();
        uniform_list("history", count, move |range, _, cx| {
            this.update(cx, |s, cx| {
                range
                    .map(|i| {
                        let mut row = div()
                            .w_full()
                            .flex()
                            .gap(px(8.))
                            .pb(px(if grid { 8. } else { 3. }))
                            .h(px(if grid {
                                153.
                            } else if simple {
                                44.
                            } else {
                                62.
                            }));
                        for col in 0..columns {
                            let ix = i * columns + col;
                            if ix < s.rows.len() {
                                row = row.child(s.tile(ix, cx));
                            } else {
                                row = row.child(div().flex_1());
                            }
                        }
                        row
                    })
                    .collect::<Vec<_>>()
            })
        })
        .track_scroll(&self.scroll)
        .size_full()
    }
    fn empty(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.colors;
        let searching = !self.query.is_empty();
        let (title, tip) = if searching {
            (
                self.t("没有找到匹配的条目", "No matching items"),
                self.t(
                    "试试更短的关键词，或切换列表",
                    "Try fewer words or another list",
                ),
            )
        } else if !self.active.is_empty() {
            (
                self.t("列表为空", "This list is empty"),
                self.t(
                    "符合条件的内容会出现在这里",
                    "Matching items will appear here",
                ),
            )
        } else if self.prefs.paused {
            (
                self.t("已暂停监控", "Monitoring paused"),
                self.t("恢复后将记录新复制的内容", "Resume to capture new items"),
            )
        } else if platform::MOBILE {
            (
                self.t("剪贴板历史", "Clipboard history"),
                self.t(
                    "点击下方导入，或从其他应用分享到 Tap2V",
                    "Tap Import below or share to Tap2V from another app",
                ),
            )
        } else {
            (
                self.t("复制一段文字，试试 Tap2V", "Copy something to get started"),
                self.t(
                    "在任意应用中复制，随后在这里搜索和粘贴",
                    "Copy in any app, then search and paste here",
                ),
            )
        };
        div()
            .flex_1()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap_3()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(64.))
                    .rounded(px(19.))
                    .bg(rgb(p.selected))
                    .child(icon(
                        if searching { "search" } else { "clipboard" },
                        p.accent,
                        30.,
                    )),
            )
            .child(
                div()
                    .mt_2()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(px(18.))
                    .child(title),
            )
            .child(div().text_color(rgb(p.muted)).text_size(px(13.)).child(tip))
            .child(
                div()
                    .mt_2()
                    .flex()
                    .gap_2()
                    .when(
                        !searching && self.active.is_empty() && !self.prefs.paused,
                        |d| {
                            d.child(self.button(
                                "empty-guide",
                                self.t("快速入门", "Quick guide"),
                                "checklist",
                                Act::Open(Sheet::Guide),
                                false,
                                cx,
                            ))
                        },
                    )
                    .child(if searching || !self.active.is_empty() {
                        self.button(
                            "empty-reset",
                            self.t("查看全部", "View all"),
                            "history",
                            Act::Reset,
                            false,
                            cx,
                        )
                    } else if self.prefs.paused {
                        self.button(
                            "resume",
                            self.t("恢复监控", "Resume"),
                            "play",
                            Act::Pause,
                            true,
                            cx,
                        )
                    } else {
                        self.button(
                            "empty-add",
                            self.t("新建文本", "New text"),
                            "plus",
                            Act::New,
                            false,
                            cx,
                        )
                    }),
            )
    }

    pub(super) fn preview(&mut self, full: bool, cx: &mut Context<Self>) -> Div {
        let p = self.colors;
        let Some(row) = self.rows.get(self.at).cloned() else {
            return div();
        };
        let (kind, tone) = self.kind(row.kind);
        let thumb = self.thumbnail(&row, cx);
        let mut banner = div()
            .flex_none()
            .w_full()
            .flex()
            .items_center()
            .gap_2()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .px_2()
                    .py_1()
                    .rounded(px(7.))
                    .bg(rgba((tone << 8) | 26))
                    .text_size(px(11.5))
                    .text_color(rgb(if p.dark { p.ink } else { tone }))
                    .child(icon(row.kind.key(), tone, 13.))
                    .child(kind),
            )
            .child(div().flex_1());
        if full {
            banner = banner
                .child(self.tool("zoom-minus", "minus", Act::Zoom(-1), false, cx))
                .child(self.tool("zoom-plus", "plus", Act::Zoom(1), false, cx));
        }
        if full {
            banner = banner.child(self.tool("close-preview", "close", Act::Back, false, cx));
        } else {
            banner =
                banner.child(self.tool("enlarge", "expand", Act::Open(Sheet::Preview), false, cx));
        }
        if row.kind.textual() || row.kind == Kind::Image {
            banner = banner.child(self.tool("edit-content", "edit", Act::Body, false, cx));
        }
        banner =
            banner.child(self.tool("preview-more", "more", Act::Open(Sheet::Actions), false, cx));
        let zoom = self.prefs.zoom as f32;
        let mut content = div()
            .id(("contents", self.at))
            .min_h_0()
            .flex_1()
            .w_full()
            .overflow_y_scroll()
            .font_family(self.preview_family())
            .text_size(px(zoom + if full { 16. } else { 14. }))
            .line_height(px(zoom * 1.5 + if full { 26. } else { 23. }))
            .text_color(rgb(p.ink));
        if cfg!(target_os = "macos") {
            content = content
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|s, e: &MouseDownEvent, _, _| s.drag_origin = Some(e.position)),
                )
                .on_mouse_up(
                    MouseButton::Left,
                    cx.listener(|s, _, _, _| s.drag_origin = None),
                )
                .on_mouse_move(cx.listener(|s, e: &MouseMoveEvent, _, _| {
                    if !e.dragging() {
                        s.drag_origin = None;
                        return;
                    }
                    if let Some(start) = s.drag_origin
                        && ((e.position.x - start.x).abs() + (e.position.y - start.y).abs())
                            >= px(6.)
                    {
                        s.drag_origin = None;
                        if let Ok(payload) = s.payload(PasteMode::Original) {
                            let _: Result<bool> = platform::invoke("drag", &payload);
                        }
                    }
                }));
        }
        if !row.title.is_empty() {
            content = content.child(
                div()
                    .text_size(px(19.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .mb(px(14.))
                    .child(row.title.clone()),
            );
        }
        if row.kind == Kind::Color
            && let Some(hex) = color_hex(&row.text)
        {
            content = content.child(div().w_full().h(px(120.)).rounded_lg().mb_3().bg(rgb(hex)));
        }
        if let Some(image) = thumb {
            content = content.child(
                img(image)
                    .w_full()
                    .min_w(relative(1.))
                    .max_w(relative(1.))
                    .h(px((1. + zoom * 0.15) * if full { 330. } else { 215. }))
                    .object_fit(ObjectFit::Contain),
            );
        } else if !row.files.is_empty() {
            for path in &row.files {
                content = content.child(
                    div()
                        .flex()
                        .gap_2()
                        .items_center()
                        .pb_2()
                        .child(icon("file", tone, 18.))
                        .child(path.clone()),
                );
            }
        } else if let Some(text) = self.rich_text(&row, cx) {
            content = content.child(text);
        } else {
            content = content.child(
                div()
                    .when(row.kind == Kind::Link, |d| d.text_color(rgb(p.accent)))
                    .child(snippet(&row.text, if full { 500_000 } else { 24_000 })),
            );
        }
        let meta = div()
            .flex_none()
            .flex()
            .items_center()
            .w_full()
            .gap_2()
            .pt_3()
            .border_t_1()
            .border_color(rgb(p.line))
            .text_size(px(11.5))
            .text_color(rgb(p.muted))
            .child(div().flex_1().min_w_0().truncate().child(format!(
                "{}  ·  {}",
                if row.app.is_empty() { kind } else { &row.app },
                self.time(row.copied_ms)
            )))
            .child(if row.kind.textual() {
                format!(
                    "{} {}   ·   {}",
                    row.text.chars().count(),
                    self.t("字符", "chars"),
                    size_label(row.bytes)
                )
            } else {
                size_label(row.bytes)
            });
        div()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .flex()
            .flex_col()
            .gap(px(15.))
            .p(px(19.))
            .when(!full, |d| {
                d.border_l_1().border_color(rgb(p.line)).bg(rgb(p.pane))
            })
            .child(banner)
            .child(content)
            .child(meta)
    }
    fn footer(&self, cx: &mut Context<Self>) -> Div {
        let p = self.colors;
        let paused = self.prefs.paused;
        let count = if self.selected.len() > 1 {
            format!("{} {}", self.t("已选", "Selected"), self.selected.len())
        } else {
            format!("{} {}", self.rows.len(), self.t("条记录", "items"))
        };
        let mut foot = div()
            .flex_none()
            .w_full()
            .flex()
            .items_center()
            .px_3()
            .gap(px(8.))
            .h(px(49.))
            .border_t_1()
            .border_color(rgb(p.line))
            .text_size(px(12.));
        if platform::MOBILE {
            if self.selecting {
                foot = foot
                    .child(self.button(
                        "finish-selection",
                        self.t("完成", "Done"),
                        "",
                        Act::ToggleSelection,
                        false,
                        cx,
                    ))
                    .child(div().text_color(rgb(p.accent)).child(format!(
                        "{} {}",
                        self.t("已选", "Selected"),
                        self.selected.len()
                    )))
                    .child(div().flex_1());
                if self.selected.is_empty() {
                    return foot.child(self.button(
                        "all-mobile",
                        self.t("全选", "Select all"),
                        "checklist",
                        Act::SelectAll,
                        true,
                        cx,
                    ));
                }
                return foot
                    .child(self.tool(
                        "multi-options",
                        "more",
                        Act::Open(Sheet::Actions),
                        false,
                        cx,
                    ))
                    .child(self.button(
                        "copy-selection",
                        self.t("复制", "Copy"),
                        "copy",
                        Act::Copy(self.mode(false)),
                        true,
                        cx,
                    ));
            }
            foot = foot.child(self.button(
                "board-in",
                self.t("导入", "Import"),
                "clipboard",
                Act::Import,
                false,
                cx,
            ));
            if self.undo.is_some() {
                foot = foot.child(self.button(
                    "undo-mobile",
                    self.t("撤销", "Undo"),
                    "",
                    Act::Undo,
                    false,
                    cx,
                ));
            } else if self.sheet == Sheet::Home && !self.rows.is_empty() {
                foot = foot.child(self.button(
                    "multi-mobile",
                    self.t("多选", "Select"),
                    "checklist",
                    Act::ToggleSelection,
                    false,
                    cx,
                ));
            } else {
                foot = foot.child(div().text_color(rgb(p.muted)).child(count));
            }
            foot = foot.child(div().flex_1());
            if !self.rows.is_empty() {
                foot = foot
                    .child(self.tool("choices", "more", Act::Open(Sheet::Actions), false, cx))
                    .child(self.button(
                        "copy-mobile",
                        self.t("复制", "Copy"),
                        "copy",
                        Act::Copy(self.mode(false)),
                        true,
                        cx,
                    ));
            }
            return foot;
        }
        let state = div()
            .id("status")
            .flex()
            .items_center()
            .gap(px(6.))
            .px(px(7.))
            .py_1()
            .rounded_md()
            .cursor_pointer()
            .text_color(rgb(p.sub))
            .hover(move |d| d.bg(rgb(p.hover)))
            .child(div().size(px(7.)).rounded_full().bg(rgb(if paused {
                0xe79031
            } else {
                p.good
            })))
            .when(!self.narrow, |d| {
                d.child(if paused {
                    self.t("已暂停", "Paused")
                } else {
                    self.t("监控中", "Listening")
                })
            })
            .on_click(cx.listener(|s, _, w, cx| s.act(Act::Pause, w, cx)));
        foot = foot
            .child(state)
            .child(div().text_color(rgb(p.muted)).child(count));
        if self.undo.is_some() {
            foot =
                foot.child(self.button("undo", self.t("撤销", "Undo"), "", Act::Undo, false, cx));
        }
        foot = foot.child(div().flex_1());
        if !self.rows.is_empty() {
            if !self.prefs.direct_paste {
                if !self.narrow {
                    foot = foot.child(self.tool("delete", "trash", Act::Delete, false, cx));
                }
            } else if !self.narrow {
                foot = foot
                    .child(self.tool("delete", "trash", Act::Delete, false, cx))
                    .child(self.button(
                        "copy",
                        self.t("复制", "Copy"),
                        "copy",
                        Act::Copy(self.mode(false)),
                        false,
                        cx,
                    ));
            } else {
                foot = foot.child(self.tool(
                    "copy-small",
                    "copy",
                    Act::Copy(self.mode(false)),
                    false,
                    cx,
                ));
            }
            foot = foot
                .child(self.tool("actions", "more", Act::Open(Sheet::Actions), false, cx))
                .child(self.button(
                    "paste",
                    if self.prefs.direct_paste {
                        self.t("粘贴", "Paste")
                    } else {
                        self.t("复制", "Copy")
                    },
                    if self.prefs.direct_paste {
                        "return"
                    } else {
                        "copy"
                    },
                    Act::Paste(self.mode(false)),
                    true,
                    cx,
                ));
        } else if !self.narrow {
            foot = foot.child(div().text_color(rgb(p.muted)).child(format!(
                "{}   {}",
                self.t("快捷键", "Shortcut"),
                self.hotkey.replace('-', " + ").to_uppercase()
            )));
        }
        foot
    }
}
impl Render for Panel {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        #[cfg(target_os = "macos")]
        {
            self.first_paint_due = None;
        }
        self.update_drop_zone();
        let width = f32::from(w.viewport_size().width);
        self.narrow = width < 620.;
        self.columns = if self.prefs.layout == View::Grid {
            ((width / 225.).floor() as usize).clamp(2, 6)
        } else {
            1
        };
        let dark = match self.prefs.theme.as_str() {
            "dark" => true,
            "light" => false,
            _ => matches!(
                w.appearance(),
                WindowAppearance::Dark | WindowAppearance::VibrantDark
            ),
        };
        #[cfg(target_os = "ios")]
        if self.colors.dark != dark {
            w.defer(cx, move |_, _| {
                use gpui_ios::StatusBarContentStyle;
                gpui_ios::ios::set_status_bar_style(if dark {
                    StatusBarContentStyle::Light
                } else {
                    StatusBarContentStyle::Dark
                });
            });
        }
        self.colors = Palette::new(dark);
        let p = self.colors;
        let main = self.sheet == Sheet::Home;
        let inset = w.insets().effective();
        let mut root = div()
            .id("tap2v")
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .overflow_hidden()
            .when(platform::MOBILE, |d| {
                d.pt(inset.top)
                    .pb(inset.bottom)
                    .pl(inset.left)
                    .pr(inset.right)
            })
            .when(!platform::MOBILE, |d| d.rounded(px(17.)))
            .bg(rgb(p.bg))
            .border_1()
            .border_color(rgb(p.line))
            .text_color(rgb(p.ink))
            .text_size(px(14.))
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .on_drop(cx.listener(|s, files: &ExternalPaths, _, cx| {
                let clip = Capture {
                    source: "app.tap2v.drop".into(),
                    app: "Tap2V".into(),
                    items: files
                        .paths()
                        .iter()
                        .map(|p| Item {
                            files: vec![p.to_string_lossy().into_owned()],
                            ..Default::default()
                        })
                        .collect(),
                };
                s.accept_file_drop(clip);
                cx.notify();
            }));
        if main {
            root = root.child(self.header(cx));
            if !self.prefs.compact {
                root = root.child(self.tab_bar(cx));
            }
            if self.rows.is_empty() {
                root = root.child(self.empty(cx));
            } else {
                let split = self.prefs.layout == View::Split && !self.narrow && !self.prefs.compact;
                let mut body = div()
                    .flex_1()
                    .flex()
                    .min_h_0()
                    .w_full()
                    .overflow_hidden()
                    .child(
                        div()
                            .when(split, |d| d.w(px((width * 0.437).clamp(280., 510.))))
                            .when(!split, |d| d.flex_1())
                            .h_full()
                            .min_w_0()
                            .p(px(8.))
                            .child(self.list(cx)),
                    );
                if split {
                    body = body.child(self.preview(false, cx));
                }
                root = root.child(body);
            }
            root = root.child(self.footer(cx));
        } else if self.sheet == Sheet::Preview {
            root = root.child(self.preview(true, cx)).child(self.footer(cx));
        } else {
            root = root.child(self.sheet_view(cx));
        }
        if self.transfer.load_failed {
            root = root.child(
                div()
                    .absolute()
                    .bottom(px(10.))
                    .left(px(14.))
                    .child(self.button(
                        "retry-index",
                        self.t("历史未加载完整，点此重试", "History incomplete · Retry"),
                        "sync",
                        Act::RetryIndex,
                        true,
                        cx,
                    )),
            );
        } else if self.transfer.active() {
            root = root.child(
                div()
                    .absolute()
                    .bottom(px(10.))
                    .left(px(14.))
                    .px_3()
                    .py_2()
                    .rounded_lg()
                    .bg(rgb(p.selected))
                    .text_color(rgb(p.accent))
                    .text_size(px(12.))
                    .child(if self.transfer.loading {
                        self.t("正在加载其余历史…", "Loading remaining history…")
                    } else if self.transfer.maintenance {
                        self.t("正在更新历史记录…", "Updating history…")
                    } else if self.transfer.importing {
                        self.t("正在导入备份…", "Importing backup…")
                    } else {
                        self.t("正在导出备份…", "Exporting backup…")
                    }),
            );
        }
        if let Some((text, _)) = &self.notice {
            root = root.child(
                div()
                    .absolute()
                    .bottom(px(58.))
                    .left(px(14.))
                    .px_3()
                    .py_2()
                    .rounded_lg()
                    .bg(rgb(if dark { 0xe7edfb } else { 0x222c41 }))
                    .text_color(rgb(if dark { 0x1c2433 } else { 0xffffff }))
                    .text_size(px(12.))
                    .shadow_md()
                    .child(text.clone()),
            );
        }
        #[cfg(feature = "qa")]
        if let Some(token) = self.bench.as_ref().and_then(|b| b.paint_id()) {
            let view = cx.weak_entity();
            root = root.child(
                canvas(
                    |_, _, _| (),
                    move |_, (), w, cx| {
                        // Arm the observer in the actual GPUI paint pass.
                        // An unrelated Android view traversal cannot satisfy it early.
                        #[cfg(target_os = "android")]
                        crate::jvm::call(11, &(token as i32).to_le_bytes())
                            .expect("frame observer");
                        w.defer(cx, move |_window, cx| {
                            let _ = view.update(cx, |panel, _| {
                                if let Some(b) = panel.bench.as_mut() {
                                    #[cfg(any(
                                        all(target_os = "macos", feature = "metal-qa"),
                                        all(target_os = "windows", feature = "d3d-qa")
                                    ))]
                                    if b.readback && b.paint_id() == Some(token) {
                                        let pixels = _window.render_to_image().expect("GPU frame");
                                        assert!(pixels.width() > 0 && pixels.height() > 0);
                                        std::hint::black_box(&pixels);
                                    }
                                    b.finish(token);
                                }
                            });
                        });
                    },
                )
                .absolute()
                .top_0()
                .left_0()
                .size(px(1.)),
            );
        }
        root
    }
}

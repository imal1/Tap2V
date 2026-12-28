use super::view::{size_label, snippet};
use super::*;

impl Panel {
    pub(super) fn mod_name(&self, key: &str) -> &'static str {
        match key {
            "cmd" if cfg!(target_os = "macos") => "⌘",
            "cmd" => "Win+",
            "ctrl" if cfg!(target_os = "windows") => "Ctrl+",
            "alt" if cfg!(target_os = "windows") => "Alt+",
            "shift" if cfg!(target_os = "windows") => "Shift+",
            "ctrl" => "⌃",
            "alt" => "⌥",
            "shift" => "⇧",
            _ => "",
        }
    }
    fn hotkey_text(&self, key: &str) -> String {
        if key.is_empty() {
            return self.t("未设置", "Unassigned").into();
        }
        key.split(['+', '-'])
            .map(|s| match self.mod_name(s) {
                "" => s.to_uppercase(),
                v => v.into(),
            })
            .collect()
    }
    fn onoff(&self, on: bool) -> &'static str {
        if on {
            self.t("开启", "On")
        } else {
            self.t("关闭", "Off")
        }
    }
    pub(super) fn permission_label(&self) -> &'static str {
        #[cfg(target_os = "macos")]
        let granted = {
            let scope = &self.paste_scope;
            if scope.scoped {
                return if scope.full {
                    self.t("所有应用", "All apps")
                } else if scope.limited {
                    self.t("部分应用 · 申请全部", "Limited · Request all")
                } else {
                    self.t("申请所有应用", "Request all apps")
                };
            }
            scope.full
        };
        #[cfg(not(target_os = "macos"))]
        let granted = self.trusted;
        if granted {
            self.t("已授权", "Granted")
        } else {
            self.t("前往授权", "Grant access")
        }
    }
    #[cfg(target_os = "macos")]
    pub(super) fn target_permission(&self) -> Option<(&'static str, String, Act)> {
        let state = &self.paste_scope;
        if !state.scoped || state.full || state.bundle.is_empty() {
            return None;
        }
        let title = if state.allowed {
            self.t("已允许粘贴到", "Paste allowed in")
        } else {
            self.t("只申请此应用", "Request this app only")
        };
        Some((
            title,
            state.name.clone(),
            Act::TargetAccess(state.bundle.clone()),
        ))
    }
    fn row(
        &self,
        title: impl Into<String>,
        value: impl Into<String>,
        glyph: &str,
        act: Act,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let p = self.colors;
        let title = title.into();
        let value = value.into();
        let on = value == self.onoff(true);
        let off = value == self.onoff(false);
        let danger = matches!(
            act,
            Act::Delete | Act::Confirm | Act::Open(Sheet::Confirm(_))
        );
        div()
            .id(SharedString::from(format!("row-{title}-{act:?}")))
            .w_full()
            .flex_none()
            .flex()
            .items_center()
            .px(px(12.))
            .gap_3()
            .h(px(42.))
            .cursor_pointer()
            .rounded(px(8.))
            .hover(move |d| d.bg(rgb(p.hover)))
            .child(icon(glyph, if danger { p.bad } else { p.sub }, 16.))
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .truncate()
                    .text_size(px(13.5))
                    .text_color(rgb(if danger { p.bad } else { p.ink }))
                    .child(title),
            )
            .when(on || off, |d| {
                d.child(
                    div()
                        .w(px(31.))
                        .h(px(18.))
                        .rounded_full()
                        .flex()
                        .items_center()
                        .px(px(2.))
                        .bg(rgb(if on {
                            0x426ae5
                        } else {
                            if p.dark { 0x484e5b } else { 0xc8ced9 }
                        }))
                        .when(on, |x| x.justify_end())
                        .child(div().size(px(14.)).rounded_full().bg(white()).shadow_sm()),
                )
            })
            .when(!on && !off, |d| {
                d.child(
                    div()
                        .max_w(relative(0.50))
                        .truncate()
                        .text_color(rgb(p.muted))
                        .text_size(px(12.))
                        .child(value),
                )
                .child(icon("next", p.muted, 12.))
            })
            .on_click(cx.listener(move |s, _, w, cx| s.act(act.clone(), w, cx)))
    }
    fn section(&self, text: &'static str) -> Div {
        div()
            .flex_none()
            .px(px(12.))
            .mt_3()
            .mb_1()
            .text_size(px(12.))
            .text_color(rgb(self.colors.accent))
            .font_weight(FontWeight::SEMIBOLD)
            .child(text)
    }
    fn note(&self, text: impl Into<String>) -> Div {
        div()
            .px(px(12.))
            .py_2()
            .text_size(px(12.))
            .line_height(px(19.))
            .text_color(rgb(self.colors.muted))
            .child(text.into())
    }
    fn form_title(&self, f: &Form) -> &'static str {
        match f {
            Form::NewText => self.t("新建文本", "New text"),
            Form::Find => self.t("查找与替换", "Find & replace"),
            Form::Body(_) => self.t("编辑文本", "Edit text"),
            Form::Title(_) => self.t("编辑标题", "Edit title"),
            Form::Image(_) => self.t("编辑图片", "Edit image"),
            Form::ListName(Some(_)) => self.t("重命名列表", "Rename list"),
            Form::ListName(None) => self.t("新建普通列表", "New list"),
            Form::SmartName => self.t("智能列表名称", "Smart list name"),
            Form::Condition(None) => self.t("添加筛选条件", "Add a condition"),
            Form::Condition(Some(_)) => self.t("编辑筛选条件", "Edit condition"),
            Form::RuleName(_) => self.t("重命名排除规则", "Rename exclusion"),
            Form::Rule(_) => self.t("编辑排除规则", "Edit exclusion"),
            Form::Hotkey(_) => self.t("设置快捷键", "Keyboard shortcut"),
            Form::Limit => self.t("内容大小上限", "Content size limit"),
            Form::Peer => self.t("添加设备", "Add device"),
            Form::CloudKey => self.t("输入恢复密钥", "Enter recovery key"),
        }
    }
    pub(super) fn sheet_view(&mut self, cx: &mut Context<Self>) -> Div {
        let p = self.colors;
        let title = match &self.sheet {
            Sheet::Guide => self.t("快速入门", "Getting started"),
            Sheet::Storage => self.t("数据库与诊断", "Storage and diagnostics"),
            Sheet::Actions => self.t("条目操作", "Item actions"),
            Sheet::Settings(_) => self.t("设置", "Settings"),
            Sheet::AddTo => self.t("添加至列表", "Add to list"),
            Sheet::Lists => self.t("管理列表", "Manage lists"),
            Sheet::Edit(f) => self.form_title(f),
            Sheet::Unsaved(..) => self.t("保存改动？", "Save changes?"),
            Sheet::Smart => self.t("编辑智能列表", "Edit smart list"),
            #[cfg(target_os = "macos")]
            Sheet::Confirm(Removal::EnableDvorak) => {
                self.t("检查 Dvorak 键位", "Check Dvorak layout")
            }
            Sheet::Confirm(Removal::EnableCloud) => {
                self.t("开启 iCloud 同步", "Enable iCloud sync")
            }
            Sheet::Confirm(Removal::Resync) => self.t("重新同步", "Re-sync"),
            Sheet::Confirm(Removal::ResetLocal) => self.t("重置本机数据库", "Reset local database"),
            Sheet::Confirm(Removal::Repair) => self.t("修复关联", "Repair references"),
            Sheet::Confirm(_) => self.t("确认删除", "Confirm removal"),
            Sheet::Inspector => self.t("剪贴板查看器", "Clipboard inspector"),
            _ => "Tap2V",
        };
        let mut top = div()
            .h(px(56.))
            .px_4()
            .w_full()
            .flex_none()
            .flex()
            .gap_3()
            .items_center()
            .border_b_1()
            .border_color(rgb(p.line))
            .child(self.tool("back", "back", Act::Back, false, cx))
            .child(
                div()
                    .flex_1()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(px(16.))
                    .child(title)
                    .on_mouse_down(MouseButton::Left, |_, w, _| w.start_window_move()),
            );
        let confirm = match self.sheet {
            Sheet::Edit(_) => Some(Act::Submit),
            Sheet::Smart => Some(Act::SaveSmart),
            _ => None,
        };
        if let Some(action) = confirm {
            let label = if self.sheet == Sheet::Edit(Form::Find) {
                self.t("完成", "Done")
            } else {
                self.t("保存", "Save")
            };
            top = top.child(self.button("submit", label, "check", action, true, cx));
        } else if self.sheet == Sheet::Inspector {
            top = top.child(self.button(
                "reload",
                self.t("重新加载", "Reload"),
                "sync",
                Act::Open(Sheet::Inspector),
                false,
                cx,
            ));
        } else if !matches!(self.sheet, Sheet::Confirm(_) | Sheet::Unsaved(..)) {
            top = top.child(self.tool("close-sheet", "close", Act::Reset, false, cx));
        }
        let mut frame = div().flex_1().min_h_0().flex().flex_col().child(top);
        if cfg!(target_os = "macos") && self.sheet == Sheet::Inspector {
            frame = frame.child(
                div().h(px(48.)).flex_none().flex().px_4().py_1().child(
                    div()
                        .flex_1()
                        .flex()
                        .gap_2()
                        .items_center()
                        .justify_center()
                        .bg(rgb(p.selected))
                        .rounded_md()
                        .text_color(rgb(p.accent))
                        .text_size(px(13.))
                        .child(icon("download", p.accent, 16.))
                        .child(self.t(
                            "拖到这里检查原始格式，不保存到历史",
                            "Drop here to inspect formats without saving",
                        )),
                ),
            );
        }
        let mut main = div()
            .flex_1()
            .flex()
            .min_h_0()
            .when(self.narrow, |d| d.flex_col());
        if let Sheet::Settings(i) = self.sheet {
            let mut nav = div()
                .id("settings-nav")
                .flex_none()
                .flex()
                .gap_1()
                .p_2()
                .bg(rgb(p.pane))
                .when(!self.narrow, |d| {
                    d.w(px(170.))
                        .flex_col()
                        .border_r_1()
                        .border_color(rgb(p.line))
                        .overflow_y_scroll()
                })
                .when(self.narrow, |d| d.h(px(54.)).overflow_x_scroll());
            for (j, (name, glyph)) in [
                (self.t("通用", "General"), "settings"),
                (self.t("隐私与规则", "Privacy"), "shield"),
                (self.t("快捷键", "Shortcuts"), "keyboard"),
                (self.t("同步", "Sync"), "sync"),
                (self.t("数据管理", "Storage"), "box"),
            ]
            .into_iter()
            .enumerate()
            {
                if platform::MOBILE && j == 2 {
                    continue;
                }
                let on = i as usize == j;
                let fg = if on { p.accent } else { p.sub };
                nav = nav.child(
                    div()
                        .id(("page", j))
                        .h(px(36.))
                        .flex_none()
                        .flex()
                        .items_center()
                        .gap_2()
                        .px_3()
                        .cursor_pointer()
                        .rounded_md()
                        .when(on, |d| d.bg(rgb(p.selected)))
                        .when(!on, |d| d.hover(move |d| d.bg(rgb(p.hover))))
                        .child(icon(glyph, fg, 16.))
                        .child(div().text_size(px(13.)).text_color(rgb(fg)).child(name))
                        .on_click(cx.listener(move |s, _, w, cx| {
                            s.act(Act::Open(Sheet::Settings(j as u8)), w, cx)
                        })),
                );
            }
            main = main.child(nav);
        }
        let body = match self.sheet.clone() {
            Sheet::Settings(i) => self.settings(i, cx),
            Sheet::Actions => self.actions(cx),
            Sheet::Lists | Sheet::AddTo => self.lists(cx),
            Sheet::Edit(f) => self.form(f, cx),
            Sheet::Smart => self.smart(cx),
            Sheet::Confirm(what) => self.confirm(what, cx),
            Sheet::Unsaved(form, _) => self.unsaved(&form, cx),
            Sheet::Inspector => self.inspector(cx),
            Sheet::Guide => self.guide(cx),
            Sheet::Storage => self.storage(cx),
            _ => div(),
        };
        let id = match &self.sheet {
            Sheet::Settings(i) => format!("settings-{i}"),
            s => format!("sheet-{:?}", std::mem::discriminant(s)),
        };
        main = main.child(
            div()
                .id(SharedString::from(id))
                .flex_1()
                .min_h_0()
                .min_w_0()
                .p(px(14.))
                .overflow_y_scroll()
                .child(body),
        );
        frame = frame.child(main);
        frame
    }

    fn guide(&self, cx: &mut Context<Self>) -> Div {
        let p = self.colors;
        let mut body = div().flex().flex_col().gap_1().child(
            div()
                .flex()
                .items_center()
                .gap_3()
                .px_3()
                .py_2()
                .child(brand())
                .child(
                    div()
                        .text_size(px(19.))
                        .font_weight(FontWeight::BOLD)
                        .child("Tap2V"),
                )
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(rgb(p.muted))
                        .child(env!("CARGO_PKG_VERSION")),
                ),
        );
        if platform::MOBILE {
            body=body.child(self.section(self.t("收集与粘贴","Capture and paste")))
                .child(self.note(self.t("在首页点「导入」，或从其他应用的分享菜单选 Tap2V。系统可能会请求粘贴权限。打开时自动保存默认关闭。","Tap Import on the main screen or share to Tap2V from another app. The system may request permission to paste. Automatic capture on open is off by default.")))
                .child(self.section(self.t("使用 Tap2V 键盘","Use the Tap2V keyboard")))
                .child(self.note(if cfg!(target_os="ios") {
                    self.t("在系统设置的「通用 → 键盘 → 键盘」中添加 Tap2V。输入时长按地球图标切换。键盘只读共享历史，无需打开「完全访问」。","Add Tap2V in Settings → General → Keyboard → Keyboards. Hold the globe key to switch keyboards. The keyboard reads shared history without Full Access.")
                }else{
                    self.t("在系统输入法设置中启用 Tap2V，在输入框中切换键盘。点按任意文字条目即可插入。","Enable Tap2V in your system keyboard settings. Switch keyboards in a text field and tap an item to insert its text.")
                }));
            if !self.demo {
                body = body.child(self.row(
                    if cfg!(target_os = "ios") {
                        self.t("打开应用设置", "Open app settings")
                    } else {
                        self.t("打开输入法设置", "Open keyboard settings")
                    },
                    "",
                    "keyboard",
                    Act::Change("keyboard-settings"),
                    cx,
                ));
            }
        } else {
            body=body.child(self.section(self.t("快速粘贴","Quick paste")))
                .child(self.note(self.t("在其他应用复制，按面板快捷键呼出历史。输入多个词可缩小范围。方向键选择，空格预览，回车粘贴。","Copy in another app and open history with your panel shortcut. Search with multiple words, select with arrow keys, preview with Space and paste with Return.")))
                .child(self.row(self.t("面板快捷键","Panel shortcut"),self.hotkey_text(&self.hotkey),"keyboard",Act::Open(Sheet::Settings(2)),cx))
                .child(self.note(format!("{}1–9  ·  {}     {}  ·  {}",self.mod_name(&self.prefs.quick),self.t("快速选择","Quick selection"),self.mod_name(&self.prefs.plain_key).trim_end_matches('+'),self.t("按住切换格式","Hold to switch format"))));
        }
        if cfg!(target_os = "macos") {
            body=body.child(self.section(self.t("系统权限","System access")))
                .child(self.note(self.t("读取权限用于保存新复制的内容。直接粘贴需要辅助功能权限，未授权时可以先复制再手动粘贴。","Clipboard access saves new copies. Direct paste needs Accessibility access. Without it you can copy and paste manually.")));
            if self.board_access >= 0 {
                body = body.child(self.row(
                    self.t("剪贴板读取权限", "Clipboard access"),
                    self.t("系统设置", "System Settings"),
                    "shield",
                    Act::Change("board-settings"),
                    cx,
                ));
            }
            #[cfg(target_os = "macos")]
            if let Some((title, app, action)) = self.target_permission() {
                body = body.child(self.row(title, app, "shield", action, cx));
            }
            body = body.child(self.row(
                self.t("直接粘贴", "Direct paste"),
                self.permission_label(),
                "return",
                Act::Permission,
                cx,
            ));
        }
        body.child(self.section(self.t("整理和保护历史","Organize and protect history")))
            .child(self.note(self.t("普通列表可手动收藏和排序。智能列表会按来源、内容、文件或日期等条件自动筛选。","Save and reorder items in regular lists. Smart lists filter by source, content, files or dates.")))
            .child(self.row(self.t("管理列表","Manage lists"),"","list",Act::Open(Sheet::Lists),cx))
            .child(self.note(self.t("历史和备份以明文保存。可排除应用或特定内容。敏感标记无法识别所有密码，复制机密前请暂停监控。","History and backups are stored in plain text. Exclude apps or content with rules. Sensitive markers cannot detect every password. Pause before copying secrets.")))
            .child(self.row(self.t("隐私与规则","Privacy and rules"),"","shield",Act::Open(Sheet::Settings(1)),cx))
            .child(self.note(if cfg!(target_vendor="apple"){self.t("同步默认关闭。仅与可信设备交换配对码。开启 iCloud 前请保存恢复密钥。","Sync is off by default. Exchange pairing codes only with trusted devices. Save the recovery key before turning on iCloud.")}else{self.t("同步默认关闭。请只与可信的局域网设备交换配对码。","Sync is off by default. Exchange pairing codes only with trusted devices on your local network.")}))
            .child(self.row(self.t("设备同步","Sync devices"),"","sync",Act::Open(Sheet::Settings(3)),cx))
    }

    fn settings(&self, tab: u8, cx: &mut Context<Self>) -> Div {
        let q = &self.prefs;
        let privacy = &self.privacy;
        let mut body = div().flex().flex_col();
        let row = |name: &'static str, value: &str, glyph: &str, action: Act| {
            (name, value.to_string(), glyph.to_string(), action)
        };
        let mut items = Vec::new();
        match tab {
            0 => {
                #[cfg(target_os = "macos")]
                if let Some((_, Some(reason))) = platform::recovery::status() {
                    use platform::recovery::Notice;
                    body=body.child(self.note(match reason {
                        Notice::Suggest=>self.t("上次运行可能意外结束。启用崩溃恢复后，Tap2V 意外退出时会在后台重新打开。","Tap2V may have closed unexpectedly. Crash recovery reopens it in the background after a crash."),
                        Notice::Frequent=>self.t("Tap2V 多次意外退出。自动恢复已关闭，请排查原因后再开启。","Repeated crashes stopped automatic recovery. Resolve the problem before enabling it again."),
                        Notice::Disk=>self.t("磁盘空间不足，已停止自动恢复。请先腾出空间。","Low disk space stopped recovery. Free up space before enabling it again."),
                        Notice::Memory=>self.t("系统因内存不足终止了 Tap2V。自动恢复已关闭。","The system ended Tap2V because of memory pressure. Automatic recovery is off."),
                        Notice::Unavailable=>self.t("无法启动崩溃恢复。请检查应用位置和数据目录权限。","Could not start recovery. Check the app location and data folder permissions."),
                    }));
                    items.push(row(
                        self.t("启用崩溃恢复", "Enable crash recovery"),
                        "",
                        "play",
                        Act::Change("recover"),
                    ));
                    items.push(row(
                        self.t("以后再说", "Not now"),
                        "",
                        "history",
                        Act::Change("recovery-later"),
                    ));
                    if reason == Notice::Suggest {
                        items.push(row(
                            self.t("不再提示", "Don't ask again"),
                            "",
                            "close",
                            Act::Change("recovery-quiet"),
                        ));
                    }
                }
                let theme = match q.theme.as_str() {
                    "dark" => self.t("深色", "Dark"),
                    "light" => self.t("浅色", "Light"),
                    _ => self.t("跟随系统", "System"),
                };
                let placement = match q.placement.as_str() {
                    "cursor" => self.t("鼠标旁", "Cursor"),
                    "menu" => self.t("菜单栏旁", "Menu bar"),
                    "center" => self.t("屏幕中央", "Center"),
                    _ => self.t("上次位置", "Last position"),
                };
                let keep = if q.keep == 0 {
                    self.t("手动", "Manual").to_string()
                } else {
                    format!("{} {}", q.keep, self.t("天", "days"))
                };
                items.extend([
                    row(
                        self.t("界面语言", "Language"),
                        self.t("简体中文", "English"),
                        "text",
                        Act::Change("language"),
                    ),
                    row(
                        self.t("外观", "Appearance"),
                        theme,
                        "color",
                        Act::Change("theme"),
                    ),
                    row(
                        self.t("预览字体", "Preview font"),
                        if q.monospaced {
                            self.t("等宽", "Monospaced")
                        } else {
                            self.t("系统", "System")
                        },
                        "text",
                        Act::Change("font"),
                    ),
                    row(
                        self.t("窗口位置", "Window position"),
                        placement,
                        "pin",
                        Act::Change("placement"),
                    ),
                    row(
                        self.t("显示面板时", "When showing panel"),
                        match q.reset {
                            0 => self.t("保持上次视图", "Keep view"),
                            1 => self.t("有新内容时重置", "Reset on new content"),
                            _ => self.t("总是重置", "Always reset"),
                        },
                        "history",
                        Act::Change("reset"),
                    ),
                    row(
                        self.t("紧凑模式", "Compact view"),
                        self.onoff(q.compact),
                        "list",
                        Act::Compact,
                    ),
                    row(
                        self.t("保持置顶", "Keep on top"),
                        self.onoff(q.pinned),
                        "pin",
                        Act::Pin,
                    ),
                    row(
                        self.t("登录时启动", "Start at login"),
                        self.onoff(self.login),
                        "play",
                        Act::Change("login"),
                    ),
                    #[cfg(target_os = "macos")]
                    row(
                        self.t("崩溃后自动恢复", "Recover after crash"),
                        platform::recovery::status()
                            .map(|(on, _)| self.onoff(on))
                            .unwrap_or(self.t("不可用", "Unavailable")),
                        "history",
                        Act::Change("recover"),
                    ),
                    row(
                        self.t("打开时保存剪贴板", "Save clipboard on open"),
                        self.onoff(q.save_on_open),
                        "copy",
                        Act::Change("save-on-open"),
                    ),
                    row(
                        self.t("默认粘贴为纯文本", "Plain text by default"),
                        self.onoff(q.plain),
                        "text",
                        Act::Change("plain"),
                    ),
                    row(
                        self.t("直接粘贴到前一个应用", "Paste into previous app"),
                        self.onoff(q.direct_paste),
                        "return",
                        Act::Change("direct-paste"),
                    ),
                    row(
                        self.t("粘贴后移至最前", "Move pasted item to top"),
                        self.onoff(q.bump),
                        "history",
                        Act::Change("bump"),
                    ),
                    row(
                        self.t("复制时播放声音", "Play sound on capture"),
                        self.onoff(q.sound),
                        "play",
                        Act::Change("sound"),
                    ),
                    row(
                        self.t("剪贴板检查间隔", "Monitor interval"),
                        &format!("{} ms", q.interval),
                        "sync",
                        Act::Change("interval"),
                    ),
                    row(
                        self.t("自动清理历史", "Remove older items"),
                        &keep,
                        "trash",
                        Act::Change("keep"),
                    ),
                    row(
                        self.t("直接粘贴权限", "Direct paste access"),
                        self.permission_label(),
                        "shield",
                        Act::Permission,
                    ),
                ]);
                if cfg!(target_vendor = "apple") {
                    items.push(row(
                        self.t("富文本预览自适应深浅色", "Adapt rich-text contrast"),
                        self.onoff(q.adaptive),
                        "rich",
                        Act::Change("adaptive"),
                    ));
                }
                if cfg!(target_os = "windows") {
                    items.push(row(
                        self.t("注册条目链接", "Register item links"),
                        "tap2v://",
                        "link",
                        Act::Change("register-links"),
                    ));
                }
                if cfg!(target_os = "macos") {
                    #[cfg(target_os = "macos")]
                    items.push(row(
                        self.t("低延迟显示（可能撕裂）", "Low latency (may tear)"),
                        self.onoff(q.fast_display),
                        "eye",
                        Act::Change("fast-display"),
                    ));
                    if self.board_access >= 0 {
                        items.push(row(
                            self.t("剪贴板读取权限", "Clipboard access"),
                            match self.board_access {
                                1 => self.t("每次询问", "Ask"),
                                2 => self.t("始终允许", "Always allow"),
                                3 => self.t("已拒绝", "Denied"),
                                _ => self.t("系统默认", "System default"),
                            },
                            "shield",
                            Act::Change("board-settings"),
                        ));
                    }
                    if q.sound {
                        items.push(row(
                            self.t("专注模式下静音", "Silence during Focus"),
                            self.onoff(q.quiet_focus),
                            "settings",
                            Act::Change("quiet-focus"),
                        ));
                    }
                    items.push(row(
                        self.t("显示菜单栏图标", "Show menu bar icon"),
                        self.onoff(q.status_icon),
                        "pin",
                        Act::Change("status-icon"),
                    ));
                    items.push(row(
                        self.t("自动获取链接标题", "Fetch link titles"),
                        self.onoff(q.fetch_titles),
                        "link",
                        Act::Change("fetch"),
                    ));
                }
            }
            1 => {
                items.extend([
                    row(
                        self.t("Excel 超过 100 KB 仅存纯文本", "Excel over 100 KB as text"),
                        self.onoff(privacy.plain_excel),
                        "text",
                        Act::Change("plain-excel"),
                    ),
                    row(
                        self.t("忽略空白内容", "Ignore whitespace"),
                        self.onoff(privacy.skip_blank),
                        "text",
                        Act::Change("blank"),
                    ),
                    row(
                        self.t("忽略自动生成的内容", "Ignore generated items"),
                        self.onoff(privacy.skip_generated),
                        "filter",
                        Act::Change("generated"),
                    ),
                    row(
                        self.t("忽略来自 iOS 的内容", "Ignore remote clipboard"),
                        self.onoff(privacy.skip_remote),
                        "sync",
                        Act::Change("remote"),
                    ),
                    row(
                        self.t("忽略大于此值的内容", "Skip larger items"),
                        &format!("{} MiB", privacy.max_bytes / (1024 * 1024)),
                        "box",
                        Act::Edit(Form::Limit),
                    ),
                    row(
                        self.t("测试当前剪贴板", "Check current clipboard"),
                        "",
                        "checklist",
                        Act::Test,
                    ),
                    row(
                        self.t("添加排除规则", "Add exclusion"),
                        "",
                        "plus",
                        Act::Edit(Form::Rule(None)),
                    ),
                    row(
                        self.t("导入规则", "Import rules"),
                        "JSON",
                        "folder",
                        Act::Rules(false),
                    ),
                    row(
                        self.t("导出规则", "Export rules"),
                        "JSON",
                        "save",
                        Act::Rules(true),
                    ),
                ]);
            }
            2 => {
                for (i, title) in [
                    self.t("激活面板", "Show panel"),
                    self.t("停止或恢复监控", "Pause or resume"),
                    self.t("粘贴最近的纯文本", "Paste latest plain text"),
                    self.t("清空系统剪贴板", "Clear clipboard"),
                    self.t("下一个列表", "Next list"),
                    self.t("上一个列表", "Previous list"),
                    self.t("显示列表菜单", "Open lists"),
                    self.t("新建文本", "New text"),
                    self.t("重置搜索和列表位置", "Reset search and list position"),
                ]
                .into_iter()
                .take(q.keys.len())
                .enumerate()
                {
                    items.push(row(
                        title,
                        &self.hotkey_text(&q.keys[i]),
                        "keyboard",
                        Act::Edit(Form::Hotkey(i)),
                    ));
                }
                items.extend([
                    row(
                        self.t("快速粘贴", "Quick paste"),
                        &format!("{}1–9", self.mod_name(&q.quick)),
                        "return",
                        Act::Change("quick"),
                    ),
                    row(
                        self.t("纯文本切换修饰键", "Plain text modifier"),
                        self.mod_name(&q.plain_key),
                        "text",
                        Act::Change("plain_key"),
                    ),
                    row(
                        self.t("Vim 导航", "Vim navigation"),
                        self.onoff(q.vim),
                        "keyboard",
                        Act::Change("vim"),
                    ),
                ]);
                if cfg!(target_os = "macos") {
                    items.push(row(
                        self.t("使用 Dvorak 键位直接粘贴", "Paste using Dvorak layout"),
                        self.onoff(q.dvorak),
                        "keyboard",
                        Act::Change("dvorak"),
                    ));
                }
            }
            3 => {
                let n = &self.network.settings;
                items.extend([
                    row(
                        self.t("局域网同步", "LAN sync"),
                        self.onoff(n.lan),
                        "sync",
                        Act::Change("lan"),
                    ),
                    row(
                        self.t("复制本机配对码", "Copy this device’s code"),
                        "",
                        "copy",
                        Act::CopyCode,
                    ),
                    row(
                        self.t("添加已知设备", "Add trusted device"),
                        "",
                        "plus",
                        Act::Edit(Form::Peer),
                    ),
                ]);
                if cfg!(target_vendor = "apple") {
                    items.extend([
                        row("iCloud", self.onoff(n.cloud), "sync", Act::Change("cloud")),
                        row(
                            self.t("复制云端恢复密钥", "Copy recovery key"),
                            "",
                            "copy",
                            Act::CopyCloud,
                        ),
                        row(
                            self.t("使用另一台设备的密钥", "Use another device’s key"),
                            "",
                            "shield",
                            Act::Edit(Form::CloudKey),
                        ),
                    ]);
                }
                if n.cloud || n.lan {
                    items.push(row(self.t("重新连接", "Reconnect"), "", "sync", Act::Sync));
                    items.push(row(
                        self.t("重新同步全部记录", "Re-sync all records"),
                        "",
                        "sync",
                        Act::ResetSync,
                    ));
                }
            }
            _ => {
                items.extend([
                    row(
                        self.t("剪贴板查看器", "Clipboard inspector"),
                        "",
                        "eye",
                        Act::Open(Sheet::Inspector),
                    ),
                    row(
                        self.t("数据库与诊断", "Storage and diagnostics"),
                        "",
                        "box",
                        Act::Open(Sheet::Storage),
                    ),
                    row(
                        self.t("添加示例内容", "Add example clips"),
                        "",
                        "text",
                        Act::ExampleClips,
                    ),
                    row(
                        self.t("添加示例列表", "Add example lists"),
                        "",
                        "list",
                        Act::ExampleLists,
                    ),
                    row(
                        self.t("整理数据库", "Optimize storage"),
                        "",
                        "box",
                        Act::Maintain,
                    ),
                    row(
                        self.t("导入备份", "Import backup"),
                        "Tap2V JSON",
                        "folder",
                        Act::Archive(false),
                    ),
                    row(
                        self.t("导出备份", "Export backup"),
                        "Tap2V JSON",
                        "save",
                        Act::Archive(true),
                    ),
                    row(
                        self.t("清空系统剪贴板", "Clear system clipboard"),
                        "",
                        "clipboard",
                        Act::ClearBoard,
                    ),
                    row(
                        self.t("清理未收藏历史", "Clear unsaved history"),
                        "",
                        "trash",
                        Act::Open(Sheet::Confirm(Removal::History)),
                    ),
                    row(
                        self.t("删除全部历史", "Delete all history"),
                        "",
                        "trash",
                        Act::Open(Sheet::Confirm(Removal::All)),
                    ),
                ]);
            }
        }
        if platform::MOBILE && tab == 0 {
            items.extend([
                row(
                    self.t("轻触条目", "Tap item"),
                    if q.tap_copy {
                        self.t("复制", "Copy")
                    } else {
                        self.t("预览", "Preview")
                    },
                    "eye",
                    Act::Change("tap-copy"),
                ),
                row(
                    self.t("键盘扩展紧凑模式", "Compact keyboard extension"),
                    self.onoff(q.compact_keyboard),
                    "keyboard",
                    Act::Change("compact-keyboard"),
                ),
            ]);
        }
        if tab == 0 {
            items.extend([
                row(
                    self.t("多文件保存为一条", "Group copied files"),
                    self.onoff(q.group_files),
                    "file",
                    Act::Change("group-files"),
                ),
                row(
                    self.t("识别 HEX 颜色", "Recognize HEX colors"),
                    self.onoff(q.recognize_hex),
                    "color",
                    Act::Change("recognize-hex"),
                ),
            ]);
        }
        if tab == 0 {
            items.push(row(
                self.t("快速入门与权限", "Getting started and access"),
                "Tap2V",
                "checklist",
                Act::Open(Sheet::Guide),
            ));
        }
        for (name, value, glyph, action) in items {
            if platform::MOBILE
                && matches!(
                    action,
                    Act::Pin
                        | Act::Permission
                        | Act::Change(
                            "reset"
                                | "interval"
                                | "login"
                                | "placement"
                                | "direct-paste"
                                | "bump"
                                | "sound"
                                | "plain-excel"
                        )
                )
            {
                continue;
            }
            #[cfg(target_os = "macos")]
            if action == Act::Permission
                && let Some((title, app, access)) = self.target_permission()
            {
                body = body.child(self.row(title, app, "shield", access, cx));
            }
            if cfg!(target_os = "windows") && action == Act::Permission {
                continue;
            }
            if let Act::Edit(Form::Hotkey(i)) = &action {
                if *i == 0 {
                    body = body.child(self.section(self.t("全局快捷键", "System-wide shortcuts")));
                } else if *i == GLOBAL_KEYS {
                    body = body.child(self.section(self.t("面板内快捷键", "Panel shortcuts")));
                }
            }
            body = body.child(self.row(name, value, &glyph, action, cx));
        }
        match tab{
            0=>{
                if cfg!(target_os="macos"){body=body.child(self.note(self.t("开启标题获取后，Tap2V 会访问新复制的 HTTPS 链接。带查询参数、账号或密码的链接会跳过。","Title lookup visits new HTTPS links. URLs with queries or credentials are skipped.")));}
                if platform::MOBILE {
                    body=body.child(self.note(self.t("打开时保存仅在应用进入前台时读取剪贴板。系统可能会询问粘贴权限。", "Save on open reads the clipboard only when entering the foreground. The system may ask for paste access.")));
                }
                body.child(self.note(self.t("自动清理会保留已加入普通列表的条目。","Items in regular lists are kept during automatic cleanup.")))
            },
            1=>{
                body=body.child(self.section(self.t("排除规则","Exclusions")));
                for (i,r) in privacy.exclusions.iter().enumerate(){
                    body=body.child(div().flex().items_center()
                        .child(div().min_w_0().flex_1().child(self.row(r.name.clone(),snippet(&r.rule.value,26),"filter",Act::Edit(Form::Rule(Some(i))),cx)))
                        .child(self.item_action("rename-rule",i,"edit",Act::Edit(Form::RuleName(i)),false,cx))
                        .child(self.item_action("toggle-rule",i,"check",Act::ToggleRule(i),r.enabled,cx))
                        .child(self.item_action("remove-rule",i,"trash",Act::Open(Sheet::Confirm(Removal::Rule(i))),false,cx)));
                }
                body=body.child(self.section(self.t("从预设创建规则","Start with a preset")));
                let mut choices=div().flex().flex_wrap().gap_2();
                for (key,zh,en,field,op,value) in [
                    ("tmp","临时文件","Temporary files",Field::FileName,Match::Glob,"*.tmp"),
                    ("images","所有图片","All images",Field::Type,Match::Equals,"public.image"),
                    ("files","文件","Files",Field::Kind,Match::Equals,"file"),
                    ("certificate","证书与私钥","PEM certificates and keys",Field::Text,Match::Regex,r"-----BEGIN ([A-Z0-9 ]*PRIVATE KEY|CERTIFICATE)-----"),
                    ("uu","UU 远程","UU Remote",Field::App,Match::Regex,r"^(网易\s*)?UU\s*(远程|Remote)$"),
                    ("mi","小米互联","Xiaomi Interconnect",Field::App,Match::Regex,r"^(小米互联服务|Xiaomi Interconnect(ivity)?)$"),
                ] {
                    choices=choices.child(self.button(key,self.t(zh,en),"plus",Act::Preset(field,op,value),false,cx));
                }
                body=body.child(choices);
                body.child(self.note(self.t("始终忽略标记为机密或临时的内容。排除规则在写入历史前生效。","Concealed and transient items are always ignored. Filters apply before storage.")))
            }
            2=>body.child(self.note(if cfg!(target_os="windows") {
                self.t("用 ↑ ↓ 选择、空格预览、回车粘贴、Tab 切换列表、Ctrl+N 新建、Ctrl+E 编辑、Ctrl+S 保存、Ctrl+B 切换紧凑模式。","Use arrows to select, Space to preview, Enter to paste and Tab to switch lists. Ctrl+N creates a clip, Ctrl+E edits, Ctrl+S saves and Ctrl+B toggles compact view.")
            } else {self.t("窗口内可用 ↑ ↓ 选择、空格预览、回车粘贴、Tab 切换列表、⌘N 新建、⌘E 编辑、⌘S 保存、⌘B 切换紧凑模式。","Use arrows to select, Space to preview, Enter to paste and Tab to switch lists. ⌘N creates a clip, ⌘E edits, ⌘S saves and ⌘B toggles compact view.")})),
            3=>{
                body=body.child(self.note(self.t("在同一局域网内互相添加配对码。云端同步前，在新设备输入原设备的恢复密钥。","Add codes on both devices over LAN. Enter the original recovery key before enabling iCloud on another device.")));
                for (i,peer) in self.network.settings.peers.iter().enumerate(){
                    body=body.child(self.row(peer.label(),self.t("移除","Remove"),"close",Act::ForgetPeer(i),cx));
                }
                body=body.child(self.section(self.t("同步日志","Sync log")));
                if self.network.last_sync > 0 {
                    body=body.child(self.note(format!("{}  ·  {}", self.t("最近交换记录","Last exchange"),self.time(self.network.last_sync))));
                }
                if !self.network.log.is_empty(){
                    body=body.child(self.row(self.t("复制同步日志","Copy sync log"),"","copy",Act::CopyLog,cx));
                } else {
                    body=body.child(self.note(self.t("本次启动尚无同步事件","No sync events in this session")));
                }
                if !self.network.log.is_empty() || self.network.last_sync > 0 {
                    body=body.child(self.row(self.t("清除本机日志","Clear local log"),"","trash",Act::ClearLog,cx));
                }
                for (time,s) in &self.network.log{body=body.child(self.note(format!("{}  ·  {}",self.time(*time),self.sync_text(*s))));}
                body
            }
            _=>body.child(self.note(self.t("备份包含剪贴板原文和附件。请将文件保存在安全位置。","Backups contain original text and attachments. Save the file in a private location.")))
                .child(self.note(format!("Tap2V  ·  {}",env!("CARGO_PKG_VERSION")))),
        }
    }
    fn item_action(
        &self,
        name: &'static str,
        index: usize,
        glyph: &str,
        action: Act,
        on: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let p = self.colors;
        div()
            .id((name, index))
            .flex_none()
            .size(px(30.))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .rounded_md()
            .when(on, |d| d.bg(rgb(p.selected)))
            .hover(move |d| d.bg(rgb(p.hover)))
            .child(icon(glyph, if on { p.accent } else { p.muted }, 15.))
            .on_click(cx.listener(move |s, _, w, cx| s.act(action.clone(), w, cx)))
    }

    fn actions(&self, cx: &mut Context<Self>) -> Div {
        let mut body = div().flex().flex_col();
        let Some(r) = self.rows.get(self.at) else {
            return body;
        };
        body = body.child(self.note(snippet(&r.text, 150)));
        let mut choices = vec![
            (
                self.t("按原格式粘贴", "Paste original"),
                "return",
                Act::Paste(PasteMode::Original),
            ),
            (
                self.t("粘贴为纯文本", "Paste plain text"),
                "text",
                Act::Paste(PasteMode::Plain),
            ),
            (
                self.t("复制原始内容", "Copy original"),
                "copy",
                Act::Copy(PasteMode::Original),
            ),
            (
                self.t("复制为纯文本", "Copy plain text"),
                "copy",
                Act::Copy(PasteMode::Plain),
            ),
            (
                self.t("添加至列表", "Add to list"),
                "folder",
                Act::Open(Sheet::AddTo),
            ),
            (
                self.t("快速预览", "Preview"),
                "eye",
                Act::Open(Sheet::Preview),
            ),
            (self.t("编辑标题", "Edit title"), "edit", Act::Title),
        ];
        if !platform::MOBILE {
            choices.push((
                self.t("在独立置顶窗口中打开", "Open in pinned window"),
                "pin",
                Act::Float,
            ));
        }
        if self
            .db
            .index
            .list(&self.active)
            .is_some_and(|l| l.filter.is_none())
        {
            choices.push((
                self.t("从当前列表移除", "Remove from this list"),
                "close",
                Act::RemoveFrom,
            ));
        }
        if r.kind.textual() || r.kind == Kind::Image {
            choices.push((self.t("编辑内容", "Edit content"), "edit", Act::Body));
        }
        if r.kind == Kind::Link {
            choices.push((
                self.t("在浏览器中打开", "Open in browser"),
                "link",
                Act::Launch,
            ));
        }
        if !r.files.is_empty() {
            choices.extend([
                (
                    self.t("复制完整路径", "Copy paths"),
                    "copy",
                    Act::Copy(PasteMode::Paths),
                ),
                (
                    self.t("粘贴完整路径", "Paste paths"),
                    "return",
                    Act::Paste(PasteMode::Paths),
                ),
                (
                    self.t("在文件夹中显示", "Show in folder"),
                    "folder",
                    Act::Reveal,
                ),
                (
                    self.t("排除此扩展名", "Exclude extension"),
                    "filter",
                    Act::RuleFor(Field::Extension),
                ),
                (
                    self.t("排除此文件名", "Exclude file name"),
                    "filter",
                    Act::RuleFor(Field::FileName),
                ),
                (
                    self.t("排除所在目录", "Exclude parent directory"),
                    "filter",
                    Act::RuleFor(Field::Directory),
                ),
            ]);
        }
        if r.kind.textual() {
            choices.extend([
                (
                    self.t("粘贴为星号列表", "Paste with stars"),
                    "list",
                    Act::Paste(PasteMode::Star),
                ),
                (
                    self.t("粘贴为短横线列表", "Paste with dashes"),
                    "list",
                    Act::Paste(PasteMode::Dash),
                ),
                (
                    self.t("粘贴为编号列表", "Paste numbered list"),
                    "list",
                    Act::Paste(PasteMode::Numbered),
                ),
                (
                    self.t("移除项目符号并粘贴", "Paste without bullets"),
                    "list",
                    Act::Paste(PasteMode::NoBullets),
                ),
                (
                    self.t("复制为星号列表", "Copy with stars"),
                    "copy",
                    Act::Copy(PasteMode::Star),
                ),
                (
                    self.t("复制为短横线列表", "Copy with dashes"),
                    "copy",
                    Act::Copy(PasteMode::Dash),
                ),
                (
                    self.t("复制为编号列表", "Copy numbered list"),
                    "copy",
                    Act::Copy(PasteMode::Numbered),
                ),
                (
                    self.t("移除项目符号并复制", "Copy without bullets"),
                    "copy",
                    Act::Copy(PasteMode::NoBullets),
                ),
            ]);
        }
        choices.extend([
            (
                self.t("复制 Tap2V 链接", "Copy Tap2V link"),
                "link",
                Act::Link,
            ),
            (self.t("保存到文件", "Save to file"), "save", Act::Save),
            (self.t("分享", "Share"), "share", Act::Share),
            (
                self.t("排除来源应用", "Exclude source app"),
                "shield",
                Act::RuleFor(Field::App),
            ),
            (
                self.t("排除此类型", "Exclude this type"),
                "shield",
                Act::RuleFor(Field::Type),
            ),
            (
                self.t("排除相似内容", "Exclude matching text"),
                "shield",
                Act::RuleFor(Field::Text),
            ),
            (self.t("全选", "Select all"), "checklist", Act::SelectAll),
            (self.t("删除", "Delete"), "trash", Act::Delete),
        ]);
        let target: String = if self.prefs.direct_paste && !platform::MOBILE && !self.demo {
            platform::invoke("paste-app", &json!({})).unwrap_or_default()
        } else {
            String::new()
        };
        for (title, glyph, a) in choices {
            if (platform::MOBILE && a == Act::Reveal)
                || ((platform::MOBILE || !self.prefs.direct_paste) && matches!(a, Act::Paste(_)))
            {
                continue;
            }
            let value = if matches!(a, Act::Paste(_)) && !target.is_empty() {
                format!("→ {}", snippet(&target, 48))
            } else {
                String::new()
            };
            body = body.child(self.row(title, value, glyph, a, cx));
        }
        body
    }
    fn lists(&self, cx: &mut Context<Self>) -> Div {
        let adding = self.sheet == Sheet::AddTo;
        let mut body = div().flex().flex_col().child(self.row(
            self.t("新建普通列表", "New list"),
            "",
            "plus",
            Act::Edit(Form::ListName(None)),
            cx,
        ));
        if !adding {
            body = body.child(self.row(
                self.t("新建智能列表", "New smart list"),
                "",
                "filter",
                Act::NewSmart,
                cx,
            ));
        }
        if !adding
            && let Some(l) = self.db.index.list(&self.active)
            && l.filter.is_none()
        {
            body = body.child(self.row(
                self.t("按复制时间排序", "Sort by copy time"),
                snippet(&l.name, 22),
                "history",
                Act::SortByTime(l.id.clone()),
                cx,
            ));
        }
        body = body.child(self.section(self.t("我的列表", "My lists")));
        for (i, l) in self.db.index.lists.iter().enumerate() {
            let smart = l.filter.is_some();
            if adding && smart {
                continue;
            }
            let act = if adding {
                Act::Add(l.id.clone())
            } else {
                Act::Tab(l.id.clone())
            };
            let count = if smart {
                self.t("智能", "Smart").into()
            } else {
                l.members
                    .iter()
                    .filter(|id| self.db.index.get(id).is_some())
                    .count()
                    .to_string()
            };
            let mut row =
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(div().flex_1().min_w_0().child(self.row(
                        if !platform::MOBILE && !adding && i < 9 {
                            format!("{}   {}", i + 1, l.name)
                        } else {
                            l.name.clone()
                        },
                        count,
                        if smart { "filter" } else { "folder" },
                        act,
                        cx,
                    )));
            if !adding {
                let edit = if smart {
                    Act::EditSmart(l.id.clone())
                } else {
                    Act::Edit(Form::ListName(Some(l.id.clone())))
                };
                row = row
                    .child(self.item_action("list-edit", i, "edit", edit, false, cx))
                    .child(self.item_action(
                        "list-left",
                        i,
                        "back",
                        Act::ReorderList(i, -1),
                        false,
                        cx,
                    ))
                    .child(self.item_action(
                        "list-right",
                        i,
                        "next",
                        Act::ReorderList(i, 1),
                        false,
                        cx,
                    ))
                    .child(self.item_action(
                        "list-remove",
                        i,
                        "trash",
                        Act::Open(Sheet::Confirm(Removal::Collection(l.id.clone()))),
                        false,
                        cx,
                    ));
            }
            body = body.child(row);
        }
        body.child(self.note(self.t(
            "拖动条目到列表标签即可收藏。普通列表中可拖动排序。",
            "Drag a clip to a list tab. Reorder tabs and list items by dragging. Press 1–9 to open a list.",
        )))
    }
    pub(super) fn condition_name(&self, f: Field) -> &'static str {
        match f {
            Field::App => self.t("来源应用", "Source app"),
            Field::Text => self.t("内容", "Text"),
            Field::Title => self.t("标题", "Title"),
            Field::Kind => self.t("内容类型", "Content type"),
            Field::FileName => self.t("文件名", "File name"),
            Field::Extension => self.t("扩展名", "Extension"),
            Field::Path => self.t("路径", "Path"),
            Field::Directory => self.t("目录", "Directory"),
            Field::Type => self.t("剪贴板类型", "Clipboard type"),
            Field::Date => self.t("日期", "Date"),
        }
    }
    fn match_name(&self, op: Match) -> &'static str {
        match op {
            Match::Contains => self.t("包含", "Contains"),
            Match::Equals => self.t("等于", "Equals"),
            Match::Prefix => self.t("前缀", "Starts with"),
            Match::Regex => self.t("正则表达式", "Regular expression"),
            Match::Glob => self.t("通配符", "Wildcard"),
        }
    }
    fn smart(&self, cx: &mut Context<Self>) -> Div {
        let mut body = div().flex().flex_col();
        if let Some(list) = &self.draft
            && let Some(filter) = &list.filter
        {
            body = body
                .child(self.row(
                    self.t("名称", "Name"),
                    list.name.clone(),
                    "edit",
                    Act::Edit(Form::SmartName),
                    cx,
                ))
                .child(self.row(
                    self.t("满足下列条件", "Match conditions"),
                    if filter.any {
                        self.t("任一", "Any")
                    } else {
                        self.t("全部", "All")
                    },
                    "filter",
                    Act::Any,
                    cx,
                ));
            for (i, c) in filter.conditions.iter().enumerate() {
                body = body.child(
                    div()
                        .flex()
                        .items_center()
                        .child(div().min_w_0().flex_1().child(self.row(
                            format!(
                                "{}  {} · {}",
                                i + 1,
                                self.condition_name(c.field),
                                self.match_name(c.op)
                            ),
                            c.value.clone(),
                            "edit",
                            Act::Edit(Form::Condition(Some(i))),
                            cx,
                        )))
                        .child(self.item_action(
                            "drop-condition",
                            i,
                            "trash",
                            Act::DropClause(i),
                            false,
                            cx,
                        )),
                );
            }
            body = body.child(self.row(
                self.t("添加条件", "Add condition"),
                "",
                "plus",
                Act::Edit(Form::Condition(None)),
                cx,
            ));
        }
        body
    }
    fn edit_tools(&self, find: bool, cx: &mut Context<Self>) -> Div {
        #[cfg(target_os = "macos")]
        if !find && self.editor.tools.open {
            return self.writing_bar(cx);
        }
        let buttons = if find {
            [
                ("prev", self.t("上一处", "Previous"), TextTool::Next(true)),
                ("next", self.t("下一处", "Next"), TextTool::Next(false)),
                (
                    "replace",
                    self.t("替换", "Replace"),
                    TextTool::Replace(false),
                ),
                (
                    "replace-all",
                    self.t("全部替换", "Replace all"),
                    TextTool::Replace(true),
                ),
            ]
        } else {
            [
                (
                    "find",
                    self.t("查找与替换", "Find & replace"),
                    TextTool::Find,
                ),
                ("uppercase", self.t("大写", "Uppercase"), TextTool::Upper),
                ("lowercase", self.t("小写", "Lowercase"), TextTool::Lower),
                (
                    "capitalize",
                    self.t("首字母大写", "Capitalize"),
                    TextTool::Capitalize,
                ),
            ]
        };
        let mut bar = div().flex().flex_wrap().gap_2().flex_none();
        for (id, label, tool) in buttons.into_iter().chain([
            ("undo-edit", self.t("撤销", "Undo"), TextTool::Undo),
            ("redo-edit", self.t("重做", "Redo"), TextTool::Redo),
        ]) {
            bar = bar.child(self.button(id, label, "", Act::Text(tool), id == "next", cx));
        }
        #[cfg(target_os = "macos")]
        if !find {
            bar = bar.child(self.button(
                "system-tools",
                self.t("系统文字工具", "Text services"),
                "",
                Act::Text(TextTool::Writing(writing::Command::Toggle)),
                false,
                cx,
            ));
        }
        if matches!(self.sheet, Sheet::Edit(Form::Body(_))) {
            bar = bar.child(self.button(
                "save-text-copy",
                self.t("另存为新文本", "Save text copy"),
                "copy",
                Act::SaveTextCopy,
                false,
                cx,
            ));
        }
        bar
    }
    fn find_form(&self, cx: &mut Context<Self>) -> Div {
        let Some(state) = self.find.as_ref() else {
            return div();
        };
        let p = self.colors;
        let mut form = div().flex().flex_col().gap_2();
        for (replace, label, hint) in [
            (
                false,
                self.t("查找", "Find"),
                self.t("输入需要查找的文字", "Enter text to find"),
            ),
            (
                true,
                self.t("替换为", "Replace with"),
                self.t("留空会删除匹配文字", "Leave empty to remove matches"),
            ),
        ] {
            let active = state.replacing == replace;
            let field = div()
                .h(px(42.))
                .flex_none()
                .px_3()
                .py_2()
                .border_1()
                .rounded_lg()
                .bg(rgb(p.card))
                .border_color(rgb(if active { p.accent } else { p.line }));
            let field = if active {
                field.child(self.input(hint, false, cx))
            } else {
                let text = &state.other.value;
                field
                    .cursor_text()
                    .text_ellipsis()
                    .text_color(rgb(if text.is_empty() { p.muted } else { p.ink }))
                    .child(if text.is_empty() {
                        hint.to_owned()
                    } else {
                        snippet(text, 100)
                    })
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|panel, _, w, cx| {
                            panel.act(Act::Text(TextTool::Switch), w, cx)
                        }),
                    )
            };
            form = form
                .child(
                    div()
                        .px_1()
                        .text_size(px(12.))
                        .text_color(rgb(p.sub))
                        .child(label),
                )
                .child(field);
        }
        form = form.child(self.edit_tools(true, cx));
        let needle = if state.replacing {
            &state.other.value
        } else {
            &self.editor.value
        };
        let doc = &state.document;
        let selected = doc.selection();
        if !needle.is_empty() && doc.value[selected.clone()] == *needle {
            let left = &doc.value[..selected.start];
            let begin = left.char_indices().rev().nth(33).map_or(0, |(i, _)| i);
            let mut preview = left[begin..].replace(['\n', '\r'], " ");
            let start = preview.len();
            preview.push_str(&snippet(needle, 72));
            let end = preview.len();
            preview.push_str(&snippet(&doc.value[selected.end..], 48).replace(['\n', '\r'], " "));
            form = form.child(div().bg(rgb(p.card)).rounded_lg().p_3().child(
                StyledText::new(preview).with_highlights([(
                    start..end,
                    HighlightStyle {
                        background_color: Some(rgb(p.selected).into()),
                        color: Some(rgb(p.accent).into()),
                        ..Default::default()
                    },
                )]),
            ));
        }
        form.child(self.note(self.t(
            "区分大小写。点按完成返回正文，保存前不会修改历史。",
            "Case sensitive. Done returns to the draft. Save it to update your history.",
        )))
    }
    fn form(&mut self, f: Form, cx: &mut Context<Self>) -> Div {
        if f == Form::Find {
            return self.find_form(cx);
        }
        let p = self.colors;
        let multi = self.multiline();
        let mut body = div().flex().flex_col().gap_2();
        if matches!(f, Form::Rule(_) | Form::Condition(_)) {
            let field = self.condition.field;
            body = body.child(self.row(
                self.t("匹配字段", "Field"),
                self.condition_name(field),
                "filter",
                Act::Field,
                cx,
            ));
            if !matches!(field, Field::Date | Field::Directory) {
                body = body.child(self.row(
                    self.t("匹配方式", "Match"),
                    self.match_name(self.condition.op),
                    "text",
                    Act::Op,
                    cx,
                ));
            }
            if field == Field::FileName && self.condition.op == Match::Glob {
                body=body.child(self.note(self.t("用 * 匹配任意字符，用 ? 匹配一个字符。也可以输入 .log 匹配扩展名。","Use * for any number of characters, ? for one, or .log to match the extension.")));
            }
            if !matches!(field, Field::Date | Field::Kind) {
                body = body.child(self.row(
                    self.t("区分大小写", "Case sensitive"),
                    self.onoff(self.condition.sensitive),
                    "check",
                    Act::Sensitive,
                    cx,
                ));
            }
            if !platform::MOBILE
                && matches!(
                    field,
                    Field::App
                        | Field::Directory
                        | Field::FileName
                        | Field::Extension
                        | Field::Path
                )
            {
                let label = match field {
                    Field::App => self.t("选择应用…", "Choose app…"),
                    Field::Directory => self.t("选择文件夹…", "Choose folder…"),
                    _ => self.t("选择文件…", "Choose file…"),
                };
                body = body.child(self.row(label, "", "file", Act::BrowseRule, cx));
            }
            let options: &[(&str, &str, &str)] = match field {
                Field::Date => &[
                    ("today", "今天", "Today"),
                    ("yesterday", "昨天", "Yesterday"),
                    ("week", "本周", "This week"),
                    ("month", "本月", "This month"),
                    ("year", "今年", "This year"),
                ],
                Field::Kind => &[
                    ("text", "文本", "Text"),
                    ("rich", "富文本", "Rich text"),
                    ("image", "图片", "Image"),
                    ("link", "链接", "Link"),
                    ("file", "文件", "File"),
                    ("pdf", "PDF", "PDF"),
                    ("color", "颜色", "Color"),
                ],
                _ => &[],
            };
            if !options.is_empty() {
                let mut values = div().flex().flex_wrap().gap_2();
                for &(key, zh, en) in options {
                    values = values.child(self.button(
                        key,
                        self.t(zh, en),
                        "",
                        Act::RuleValue(key),
                        self.editor.value == key,
                        cx,
                    ));
                }
                body = body.child(values);
            }
        }
        let hint = match f {
            Form::Hotkey(_) if cfg!(target_os = "windows") => "ctrl-shift-v",
            Form::Hotkey(_) => "cmd-shift-v",
            Form::Limit => "32",
            Form::Peer => "tap2v1@…",
            Form::CloudKey => "tap2v-cloud:…",
            Form::Image(_) => self.t("底部标注文字（可选）", "Caption (optional)"),
            Form::Rule(_) | Form::Condition(_) => match self.condition.field {
                Field::Date => "today / yesterday / week / month / year",
                Field::Kind => "text / rich / image / link / file / pdf / color",
                Field::Extension => "pdf",
                Field::Type => "public.image",
                Field::App => "com.apple.Safari",
                _ => self.t("输入需要匹配的内容", "Enter a value"),
            },
            _ => self.t("在这里输入…", "Type here…"),
        };
        if let Form::Image(ref id) = f
            && let Some(row) = self.db.index.get(id).cloned()
        {
            if let Some(image) = self.thumbnail(&row, cx) {
                body = body.child(self.markup_preview(image, cx));
            }
            let mut controls = div().flex().flex_wrap().gap_2();
            for (i, title) in [
                self.t("左", "Left"),
                self.t("上", "Top"),
                self.t("右", "Right"),
                self.t("下", "Bottom"),
            ]
            .iter()
            .enumerate()
            {
                controls = controls.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1()
                        .text_size(px(12.))
                        .child(*title)
                        .child(self.item_action(
                            "crop-reduce",
                            i,
                            "back",
                            Act::Crop(i, -5),
                            false,
                            cx,
                        ))
                        .child(format!("{}%", self.crop[i]))
                        .child(self.item_action("crop-add", i, "next", Act::Crop(i, 5), false, cx)),
                );
            }
            body = body.child(controls);
        }
        body = body.child(
            div()
                .h(px(if multi { 270. } else { 46. }))
                .px_3()
                .py_2()
                .border_1()
                .border_color(rgb(p.accent))
                .rounded_lg()
                .bg(rgb(p.card))
                .child(self.input(hint, multi, cx)),
        );
        if multi {
            body = body.child(self.edit_tools(false, cx));
        }
        let help = match f {
            Form::Hotkey(i) if i >= GLOBAL_KEYS => self.t(
                "仅在历史、预览或列表面板生效。输入组合键，例如 ctrl-shift-l。留空可取消绑定。",
                "Only in history, preview or lists. Enter a shortcut such as ctrl-shift-l. Leave blank to unbind.",
            ),
            Form::Hotkey(_) if cfg!(target_os = "windows") => self.t(
                "输入组合键，例如 ctrl-alt-v。留空可取消绑定。",
                "Enter a shortcut such as ctrl-alt-v. Leave blank to unbind.",
            ),
            Form::Hotkey(_) => self.t(
                "输入组合键，例如 cmd-alt-v。留空可取消绑定。",
                "Enter a shortcut such as cmd-alt-v. Leave blank to unbind.",
            ),
            Form::Limit => self.t(
                "单位 MiB，填 0 关闭用户限制。单条记录安全上限为 128 MiB。",
                "Enter MiB. 0 disables the user limit. Individual items are capped at 128 MiB.",
            ),
            Form::Body(_) => self.t(
                "修改后点保存会用纯文本替换正文。另存为新文本可保留原条目。",
                "Saving edits replaces the content with plain text. Save a text copy to keep the original.",
            ),
            Form::Image(_) => self.t(
                "拖动或依次点按图片的两个对角。灰色区域会被裁掉，保存为 PNG。",
                "Drag or tap two opposite corners. Shaded edges are cropped. Saves as PNG.",
            ),
            Form::Peer => self.t(
                "仅添加你信任的设备，并在对方设备上添加本机配对码。",
                "Only add trusted devices. Also add your code on the other device.",
            ),
            Form::CloudKey => self.t(
                "密钥将替换本机恢复密钥。请先保留原密钥。",
                "This replaces your local recovery key. Keep a copy of the previous one.",
            ),
            _ if platform::MOBILE => self.t("点按右上角保存更改", "Tap Save to apply changes"),
            _ if cfg!(target_os = "windows") => self.t(
                "按 Ctrl+S 保存，Esc 返回",
                "Press Ctrl+S to save or Esc to go back",
            ),
            _ => self.t("按 ⌘S 保存，Esc 返回", "Press ⌘S to save or Esc to go back"),
        };
        body.child(self.note(help))
    }
    fn unsaved(&self, form: &Form, cx: &mut Context<Self>) -> Div {
        let message = match form {
            Form::NewText => self.t("新条目还没有保存。", "This new clip hasn't been saved."),
            Form::Title(_) => self.t("标题有未保存的改动。", "The title has unsaved changes."),
            Form::Image(_) => self.t("图片有未保存的改动。", "The image has unsaved changes."),
            _ => self.t("正文有未保存的改动。", "The text has unsaved changes."),
        };
        div()
            .py_8()
            .px_5()
            .flex()
            .flex_col()
            .items_center()
            .gap_3()
            .child(icon("edit", self.colors.accent, 28.))
            .child(div().font_weight(FontWeight::SEMIBOLD).child(message))
            .child(self.note(self.t(
                "如果不保存，离开后这些改动将丢失。",
                "If you leave without saving, your changes will be lost.",
            )))
            .child(
                div()
                    .flex()
                    .gap_3()
                    .when(self.narrow, |d| d.flex_col())
                    .child(self.button(
                        "draft-save",
                        self.t("保存", "Save"),
                        "check",
                        Act::Submit,
                        true,
                        cx,
                    ))
                    .child(self.button(
                        "draft-keep",
                        self.t("继续编辑", "Keep editing"),
                        "",
                        Act::Back,
                        false,
                        cx,
                    ))
                    .child(
                        self.button(
                            "draft-discard",
                            self.t("不保存", "Don't save"),
                            "",
                            Act::DiscardDraft,
                            false,
                            cx,
                        )
                        .text_color(rgb(self.colors.bad)),
                    ),
            )
    }
    fn confirm(&self, r: Removal, cx: &mut Context<Self>) -> Div {
        let message=match &r{
            #[cfg(target_os = "macos")]
            Removal::EnableDvorak=>self.t("当前键盘布局按住 ⌘ 时，Dvorak 的 V 键可能会触发其他命令。仅在需要此键位时继续。若直接粘贴失效，请关闭此选项。","With the current layout, pressing Command and the Dvorak V key may trigger another command. Continue only if you need this mapping. If paste stops working, turn it off.").into(),
            Removal::EnableCloud=>self.t("将本机历史和列表加密后与当前 iCloud 账号合并。若已有其他设备，请先在设置中输入其恢复密钥。","Merge encrypted local history and lists with the current iCloud account. If another device is in use, enter its recovery key in Settings first.").into(),
            Removal::Resync=>self.t("向已开启的同步目标重新发送全部历史、列表和删除记录？若云端已清空，重新同步会再次上传本机历史。","Send all history, lists and deletions to enabled destinations again? This will repopulate a cleared cloud store.").into(),
            Removal::Collection(_)=>self.t("删除这个列表？其中的剪贴板条目会保留。","Delete this list? Its clips will be kept.").into(),
            Removal::Selection(ids)=>format!("{} {} {}",self.t("删除选中的","Delete"),ids.len(),self.t("条记录？","items?")),
            Removal::ResetLocal=>self.t("删除本机历史、列表、附件和同步进度？此操作不可撤销。保留偏好、规则和配对，不会删除其他设备的记录。重新同步可能恢复远端内容。","Erase local history, lists, attachments and sync progress? This cannot be undone. Preferences, rules and pairings stay. Other devices keep their data. Syncing again may restore remote records.").into(),
            Removal::Repair=>self.t("移除普通列表中已删除条目的引用？此操作会同步到其他设备。","Remove references to deleted items from regular lists? Changes will sync to other devices.").into(),
            Removal::Rule(_)=>self.t("删除此排除规则？","Remove this exclusion?").into(),
            Removal::History=>self.t("清空未加入普通列表的历史？此操作不可撤销。","Clear history outside regular lists? This cannot be undone.").into(),
            Removal::All=>self.t("删除所有历史，包括已收藏内容？删除将同步到已配对设备，无法撤销。","Delete all clips, including saved items? This syncs to paired devices and cannot be undone.").into(),
        };
        let (symbol, color, label) = match r {
            #[cfg(target_os = "macos")]
            Removal::EnableDvorak => (
                "keyboard",
                self.colors.accent,
                self.t("继续启用", "Enable anyway"),
            ),
            Removal::EnableCloud => (
                "sync",
                self.colors.accent,
                self.t("开启同步", "Enable sync"),
            ),
            Removal::Resync => ("sync", self.colors.accent, self.t("重新同步", "Re-sync")),
            Removal::ResetLocal => (
                "trash",
                self.colors.bad,
                self.t("重置本机", "Reset locally"),
            ),
            Removal::Repair => ("box", self.colors.accent, self.t("修复", "Repair")),
            _ => ("trash", self.colors.bad, self.t("确认删除", "Delete")),
        };
        div()
            .py_8()
            .px_5()
            .flex()
            .flex_col()
            .gap_4()
            .items_center()
            .child(icon(symbol, color, 28.))
            .child(message)
            .child(
                div()
                    .flex()
                    .gap_3()
                    .child(self.button(
                        "cancel-delete",
                        self.t("取消", "Cancel"),
                        "",
                        Act::Back,
                        false,
                        cx,
                    ))
                    .child(self.button("confirm-delete", label, "", Act::Confirm, true, cx)),
            )
    }
    fn storage(&self, cx: &mut Context<Self>) -> Div {
        let mut body = div().flex().flex_col().gap_1();
        let Some(r) = &self.report else {
            return body.child(self.note(self.t("正在检查数据库…", "Checking database…")));
        };
        let ok = if r.quick_check {
            self.t("正常", "OK")
        } else {
            self.t("需要检查", "Attention required")
        };
        for (name, value) in [
            (self.t("SQLite 完整性", "SQLite integrity"), ok.to_string()),
            (self.t("磁盘占用", "On disk"), size_label(r.bytes as usize)),
            (self.t("剪贴板历史", "History"), r.history.to_string()),
            (self.t("独立附件", "Attachments"), r.attachments.to_string()),
            (
                self.t("普通列表", "Regular lists"),
                r.lists.saturating_sub(r.smart_lists).to_string(),
            ),
            (self.t("智能列表", "Smart lists"), r.smart_lists.to_string()),
            (
                self.t("删除同步标记", "Deletion records"),
                r.tombstones.to_string(),
            ),
        ] {
            body = body.child(
                div()
                    .flex()
                    .justify_between()
                    .px_3()
                    .py_2()
                    .text_size(px(13.))
                    .child(name)
                    .child(div().text_color(rgb(self.colors.sub)).child(value)),
            );
        }
        if r.stale_members > 0 {
            body = body.child(self.row(
                self.t("修复失效的列表关联", "Repair stale list references"),
                r.stale_members.to_string(),
                "sync",
                Act::Open(Sheet::Confirm(Removal::Repair)),
                cx,
            ));
        }
        body.child(self.row(self.t("刷新","Refresh"),"","sync",Act::Open(Sheet::Storage),cx))
            .child(self.row(self.t("复制诊断信息","Copy diagnostics"),"","copy",Act::Diagnostics(true),cx))
            .child(self.row(self.t("导出诊断日志","Export diagnostics"),"JSON","save",Act::Diagnostics(false),cx))
            .child(self.row(self.t("重置本机数据库","Reset local database"),"","trash",Act::Open(Sheet::Confirm(Removal::ResetLocal)),cx))
            .child(self.note(self.t("仅包含版本、平台、统计数字和同步状态，不含正文、路径或设备地址。","Includes version, platform, counts and sync status. Content, paths and device addresses are omitted.")))
    }

    fn inspector(&self, cx: &mut Context<Self>) -> Div {
        let mut body = div().flex().flex_col().gap_1();
        let Some(c) = &self.inspected else {
            return body.child(
                self.note(self.t("剪贴板为空或内容受保护", "Clipboard empty or protected")),
            );
        };
        let formats = c.flavors();
        body = body.child(self.note(format!(
            "{}  ·  {}  ·  {}  ·  {} {}",
            c.app,
            c.source,
            size_label(c.size()),
            c.items.len(),
            self.t("个项目", "items")
        )));
        if let Some(format) = formats.get(self.inspect_at) {
            let utf8 = std::str::from_utf8(format.data)
                .ok()
                .filter(|s| !s.contains('\0'));
            let value = if let Some(s) = &self.inspect_plist {
                snippet(s, 16384)
            } else if let Some(s) = utf8.filter(|_| !self.inspect_hex) {
                snippet(s, 4096)
            } else {
                format
                    .data
                    .chunks(if self.narrow { 8 } else { 16 })
                    .take(64)
                    .enumerate()
                    .map(|(i, v)| {
                        let mut line = format!("{:04X}   ", i * if self.narrow { 8 } else { 16 });
                        for b in v {
                            use std::fmt::Write;
                            let _ = write!(&mut line, "{b:02X} ");
                        }
                        line
                    })
                    .collect::<Vec<_>>()
                    .join("\n")
            };
            let mut actions = div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_2()
                .child(self.button(
                    "copy-raw",
                    self.t("复制格式", "Copy format"),
                    "copy",
                    Act::InspectCopy,
                    true,
                    cx,
                ))
                .child(self.button(
                    "save-raw",
                    self.t("保存", "Save"),
                    "save",
                    Act::InspectSave,
                    false,
                    cx,
                ));
            if cfg!(target_vendor = "apple")
                && format.data.len() <= 262144
                && (format.data.starts_with(b"bplist")
                    || utf8.is_some_and(|s| {
                        s.trim_start().starts_with("<?xml") || s.trim_start().starts_with("<plist")
                    }))
            {
                actions = actions.child(self.button(
                    "plist",
                    if self.inspect_plist.is_none() {
                        "Plist"
                    } else {
                        self.t("原始", "Raw")
                    },
                    "",
                    Act::InspectPlist,
                    false,
                    cx,
                ));
            }
            if utf8.is_some() {
                actions = actions.child(self.button(
                    "hex-raw",
                    if self.inspect_hex { "UTF-8" } else { "HEX" },
                    "",
                    Act::InspectHex,
                    false,
                    cx,
                ));
            }
            body = body.child(actions).child(
                div()
                    .id("format-preview")
                    .h(px(130.))
                    .flex_none()
                    .overflow_y_scroll()
                    .p_3()
                    .bg(rgb(self.colors.pane))
                    .rounded_lg()
                    .text_size(px(12.))
                    .line_height(px(18.))
                    .child(value),
            );
        }
        let mut last = None;
        for (i, f) in formats.into_iter().enumerate() {
            if c.items.len() > 1 && last != Some(f.index) {
                body = body.child(self.note(format!("{} {}", self.t("项目", "Item"), f.index + 1)));
                last = Some(f.index);
            }
            body = body.child(self.row(
                f.uti.to_owned(),
                size_label(f.data.len()),
                if i == self.inspect_at {
                    "check"
                } else {
                    "file"
                },
                Act::Inspect(i),
                cx,
            ));
        }
        body
    }
}

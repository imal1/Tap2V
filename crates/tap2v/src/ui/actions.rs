use super::*;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use std::fs;

pub(super) fn combo(m: Modifiers, name: &str) -> bool {
    match name {
        "cmd" => m.platform,
        "ctrl" => m.control,
        "alt" => m.alt,
        "shift" => m.shift,
        _ => false,
    }
}
fn shortcut(raw: &str) -> Option<Keystroke> {
    if raw.is_empty() || raw.len() > 64 {
        return None;
    }
    let normalized = raw
        .to_ascii_lowercase()
        .replace('+', "-")
        .replace("control-", "ctrl-")
        .replace("option-", "alt-")
        .replace("command-", "cmd-");
    let mut key = Keystroke::parse_with_os(&normalized, OperatingSystem::Unknown).ok()?;
    if key.key_char.is_some() {
        return None;
    }
    if key.key == "return" {
        key.key = "enter".into();
    }
    if key
        .key
        .strip_prefix('f')
        .and_then(|n| n.parse::<u8>().ok())
        .is_some_and(|n| (1..=12).contains(&n))
    {
        return Some(key);
    }
    let m = key.modifiers;
    let valid = key.key.len() == 1 && key.key.as_bytes()[0].is_ascii_alphanumeric()
        || matches!(
            key.key.as_str(),
            "space" | "tab" | "enter" | "backspace" | "delete" | "up" | "down" | "left" | "right"
        );
    (valid && (m.platform || m.alt || m.control || (m.shift && key.key == "tab"))).then_some(key)
}

fn cycle<T: PartialEq + Clone>(current: &T, values: &[T]) -> T {
    values[values
        .iter()
        .position(|v| v == current)
        .map_or(0, |i| (i + 1) % values.len())]
    .clone()
}
impl Panel {
    pub(super) fn mode(&self, alternate: bool) -> PasteMode {
        if self.prefs.plain ^ alternate {
            PasteMode::Plain
        } else {
            PasteMode::Original
        }
    }
    pub(super) fn act(&mut self, action: Act, w: &mut Window, cx: &mut Context<Self>) {
        let entering_key = self.sheet == Sheet::Edit(Form::CloudKey);
        if let Err(e) = self.perform(action, w, cx) {
            // Never put clipboard content, file names or database errors in logs.
            let s = match e.to_string().as_str() {
                "blocked by privacy rules" => {
                    self.t("已被隐私规则拦截", "Blocked by privacy settings")
                }
                "clip changed during edit" if self.multiline() => self.t(
                    "原条目已更新或删除，可另存为新文本",
                    "Clip changed or deleted. You can save a text copy.",
                ),
                "clip changed during edit" => self.t(
                    "原条目已更新或删除，未覆盖其他改动",
                    "Clip changed or deleted. No changes were overwritten.",
                ),
                "disable cloud first" => self.t(
                    "请先关闭 iCloud 同步再更换恢复密钥",
                    "Turn off iCloud sync before changing the recovery key",
                ),
                "invalid recovery key" => self.t("恢复密钥格式无效", "Invalid recovery key"),
                "shortcut unavailable" => {
                    self.t("快捷键无效或已占用", "Shortcut invalid or already in use")
                }
                "transfer in progress" => self.t(
                    "请等待历史记录更新完成",
                    "Wait for the history update to finish",
                ),
                "duplicate exclusion" => {
                    self.t("已有相同的排除规则", "This exclusion already exists")
                }
                "duplicate list" => self.t("已有同名列表", "That list already exists"),
                "invalid regular expression" => {
                    self.t("正则表达式无效", "Invalid regular expression")
                }
                "no selection" | "no current item" => {
                    self.t("请先选择条目", "Select an item first")
                }
                "unknown time range" => self.t("请选择有效日期范围", "Choose a valid date range"),
                "set activation key first" => self.t(
                    "隐藏图标前，请先设置激活面板的快捷键",
                    "Set a panel shortcut before hiding the icon",
                ),
                "expanded text too large" => self.t(
                    "替换后的文字超出大小上限",
                    "The replacement would exceed the text size limit",
                ),
                "no clipboard" => self.t("剪贴板为空或不可访问", "Clipboard empty or inaccessible"),
                "disable sync before reset" => self.t(
                    "请先在同步设置中关闭局域网和 iCloud 同步",
                    "Turn off LAN and iCloud sync in Settings first",
                ),
                "wait for undo window" => self.t(
                    "请在撤销倒计时结束后重试",
                    "Wait until the undo period ends",
                ),
                "invalid rule file" => self.t(
                    "请选择有效的 Tap2V 规则文件",
                    "Choose a valid Tap2V rules file",
                ),
                "choose a location outside the app database" => self.t(
                    "请选择 Tap2V 数据目录以外的位置",
                    "Choose a folder outside Tap2V data",
                ),
                "bad size" => self.t(
                    "请输入 0 到 128 之间的整数",
                    "Enter an integer from 0 to 128",
                ),
                _ => self.t(
                    "操作未完成，请检查输入或系统权限",
                    "Check the input or system permissions",
                ),
            };
            self.say(s);
        }
        if self.sheet != Sheet::Edit(Form::Find) {
            self.find = None;
        }
        if entering_key
            && self.sheet != Sheet::Edit(Form::CloudKey)
            && !matches!(self.sheet, Sheet::Edit(_))
        {
            self.editor = Editor::new(self.query.clone());
        }
        if platform::MOBILE {
            if matches!(self.sheet, Sheet::Edit(Form::Image(_))) {
                w.dismiss_virtual_keyboard();
            } else if matches!(self.sheet, Sheet::Edit(_)) {
                w.request_virtual_keyboard();
            } else if !self.typing {
                w.dismiss_virtual_keyboard();
            }
        }
        cx.notify();
    }
    pub(super) fn perform(&mut self, a: Act, w: &mut Window, cx: &mut Context<Self>) -> Result<()> {
        if (self.transfer.importing || self.transfer.loading)
            && matches!(
                a,
                Act::Confirm
                    | Act::ExampleClips
                    | Act::ExampleLists
                    | Act::Submit
                    | Act::SaveTextCopy
                    | Act::RemoveFrom
                    | Act::Add(_)
                    | Act::Change(_)
                    | Act::Undo
                    | Act::Delete
                    | Act::ReorderList(..)
                    | Act::SortByTime(_)
                    | Act::ToggleRule(_)
                    | Act::Rules(false)
                    | Act::Maintain
                    | Act::SaveSmart
                    | Act::Pin
                    | Act::Compact
                    | Act::Layout(_)
                    | Act::Zoom(_)
            )
        {
            anyhow::bail!("transfer in progress");
        }
        if let Sheet::Unsaved(form, next) = &self.sheet {
            match a {
                Act::Back | Act::Hide => {
                    self.sheet = Sheet::Edit(form.clone());
                    self.typing = true;
                    return Ok(());
                }
                Act::Submit | Act::DiscardDraft => {
                    let next = next.as_ref().clone();
                    if a == Act::Submit {
                        // On a failed save the draft, selection and undo stack remain editable.
                        self.sheet = Sheet::Edit(form.clone());
                        self.typing = true;
                        self.submit()?;
                    } else {
                        self.home();
                    }
                    if matches!(next, Act::Back | Act::Hide) {
                        return Ok(());
                    }
                    return self.perform(next, w, cx);
                }
                Act::Pause | Act::ClearBoard | Act::Show | Act::LastPlain => {}
                _ => return Ok(()),
            }
        }
        if matches!(
            a,
            Act::Back
                | Act::Hide
                | Act::Reset
                | Act::Quit
                | Act::New
                | Act::Title
                | Act::Body
                | Act::Edit(_)
                | Act::Open(_)
                | Act::Follow(_)
                | Act::Next(_)
                | Act::Tab(_)
                | Act::ToggleSelection
        ) {
            if self.sheet == Sheet::Edit(Form::Find) && !matches!(a, Act::Back | Act::Hide) {
                self.finish_find();
            }
            if let Sheet::Edit(form) = &self.sheet
                && self.modified(form)
            {
                let quitting = a == Act::Quit;
                self.sheet = Sheet::Unsaved(form.clone(), Box::new(a));
                self.typing = false;
                if quitting && !self.demo {
                    self.show(w, cx);
                }
                return Ok(());
            }
        }
        match a {
            Act::DiscardDraft => {}
            Act::Follow(id) => {
                // URL callbacks and the foreground event can arrive in either order.
                if !self.transfer.importing && self.db.reload_if_needed().is_err() {
                    self.say(self.t("无法刷新历史", "Could not refresh history"));
                    return Ok(());
                }
                self.reset();
                self.transfer.pending_link = None;
                if let Some(i) = self.rows.iter().position(|x| x.id == id) {
                    self.select(i, false, false);
                } else if self.transfer.loading {
                    self.transfer.pending_link = Some(deep_link(&id));
                } else {
                    self.say(self.t("未找到条目", "Item not found"));
                }
            }
            Act::Text(tool) => {
                self.text_tool(tool)?;
                w.notify_text_input_changed(&self.focus);
            }
            Act::Zoom(step) => {
                self.prefs.zoom = if step == 0 {
                    0
                } else {
                    self.prefs.zoom.saturating_add(step).clamp(-3, 12)
                };
                self.db.set("preferences", &self.prefs)?;
            }
            Act::RetryIndex => {
                if self.transfer.load_failed {
                    self.load_history(cx);
                }
            }
            Act::Show => self.show(w, cx),
            Act::Hide => {
                if self.sheet == Sheet::Home {
                    platform::action("hide");
                } else {
                    self.back();
                }
            }
            Act::Quit => {
                platform::action("shutdown");
                cx.quit();
            }
            Act::Pause => {
                self.prefs.paused = !self.prefs.paused;
                if self.prefs.paused {
                    platform::action("stop-titles");
                }
                self.last = platform::generation();
                if self.transfer.importing {
                    self.transfer.save_monitor = true;
                    self.sync_native(false)?;
                } else {
                    self.save_prefs()?;
                }
                self.say(if self.prefs.paused {
                    self.t("已暂停监控", "Monitoring paused")
                } else {
                    self.t("已恢复监控", "Monitoring resumed")
                });
            }
            Act::Import => {
                ensure!(platform::flag("import"), "no clipboard");
            }
            Act::ExampleClips | Act::ExampleLists => {
                let mut added = 0;
                if a == Act::ExampleLists {
                    for (name, rule) in [
                        (self.t("收藏夹", "Favorites"), None),
                        (
                            self.t("今天复制", "Copied today"),
                            Some(Clause::new(Field::Date, Match::Equals, "today")),
                        ),
                        (
                            self.t("我的 PDF", "My PDFs"),
                            Some(Clause::new(Field::Kind, Match::Equals, "pdf")),
                        ),
                        (
                            self.t("网页链接", "Web links"),
                            Some(Clause::new(Field::Kind, Match::Equals, "link")),
                        ),
                    ] {
                        if self
                            .db
                            .index
                            .lists
                            .iter()
                            .any(|l| l.name.eq_ignore_ascii_case(name))
                        {
                            continue;
                        }
                        let filter = rule.map(|rule| Filter {
                            any: false,
                            conditions: vec![rule],
                        });
                        self.db.save_list(List::new(
                            name,
                            self.db.index.lists.len() as i64,
                            filter,
                        )?)?;
                        added += 1;
                    }
                } else {
                    for text in [
                        self.t("周五复盘\n\n• 整理访谈记录\n• 检查深色模式", "Friday review\n\n• Organize interviews\n• Check dark mode"),
                        "#42B883",
                        "https://www.rust-lang.org/learn",
                        self.t("常用片段可以加入列表，自动清理时会保留。","Save frequently used snippets to a regular list to keep them during automatic cleanup.")
                    ] {
                        if self.db.index.all().iter().any(|row|row.text==text) {
                            continue;
                        }
                        let mut clip = Capture::text(text);
                        clip.source = "app.tap2v.example".into();
                        clip.app = "Tap2V".into();
                        if self.db.capture(clip,now_ms())?.is_some() {
                            added += 1;
                        }
                    }
                }
                self.refresh(false);
                self.say(format!(
                    "{} · {added}",
                    self.t("已添加示例", "Examples added")
                ));
            }
            Act::ClearBoard => {
                self.last = self.native.clear()?;
                self.inspected = None;
                self.inspect_plist = None;
                self.say(self.t("系统剪贴板已清空", "System clipboard cleared"));
            }
            Act::Undo => {
                if let Some((undo, _)) = self.undo.take() {
                    if undo.needs_worker() {
                        return self.apply_batch(archive::Batch::Restore(undo), cx);
                    }
                    self.db.undo(undo)?;
                    self.refresh(true);
                    self.say(self.t("已恢复", "Restored"));
                }
            }
            Act::Reset => self.reset(),
            Act::SelectAll => {
                if platform::MOBILE {
                    self.home();
                    self.selecting = true;
                }
                self.selected = self.rows.iter().map(|x| x.id.clone()).collect();
            }
            Act::ToggleSelection => {
                self.home();
                self.selecting = !self.selecting;
                if self.selecting {
                    self.selected.clear();
                    w.dismiss_virtual_keyboard();
                } else {
                    self.select(self.at, false, false);
                }
            }
            Act::Float => self.pin_current(cx)?,
            Act::Pin => {
                self.prefs.pinned = !self.prefs.pinned;
                self.save_prefs()?;
            }
            Act::Compact => {
                self.prefs.compact = !self.prefs.compact;
                self.save_prefs()?;
            }
            Act::Layout(v) => {
                self.prefs.layout = v;
                self.save_prefs()?;
                self.scroll.scroll_to_item(0, ScrollStrategy::Top);
            }
            Act::Tab(id) => {
                self.selecting = false;
                self.active = id;
                self.home();
                self.refresh(true);
            }
            Act::Open(Sheet::Inspector) => {
                self.sheet = Sheet::Inspector;
                self.inspect_at = 0;
                self.inspected = None;
                self.inspect_hex = false;
                self.inspect_plist = None;
                let h = self.native.header()?.context("no clipboard")?;
                ensure!(
                    self.db.guard.header_reason(&h).is_none(),
                    "blocked by privacy rules"
                );
                let content = self.native.read(h.generation)?.context("no clipboard")?;
                ensure!(
                    self.db.guard.reason(&content).is_none(),
                    "blocked by privacy rules"
                );
                self.inspected = Some(content);
            }
            Act::Open(Sheet::Storage) => {
                self.sheet = Sheet::Storage;
                self.report = None;
                let dir = self.db.dir().to_path_buf();
                let report = cx.background_spawn(async move { Library::replica(&dir)?.report() });
                cx.spawn(async move |this, cx| {
                    let result = report.await;
                    let _ = this.update(cx, |panel, cx| {
                        match result {
                            Ok(report) => panel.report = Some(report),
                            Err(_) => {
                                if panel.sheet == Sheet::Storage {
                                    panel.sheet = Sheet::Settings(4);
                                }
                                panel.say(
                                    panel.t("无法读取数据库状态", "Could not inspect the database"),
                                );
                            }
                        }
                        cx.notify();
                    });
                })
                .detach();
            }
            Act::Open(sheet) => {
                #[cfg(target_os = "macos")]
                if matches!(sheet, Sheet::Guide | Sheet::Settings(0)) {
                    self.refresh_paste_scope();
                }
                self.sheet = sheet;
            }
            Act::Back => self.back(),
            Act::Next(by) => {
                let all = self.tabs();
                let i = all
                    .iter()
                    .position(|(k, _, _)| k == &self.active)
                    .unwrap_or(0);
                let n = (i as i32 + by).rem_euclid(all.len() as i32) as usize;
                self.active = all[n].0.clone();
                self.home();
                self.refresh(true);
            }
            Act::Copy(mode) | Act::Paste(mode) => {
                let direct =
                    matches!(a, Act::Paste(_)) && self.prefs.direct_paste && !platform::MOBILE;
                let content = self.payload(mode)?;
                let ids = self.ids();
                let requested = self.output(content, direct)?;
                if requested && !self.transfer.importing && self.prefs.bump && ids.len() == 1 {
                    // Activating the destination can be asynchronous. A successful
                    // clipboard write alone is not a posted paste key.
                    self.pending_move = Some((self.last, ids[0].clone()));
                }
            }
            Act::LastPlain => {
                self.native.remember();
                let id = self
                    .db
                    .index
                    .all()
                    .first()
                    .context("no selection")?
                    .id
                    .clone();
                self.output(
                    compose(&[self.db.clip(&id)?], PasteMode::Plain)?,
                    self.prefs.direct_paste,
                )?;
            }
            Act::New => self.begin(Form::NewText)?,
            Act::Title => self.begin(Form::Title(self.current()?.id.clone()))?,
            Act::Body => {
                let row = self.current()?;
                if row.kind == Kind::Image {
                    self.begin(Form::Image(row.id.clone()))?;
                } else if row.kind.textual() {
                    self.begin(Form::Body(row.id.clone()))?;
                } else {
                    self.sheet = Sheet::Preview;
                }
            }
            Act::Link => {
                self.output(Capture::text(deep_link(&self.current()?.id)), false)?;
            }
            Act::Share => {
                let data = self.payload(PasteMode::Original)?;
                ensure!(platform::invoke::<bool>("share", &data)?, "share failed");
                self.home();
            }
            Act::Save => {
                let c = self.payload(PasteMode::Original)?;
                let (name, data) = if c.kind() == Kind::Image {
                    let s: String = platform::invoke("edit-image", &json!({"clip":c}))?;
                    ("Tap2V.png", STANDARD.decode(s)?)
                } else if c.kind() == Kind::Pdf {
                    let r = c.items[0]
                        .formats
                        .iter()
                        .find(|f| f.uti == "com.adobe.pdf" || f.uti == "application/pdf")
                        .context("no pdf")?;
                    ("Tap2V.pdf", r.data.clone())
                } else if c.kind() == Kind::File {
                    (
                        "Tap2V.txt",
                        c.items
                            .iter()
                            .flat_map(|i| i.files.iter().cloned())
                            .collect::<Vec<_>>()
                            .join("\n")
                            .into_bytes(),
                    )
                } else {
                    ("Tap2V.txt", c.label().into_bytes())
                };
                if platform::MOBILE {
                    self.export_mobile(name, |path| {
                        fs::write(path, &data)?;
                        Ok(())
                    })?;
                } else if let Some(p) = platform::choose(true, name) {
                    self.db.save_confirmed(&p, &data)?;
                    self.say(self.t("已保存", "Saved"));
                }
                self.home();
            }
            Act::Reveal => {
                let path = self.current()?.files.first().context("file")?;
                let _: bool = platform::invoke("reveal", &json!({"path":path}))?;
                self.home();
            }
            Act::Launch => {
                let url = self.current()?.text.trim();
                ensure!(
                    platform::invoke::<bool>("open-url", &json!({"url":url}))?,
                    "invalid URL"
                );
                self.home();
            }
            Act::Add(key) => {
                let mut list = self.db.index.list(&key).context("list")?.clone();
                list.add(self.ids())?;
                self.db.save_list(list)?;
                self.home();
                self.refresh(false);
                self.say(self.t("已添加至列表", "Added to list"));
            }
            Act::RemoveFrom => {
                let mut list = self.db.index.list(&self.active).context("list")?.clone();
                list.members.retain(|id| !self.selected.contains(id));
                self.db.save_list(list)?;
                self.home();
                self.refresh(true);
            }
            Act::Delete => {
                let ids = self.ids();
                ensure!(!ids.is_empty(), "no selection");
                if ids.len() > 1 {
                    self.sheet = Sheet::Confirm(Removal::Selection(ids));
                } else {
                    self.remove(ids)?;
                }
            }
            Act::Confirm => {
                if let Sheet::Confirm(what) = self.sheet.clone() {
                    #[cfg(target_os = "macos")]
                    if matches!(what, Removal::History | Removal::All) {
                        // Settle existing copies before taking the list of IDs.
                        self.finish_accepted_copies()?;
                    }
                    match what {
                        #[cfg(target_os = "macos")]
                        Removal::EnableDvorak => {
                            self.prefs.dvorak = true;
                            self.save_prefs()?;
                            self.sheet = Sheet::Settings(2);
                        }
                        Removal::EnableCloud => self.enable_cloud()?,
                        Removal::Resync => self.sync_action(Act::ResetSync)?,
                        Removal::ResetLocal => {
                            ensure!(
                                !self.network.settings.lan && !self.network.settings.cloud,
                                "disable sync before reset"
                            );
                            ensure!(self.undo.is_none(), "wait for undo window");
                            ensure!(
                                !self.transfer.maintenance && !self.transfer.buffering(),
                                "transfer in progress"
                            );
                            self.apply_batch(archive::Batch::ResetLocal, cx)?;
                            platform::action("stop-titles");
                            self.retry = None;
                            self.draft = None;
                            self.reset();
                        }
                        Removal::Repair => {
                            ensure!(self.undo.is_none(), "wait for undo window");
                            let n = self.db.repair_members()?;
                            self.sheet = Sheet::Settings(4);
                            self.refresh(false);
                            self.say(format!(
                                "{} · {n}",
                                self.t("已修复关联", "References repaired")
                            ));
                        }
                        Removal::Selection(ids) if ids.len() > 32 => {
                            self.apply_batch(archive::Batch::Delete(ids), cx)?;
                            self.home();
                        }
                        Removal::Selection(ids) => self.remove(ids)?,
                        Removal::Collection(id) => {
                            if self.active == id {
                                self.active.clear();
                            }
                            self.remove(vec![id])?;
                        }
                        Removal::History => {
                            let ids = self.db.index.expired(i64::MAX);
                            self.apply_batch(archive::Batch::Purge(ids), cx)?;
                            self.home();
                        }
                        Removal::All => {
                            let ids = self
                                .db
                                .index
                                .all()
                                .iter()
                                .map(|r| r.id.clone())
                                .collect::<Vec<_>>();
                            self.apply_batch(archive::Batch::Purge(ids), cx)?;
                            self.reset();
                        }
                        Removal::Rule(i) => {
                            if i < self.privacy.exclusions.len() {
                                let mut candidate = self.privacy.clone();
                                candidate.exclusions.remove(i);
                                self.db.set_privacy(&candidate)?;
                                self.privacy = candidate;
                            }
                            self.sheet = Sheet::Settings(1);
                        }
                    }
                }
            }
            Act::Edit(form) => self.begin(form)?,
            Act::Submit => self.submit()?,
            Act::SaveTextCopy => {
                ensure!(matches!(self.sheet, Sheet::Edit(Form::Body(_))), "no draft");
                self.save_text(self.editor.value.clone())?;
            }
            Act::NewSmart => {
                self.draft = None;
                self.begin(Form::SmartName)?;
            }
            Act::EditSmart(id) => {
                self.draft = self.db.index.list(&id).cloned();
                self.sheet = Sheet::Smart;
            }
            Act::SaveSmart => {
                let list = self.draft.clone().context("missing list")?;
                self.db.save_list(list.clone())?;
                self.draft = None;
                self.active = list.id;
                self.home();
                self.refresh(true);
            }
            Act::DropClause(i) => {
                if let Some(filter) = self.draft.as_mut().and_then(|l| l.filter.as_mut())
                    && i < filter.conditions.len()
                {
                    filter.conditions.remove(i);
                }
            }
            Act::Any => {
                if let Some(filter) = self.draft.as_mut().and_then(|l| l.filter.as_mut()) {
                    filter.any = !filter.any;
                }
            }
            Act::Field => {
                let fields = if matches!(self.sheet, Sheet::Edit(Form::Condition(_))) {
                    &[
                        Field::Text,
                        Field::App,
                        Field::Kind,
                        Field::Title,
                        Field::Date,
                        Field::Extension,
                        Field::FileName,
                        Field::Type,
                        Field::Path,
                        Field::Directory,
                    ][..]
                } else {
                    &[
                        Field::Text,
                        Field::App,
                        Field::Type,
                        Field::Directory,
                        Field::Path,
                        Field::Extension,
                        Field::FileName,
                        Field::Title,
                        Field::Kind,
                    ][..]
                };
                self.condition.field = cycle(&self.condition.field, fields);
                if self.condition.field == Field::FileName {
                    self.condition.op = Match::Glob;
                } else if self.condition.op == Match::Glob {
                    self.condition.op = Match::Contains;
                }
                if matches!(
                    self.condition.field,
                    Field::Kind | Field::Date | Field::Extension | Field::Type | Field::Directory
                ) {
                    self.condition.op = Match::Equals;
                }
            }
            Act::Op => {
                self.condition.op = cycle(
                    &self.condition.op,
                    if self.condition.field == Field::FileName {
                        &[
                            Match::Glob,
                            Match::Contains,
                            Match::Equals,
                            Match::Prefix,
                            Match::Regex,
                        ]
                    } else {
                        &[Match::Contains, Match::Equals, Match::Prefix, Match::Regex]
                    },
                )
            }
            Act::Sensitive => self.condition.sensitive = !self.condition.sensitive,
            Act::Preset(field, op, pattern) => {
                self.begin(Form::Rule(None))?;
                self.condition = Clause::new(field, op, pattern);
                self.editor = Editor::new(pattern.into());
                self.editor.select_all();
            }
            Act::RuleValue(value) => {
                self.editor = Editor::new(value.into());
                self.condition.op = Match::Equals;
                self.editor.select_all();
            }
            Act::BrowseRule => {
                let field = self.condition.field;
                let result: Option<String> = platform::invoke(
                    "choose",
                    &json!({
                        "application":field==Field::App,"directory":field==Field::Directory
                    }),
                )?;
                if let Some(path) = result {
                    let p = std::path::Path::new(&path);
                    let value = match field {
                        Field::FileName => p
                            .file_name()
                            .context("name")?
                            .to_string_lossy()
                            .into_owned(),
                        Field::Extension => p
                            .extension()
                            .context("extension")?
                            .to_string_lossy()
                            .into_owned(),
                        _ => path,
                    };
                    self.condition.op = Match::Equals;
                    self.editor = Editor::new(value);
                    self.editor.select_all();
                }
            }
            Act::RuleFor(field) => {
                let row = self.current()?;
                let value = match field {
                    Field::App => row.source.clone(),
                    Field::Type if row.kind == Kind::Image => "public.image".into(),
                    Field::Directory => row
                        .files
                        .first()
                        .and_then(|s| std::path::Path::new(s).parent())
                        .map(|p| p.to_string_lossy().into_owned())
                        .unwrap_or_default(),
                    Field::FileName => row
                        .files
                        .first()
                        .and_then(|s| s.rsplit(['/', '\\']).next())
                        .unwrap_or_default()
                        .into(),
                    Field::Type => row.types.first().cloned().unwrap_or_default(),
                    Field::Extension => row
                        .files
                        .first()
                        .and_then(|f| std::path::Path::new(f).extension())
                        .map(|s| s.to_string_lossy().to_string())
                        .unwrap_or_default(),
                    _ => row.text.chars().take(64).collect(),
                };
                self.begin(Form::Rule(None))?;
                self.condition = Clause::new(
                    field,
                    if field == Field::Text {
                        Match::Contains
                    } else {
                        Match::Equals
                    },
                    value.clone(),
                );
                self.editor = Editor::new(value);
            }
            Act::ToggleRule(i) => {
                let mut candidate = self.privacy.clone();
                let rule = candidate.exclusions.get_mut(i).context("missing rule")?;
                rule.enabled = !rule.enabled;
                self.db.set_privacy(&candidate)?;
                self.privacy = candidate;
            }
            Act::Test => {
                let h = self.native.header()?.context("no clipboard")?;
                let reason = if let Some(reason) = self.db.guard.header_reason(&h) {
                    Some(reason.to_string())
                } else {
                    let c = self.native.read(h.generation)?.context("no clipboard")?;
                    self.db.guard.reason(&c).map(str::to_string)
                };
                self.say(if let Some(name) = reason {
                    format!("{} · {name}", self.t("已拦截", "Blocked"))
                } else {
                    self.t("允许保存当前剪贴板", "Current clipboard allowed")
                        .to_string()
                });
            }
            Act::Change(key) => self.setting(key)?,
            Act::Rules(save) | Act::Archive(save) if platform::MOBILE => {
                let rules = matches!(a, Act::Rules(_));
                if !save {
                    ensure!(
                        platform::invoke::<bool>("import-file", &json!({"rules":rules}))?,
                        "picker failed"
                    );
                } else if rules {
                    self.export_mobile("Tap2V-rules.json", |p| {
                        fs::write(p, self.privacy.rule_document()?)?;
                        Ok(())
                    })?;
                } else {
                    self.export_archive(None, cx)?;
                }
            }
            Act::Rules(save) => {
                if let Some(path) = platform::choose(save, "Tap2V-rules.json") {
                    if save {
                        self.db
                            .save_confirmed(&path, &self.privacy.rule_document()?)?;
                    } else {
                        let p = Privacy::read_rules(&path)?;
                        self.db.set_privacy(&p)?;
                        self.native.max_bytes = p.max_bytes;
                        self.privacy = p;
                    }
                    self.say(self.t("规则已更新", "Rules updated"));
                }
            }
            Act::ClearLog => self.network.clear_log(&self.db)?,
            Act::Diagnostics(_) | Act::CopyLog => {
                let log_only = a == Act::CopyLog;
                let text = if log_only {
                    self.network
                        .log
                        .iter()
                        .map(|(ms, status)| format!("{ms}  {}", self.sync_text(*status)))
                        .collect::<Vec<_>>()
                        .join("\n")
                } else {
                    self.diagnostics()?
                };
                if log_only || a == Act::Diagnostics(true) {
                    let mut c = Capture::text(text);
                    c.items[0].formats.push(tap2v_core::Representation {
                        uti: "org.nspasteboard.ConcealedType".into(),
                        data: vec![1],
                    });
                    self.last = self.native.write(&c)?;
                    self.say(if log_only {
                        self.t("已复制同步日志", "Sync log copied")
                    } else {
                        self.t("已复制诊断信息", "Diagnostics copied")
                    });
                } else if platform::MOBILE {
                    self.export_mobile("Tap2V-diagnostics.json", |p| {
                        fs::write(p, &text)?;
                        Ok(())
                    })?;
                } else if let Some(path) = platform::choose(true, "Tap2V-diagnostics.json") {
                    self.db.save_confirmed(&path, text.as_bytes())?;
                    self.say(self.t("已导出诊断信息", "Diagnostics exported"));
                }
            }
            Act::Archive(save) => {
                if let Some(path) = platform::choose(save, "Tap2V-backup.json") {
                    if save {
                        self.export_archive(Some(path), cx)?;
                    } else {
                        self.import_archive(path, cx)?;
                    }
                }
            }
            Act::Maintain => {
                ensure!(self.undo.is_none(), "wait for undo window");
                let dir = self.db.dir().to_path_buf();
                self.say(self.t("正在整理数据库…", "Optimizing storage…"));
                let task = cx.background_spawn(async move { Library::replica(&dir)?.maintain() });
                cx.spawn(async move |this, cx| {
                    let ok = task.await.is_ok();
                    let _ = this.update(cx, |s, cx| {
                        s.say(if ok {
                            s.t("数据库已整理", "Database optimized")
                        } else {
                            s.t("数据库忙，请稍后重试", "Database busy. Try again later.")
                        });
                        cx.notify();
                    });
                })
                .detach();
            }
            Act::Permission => platform::action("access"),
            #[cfg(target_os = "macos")]
            Act::TargetAccess(bundle) => {
                if !platform::invoke::<bool>("access-target", &json!({"bundle":bundle}))? {
                    self.say(self.t(
                        "粘贴目标已更改或不可用",
                        "The paste target changed or is unavailable.",
                    ));
                }
                self.refresh_paste_scope();
            }
            Act::Crop(i, by) => {
                if i < 4 {
                    self.markup.crop_change(self.crop);
                    let axis = i % 2;
                    self.crop[i] = (self.crop[i] + by).clamp(0, if i >= 2 { 95 } else { 90 });
                    let other = if i < 2 { i + 2 } else { i - 2 };
                    self.crop[other] = self.crop[other].min(95 - self.crop[i]);
                    self.crop[axis] = self.crop[axis].max(0);
                }
            }
            Act::SortByTime(id) => {
                self.db.sort_by_time(&id)?;
                self.refresh(true);
                self.say(self.t("已按复制时间排序", "Sorted by copy time"));
            }
            Act::ReorderList(i, by) => {
                let mut ids: Vec<_> = self.db.index.lists.iter().map(|l| l.id.clone()).collect();
                let j = i.saturating_add_signed(by as isize);
                if j < ids.len() && i < ids.len() {
                    let moved = ids.remove(i);
                    ids.insert(j, moved);
                    self.db.reorder_lists(&ids)?;
                }
            }
            Act::Inspect(i) => {
                self.inspect_at = i;
                self.inspect_plist = None;
                self.inspect_hex = false;
            }
            Act::InspectHex => {
                self.inspect_hex = !self.inspect_hex;
                self.inspect_plist = None;
            }
            Act::InspectPlist => {
                if self.inspect_plist.is_none() {
                    let content = self.inspected.as_ref().context("no clipboard")?;
                    let types = content.flavors();
                    let raw = types.get(self.inspect_at).context("format")?.data;
                    ensure!(raw.len() <= 262144, "too large");
                    let value: Option<String> =
                        platform::invoke("plist-preview", &json!({"data":STANDARD.encode(raw)}))?;
                    if value.is_none() {
                        self.say(self.t("无法解析此属性列表", "Cannot read this property list"));
                    }
                    self.inspect_plist = value;
                } else {
                    self.inspect_plist = None;
                }
            }
            Act::InspectCopy | Act::InspectSave => {
                let clip = self.inspected.as_ref().context("no clipboard")?;
                ensure!(
                    self.db.guard.reason(clip).is_none(),
                    "blocked by privacy rules"
                );
                let f = clip
                    .flavors()
                    .into_iter()
                    .nth(self.inspect_at)
                    .context("format not found")?;
                if a == Act::InspectCopy {
                    let data = f.to_capture()?;
                    self.last = self.native.write(&data)?;
                    self.say(self.t("已复制所选格式", "Selected format copied"));
                } else {
                    let name = format!("Tap2V-{}.{}", f.index + 1, f.extension());
                    if platform::MOBILE {
                        self.export_mobile(&name, |path| {
                            fs::write(path, f.data)?;
                            Ok(())
                        })?;
                    } else if let Some(path) = platform::choose(true, &name) {
                        self.db.save_confirmed(&path, f.data)?;
                        self.say(self.t("已保存", "Saved"));
                    }
                }
            }
            Act::ForgetPeer(_) | Act::ResetSync | Act::Sync | Act::CopyCode | Act::CopyCloud => {
                self.sync_action(a)?
            }
        }
        Ok(())
    }

    pub(super) fn paste_finished(&mut self, generation: i64, posted: bool) {
        if !posted && generation == self.last && generation == platform::generation() {
            self.say(self.t("已复制，请手动粘贴", "Copied. Paste manually."));
        }
        if self
            .pending_move
            .as_ref()
            .is_some_and(|(seq, _)| *seq == generation)
            && let Some((_, id)) = self.pending_move.take()
            && posted
            && !self.transfer.importing
            && self.prefs.bump
            && self.db.index.get(&id).is_some()
        {
            if self.db.edit(&id, None, None, Some(now_ms())).is_ok() {
                self.refresh(false);
            } else {
                self.say(self.t(
                    "已发送粘贴请求，未能更新排序",
                    "Paste requested. Could not reorder history.",
                ));
            }
        }
    }
    fn output(&mut self, data: Capture, paste: bool) -> Result<bool> {
        self.last = self.native.write(&data)?;
        self.pending_move = None;
        // A global plain-paste shortcut can arrive while a draft is open.
        if !self.editing_draft() {
            if self.selecting {
                self.selecting = false;
                self.select(self.at, false, false);
            }
            self.home();
        }
        if platform::MOBILE {
            self.say(self.t(
                "已复制，可切换到其他应用粘贴",
                "Copied. Paste in another app.",
            ));
        } else if paste && self.native.paste(self.last)? {
            if !self.prefs.pinned {
                platform::action("hide");
            } else {
                self.say(self.t("已发送粘贴请求", "Paste requested"));
            }
            return Ok(true);
        } else if paste {
            if self.last != platform::generation() {
                self.say(self.t(
                    "剪贴板已更改，取消粘贴",
                    "Clipboard changed. Paste cancelled.",
                ));
            } else if !platform::flag("trusted") {
                #[cfg(target_os = "macos")]
                self.say(self.t(
                    "已复制。未获目标应用授权，请手动粘贴",
                    "Copied. Grant access to the destination or paste manually.",
                ));
                #[cfg(not(target_os = "macos"))]
                self.say(self.t(
                    "已复制。直接粘贴需要系统授权",
                    "Copied. Grant access for direct paste.",
                ));
            } else {
                self.say(self.t("已复制，请手动粘贴", "Copied. Paste manually."));
            }
        } else {
            self.say(self.t("已复制", "Copied"));
        }
        Ok(false)
    }
    fn remove(&mut self, ids: Vec<String>) -> Result<()> {
        #[cfg(target_os = "macos")]
        self.finish_accepted_copies()?;
        let undo = self.db.remove(&ids)?;
        self.undo = Some((undo, Instant::now() + Duration::from_secs(9)));
        for id in &ids {
            self.thumbs.remove(id);
        }
        self.home();
        self.refresh(false);
        self.say(format!("{} {}", self.t("已删除", "Deleted"), ids.len()));
        Ok(())
    }
    fn back(&mut self) {
        match &self.sheet {
            Sheet::Home if self.selecting => {
                self.selecting = false;
                self.select(self.at, false, false);
            }
            Sheet::Home if !self.query.is_empty() => {
                self.query.clear();
                self.home();
                self.refresh(true);
            }
            Sheet::Home => platform::action("hide"),
            #[cfg(target_os = "macos")]
            Sheet::Confirm(Removal::EnableDvorak) => self.sheet = Sheet::Settings(2),
            Sheet::Confirm(Removal::EnableCloud | Removal::Resync) => self.cancel_sync(),
            Sheet::Confirm(Removal::ResetLocal) => self.sheet = Sheet::Storage,
            Sheet::Storage | Sheet::Confirm(Removal::Repair) => self.sheet = Sheet::Settings(4),
            Sheet::Edit(Form::Find) => self.finish_find(),
            Sheet::Edit(Form::Condition(_)) => self.sheet = Sheet::Smart,
            Sheet::Edit(Form::SmartName) if self.draft.is_some() => self.sheet = Sheet::Smart,
            Sheet::Edit(Form::Rule(_) | Form::RuleName(_) | Form::Limit)
            | Sheet::Confirm(Removal::Rule(_)) => self.sheet = Sheet::Settings(1),
            Sheet::Edit(Form::Hotkey(_)) => self.sheet = Sheet::Settings(2),
            Sheet::Edit(Form::Peer | Form::CloudKey) => self.sheet = Sheet::Settings(3),
            Sheet::Smart => {
                self.draft = None;
                self.sheet = Sheet::Lists;
            }
            _ => self.home(),
        }
    }
    pub(super) fn editing_draft(&self) -> bool {
        matches!(
            self.sheet,
            Sheet::Edit(
                Form::NewText | Form::Body(_) | Form::Title(_) | Form::Image(_) | Form::Find
            ) | Sheet::Unsaved(..)
        )
    }
    fn modified(&self, form: &Form) -> bool {
        // Compare with the opened version. Another device may have replaced
        // or deleted the indexed row while the editor was in the foreground.
        match form {
            Form::NewText => !self.editor.value.is_empty(),
            Form::Body(_) => self
                .original
                .as_ref()
                .is_none_or(|row| self.editor.value != row.text),
            Form::Title(_) => self
                .original
                .as_ref()
                .is_none_or(|row| self.editor.value != row.title),
            Form::Image(_) => {
                self.crop != [0; 4]
                    || !self.editor.value.is_empty()
                    || !self.markup.fills(self.crop).is_empty()
            }
            _ => false,
        }
    }
    fn begin(&mut self, form: Form) -> Result<()> {
        if form == Form::CloudKey {
            ensure!(!self.network.settings.cloud, "disable cloud first");
        }
        self.add_on_create = matches!(form, Form::ListName(None)) && self.sheet == Sheet::AddTo;
        let original = match &form {
            Form::Title(id) | Form::Body(id) | Form::Image(id) => Some(self.db.clip_revision(id)?),
            _ => None,
        };
        let value = match &form {
            Form::Body(_) => original.as_ref().context("missing clip")?.text.clone(),
            Form::Title(_) => original.as_ref().context("missing clip")?.title.clone(),
            Form::ListName(Some(id)) => self.db.index.list(id).context("list")?.name.clone(),
            Form::SmartName => self
                .draft
                .as_ref()
                .map(|l| l.name.clone())
                .unwrap_or_default(),
            Form::Condition(_) | Form::Rule(_) => {
                self.condition = if let Form::Rule(Some(i)) = form {
                    self.privacy.exclusions.get(i).context("rule")?.rule.clone()
                } else if let Form::Condition(Some(i)) = form {
                    self.draft
                        .as_ref()
                        .and_then(|l| l.filter.as_ref())
                        .and_then(|f| f.conditions.get(i))
                        .context("condition")?
                        .clone()
                } else {
                    Clause::new(Field::Text, Match::Contains, "")
                };
                self.condition.value.clone()
            }
            Form::Image(_) => {
                self.crop = [0; 4];
                self.markup = markup::Markup::default();
                String::new()
            }
            Form::RuleName(i) => self
                .privacy
                .exclusions
                .get(*i)
                .context("missing rule")?
                .name
                .clone(),
            Form::Hotkey(i) => self.prefs.keys[*i].clone(),
            Form::Limit => (self.privacy.max_bytes / (1024 * 1024)).to_string(),
            _ => String::new(),
        };
        self.original = original;
        self.editor = Editor::new(value);
        if !matches!(form, Form::Body(_)) {
            self.editor.select_all();
        }
        self.typing = true;
        self.sheet = Sheet::Edit(form);
        Ok(())
    }
    fn save_text(&mut self, text: String) -> Result<()> {
        ensure!(
            self.db.capture(Capture::text(text), now_ms())?.is_some(),
            "blocked by privacy rules"
        );
        self.reset();
        Ok(())
    }
    fn submit(&mut self) -> Result<()> {
        let Sheet::Edit(form) = self.sheet.clone() else {
            return Ok(());
        };
        // Re-encoding an unchanged rich clip would discard its other formats.
        if matches!(form, Form::Title(_) | Form::Body(_) | Form::Image(_)) && !self.modified(&form)
        {
            self.home();
            return Ok(());
        }
        let original = || self.original.as_ref().context("missing clip");
        let s = self.editor.value.clone();
        let name = s.trim();
        match form {
            Form::Find => {
                self.finish_find();
                return Ok(());
            }
            Form::NewText => return self.save_text(s),
            Form::Title(_) => self.db.save_draft(original()?, Some(name.into()), None)?,
            Form::Body(_) => self
                .db
                .save_draft(original()?, None, Some(Capture::text(s)))?,
            Form::Image(id) => {
                let clip = self.db.clip(&id)?;
                let [l, t, r, b] = self.crop;
                let s: String = platform::invoke(
                    "edit-image",
                    &json!({"clip":clip,"crop":[l,t,100-l-r,100-t-b],"label":name,"marks":self.markup.fills(self.crop)}),
                )?;
                self.db
                    .save_draft(original()?, None, Some(Capture::image(STANDARD.decode(s)?)))?;
                self.thumbs.remove(&id);
            }
            Form::ListName(key) => {
                let mut list = if let Some(id) = key {
                    let mut l = self.db.index.list(&id).context("list")?.clone();
                    l.name = name.to_string();
                    l
                } else {
                    List::new(name, self.db.index.lists.len() as i64, None)?
                };
                if self.add_on_create {
                    list.add(self.ids())?;
                }
                self.db.save_list(list.clone())?;
                self.active = list.id;
                self.query.clear();
            }
            Form::SmartName => {
                ensure!(!name.is_empty(), "empty name");
                if let Some(l) = &mut self.draft {
                    l.name = name.into();
                } else {
                    let mut l = List::new(name, self.db.index.lists.len() as i64, None)?;
                    l.filter = Some(Filter::default());
                    self.draft = Some(l);
                }
                self.sheet = Sheet::Smart;
                return Ok(());
            }
            Form::Condition(at) => {
                self.condition.value = name.into();
                self.condition.compile()?;
                let clauses = &mut self
                    .draft
                    .as_mut()
                    .and_then(|l| l.filter.as_mut())
                    .context("missing filter")?
                    .conditions;
                if let Some(i) = at {
                    *clauses.get_mut(i).context("condition")? = self.condition.clone();
                } else {
                    ensure!(clauses.len() < 64, "too many conditions");
                    clauses.push(self.condition.clone());
                }
                self.sheet = Sheet::Smart;
                return Ok(());
            }
            Form::RuleName(i) => {
                ensure!(!name.is_empty() && name.len() <= 256, "invalid name");
                let mut prefs = self.privacy.clone();
                prefs.exclusions.get_mut(i).context("missing rule")?.name = name.into();
                self.db.set_privacy(&prefs)?;
                self.privacy = prefs;
                self.sheet = Sheet::Settings(1);
                return Ok(());
            }
            Form::Rule(at) => {
                self.condition.value = name.into();
                self.condition.compile()?;
                let mut candidate = self.privacy.clone();
                let mut item = Exclusion {
                    enabled: true,
                    name: format!(
                        "{} · {}",
                        self.condition_name(self.condition.field),
                        candidate.exclusions.len() + 1
                    ),
                    rule: self.condition.clone(),
                };
                if let Some(i) = at {
                    let old = candidate.exclusions.get(i).context("missing rule")?;
                    item.enabled = old.enabled;
                    item.name = old.name.clone();
                }
                ensure!(
                    !candidate
                        .exclusions
                        .iter()
                        .enumerate()
                        .any(|(i, e)| Some(i) != at && e.rule == item.rule),
                    "duplicate exclusion"
                );
                if let Some(i) = at {
                    candidate.exclusions[i] = item;
                } else {
                    candidate.exclusions.push(item);
                }
                self.db.set_privacy(&candidate)?;
                self.privacy = candidate;
                self.sheet = Sheet::Settings(1);
                return Ok(());
            }
            Form::Hotkey(i) => {
                if name != self.prefs.keys[i] {
                    if !name.is_empty() {
                        let new = shortcut(name).context("shortcut unavailable")?;
                        ensure!(
                            !self
                                .prefs
                                .keys
                                .iter()
                                .enumerate()
                                .any(|(n, raw)| { n != i && shortcut(raw).as_ref() == Some(&new) }),
                            "shortcut unavailable"
                        );
                    }
                    if i < GLOBAL_KEYS {
                        self.native.register(i as u32, name)?;
                    }
                    self.prefs.keys[i] = name.into();
                    if i == 0 {
                        self.hotkey = name.into();
                        if name.is_empty() {
                            self.prefs.status_icon = true;
                        }
                    }
                }
                self.save_prefs()?;
                self.sheet = Sheet::Settings(2);
                return Ok(());
            }
            Form::Limit => {
                let n = name
                    .parse::<usize>()
                    .ok()
                    .filter(|v| *v <= 128)
                    .context("bad size")?;
                let mut candidate = self.privacy.clone();
                candidate.max_bytes = n * 1024 * 1024;
                self.db.set_privacy(&candidate)?;
                self.native.max_bytes = candidate.max_bytes;
                self.privacy = candidate;
                self.sheet = Sheet::Settings(1);
                return Ok(());
            }
            Form::Peer | Form::CloudKey => {
                self.sync_submit(form, name)?;
                self.sheet = Sheet::Settings(3);
                return Ok(());
            }
        }
        self.home();
        self.refresh(false);
        Ok(())
    }
    fn setting(&mut self, key: &str) -> Result<()> {
        let p = &mut self.prefs;
        match key {
            "language" => p.zh = !p.zh,
            "adaptive" => p.adaptive = !p.adaptive,
            "font" => p.monospaced = !p.monospaced,
            #[cfg(target_os = "macos")]
            "fast-display" => p.fast_display = !p.fast_display,
            "group-files" => p.group_files = !p.group_files,
            "recognize-hex" => {
                p.recognize_hex = !p.recognize_hex;
                self.db.index.recognize_hex(p.recognize_hex);
                self.refresh(false);
            }
            "status-icon" => {
                ensure!(
                    !self.hotkey.is_empty() || !p.status_icon,
                    "set activation key first"
                );
                p.status_icon = !p.status_icon;
            }
            "theme" => p.theme = cycle(&p.theme.as_str(), &["system", "light", "dark"]).into(),
            "register-links" => {
                ensure!(platform::flag("register-links"), "protocol registration");
                self.say(self.t(
                    "已将条目链接关联到此程序",
                    "Item links registered for this app",
                ));
                return Ok(());
            }
            "placement" => {
                p.placement = cycle(
                    &p.placement.as_str(),
                    &["remember", "cursor", "menu", "center"],
                )
                .into()
            }
            "plain" => p.plain = !p.plain,
            "direct-paste" => p.direct_paste = !p.direct_paste,
            "save-on-open" => p.save_on_open = !p.save_on_open,
            "tap-copy" => p.tap_copy = !p.tap_copy,
            "compact-keyboard" => p.compact_keyboard = !p.compact_keyboard,
            "bump" => p.bump = !p.bump,
            "vim" => p.vim = !p.vim,
            "sound" => p.sound = !p.sound,
            "quiet-focus" => {
                if !p.quiet_focus && !platform::flag("focus-permission") {
                    return Ok(());
                }
                p.quiet_focus = !p.quiet_focus;
            }
            #[cfg(target_os = "macos")]
            "dvorak" => {
                if !p.dvorak && !platform::flag("dvorak-layout") {
                    self.sheet = Sheet::Confirm(Removal::EnableDvorak);
                    return Ok(());
                }
                p.dvorak = !p.dvorak;
            }
            "keyboard-settings" if platform::MOBILE && !self.demo => {
                ensure!(platform::flag("keyboard-settings"), "settings unavailable");
                return Ok(());
            }
            "board-settings" => {
                platform::action("board-settings");
                return Ok(());
            }
            "fetch" => {
                p.fetch_titles = !p.fetch_titles;
                if !p.fetch_titles {
                    platform::action("stop-titles");
                }
            }
            "reset" => p.reset = (p.reset + 1) % 3,
            "interval" => p.interval = cycle(&p.interval, &[4, 8, 100, 500, 1000]),
            "keep" => p.keep = cycle(&p.keep, &[0, 1, 2, 3, 7, 14, 30, 60, 90, 180, 365]),
            "quick" => p.quick = cycle(&p.quick.as_str(), &["cmd", "alt", "ctrl", "shift"]).into(),
            "plain_key" => {
                p.plain_key = cycle(&p.plain_key.as_str(), &["alt", "cmd", "ctrl", "shift"]).into()
            }
            #[cfg(target_os = "macos")]
            "recover" | "recovery-later" | "recovery-quiet" => {
                return platform::recovery::change(key);
            }
            "login" => {
                let next = !self.login;
                self.login = platform::invoke("login", &json!({"enabled":next}))?;
                ensure!(next == self.login, "login");
            }
            "blank" | "remote" | "generated" | "plain-excel" => {
                let mut candidate = self.privacy.clone();
                let field = match key {
                    "blank" => &mut candidate.skip_blank,
                    "remote" => &mut candidate.skip_remote,
                    "plain-excel" => &mut candidate.plain_excel,
                    _ => &mut candidate.skip_generated,
                };
                *field = !*field;
                self.db.set_privacy(&candidate)?;
                self.privacy = candidate;
                return Ok(());
            }
            "lan" | "cloud" => return self.toggle_sync(key),
            _ => return Ok(()),
        }
        self.save_prefs()
    }
}

impl Panel {
    fn window_shortcut(&self, e: &KeyDownEvent) -> Option<Act> {
        if e.prefer_character_input
            || !matches!(self.sheet, Sheet::Home | Sheet::Preview | Sheet::Lists)
        {
            return None;
        }
        let key = match e.keystroke.key.as_str() {
            "return" => "enter",
            other => other,
        };
        let index = self
            .prefs
            .keys
            .iter()
            .enumerate()
            .skip(GLOBAL_KEYS)
            .find(|(_, raw)| {
                shortcut(raw).is_some_and(|configured| {
                    configured.modifiers == e.keystroke.modifiers && configured.key == key
                })
            })?
            .0;
        Some(match index {
            4 => Act::Next(1),
            5 => Act::Next(-1),
            6 => Act::Open(Sheet::Lists),
            7 => Act::New,
            8 => Act::Reset,
            _ => return None,
        })
    }
    pub(super) fn key(&mut self, e: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        let k = e.keystroke.key.as_str();
        let m = e.keystroke.modifiers;
        let cmd = if cfg!(target_vendor = "apple") {
            m.platform
        } else {
            m.control
        };
        if matches!(self.sheet, Sheet::Unsaved(..)) {
            if k == "escape" || (cmd && k == "w") {
                self.act(Act::Back, w, cx);
            } else if matches!(k, "enter" | "return") || (cmd && k == "s") {
                self.act(Act::Submit, w, cx);
            }
            w.prevent_default();
            cx.stop_propagation();
            return;
        }
        if self.editor.marked.is_some() {
            // The input method must handle arrows, return, escape and backspace while composing.
            return;
        }
        let editing =
            matches!(self.sheet, Sheet::Edit(_)) || (self.sheet == Sheet::Home && self.typing);
        let mut action = None;
        if k == "escape" {
            action = Some(Act::Back);
        } else if let Some(bound) = self.window_shortcut(e) {
            action = Some(bound);
        } else if !editing && (k == "f1" || (cmd && (k == "?" || k == "/" && m.shift))) {
            action = Some(Act::Open(Sheet::Guide));
        } else if cmd && k == "q" {
            action = Some(Act::Quit);
        } else if cmd && k == "," && !matches!(self.sheet, Sheet::Edit(_)) {
            action = Some(Act::Open(Sheet::Settings(0)));
        } else if cmd && k == "w" {
            action = Some(Act::Hide);
        } else if cmd && matches!(k, "=" | "+" | "-" | "0") && !editing {
            action = Some(Act::Zoom(match k {
                "-" => -1,
                "0" => 0,
                _ => 1,
            }));
        } else if self.sheet == Sheet::Lists
            && !cmd
            && !m.alt
            && k.len() == 1
            && matches!(k.as_bytes()[0], b'1'..=b'9')
        {
            let index = (k.as_bytes()[0] - b'1') as usize;
            if let Some(list) = self.db.index.lists.get(index) {
                action = Some(Act::Tab(list.id.clone()));
            }
        } else if self.sheet == Sheet::Home
            && combo(m, &self.prefs.quick)
            && k.len() == 1
            && matches!(k.as_bytes()[0], b'1'..=b'9')
        {
            let ix = (k.as_bytes()[0] - b'1') as usize;
            if ix < self.rows.len() {
                self.select(ix, false, false);
                action = Some(Act::Paste(self.mode(combo(m, &self.prefs.plain_key))));
            }
        } else if (self.multiline() || self.sheet == Sheet::Edit(Form::Find))
            && cmd
            && matches!(k, "f" | "g")
        {
            action = Some(Act::Text(if k == "f" {
                TextTool::Find
            } else {
                TextTool::Next(m.shift)
            }));
        } else if self.sheet == Sheet::Edit(Form::Find) && k == "tab" {
            action = Some(Act::Text(TextTool::Switch));
        } else if cmd && k == "f" && !matches!(self.sheet, Sheet::Edit(_)) {
            self.home();
            self.typing = true;
            self.editor.select_all();
        } else if cmd && k == "n" && !matches!(self.sheet, Sheet::Edit(_)) {
            action = Some(Act::New);
        } else if cmd && k == "s" && self.sheet == Sheet::Inspector {
            action = Some(Act::InspectSave);
        } else if cmd && k == "c" && self.sheet == Sheet::Inspector {
            action = Some(Act::InspectCopy);
        } else if cmd && k == "s" {
            action = Some(if matches!(self.sheet, Sheet::Edit(_)) {
                Act::Submit
            } else {
                Act::Save
            });
        } else if editing
            && cmd
            && (matches!(k, "a" | "c" | "x" | "v" | "z")
                || (cfg!(target_os = "windows") && k == "y"))
        {
            match k {
                "a" => self.editor.select_all(),
                "c" | "x" if self.sheet == Sheet::Edit(Form::CloudKey) => {}
                "c" | "x" => {
                    let sel = self.editor.selection();
                    if !sel.is_empty() {
                        let data = Capture::text(self.editor.value[sel].to_string());
                        if let Ok(v) = self.native.write(&data) {
                            self.last = v;
                            if k == "x" {
                                self.editor.replace("");
                            }
                        }
                    }
                }
                "v" => {
                    if let Ok(Some(h)) = self.native.header()
                        && let Ok(Some(c)) = self.native.read(h.generation)
                    {
                        let s = c
                            .items
                            .iter()
                            .map(|i| i.text.as_str())
                            .collect::<Vec<_>>()
                            .join("\n");
                        if !s.is_empty() {
                            self.editor.replace(&s);
                        }
                    }
                }
                "y" => self.editor.redo(),
                "z" if m.shift => self.editor.redo(),
                "z" => self.editor.undo(),
                _ => {}
            }
            self.input_changed(w, cx);
        } else if self.sheet == Sheet::Home
            && !self.typing
            && !self.query.is_empty()
            && k == "backspace"
            && !cmd
        {
            self.typing = true;
            self.editor.erase(true, false);
            self.input_changed(w, cx);
        } else if editing
            && matches!(
                k,
                "left" | "right" | "home" | "end" | "backspace" | "delete"
            )
            || self.multiline() && matches!(k, "up" | "down")
        {
            if k == "backspace" || k == "delete" {
                self.editor.erase(k == "backspace", cmd);
                self.input_changed(w, cx);
            } else {
                self.editor.movement(k, m.shift, cmd);
                w.notify_text_selection_changed(&self.focus);
            }
        } else if matches!(k, "enter" | "return") {
            if e.is_held {
                return;
            }
            match self.sheet {
                Sheet::Confirm(_) => action = Some(Act::Confirm),
                Sheet::Edit(Form::Find) if !cmd => {
                    action = Some(Act::Text(TextTool::Next(m.shift)))
                }
                Sheet::Edit(_) if self.multiline() && !cmd => {
                    self.editor.replace("\n");
                    self.input_changed(w, cx);
                }
                Sheet::Edit(_) => action = Some(Act::Submit),
                Sheet::Smart => action = Some(Act::SaveSmart),
                Sheet::Home | Sheet::Preview => {
                    action = Some(Act::Paste(self.mode(combo(m, &self.prefs.plain_key))))
                }
                _ => return,
            }
        } else if self.sheet == Sheet::Home {
            let vim = self.prefs.vim && !self.typing && !cmd && !m.alt && !m.control;
            if matches!(k, "up" | "down")
                || (vim && matches!(k, "j" | "k"))
                || (!editing && matches!(k, "left" | "right" | "home" | "end"))
            {
                let step = self.columns.max(1);
                let i = match k {
                    "home" => 0,
                    "end" => self.rows.len().saturating_sub(1),
                    "up" | "k" => self.at.saturating_sub(step),
                    "down" | "j" => (self.at + step).min(self.rows.len().saturating_sub(1)),
                    "left" => self.at.saturating_sub(1),
                    _ => self.at + 1,
                };
                self.select(i, false, m.shift);
            } else if k == "tab" || (vim && matches!(k, "h" | "l")) {
                action = Some(Act::Next(if m.shift || k == "h" { -1 } else { 1 }));
            } else {
                action = match (cmd, k) {
                    (true, "a") => Some(Act::SelectAll),
                    (true, "z") => Some(Act::Undo),
                    (true, "c") => Some(Act::Copy(self.mode(m.alt))),
                    (true, "e") => Some(Act::Body),
                    (true, "r") => Some(Act::Reset),
                    (true, "p") if m.shift && !platform::MOBILE => Some(Act::Float),
                    (true, "p") => Some(Act::Pin),
                    (true, "b") => Some(Act::Compact),
                    (true, "l") => Some(Act::Open(Sheet::Lists)),
                    (true, "t") => Some(Act::Title),
                    (_, "delete" | "backspace") if !editing => Some(Act::Delete),
                    (false, "space") if !editing && !self.rows.is_empty() => {
                        Some(Act::Open(Sheet::Preview))
                    }
                    _ => return,
                }
            }
        } else if self.sheet == Sheet::Preview && k == "space" {
            action = Some(Act::Back);
        } else {
            return;
        }
        if let Some(act) = action {
            self.act(act, w, cx);
        }
        w.prevent_default();
        cx.stop_propagation();
        cx.notify();
    }
}
impl Panel {
    pub(super) fn diagnostics(&self) -> Result<String> {
        let report = self
            .report
            .as_ref()
            .context("storage report not available")?;
        let events = self
            .network
            .log
            .iter()
            .map(|(time, status)| json!({"time_ms":time,"event":format!("{status:?}")}))
            .collect::<Vec<_>>();
        Ok(serde_json::to_string_pretty(
            &json!({"version":env!("CARGO_PKG_VERSION"),
            "os":std::env::consts::OS,"arch":std::env::consts::ARCH,"storage":report,
            "paired_count":self.network.settings.peers.len(),"events":events}),
        )?)
    }
    fn export_mobile(
        &self,
        name: &str,
        write: impl FnOnce(&std::path::Path) -> Result<()>,
    ) -> Result<()> {
        let dir = platform::mobile_home()?.join("transfer");
        fs::create_dir_all(&dir)?;
        let path = dir.join(format!("{}-{name}", tap2v_core::random_id()?));
        let res = write(&path).and_then(|_| {
            ensure!(
                platform::invoke::<bool>("export-file", &json!({"path":path,"name":name}))?,
                "picker failed"
            );
            Ok(())
        });
        if res.is_err() {
            let _ = fs::remove_file(path);
        }
        res
    }
    pub(super) fn mobile_event(&mut self, event: &str, cx: &mut Context<Self>) -> Result<()> {
        if let Some(raw) = event.strip_prefix("incoming:") {
            let c: Capture = serde_json::from_str(raw)?;
            if self.transfer.buffering() {
                ensure!(
                    self.db.guard.reason(&c).is_none(),
                    "blocked by privacy rules"
                );
                return self.transfer.enqueue(c, now_ms());
            }
            ensure!(
                self.record_capture(c, now_ms())?,
                "blocked by privacy rules"
            );
            if !self.editing_draft() {
                if self.active.is_empty() && self.query.is_empty() {
                    self.home();
                    self.selecting = false;
                    self.select(0, false, false);
                } else {
                    self.reset();
                }
            }
        } else {
            let (kind, path) = event.split_once(':').context("file picker")?;
            let file = PathBuf::from(path);
            if kind == "import-archive" {
                return self.import_archive(file, cx);
            }
            ensure!(kind == "import-rules", "unsupported file operation");
            let result = Privacy::read_rules(&file);
            let _ = fs::remove_file(&file);
            ensure!(!self.transfer.importing, "transfer in progress");
            let rules = result?;
            self.db.set_privacy(&rules)?;
            self.native.max_bytes = rules.max_bytes;
            self.privacy = rules;
        }
        self.say(self.t("已导入", "Imported"));
        Ok(())
    }
}

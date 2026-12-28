//! Exercise the production command and IME handlers in an isolated running window.
use super::*;

#[cfg(target_os = "macos")]
unsafe extern "C" {
    fn tv_qa_ime(window_number: i64) -> i32;
    fn tv_qa_capture_pacing() -> i32;
    fn tv_qa_consume(sample: u32, fixture_root: *const std::ffi::c_char) -> i32;
    pub(super) fn tv_qa_destination_name() -> *const std::ffi::c_char;
    pub(super) fn tv_qa_end_destination();
}

impl Panel {
    #[cfg(target_os = "macos")]
    fn native_destination(&mut self) -> Result<()> {
        use tap2v_core::Representation;
        ensure!(self.demo);
        let mut scratch = Library::open(self.db.dir().join("appkit-consumer"))?;
        let mut rtf = Capture::text("Tap2V Bold");
        rtf.items[0].formats.push(Representation {
            uti: "public.rtf".into(),
            data: br"{\rtf1\ansi Tap2V \b Bold\b0}".to_vec(),
        });
        let mut html = Capture::text("中文 Bold 🦀");
        html.items[0].formats.push(Representation {
            uti: "public.html".into(),
            data: "<meta charset=\"utf-8\"><span>中文 <b>Bold</b> 🦀</span>"
                .as_bytes()
                .to_vec(),
        });
        let mut files = Item::default();
        let fixture_root = std::ffi::CString::new(scratch.dir().as_os_str().as_encoded_bytes())?;
        for name in ["第一 项.txt", "Second 🦀.pdf"] {
            let path = scratch.dir().join(name);
            std::fs::write(&path, name.as_bytes())?;
            files.files.push(path.to_string_lossy().into_owned());
        }
        let name = unsafe { tv_qa_destination_name() };
        ensure!(!name.is_null(), "cannot allocate a private destination");
        let board_name = unsafe { std::ffi::CStr::from_ptr(name) }
            .to_str()?
            .to_owned();
        ensure!(board_name.starts_with("app.tap2v.qa."));
        for (i, (clip, mode, test)) in [
            (
                rtf.clone(),
                PasteMode::Original,
                "appkit_rtf_replaces_selection_and_keeps_bold",
            ),
            (
                rtf,
                PasteMode::Plain,
                "appkit_plain_paste_strips_font_traits",
            ),
            (
                html,
                PasteMode::Original,
                "appkit_html_inserts_chinese_emoji_and_bold",
            ),
            (
                Capture {
                    items: vec![files],
                    ..Default::default()
                },
                PasteMode::Original,
                "appkit_file_url_consumer_keeps_order",
            ),
        ]
        .into_iter()
        .enumerate()
        {
            let generation = self.native.write(&clip)?;
            let input = self
                .native
                .read(generation)?
                .context("private board read")?;
            let id = scratch
                .capture(input, now_ms())?
                .context("fixture rejected")?;
            let payload = compose(&[scratch.clip(&id)?], mode)?;
            self.last = self.native.write(&payload)?;
            let code = unsafe { tv_qa_consume(i as u32, fixture_root.as_ptr()) };
            ensure!(code == 0, "AppKit destination failed {test} at step {code}");
            println!("test {test} ... ok");
            let mut reader =
                std::process::Command::new(concat!(env!("OUT_DIR"), "/tap2v-appkit-reader"))
                    .args([board_name.as_str(), &i.to_string()])
                    .arg(scratch.dir())
                    .spawn()?;
            let deadline = Instant::now() + Duration::from_secs(10);
            loop {
                if let Some(status) = reader.try_wait()? {
                    ensure!(status.success(), "AppKit reader failed {test} ({status})");
                    break;
                }
                if Instant::now() > deadline {
                    let _ = reader.kill();
                    let _ = reader.wait();
                    anyhow::bail!("AppKit reader timed out on {test}");
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            println!("test cross_process_{test} ... ok");
        }
        unsafe { tv_qa_end_destination() };
        self.last = self.native.clear()?;
        Ok(())
    }
    #[cfg(target_os = "ios")]
    pub(super) fn exercise_ios(&mut self, w: &mut Window, cx: &mut Context<Self>) -> Result<()> {
        use tap2v_core::Representation;
        ensure!(self.demo && platform::flag("test-private-board"));
        let mut clip = Capture::text("Tap2V 中文");
        let html = Representation {
            uti: "public.html".into(),
            data: "<b>Tap2V</b> 中文".as_bytes().to_vec(),
        };
        clip.items[0].formats.push(html.clone());
        clip.items.push(Item::plain_text("Tap2V second"));
        let written = self.native.write(&clip)?;
        let h = self.native.header()?.context("missing public types")?;
        ensure!(h.generation == written && self.db.guard.header_reason(&h).is_none());
        let read = self.native.read(written)?.context("missing group")?;
        ensure!(
            read.items.len() == 2
                && read.items[0].text == clip.items[0].text
                && read.items[1].text == clip.items[1].text
                && read.items[0].formats.contains(&html)
        );
        let marker = "org.nspasteboard.ConcealedType";
        clip.items[1].formats.push(Representation {
            uti: marker.into(),
            data: vec![1],
        });
        let protected = self.native.write(&clip)?;
        ensure!(self.native.read(written)?.is_none());
        let h = self.native.header()?.context("missing group types")?;
        ensure!(
            h.generation == protected
                && h.types.iter().any(|s| s.eq_ignore_ascii_case(marker))
                && self.db.guard.header_reason(&h) == Some("private")
        );
        self.native.clear()?;
        let paths: Vec<_> = ["First file.txt", "第二个文件.pdf"]
            .into_iter()
            .map(|name| self.db.dir().join(name).to_string_lossy().into_owned())
            .collect();
        for path in &paths {
            std::fs::write(path, b"sample")?;
        }
        let files = Capture {
            items: vec![Item {
                files: paths.clone(),
                ..Item::default()
            }],
            ..Capture::default()
        };
        let seq = self.native.write(&files)?;
        let read = self.native.read(seq)?.context("missing file group")?;
        ensure!(
            read.items.iter().flat_map(|i| &i.files).eq(paths.iter()),
            "file order"
        );
        self.native.clear()?;
        self.refresh_due = Instant::now() + Duration::from_secs(10);
        let id = Library::share(self.db.dir(), Capture::text("shared in background"))?
            .context("empty import")?;
        ensure!(self.db.index.get(&id).is_none());
        platform::post("foreground");
        self.tick(w, cx);
        ensure!(self.rows.iter().any(|r| r.id == id));
        let path = std::env::temp_dir().join("qa-ios-native.json");
        let tmp = path.with_extension("tmp");
        std::fs::write(
            &tmp,
            serde_json::to_vec(&[
                "private_named_board",
                "multiple_item_roundtrip",
                "multiple_file_urls_in_order",
                "stale_generation_rejected",
                "foreground_shared_history",
                "second_item_concealed_blocked",
            ])?,
        )?;
        std::fs::rename(tmp, path)?;
        Ok(())
    }

    pub(super) fn exercise(&mut self, w: &mut Window, cx: &mut Context<Self>) -> Result<()> {
        ensure!(self.demo, "demo profile required");
        #[cfg(target_os = "windows")]
        {
            platform::action("hide");
            ensure!(!platform::request_repaint());
            self.show(w, cx);
            ensure!(platform::request_repaint());
            println!("test repaint_only_visible_panel ... ok");
        }
        #[cfg(target_os = "macos")]
        {
            platform::action("hide");
            ensure!(!platform::flag("visible"));
            ensure!(platform::flag("test-activation"));
            self.tick(w, cx);
            ensure!(platform::flag("visible"), "carbon did not show panel");
            println!("test carbon_event_shows_hidden_panel ... ok");
            let actual_scope: PasteScope = platform::invoke("paste-scope", &json!({}))?;
            ensure!(!actual_scope.allowed && !actual_scope.full && actual_scope.bundle.is_empty());
            let initial = self.prefs.zh;
            self.prefs.zh = true;
            self.paste_scope = PasteScope {
                scoped: true,
                limited: true,
                name: "QA".into(),
                bundle: "app.tap2v.qa.one".into(),
                ..Default::default()
            };
            ensure!(self.permission_label() == "部分应用 · 申请全部");
            let (title, label, action) = self
                .target_permission()
                .context("missing per-app request")?;
            ensure!(
                title == "只申请此应用"
                    && label == "QA"
                    && action == Act::TargetAccess("app.tap2v.qa.one".into())
            );
            self.paste_scope.allowed = true;
            self.prefs.zh = false;
            ensure!(self.target_permission().unwrap().0 == "Paste allowed in");
            self.paste_scope.full = true;
            self.paste_scope.limited = false;
            ensure!(self.permission_label() == "All apps" && self.target_permission().is_none());
            self.paste_scope.scoped = false;
            ensure!(self.permission_label() == "Granted");
            self.paste_scope.full = false;
            ensure!(self.permission_label() == "Grant access");
            self.prefs.zh = initial;
            self.perform(action, w, cx)?;
            ensure!(self.paste_scope == actual_scope && self.notice.is_some());
            self.notice = None;
            println!("test limited_full_denied_and_retargeted_access_controls ... ok");
            let access = self.board_access;
            self.board_access = 3;
            let before = self.rows.len();
            let latest = self
                .native
                .write(&Capture::text("This item must stay private"))?;
            ensure!(!self.scan()? && self.last == latest && self.rows.len() == before);
            self.board_access = access;
            ensure!(!self.scan()?);
            let matches = platform::flag("dvorak-layout");
            self.act(Act::Change("dvorak"), w, cx);
            if !matches {
                ensure!(!self.prefs.dvorak && self.sheet == Sheet::Confirm(Removal::EnableDvorak));
                self.perform(Act::Back, w, cx)?;
                ensure!(!self.prefs.dvorak && self.sheet == Sheet::Settings(2));
                self.perform(Act::Change("dvorak"), w, cx)?;
                self.perform(Act::Confirm, w, cx)?;
            }
            ensure!(self.prefs.dvorak && platform::flag("test-paste-events"));
            self.act(Act::Change("dvorak"), w, cx);
            ensure!(!self.prefs.dvorak);
            self.home();
            println!("test denied_capture_stays_skipped_and_dvorak_events_build ... ok");

            // The private native board used by test-activation above also stubs
            // SMAppService and Focus. Never change the real login item or prompt.
            ensure!(!self.login);
            let error = self.perform(Act::Change("login"), w, cx).unwrap_err();
            ensure!(!self.login && error.to_string() == "login");
            println!("test login_denial_keeps_startup_disabled ... ok");

            for expected in [false, true] {
                self.perform(Act::Change("fast-display"), w, cx)?;
                let saved = self
                    .db
                    .get::<Prefs>("preferences")?
                    .context("missing display settings")?;
                let actual: bool = platform::invoke("test-fast-display", &json!({}))?;
                ensure!(actual == expected && saved.fast_display == expected);
                self.show(w, cx);
                ensure!(self.first_paint_due.is_some() == expected);
                ensure!(platform::flag("capture-frame") == expected);
            }
            platform::action("hide");
            ensure!(!platform::flag("capture-frame"));
            self.show(w, cx);
            println!("test capture_frame_only_while_visible_and_opted_in ... ok");
            ensure!(unsafe { tv_qa_capture_pacing() } == 1);
            println!("test capture_respects_occlusion_window_order_and_display_rate ... ok");
            println!("test main_panel_display_mode_toggles_and_persists ... ok");

            let sound = self.prefs.sound;
            for expected in [!sound, sound] {
                self.perform(Act::Change("sound"), w, cx)?;
                let saved = self
                    .db
                    .get::<Prefs>("preferences")?
                    .context("missing settings")?;
                ensure!(self.prefs.sound == expected && saved.sound == expected);
            }
            let quiet = self.prefs.quiet_focus;
            self.prefs.quiet_focus = false;
            self.perform(Act::Change("quiet-focus"), w, cx)?;
            ensure!(!self.prefs.quiet_focus);
            self.prefs.quiet_focus = quiet;
            self.save_prefs()?;
            println!("test sound_preferences_and_focus_denial ... ok");

            let reset = self.prefs.reset;
            for (policy, changed, discard) in [
                (0, true, false),
                (1, false, false),
                (1, true, true),
                (2, false, true),
            ] {
                self.prefs.reset = policy;
                self.active = "link".into();
                self.query = "https".into();
                self.home();
                self.refresh(true);
                ensure!(self.rows.len() >= 2);
                self.select(1, false, false);
                let id = self.current()?.id.clone();
                // Model the list after the first layout consumed its selection.
                let base = self.scroll.0.borrow().base_handle.clone();
                let pos = gpui::point(px(0.), px(-39.));
                base.set_offset(pos);
                self.scroll.0.borrow_mut().deferred_scroll_to_item = None;
                platform::action("hide");
                self.changed = changed;
                self.show(w, cx);
                ensure!(!self.changed);
                let target = self.scroll.0.borrow().deferred_scroll_to_item;
                if discard {
                    ensure!(self.query.is_empty() && self.active.is_empty() && self.at == 0);
                    ensure!(target.is_some_and(|t|t.item_index == 0 && t.strategy == ScrollStrategy::Top));
                } else {
                    ensure!(
                        self.current()?.id == id && self.at == 1 && self.selected.contains(&id)
                    );
                    ensure!(
                        self.query == "https"
                            && self.active == "link"
                            && target.is_none()
                            && base.offset() == pos
                    );
                }
            }
            self.reset();
            self.prefs.reset = reset;
            println!("test panel_reopen_policy_preserves_selection_and_scroll ... ok");
            self.native_destination()?;
        }
        // Window-only bindings should never displace system shortcuts or discard drafts.
        for (index, combo) in [
            (4, "Ctrl+Shift+L"),
            (5, "ctrl-shift-p"),
            (6, "ctrl-shift-m"),
            (7, "ctrl-shift-n"),
            (8, "ctrl-shift-r"),
        ] {
            self.perform(Act::Edit(Form::Hotkey(index)), w, cx)?;
            self.editor.replace(combo);
            self.perform(Act::Submit, w, cx)?;
        }
        self.perform(Act::Edit(Form::Hotkey(8)), w, cx)?;
        self.editor.replace("shift-ctrl-l");
        ensure!(self.perform(Act::Submit, w, cx).is_err());
        self.editor.select_all();
        self.editor.replace("q");
        ensure!(self.perform(Act::Submit, w, cx).is_err());
        self.reset();
        let press = |panel: &mut Self, key, w: &mut Window, cx: &mut Context<Self>| {
            panel.key(
                &KeyDownEvent {
                    keystroke: Keystroke::parse(key).unwrap(),
                    is_held: false,
                    prefer_character_input: false,
                },
                w,
                cx,
            );
        };
        #[cfg(target_os = "macos")]
        {
            let vim = self.prefs.vim;
            self.prefs.vim = true;
            ensure!(self.at == 0 && self.rows.len() > self.columns.max(1));
            press(self, "j", w, cx);
            ensure!(self.at == self.columns.max(1));
            press(self, "k", w, cx);
            ensure!(self.at == 0);
            press(self, "l", w, cx);
            ensure!(!self.active.is_empty());
            press(self, "h", w, cx);
            ensure!(self.active.is_empty());
            self.typing = true;
            press(self, "j", w, cx);
            ensure!(self.at == 0 && self.typing);
            self.prefs.vim = vim;
            self.reset();
            println!("test vim_rows_lists_and_search_input_priority ... ok");
        }
        press(self, "ctrl-shift-l", w, cx);
        ensure!(!self.active.is_empty());
        press(self, "ctrl-shift-p", w, cx);
        ensure!(self.active.is_empty());
        press(self, "ctrl-shift-m", w, cx);
        ensure!(self.sheet == Sheet::Lists);
        press(self, "ctrl-shift-r", w, cx);
        ensure!(self.sheet == Sheet::Home);
        press(self, "ctrl-shift-n", w, cx);
        self.editor.replace("未保存");
        press(self, "ctrl-shift-l", w, cx);
        ensure!(self.sheet == Sheet::Edit(Form::NewText) && self.editor.value == "未保存");
        self.prefs.keys[GLOBAL_KEYS..].fill(String::new());
        self.save_prefs()?;
        println!("test custom_panel_shortcuts_duplicates_scope_and_draft ... ok");
        press(self, "escape", w, cx);
        ensure!(matches!(self.sheet, Sheet::Unsaved(Form::NewText, _)));
        self.replace_text_in_range(None, "late", w, cx);
        press(
            self,
            if cfg!(target_vendor = "apple") {
                "cmd-f"
            } else {
                "ctrl-f"
            },
            w,
            cx,
        );
        ensure!(matches!(self.sheet, Sheet::Unsaved(..)) && self.editor.value == "未保存");
        press(self, "escape", w, cx);
        ensure!(self.sheet == Sheet::Edit(Form::NewText) && self.typing);
        self.perform(Act::Quit, w, cx)?;
        ensure!(matches!(self.sheet, Sheet::Unsaved(..)));
        self.perform(Act::Back, w, cx)?;
        self.perform(Act::Text(TextTool::Find), w, cx)?;
        self.editor.replace("未");
        let id = self.rows[1].id.clone();
        self.perform(Act::Follow(id.clone()), w, cx)?;
        ensure!(matches!(self.sheet, Sheet::Unsaved(..)) && self.editor.value == "未保存");
        self.perform(Act::DiscardDraft, w, cx)?;
        ensure!(self.sheet == Sheet::Home && self.current()?.id == id);
        self.perform(Act::New, w, cx)?;
        self.perform(Act::Back, w, cx)?;
        ensure!(self.sheet == Sheet::Home);
        println!("test draft_escape_cancel_quit_find_and_follow ... ok");
        self.perform(Act::New, w, cx)?;
        let blocked = "-----BEGIN PRIVATE KEY-----";
        self.editor.replace(blocked);
        self.perform(Act::Open(Sheet::Settings(0)), w, cx)?;
        ensure!(matches!(self.sheet, Sheet::Unsaved(..)));
        let failed = self.perform(Act::Submit, w, cx);
        ensure!(
            failed.is_err()
                && self.sheet == Sheet::Edit(Form::NewText)
                && self.editor.value == blocked
        );
        self.perform(Act::Open(Sheet::Settings(0)), w, cx)?;
        self.perform(Act::DiscardDraft, w, cx)?;
        ensure!(self.sheet == Sheet::Settings(0) && self.editor.value.is_empty());
        self.reset();
        println!("test draft_private_save_error_keeps_text_and_cancels_navigation ... ok");
        self.perform(Act::New, w, cx)?;
        self.editor.replace("草稿");
        let incoming = serde_json::to_string(&Capture::text("draft share fixture"))?;
        self.mobile_event(&format!("incoming:{incoming}"), cx)?;
        ensure!(self.rows[0].text == "draft share fixture");
        let direct = std::mem::replace(&mut self.prefs.direct_paste, false);
        self.perform(Act::LastPlain, w, cx)?;
        self.prefs.direct_paste = direct;
        ensure!(self.sheet == Sheet::Edit(Form::NewText) && self.editor.value == "草稿");
        let share_id = self.rows[0].id.clone();
        self.perform(Act::Reset, w, cx)?;
        let file = Capture {
            source: "app.tap2v.drop".into(),
            app: "Tap2V".into(),
            items: vec![Item {
                files: vec!["/fixtures/保留草稿.txt".into()],
                ..Default::default()
            }],
        };
        self.accept_file_drop(file.clone());
        ensure!(self.rows[0].kind == Kind::File);
        let file_id = self.rows[0].id.clone();
        self.transfer.importing = true;
        self.accept_file_drop(file.clone());
        self.transfer.importing = false;
        ensure!(self.transfer.poll().context("missing drop")?.0 == file);
        ensure!(matches!(self.sheet, Sheet::Unsaved(..)) && self.editor.value == "草稿");
        self.perform(Act::DiscardDraft, w, cx)?;
        ensure!(self.sheet == Sheet::Home);
        self.db.remove(&[share_id, file_id])?;
        self.refresh(true);
        println!("test file_drop_during_draft_confirmation_and_import ... ok");
        println!("test draft_preserved_on_share_and_background_copy ... ok");
        let mut rich = Capture::text("保留格式");
        rich.items[0].formats.push(tap2v_core::Representation {
            uti: "public.html".into(),
            data: "<b>保留格式</b>".as_bytes().to_vec(),
        });
        let rich_id = self.db.capture(rich, now_ms())?.context("rich fixture")?;
        self.refresh(true);
        let prior = self.db.read(&rich_id)?;
        self.perform(Act::Edit(Form::Body(rich_id.clone())), w, cx)?;
        self.editor.select_all();
        self.editor.replace("保留格式");
        self.perform(Act::Submit, w, cx)?;
        ensure!(self.sheet == Sheet::Home && self.db.read(&rich_id)? == prior);
        self.perform(Act::Edit(Form::Title(rich_id.clone())), w, cx)?;
        self.editor.replace("标题");
        self.perform(Act::Submit, w, cx)?;
        ensure!(self.db.clip(&rich_id)?.items[0].formats[0].uti == "public.html");
        println!("test unchanged_editor_preserves_rich_bytes_and_version ... ok");
        self.perform(Act::Edit(Form::Body(rich_id.clone())), w, cx)?;
        self.editor.select_all();
        self.editor.replace("本地改动");
        let mut peer = Library::replica(self.db.dir())?;
        peer.edit(&rich_id, None, Some(Capture::text("远端改动")), None)?;
        self.perform(Act::Back, w, cx)?;
        ensure!(self.perform(Act::Submit, w, cx).is_err());
        ensure!(
            matches!(self.sheet, Sheet::Edit(Form::Body(_))) && self.editor.value == "本地改动"
        );
        ensure!(peer.clip_revision(&rich_id)?.text == "远端改动");
        self.editor.select_all();
        self.editor.replace(blocked);
        ensure!(self.perform(Act::SaveTextCopy, w, cx).is_err());
        ensure!(self.editor.value == blocked);
        self.editor.select_all();
        self.editor.replace("本地改动");
        self.perform(Act::SaveTextCopy, w, cx)?;
        let copy = self.current()?.id.clone();
        ensure!(self.sheet == Sheet::Home && copy != rich_id);
        ensure!(peer.clip_revision(&copy)?.text == "本地改动");
        ensure!(peer.clip_revision(&rich_id)?.text == "远端改动");
        self.db.remove(&[rich_id, copy])?;
        self.db.reload_if_needed()?;
        self.refresh(true);
        println!("test competing_edit_retains_unsaved_draft ... ok");
        input::exercise_wrap(w, cx)?;
        println!("test gpui_wrap_resize_unicode_graphemes_and_large_paragraph ... ok");
        self.act(Act::Edit(Form::CloudKey), w, cx);
        self.replace_text_in_range(None, "tap2v-cloud:测试🔐", w, cx);
        let masked = self.text_for_range(0..100, &mut None, w, cx);
        ensure!(masked == Some("*".repeat(16)));
        self.act(Act::Back, w, cx);
        ensure!(self.editor.value.is_empty());
        self.act(Act::Reset, w, cx);
        println!("test recovery_key_hidden_from_text_services_and_dismissed ... ok");
        let start = self.rows.len();
        ensure!(start >= 9);
        self.select(2, false, false);
        let item = self.current()?.clone();
        self.perform(Act::Paste(PasteMode::Original), w, cx)?;
        ensure!(
            self.pending_move.is_none() && self.rows[2].id == item.id,
            "rejected paste moved a row"
        );
        let seq = self.last;
        self.pending_move = Some((seq, item.id.clone()));
        platform::post(format!("paste-posted:{}", seq - 1));
        self.tick(w, cx);
        ensure!(
            self.pending_move.is_some() && self.rows[2].id == item.id,
            "stale completion"
        );
        platform::post(format!("paste-cancelled:{seq}"));
        self.tick(w, cx);
        ensure!(
            self.pending_move.is_none() && self.rows[2].id == item.id,
            "cancelled paste"
        );
        self.pending_move = Some((seq, item.id.clone()));
        platform::post(format!("paste-posted:{seq}"));
        self.tick(w, cx);
        ensure!(
            self.pending_move.is_none() && self.rows[0].id == item.id,
            "posted paste"
        );
        self.db.edit(&item.id, None, None, Some(item.copied_ms))?;
        self.refresh(true);
        println!("test paste_moves_only_after_matching_dispatch ... ok");
        self.replace_and_mark_text_in_range(None, "die", Some(3..3), w, cx);
        self.replace_and_mark_text_in_range(None, "迭代", Some(2..2), w, cx);
        self.replace_text_in_range(None, "迭代 计划", w, cx);
        ensure!(self.editor.marked.is_none() && self.rows.len() == 1);
        ensure!(self.rows[0].title == "迭代计划");
        println!("test ime_composition_and_multiterm_search ... ok");
        self.act(Act::Reset, w, cx);
        self.select(2, false, false);
        self.select(4, false, true);
        ensure!(self.selected.len() == 3);
        let chosen = self.ids();
        self.act(Act::Open(Sheet::AddTo), w, cx);
        self.act(Act::Edit(Form::ListName(None)), w, cx);
        self.editor.replace("批量收藏");
        self.act(Act::Submit, w, cx);
        ensure!(self.rows.len() == 3);
        ensure!(
            self.db
                .index
                .list(&self.active)
                .is_some_and(|l| l.members == chosen)
        );
        println!("test add_selection_to_new_list ... ok");
        self.act(Act::SelectAll, w, cx);
        self.act(Act::Delete, w, cx);
        ensure!(matches!(self.sheet, Sheet::Confirm(Removal::Selection(_))));
        self.act(Act::Confirm, w, cx);
        ensure!(self.rows.is_empty());
        self.act(Act::Undo, w, cx);
        ensure!(self.rows.len() == 3);
        println!("test bulk_delete_and_undo_restore_list ... ok");
        let key = self.active.clone();
        let mut list = self.db.index.list(&key).context("active list")?.clone();
        ensure!(list.move_before(&chosen[2], &chosen[0]));
        self.db.save_list(list)?;
        self.perform(Act::SortByTime(key.clone()), w, cx)?;
        ensure!(self.db.index.list(&key).context("list")?.members == chosen);
        let old = self
            .db
            .index
            .lists
            .iter()
            .position(|l| l.id == key)
            .context("tab")?;
        self.perform(Act::ReorderList(old, -(old as i32)), w, cx)?;
        ensure!(self.db.index.lists[0].id == key && self.active == key);
        self.perform(Act::ReorderList(0, old as i32), w, cx)?;
        ensure!(self.db.index.lists[old].id == key);
        println!("test reorder_tabs_and_restore_copy_order ... ok");
        self.act(Act::NewSmart, w, cx);
        self.editor.replace("只看 Rust");
        self.act(Act::Submit, w, cx);
        self.act(Act::Edit(Form::Condition(None)), w, cx);
        self.editor.replace("rust");
        self.act(Act::Submit, w, cx);
        self.act(Act::SaveSmart, w, cx);
        ensure!(self.rows.len() == 1 && self.current()?.kind == Kind::Link);
        self.act(Act::Copy(PasteMode::Plain), w, cx);
        self.act(Act::Open(Sheet::Inspector), w, cx);
        ensure!(
            self.inspected
                .as_ref()
                .is_some_and(|c| c.label().contains("rust-lang"))
        );
        println!("test smart_list_copy_to_private_board_and_inspect ... ok");
        self.act(Act::InspectHex, w, cx);
        ensure!(self.inspect_hex);
        self.act(Act::InspectCopy, w, cx);
        ensure!(
            self.native
                .read(self.last)?
                .is_some_and(|c| c.label().contains("rust-lang"))
        );
        self.act(Act::EditSmart(self.active.clone()), w, cx);
        self.act(Act::Edit(Form::Condition(Some(0))), w, cx);
        ensure!(self.editor.value == "rust");
        self.editor.replace("gpui-fast");
        self.act(Act::Submit, w, cx);
        self.act(Act::SaveSmart, w, cx);
        ensure!(self.rows.len() == 1 && self.current()?.title == "GPUI Fast");
        println!("test inspect_copy_and_edit_existing_condition ... ok");
        self.act(Act::Reset, w, cx);
        self.act(Act::New, w, cx);
        self.editor.replace("文本第一行\n🚀 第二行");
        self.act(Act::Text(TextTool::Find), w, cx);
        ensure!(self.sheet == Sheet::Edit(Form::Find));
        self.editor.replace("行");
        self.act(Act::Text(TextTool::Next(false)), w, cx);
        self.act(Act::Text(TextTool::Switch), w, cx);
        self.editor.replace("段");
        self.act(Act::Text(TextTool::Replace(true)), w, cx);
        self.act(Act::Back, w, cx);
        ensure!(
            self.sheet == Sheet::Edit(Form::NewText)
                && self.editor.value == "文本第一段\n🚀 第二段"
        );
        ensure!(self.rows.len() == start);
        self.act(Act::Text(TextTool::Undo), w, cx);
        ensure!(self.editor.value == "文本第一行\n🚀 第二行");
        self.act(Act::Text(TextTool::Redo), w, cx);
        ensure!(self.editor.value == "文本第一段\n🚀 第二段");
        self.act(Act::Text(TextTool::Undo), w, cx);
        println!("test find_replace_preserves_draft_undo_redo ... ok");
        self.act(Act::Submit, w, cx);
        ensure!(self.rows.len() == start + 1 && self.current()?.text.contains("🚀"));
        self.act(Act::Title, w, cx);
        self.editor.replace("入口");
        self.perform(Act::Open(Sheet::Settings(0)), w, cx)?;
        ensure!(matches!(self.sheet, Sheet::Unsaved(Form::Title(_), _)));
        press(self, "enter", w, cx);
        ensure!(self.sheet == Sheet::Settings(0) && self.current()?.title == "入口");
        self.act(Act::Back, w, cx);
        self.act(Act::Body, w, cx);
        self.act(Act::Back, w, cx);
        ensure!(self.sheet == Sheet::Home);
        self.act(Act::Body, w, cx);
        self.editor.select_all();
        self.editor.replace("新内容");
        self.act(Act::Hide, w, cx);
        ensure!(matches!(self.sheet, Sheet::Unsaved(Form::Body(_), _)));
        self.act(Act::Submit, w, cx);
        ensure!(self.sheet == Sheet::Home);
        println!("test draft_title_save_and_resume_and_body_close ... ok");
        ensure!(self.current()?.text == "新内容");
        println!("test multiline_editor_rename_and_rewrite ... ok");
        self.act(Act::Pause, w, cx);
        self.native.write(&Capture::text("while paused"))?;
        self.act(Act::Pause, w, cx);
        ensure!(!self.scan()?);
        let mut secret = Capture::text("not retained");
        secret.items[0].formats.push(tap2v_core::Representation {
            uti: "org.nspasteboard.ConcealedType".into(),
            data: vec![1],
        });
        self.native.write(&secret)?;
        ensure!(!self.scan()? && self.rows.len() == start + 1);
        println!("test pause_resume_and_private_type_filter ... ok");
        let index = self.privacy.exclusions.len();
        self.perform(Act::Preset(Field::FileName, Match::Glob, "*.tmp"), w, cx)?;
        ensure!(self.editor.value == "*.tmp" && self.condition.op == Match::Glob);
        self.perform(Act::Submit, w, cx)?;
        let temp = Capture {
            items: vec![Item {
                files: vec!["/data/临时.tmp".into()],
                ..Default::default()
            }],
            ..Default::default()
        };
        ensure!(self.db.guard.reason(&temp).is_some());
        self.perform(Act::Open(Sheet::Confirm(Removal::Rule(index))), w, cx)?;
        self.perform(Act::Confirm, w, cx)?;
        ensure!(self.db.guard.reason(&temp).is_none());
        self.act(Act::Reset, w, cx);
        println!("test filename_rule_preset_save_and_delete ... ok");
        self.perform(Act::Edit(Form::Rule(None)), w, cx)?;
        self.perform(Act::Field, w, cx)?;
        ensure!(self.condition.field == Field::App);
        self.editor.replace("com.example.fixture");
        self.perform(Act::Submit, w, cx)?;
        self.perform(Act::Edit(Form::RuleName(index)), w, cx)?;
        self.editor.replace("本机测试应用");
        self.perform(Act::Submit, w, cx)?;
        let mut private = Capture::text("private application fixture");
        private.source = "com.example.fixture".into();
        ensure!(self.db.guard.reason(&private) == Some("本机测试应用"));
        self.perform(Act::ToggleRule(index), w, cx)?;
        ensure!(self.db.guard.reason(&private).is_none());
        self.perform(Act::Open(Sheet::Confirm(Removal::Rule(index))), w, cx)?;
        self.perform(Act::Confirm, w, cx)?;
        ensure!(self.privacy.exclusions.len() == index);
        self.act(Act::Reset, w, cx);
        println!("test custom_source_rule_rename_disable_remove ... ok");
        #[cfg(target_vendor = "apple")]
        {
            let mut xml = Capture::text("Plist");
            xml.items[0].formats.push(tap2v_core::Representation{uti:"app.tap2v.plist".into(),
                data:br#"<?xml version="1.0"?><plist version="1.0"><array><string>Tap2V demo</string></array></plist>"#.to_vec()});
            self.last = self.native.write(&xml)?;
            self.perform(Act::Open(Sheet::Inspector), w, cx)?;
            #[cfg(target_os = "macos")]
            {
                self.update_drop_zone();
                let n = self.db.index.all().len();
                ensure!(platform::flag("test-drop"));
                self.inspected = None;
                platform::post("inspect-drop");
                self.tick(w, cx);
                ensure!(
                    self.inspected
                        .as_ref()
                        .is_some_and(|c| c.label() == "Plist")
                );
                ensure!(self.db.index.all().len() == n);
                let mut secret = Capture::text("protected fixture");
                secret.items[0].formats.push(tap2v_core::Representation {
                    uti: "org.nspasteboard.ConcealedType".into(),
                    data: vec![1],
                });
                self.last = self.native.write(&secret)?;
                ensure!(!platform::flag("test-drop"));
                ensure!(platform::invoke::<Option<Capture>>("read-drop", &json!({}))?.is_none());
                println!("test inspect_drop_preflight_and_private_formats ... ok");
            }
            let pos = self
                .inspected
                .as_ref()
                .context("inspection")?
                .flavors()
                .iter()
                .position(|f| f.uti == "app.tap2v.plist")
                .context("plist")?;
            self.perform(Act::Inspect(pos), w, cx)?;
            self.perform(Act::InspectPlist, w, cx)?;
            ensure!(
                self.inspect_plist
                    .as_ref()
                    .is_some_and(|v| v.contains("Tap2V demo"))
            );
            self.perform(Act::InspectHex, w, cx)?;
            ensure!(self.inspect_plist.is_none() && self.inspect_hex);
            self.act(Act::Reset, w, cx);
            println!("test inspect_as_plist_and_switch_back_to_hex ... ok");
        }
        #[cfg(target_os = "macos")]
        let release = {
            ensure!(self.writer.is_some() && !self.capturing());
            let (stalled, release) = capture_writer::Writer::stalled(self.db.dir())?;
            self.writer = Some(stalled);
            release
        };
        for i in 0..32 {
            self.native
                .write(&Capture::text(format!("rapid-copy-{i}")))?;
            let captured = self.scan()?;
            #[cfg(target_os = "macos")]
            ensure!(!captured && self.capturing());
            #[cfg(not(target_os = "macos"))]
            ensure!(captured);
        }
        #[cfg(target_os = "macos")]
        {
            ensure!(!self.collect_captures(false)? && self.capturing());
            self.replace_text_in_range(None, "新内容", w, cx);
            ensure!(self.current()?.text == "新内容");
            self.editor.select_all();
            self.replace_text_in_range(None, "rapid-copy-", w, cx);
            ensure!(self.rows.is_empty() && self.capturing());
            self.reset();
            println!("test search_remains_available_during_blocked_capture ... ok");
            release.send(())?;
            ensure!(self.collect_captures(true)? && !self.capturing());
            let copies: Vec<_> = self
                .rows
                .iter()
                .filter(|v| v.text.starts_with("rapid-copy-"))
                .collect();
            ensure!(
                copies.len() == 32
                    && copies
                        .iter()
                        .enumerate()
                        .all(|(i, row)| row.text == format!("rapid-copy-{}", 31 - i))
            );
            println!("test async_ordered_mac_captures_refresh_after_commit ... ok");
        }
        ensure!(self.rows.len() == start + 33);
        println!("test sequential_change_count_capture ... ok");
        self.report = Some(self.db.report()?);
        let diagnostic = self.diagnostics()?;
        for private in [
            "rapid-copy",
            "迭代计划",
            "新内容",
            "github.com",
            self.db.device(),
        ] {
            ensure!(!diagnostic.contains(private), "private data in diagnostics");
        }
        ensure!(diagnostic.contains("quick_check"));
        println!("test allowlisted_diagnostics ... ok");
        self.act(Act::Reset, w, cx);
        let icons = include_bytes!("../../../../packaging/windows/Tap2V.ico");
        let at = 6 + 16 * 3;
        let num = |i: usize| u32::from_le_bytes(icons[i..i + 4].try_into().unwrap()) as usize;
        let start = num(at + 12);
        let end = start + num(at + 8);
        let png = icons[start..end].to_vec();
        self.native.write(&Capture::image(png))?;
        let captured = self.scan()?;
        #[cfg(target_os = "macos")]
        let captured = self.collect_captures(true)? || captured;
        ensure!(captured);
        self.act(Act::Reset, w, cx);
        ensure!(self.current()?.kind == Kind::Image);
        self.act(Act::Body, w, cx);
        self.act(Act::Crop(0, 25), w, cx);
        self.act(Act::Crop(2, 25), w, cx);
        self.markup.sample_mark(&mut self.crop);
        self.editor.replace("Tap2V");
        self.act(Act::Back, w, cx);
        ensure!(matches!(self.sheet, Sheet::Unsaved(Form::Image(_), _)));
        self.act(Act::Back, w, cx);
        ensure!(self.crop == [25, 0, 25, 0] && self.editor.value == "Tap2V");
        self.act(Act::Submit, w, cx);
        println!("test draft_keep_image_crop_and_markup ... ok");
        let result = self.db.clip(&self.current()?.id)?;
        let png = &result.items[0].formats[0].data;
        ensure!(
            png.get(16..24) == Some(&[0, 0, 0, 64, 0, 0, 0, 128][..]),
            "crop size"
        );
        let decoded =
            Image::from_bytes(ImageFormat::Png, png.clone()).to_image_data(cx.svg_renderer())?;
        let pixels = decoded.as_bytes(0).context("decode markup")?;
        let offset = 4 * (32 * 64 + 32);
        let mut pixel = [pixels[offset], pixels[offset + 1], pixels[offset + 2]];
        pixel.sort_unstable();
        ensure!(
            pixel
                .iter()
                .zip([21, 25, 34])
                .all(|(c, expected)| c.abs_diff(expected) <= 5)
                && pixels[offset + 3] == 255,
            "wrong annotation {pixel:?}"
        );
        println!("test png_clipboard_crop_label_and_persist ... ok");
        println!("test image_annotation_in_cropped_pixel_coordinates ... ok");
        let original = self.current()?.id.clone();
        self.perform(Act::Open(Sheet::Settings(0)), w, cx)?;
        self.perform(Act::Change("language"), w, cx)?;
        self.perform(Act::Change("theme"), w, cx)?;
        self.perform(Act::Layout(View::Grid), w, cx)?;
        let prefs: Prefs = self.db.get("preferences")?.context("prefs")?;
        ensure!(prefs.layout == View::Grid && !prefs.zh && prefs.theme == "light");
        self.perform(Act::Back, w, cx)?;
        self.act(Act::Tab("text".into()), w, cx);
        ensure!(
            self.rows
                .iter()
                .all(|r| r.kind.textual() && r.kind != Kind::Link)
        );
        self.refresh_due = Instant::now() + Duration::from_secs(10);
        let first = Library::share(self.db.dir(), Capture::text("shared while inactive"))?.unwrap();
        ensure!(self.db.index.get(&first).is_none());
        platform::post("foreground");
        self.tick(w, cx);
        ensure!(self.rows.iter().any(|row| row.id == first));
        let second =
            Library::share(self.db.dir(), Capture::text("linked before foreground"))?.unwrap();
        ensure!(self.db.index.get(&second).is_none());
        platform::post(deep_link(&second));
        self.tick(w, cx);
        ensure!(self.current()?.id == second);
        println!("test shared_capture_refreshes_on_foreground_and_before_link ... ok");
        platform::post(deep_link(&original));
        self.tick(w, cx);
        ensure!(self.current()?.id == original);
        println!("test theme_language_layout_deep_link_and_category ... ok");
        self.act(Act::Float, w, cx);
        let backup = self.db.dir().join("qa-restore.json");
        self.db.export(&backup)?;
        self.db.remove(std::slice::from_ref(&original))?;
        self.import_archive(backup, cx)?;
        ensure!(self.transfer.importing);
        self.native
            .write(&Capture::text("captured during restore"))?;
        ensure!(!self.scan()?);
        let mut hidden = Capture::text("blocked during restore");
        hidden.items[0].formats.push(tap2v_core::Representation {
            uti: "org.nspasteboard.ConcealedType".into(),
            data: vec![1],
        });
        self.native.write(&hidden)?;
        ensure!(!self.scan()?);
        Ok(())
    }
}

impl Panel {
    #[cfg(target_os = "macos")]
    fn exercise_clear_while_capturing(
        &mut self,
        choice: Removal,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        ensure!(self.demo && !self.transfer.active());
        self.reset();
        self.native
            .write(&Capture::text("submitted before confirmation"))?;
        ensure!(!self.scan()? && self.capturing());
        self.transfer
            .enqueue(Capture::text("buffered before confirmation"), now_ms())?;
        self.perform(Act::Open(Sheet::Confirm(choice)), w, cx)?;
        self.perform(Act::Confirm, w, cx)?;
        ensure!(self.transfer.importing && !self.capturing());
        self.native
            .write(&Capture::text("accepted after confirmation"))?;
        ensure!(!self.scan()?);
        Ok(())
    }

    pub(super) fn exercise_batch(
        &mut self,
        step: &mut usize,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<bool> {
        ensure!(
            w.root::<Panel>().flatten().is_some(),
            "main panel tick redirected to a pinned window"
        );
        let n = self
            .db
            .index
            .all()
            .iter()
            .filter(|r| r.text.starts_with("batch test "))
            .count();
        match *step {
            0 => {
                for i in 0..40 {
                    self.db
                        .capture(Capture::text(format!("batch test {i}")), now_ms())?;
                }
                self.query = "batch test".into();
                self.home();
                self.refresh(true);
                ensure!(self.rows.len() == 40);
                self.act(Act::SelectAll, w, cx);
                self.act(Act::Delete, w, cx);
                self.act(Act::Confirm, w, cx);
                ensure!(self.transfer.maintenance && self.transfer.importing);
                self.act(Act::Pause, w, cx);
                ensure!(self.prefs.paused && self.transfer.save_monitor);
                self.act(Act::Pause, w, cx);
                ensure!(!self.prefs.paused);
                self.native.write(&Capture::text("captured during batch"))?;
                ensure!(!self.scan()?);
            }
            1 => {
                ensure!(n == 0 && self.undo.is_some());
                ensure!(
                    self.db
                        .index
                        .all()
                        .iter()
                        .any(|r| r.text == "captured during batch")
                );
                ensure!(!self.db.get::<Prefs>("preferences")?.unwrap().paused);
                self.act(Act::Undo, w, cx);
                ensure!(self.transfer.maintenance);
            }
            2 => {
                ensure!(n == 40 && self.undo.is_none());
                ensure!(
                    self.db
                        .index
                        .all()
                        .iter()
                        .any(|r| r.text == "captured during batch")
                );
                println!("test background_bulk_delete_pause_capture_and_undo ... ok");
                let earlier = self
                    .db
                    .index
                    .all()
                    .iter()
                    .find(|r| r.text == "captured during restore")
                    .context("test target")?
                    .id
                    .clone();
                for i in 0..108 {
                    self.db.capture(
                        Capture::text(format!("startup fixture {i}")),
                        now_ms() + 1000 + i,
                    )?;
                }
                let (initial, loading) = Library::open_panel(self.db.dir())?;
                ensure!(loading && initial.index.get(&earlier).is_none());
                self.db = initial;
                self.reset();
                self.load_history(cx);
                platform::post(deep_link(&earlier));
                self.tick(w, cx);
                ensure!(self.transfer.pending_link.is_some());
                ensure!(self.record_capture(Capture::text("captured while indexing"), now_ms())?);
                ensure!(self.perform(Act::Delete, w, cx).is_err());
            }
            3 => {
                ensure!(self.current()?.text == "captured during restore");
                ensure!(
                    self.db
                        .index
                        .all()
                        .iter()
                        .any(|r| r.text == "captured while indexing")
                );
                ensure!(n == 40);
                println!("test initial_page_capture_and_deferred_deep_link ... ok");
                self.perform(Act::ExampleClips, w, cx)?;
                self.perform(Act::ExampleLists, w, cx)?;
                let before = (self.db.index.all().len(), self.db.index.lists.clone());
                let sample = self
                    .db
                    .index
                    .all()
                    .iter()
                    .find(|r| r.text == "#42B883")
                    .context("sample")?
                    .id
                    .clone();
                self.db
                    .edit(&sample, Some("keep my title".into()), None, None)?;
                self.perform(Act::ExampleClips, w, cx)?;
                self.perform(Act::ExampleLists, w, cx)?;
                ensure!(before == (self.db.index.all().len(), self.db.index.lists.clone()));
                ensure!(
                    self.db
                        .index
                        .get(&sample)
                        .is_some_and(|r| r.title == "keep my title")
                );
                println!("test example_clips_and_lists_preserve_user_edits ... ok");
                self.perform(Act::Change("recognize-hex"), w, cx)?;
                ensure!(self.db.index.get(&sample).unwrap().kind == Kind::Text);
                self.perform(Act::Change("recognize-hex"), w, cx)?;
                ensure!(self.db.index.get(&sample).unwrap().kind == Kind::Color);
                self.perform(Act::Change("group-files"), w, cx)?;
                let files = Capture {
                    items: ["/A", "/B"]
                        .map(|s| Item {
                            files: vec![s.to_owned()],
                            ..Default::default()
                        })
                        .to_vec(),
                    ..Default::default()
                };
                // The previous startup test intentionally creates future-dated rows.
                let newest = self.db.index.all()[0].copied_ms;
                ensure!(self.record_capture(files, newest + 1)?);
                ensure!(self.db.index.all()[0].files == ["/A"]);
                ensure!(self.db.index.all()[1].files == ["/B"]);
                println!("test local_hex_display_and_split_file_capture ... ok");
                ensure!(self.demo);
                self.perform(Act::Open(Sheet::Confirm(Removal::ResetLocal)), w, cx)?;
                self.perform(Act::Back, w, cx)?;
                ensure!(self.sheet == Sheet::Storage && self.db.index.get(&sample).is_some());
                self.perform(Act::Open(Sheet::Confirm(Removal::ResetLocal)), w, cx)?;
                self.network.settings.lan = true;
                ensure!(self.perform(Act::Confirm, w, cx).is_err());
                self.network.settings.lan = false;
                ensure!(self.db.index.get(&sample).is_some());
                self.perform(Act::Confirm, w, cx)?;
                ensure!(self.transfer.maintenance && self.transfer.importing);
                self.native.write(&Capture::text("after local reset"))?;
                ensure!(!self.scan()?);
            }
            4 => {
                ensure!(self.db.index.lists.is_empty());
                ensure!(self.db.index.all().len() == 1);
                ensure!(self.db.index.all()[0].text == "after local reset");
                ensure!(self.db.report()?.tombstones == 0);
                ensure!(
                    self.db
                        .get::<Prefs>("preferences")?
                        .is_some_and(|p| !p.group_files)
                );
                ensure!(self.undo.is_none());
                println!("test local_reset_cancel_sync_guard_and_new_capture ... ok");
                #[cfg(not(target_os = "macos"))]
                return Ok(true);
                #[cfg(target_os = "macos")]
                {
                    ensure!(self.demo);
                    self.perform(Act::New, w, cx)?;
                    w.focus(&self.focus, cx);
                    cx.notify();
                    let id: i64 = platform::invoke("window-id", &json!({}))?;
                    ensure!(id > 0);
                    w.defer(cx, move |w, cx| {
                        // Install the new editor's input handler even without a display refresh.
                        w.draw(cx).clear(cx);
                        // SAFETY: main thread, own disposable GPUI panel, no cross-process input.
                        assert_eq!(unsafe { tv_qa_ime(id) }, 0);
                    });
                }
            }
            #[cfg(target_os = "macos")]
            5..500 => {
                // SAFETY: on the same UI thread, a negative value polls the QA callback.
                match unsafe { tv_qa_ime(-1) } {
                    0 => ensure!(*step < 499, "AppKit input test timeout"),
                    1 => {
                        ensure!(self.editor.value == "首🦀拼音" && self.editor.marked.is_none());
                        ensure!(self.db.index.all().len() == 1, "draft was persisted");
                        println!("test appkit_marked_text_candidate_rect_utf16_and_commit ... ok");
                        self.editor.select_all();
                        self.editor.replace("🦀 The quickk brown fox.");
                        self.text_tool(TextTool::Writing(writing::Command::Toggle))?;
                        self.text_tool(TextTool::Writing(writing::Command::Check(false)))?;
                        ensure!(self.editor.tools.checking());
                        *step = 500;
                        cx.notify();
                        w.defer(cx, |w, cx| {
                            w.draw(cx).clear(cx);
                        });
                    }
                    stage => anyhow::bail!("AppKit input stage {stage}"),
                }
            }
            #[cfg(target_os = "macos")]
            5000 | 5001 => {
                ensure!(self.db.index.all().len() == 1);
                ensure!(self.db.index.all()[0].text == "accepted after confirmation");
                if *step == 5001 {
                    println!(
                        "test clear_history_includes_accepted_copies_but_preserves_later_copies ... ok"
                    );
                    return Ok(true);
                }
                self.exercise_clear_while_capturing(Removal::All, w, cx)?;
            }
            #[cfg(target_os = "macos")]
            500.. => {
                ensure!(*step < 4200, "AppKit spelling completion timeout");
                if !self.editor.tools.checking() {
                    ensure!(
                        self.editor.tools.completed,
                        "system checker did not respond"
                    );
                    let before = if *step < 2300 {
                        "🦀 The quickk brown fox."
                    } else {
                        "🦀 --"
                    };
                    ensure!(self.editor.value == before);
                    ensure!(self.db.index.all().len() == 1, "check changed history");
                    if *step < 2300 {
                        self.editor.select_all();
                        self.editor.replace("🦀 --");
                        self.text_tool(TextTool::Writing(writing::Command::Check(true)))?;
                        ensure!(self.editor.tools.checking());
                        *step = 2300;
                    } else {
                        self.text_tool(TextTool::Writing(writing::Command::Stop))?;
                        self.text_tool(TextTool::Writing(writing::Command::Toggle))?;
                        ensure!(!self.editor.tools.open);
                        println!(
                            "test appkit_spelling_and_replacement_request_leave_draft_intact ... ok"
                        );
                        self.exercise_clear_while_capturing(Removal::History, w, cx)?;
                        *step = 4999;
                    }
                }
            }
            #[cfg(not(target_os = "macos"))]
            _ => unreachable!(),
        }
        *step += 1;
        Ok(false)
    }
}

#[cfg(any(
    all(target_os = "macos", feature = "metal-qa"),
    all(target_os = "windows", feature = "d3d-qa")
))]
impl Panel {
    /// Render only the demo's own GPUI scene. No system or other window pixels.
    pub(super) fn render_fixture(&mut self, w: &mut Window, cx: &mut Context<Self>) -> Result<()> {
        let Some(out) = std::env::var_os("TAP2V_QA_SCREEN") else {
            return Ok(());
        };
        ensure!(self.demo && self.rows.len() == 9);
        let file = std::path::PathBuf::from(out);
        ensure!(file.extension().is_some_and(|v| v == "png") && !file.exists());
        let view = std::env::var("TAP2V_QA_VIEW").unwrap_or_else(|_| "home".into());
        match view.as_str() {
            "home" => {}
            "unsaved" => {
                self.perform(Act::New, w, cx)?;
                self.editor.replace("新条目");
                self.perform(Act::Back, w, cx)?;
                ensure!(matches!(self.sheet, Sheet::Unsaved(..)));
            }
            "editor" | "tools" => {
                let id = self.current()?.id.clone();
                self.perform(Act::Edit(Form::Body(id)), w, cx)?;
                #[cfg(target_os = "macos")]
                if std::env::var("TAP2V_QA_VIEW").as_deref() == Ok("tools") {
                    self.text_tool(TextTool::Writing(writing::Command::Toggle))?;
                }
            }
            "search" => {
                self.query = "交互".into();
                self.home();
                self.refresh(true);
                ensure!(
                    self.rows.len() == 4
                        && self.rows.iter().all(|row| row.text.contains(&self.query))
                );
            }
            "rules" => self.perform(Act::Edit(Form::Rule(None)), w, cx)?,
            #[cfg(target_os = "macos")]
            "permissions" => {
                self.perform(Act::Open(Sheet::Guide), w, cx)?;
                self.paste_scope = PasteScope {
                    scoped: true,
                    limited: true,
                    bundle: "app.tap2v.qa.editor".into(),
                    name: self.t("示例编辑器", "Sample Editor").into(),
                    ..Default::default()
                };
            }
            "settings" => self.perform(Act::Open(Sheet::Settings(0)), w, cx)?,
            "preview" => self.perform(Act::Open(Sheet::Preview), w, cx)?,
            _ => anyhow::bail!("unsupported demo view"),
        }
        let grid = self.prefs.layout == View::Grid;
        let dark = self.colors.dark;
        cx.notify();
        w.defer(cx, move |w, cx| {
            // A hidden test window can inherit the current pointer position.
            // Clear hover through GPUI's local test input, never the OS cursor.
            #[cfg(target_os = "macos")]
            {
                let outside = gpui::point(px(-1.), px(-1.));
                w.simulate_mouse_move(outside, cx);
                assert_eq!(w.mouse_position(), outside);
            }
            w.draw(cx).clear(cx);
            let pixels = w.render_to_image().expect("read own GPUI texture");
            assert!(pixels.width() >= 360 && pixels.height() >= 336);
            #[cfg(target_os = "macos")]
            if std::env::args().any(|s| s == "--background") {
                let scale = w.scale_factor();
                assert_eq!(pixels.width(), (818. * scale).round() as u32);
                assert_eq!(pixels.height(), (542. * scale).round() as u32);
            }
            assert!(
                pixels
                    .pixels()
                    .any(|p| p[3] > 240 && p[2].saturating_sub(p[0]) > 45),
                "missing blue accent"
            );
            pixels.save(&file).expect("save PNG");
            // A clear frame and one visible tile can still hide a broken D3D
            // clip stack. Check content inside every fully visible demo tile.
            if view == "home" {
                let scale = w.scale_factor();
                let logical_width = pixels.width() as f32 / scale;
                assert!((logical_width - 818.).abs() < 4., "unexpected demo width");
                let point = |x: u32| (x as f32 * scale) as u32;
                for n in 0..if grid { 6 } else { 5 } {
                    let (x, y, width, height) = if grid {
                        (22 + 269 * (n % 3), 122 + 153 * (n / 3), 224, 68)
                    } else {
                        (65, 117 + 62 * n, 214, 39)
                    };
                    let mut ink = 0;
                    for y in point(y)..point(y + height) {
                        for x in point(x)..point(x + width) {
                            let p = pixels.get_pixel(x, y);
                            let has_ink = if dark { p[2] >= 186 } else { p[0] < 153 };
                            if has_ink {
                                ink += 1;
                            }
                        }
                    }
                    assert!(ink >= 35, "empty demo tile {n} ({ink} ink pixels)");
                }
                println!("test visible_demo_tile_content ... ok");
            }
            println!("test gpu_offscreen_demo_pixels ... ok");
        });
        Ok(())
    }
}

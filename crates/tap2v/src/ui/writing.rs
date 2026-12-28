//! Explicit macOS text services on an unsaved body draft.
use super::*;
use std::ops::Range;
use std::sync::atomic::{AtomicU64, Ordering};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Command {
    Toggle,
    Check(bool),
    Apply(usize),
    Skip,
    Speak,
    Stop,
}

#[derive(Default)]
pub(super) struct Tools {
    pub open: bool,
    pending: Option<(u64, Request, Instant)>,
    suggestion: Option<Suggestion>,
    speech_requested: bool,
    #[cfg(feature = "qa")]
    pub completed: bool,
}

struct Request {
    scope: Range<usize>,
    substitute: bool,
}
struct Suggestion {
    range: Range<usize>,
    choices: Vec<String>,
    rest: Request,
}

struct Preview(String);
impl Render for Preview {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .max_w(px(360.))
            .rounded_md()
            .p_2()
            .bg(rgb(0x202631))
            .text_color(gpui::white())
            .text_sm()
            .child(self.0.clone())
    }
}

impl Tools {
    pub fn expired(&mut self, now: Instant) -> bool {
        if self
            .pending
            .as_ref()
            .is_some_and(|(_, _, t)| now.saturating_duration_since(*t) > Duration::from_secs(15))
        {
            self.invalidate();
            return true;
        }
        false
    }

    // An edit, IME composition, undo or replacement invalidates the UTF-16
    // ranges of both visible and in-flight suggestions.
    pub fn invalidate(&mut self) {
        self.pending = None;
        self.suggestion = None;
        #[cfg(feature = "qa")]
        {
            self.completed = false;
        }
    }

    pub fn stop(&mut self) {
        if std::mem::take(&mut self.speech_requested) {
            platform::action("draft-stop");
        }
    }

    #[cfg(feature = "qa")]
    pub fn checking(&self) -> bool {
        self.pending.is_some()
    }
}
impl Drop for Tools {
    fn drop(&mut self) {
        self.stop();
    }
}

impl Editor {
    fn scope(&self) -> Range<usize> {
        let r = self.selection();
        if r.is_empty() { 0..self.value.len() } else { r }
    }

    fn accept_suggestion(&mut self, index: usize) {
        if let Some(issue) = self.tools.suggestion.take()
            && let Some(choice) = issue.choices.get(index)
        {
            self.select_bytes(issue.range);
            self.replace(choice);
        }
    }

    fn resolve_check(
        &mut self,
        token: u64,
        issue: Option<(usize, usize, Vec<String>)>,
    ) -> Option<bool> {
        let tools = &mut self.tools;
        let (active, _, _) = tools.pending.as_ref()?;
        if *active != token {
            return None;
        }
        let (_, mut request, _) = tools.pending.take()?;
        let Some((location, length, choices)) = issue else {
            return Some(false);
        };
        let fragment = self.value.get(request.scope.clone())?;
        let end = location.checked_add(length)?;
        let utf16 = location..end;
        let bytes = input::bytes(fragment, utf16.clone());
        if bytes.is_empty() || input::units(fragment, bytes.clone()) != utf16 {
            return Some(false);
        }
        let base = request.scope.start;
        let range = base + bytes.start..base + bytes.end;
        request.scope.start = range.end;
        self.select_bytes(range.clone());
        self.tools.suggestion = Some(Suggestion {
            range,
            choices,
            rest: request,
        });
        Some(true)
    }
}

impl Panel {
    pub(super) fn writing_command(&mut self, command: Command) -> Result<()> {
        use Command::*;
        let editor = &mut self.editor;
        let tools = &mut editor.tools;
        if command == Toggle {
            tools.open = !tools.open;
            tools.invalidate();
            tools.stop();
            return Ok(());
        }
        if !tools.open {
            return Ok(());
        }
        match command {
            Stop => tools.stop(),
            Apply(i) => editor.accept_suggestion(i),
            Speak | Check(_) | Skip => {
                let request = if command == Skip {
                    let Some(issue) = tools.suggestion.take() else {
                        return Ok(());
                    };
                    issue.rest
                } else {
                    Request {
                        scope: editor.scope(),
                        substitute: command == Check(true),
                    }
                };
                let text = &editor.value[request.scope.clone()];
                let empty = text.is_empty();
                if empty || text.len() > 64 * 1024 {
                    self.say(if empty {
                        self.t("没有更多文字", "No more text")
                    } else {
                        self.t(
                            "请选择一段较短的文字（最多 64 KiB）",
                            "Select a shorter passage (up to 64 KiB)",
                        )
                    });
                    return Ok(());
                }
                if command == Speak {
                    editor.tools.speech_requested =
                        platform::invoke("draft-speak", &json!({"text":text}))?;
                    if !editor.tools.speech_requested {
                        self.say(self.t("当前无法朗读", "Speech unavailable"));
                    }
                } else {
                    static TOKEN: AtomicU64 = AtomicU64::new(1);
                    let token = TOKEN.fetch_add(1, Ordering::Relaxed);
                    editor.tools.invalidate();
                    let ok: bool = platform::invoke(
                        "draft-check",
                        &json!({"text":text, "token":token, "substitute":request.substitute}),
                    )?;
                    ensure!(ok, "system checker unavailable");
                    editor.tools.pending = Some((token, request, Instant::now()));
                }
            }
            Toggle => unreachable!(),
        }
        Ok(())
    }

    pub(super) fn writing_event(&mut self, raw: &str, w: &mut Window, cx: &mut Context<Self>) {
        if self.multiline()
            && self.editor.marked.is_none()
            && let Ok((token, result)) = serde_json::from_str(raw)
            && let Some(found) = self.editor.resolve_check(token, result)
        {
            #[cfg(feature = "qa")]
            {
                self.editor.tools.completed = true;
            }
            if !found {
                self.say(self.t("未发现可用建议", "No suggestions found"));
            }
            w.notify_text_input_changed(&self.focus);
            cx.notify();
        }
    }

    pub(super) fn writing_bar(&self, cx: &mut Context<Self>) -> Div {
        use Command::*;
        let action = |tool| Act::Text(TextTool::Writing(tool));
        let mut bar = div().flex().flex_wrap().gap_2().flex_none();
        let tools = &self.editor.tools;
        for (id, label, cmd) in [
            ("back-edit", self.t("返回编辑", "Back"), Toggle),
            (
                "spell",
                self.t("拼写和语法", "Spelling & grammar"),
                Check(false),
            ),
            ("subs", self.t("智能替换", "Substitutions"), Check(true)),
            ("speak", self.t("朗读", "Speak"), Speak),
            ("stop", self.t("停止朗读", "Stop speaking"), Stop),
        ] {
            bar = bar.child(self.button(id, label, "", action(cmd), false, cx));
        }
        let mut result = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .text_size(px(12.))
            .text_color(rgb(self.colors.sub));
        if let Some(issue) = &tools.suggestion {
            if issue.choices.is_empty() {
                result = result.child(self.t("请检查选中文字", "Review the selected text"));
            }
            for (i, (id, choice)) in ["choice-0", "choice-1", "choice-2"]
                .into_iter()
                .zip(&issue.choices)
                .enumerate()
            {
                // A potentially long personal substitution must be visible in full before applying it.
                let label = if choice.is_empty() {
                    self.t("删除所选文字", "Remove selection")
                } else {
                    choice.as_str()
                };
                result = result.child(
                    self.button(id, "", "", action(Apply(i)), i == 0, cx)
                        .child(view::snippet(label, 22))
                        .tooltip({
                            let text = label.to_string();
                            move |_, cx| cx.new(|_| Preview(text.clone())).into()
                        }),
                );
            }
            result = result.child(self.button(
                "skip",
                self.t("跳过", "Skip"),
                "",
                action(Skip),
                false,
                cx,
            ));
        } else if tools.pending.is_some() {
            result = result.child(self.t("正在检查…", "Checking…"));
        } else {
            result = result.child(self.t(
                "处理选中文字。未选择时处理整篇草稿。",
                "Uses selected text or the entire draft if nothing is selected.",
            ));
        }
        div().flex().flex_col().gap_2().child(bar).child(result)
    }
}

#[cfg(test)]
mod tests {
    use super::{Duration, Editor, Instant, Request};

    fn begin(editor: &mut Editor, token: u64) {
        let scope = editor.scope();
        editor.tools.pending = Some((
            token,
            Request {
                scope,
                substitute: false,
            },
            Instant::now(),
        ));
    }

    #[test]
    fn suggestions_map_utf16_to_selected_fragment_and_share_the_undo_chain() {
        let initial = "前缀🌊🦀 Helo 后缀";
        let mut e = Editor::new(initial.into());
        e.select_bytes("前缀🌊".len().."前缀🌊🦀 Helo".len());
        begin(&mut e, 7);
        assert_eq!(
            e.resolve_check(7, Some((3, 4, vec!["Hello".into()]))),
            Some(true)
        );
        assert_eq!(&e.value[e.selection()], "Helo");
        assert_eq!(e.value, initial);
        e.accept_suggestion(0);
        assert_eq!(e.value, "前缀🌊🦀 Hello 后缀");
        e.undo();
        assert_eq!(e.value, initial);
        e.redo();
        assert_eq!(e.value, "前缀🌊🦀 Hello 后缀");
    }

    #[test]
    fn editing_composing_and_undoing_discard_late_spelling_results() {
        let mut e = Editor::new("ab".into());
        begin(&mut e, 8);
        let issue = || Some((0, 1, vec!["z".into()]));
        assert_eq!(e.resolve_check(7, issue()), None);
        assert!(e.tools.pending.is_some());
        e.replace("c");
        assert_eq!(e.resolve_check(8, issue()), None);
        begin(&mut e, 9);
        e.undo();
        assert_eq!(e.resolve_check(9, issue()), None);
        begin(&mut e, 90);
        e.movement("left", false, false);
        assert_eq!(e.resolve_check(90, issue()), None);
        begin(&mut e, 10);
        assert_eq!(e.resolve_check(10, issue()), Some(true));
        e.replace_bytes(0..1, "han", None, true);
        e.accept_suggestion(0);
        assert_eq!(e.value, "hanb");
        assert_eq!(e.marked, Some(0..3));
    }

    #[test]
    fn invalid_utf16_or_expired_response_does_not_change_the_draft() {
        let mut e = Editor::new("🦀 text".into());
        begin(&mut e, 2);
        assert_eq!(
            e.resolve_check(2, Some((1, 3, vec!["x".into()]))),
            Some(false)
        );
        e.accept_suggestion(0);
        begin(&mut e, 3);
        assert!(e.tools.expired(Instant::now() + Duration::from_secs(16)));
        assert_eq!(e.resolve_check(3, Some((3, 4, vec!["wrap".into()]))), None);
        assert_eq!(e.value, "🦀 text");
    }
}

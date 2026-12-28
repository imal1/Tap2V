//! Edit a draft without publishing either the draft or the search fields.
use super::*;
use unicode_segmentation::UnicodeSegmentation;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum TextTool {
    Undo,
    Redo,
    Upper,
    Lower,
    Capitalize,
    #[cfg(target_os = "macos")]
    Writing(writing::Command),
    Find,
    Switch,
    Next(bool),
    Replace(bool),
}

// Exactly one field owns the platform input method. Move the editor with
// its selection and undo history intact when the user switches fields.
pub(super) struct FindSession {
    pub(super) form: Form,
    pub(super) document: Editor,
    pub(super) other: Editor,
    pub(super) replacing: bool,
}

impl Editor {
    fn transform(&mut self, tool: TextTool) {
        let mut range = self.selection();
        if range.is_empty() {
            range = 0..self.value.len();
        }
        let text = &self.value[range.clone()];
        let value = match tool {
            TextTool::Upper => text.to_uppercase(),
            TextTool::Lower => text.to_lowercase(),
            TextTool::Capitalize => {
                let mut result = String::with_capacity(text.len());
                for word in text.split_word_bounds() {
                    let mut chars = word.chars();
                    if let Some(ch) = chars.next() {
                        result.extend(ch.to_uppercase());
                        result.push_str(&chars.as_str().to_lowercase());
                    }
                }
                result
            }
            _ => return,
        };
        if text != value {
            let start = range.start;
            self.replace_bytes(range, &value, None, false);
            self.select_bytes(start..start + value.len());
        }
    }
    fn jump(&mut self, needle: &str, backwards: bool) -> bool {
        if needle.is_empty() {
            return false;
        }
        let range = self.selection();
        let found = if backwards {
            self.value[..range.start]
                .rfind(needle)
                .or_else(|| self.value.rfind(needle))
        } else {
            self.value[range.end..]
                .find(needle)
                .map(|n| range.end + n)
                .or_else(|| self.value.find(needle))
        };
        if let Some(pos) = found {
            self.select_bytes(pos..pos + needle.len());
        }
        found.is_some()
    }
    fn substitute(&mut self, needle: &str, replacement: &str, all: bool) -> Result<usize> {
        if needle.is_empty() {
            return Ok(0);
        }
        let count = if all {
            self.value.matches(needle).count()
        } else {
            usize::from(&self.value[self.selection()] == needle || self.jump(needle, false))
        };
        if count == 0 || needle == replacement {
            return Ok(count);
        }
        let remaining = self.value.len() - needle.len() * count;
        // Check expansion before allocating even when replacing every byte.
        ensure!(
            remaining.saturating_add(replacement.len().saturating_mul(count))
                <= tap2v_core::MAX_CAPTURE,
            "expanded text too large"
        );
        if all {
            let text = self.value.replace(needle, replacement);
            self.replace_bytes(0..self.value.len(), &text, None, false);
        } else {
            self.replace(replacement);
            self.jump(needle, false);
        }
        Ok(count)
    }
}

impl Panel {
    pub(super) fn finish_find(&mut self) {
        if let Some(mut state) = self.find.take() {
            if state.replacing {
                std::mem::swap(&mut state.other, &mut self.editor);
            }
            state.document.last_find = (std::mem::take(&mut self.editor.value), state.other.value);
            self.editor = state.document;
            self.sheet = Sheet::Edit(state.form);
        } else {
            self.home();
        }
    }
    pub(super) fn text_tool(&mut self, tool: TextTool) -> Result<()> {
        #[cfg(target_os = "macos")]
        if tool == TextTool::Writing(writing::Command::Stop) {
            self.editor.tools.stop();
            return Ok(());
        }
        if self.editor.marked.is_some() {
            return Ok(());
        }
        if self.multiline() {
            match tool {
                #[cfg(target_os = "macos")]
                TextTool::Writing(cmd) => self.writing_command(cmd)?,
                TextTool::Find => {
                    let Sheet::Edit(form) = self.sheet.clone() else {
                        return Ok(());
                    };
                    #[cfg(target_os = "macos")]
                    {
                        self.editor.tools = Default::default();
                    }
                    let mut document = std::mem::take(&mut self.editor);
                    let (mut find, replace) = std::mem::take(&mut document.last_find);
                    let selection = &document.value[document.selection()];
                    if !selection.is_empty() && !selection.contains(['\n', '\r']) {
                        find = selection.to_owned();
                    }
                    self.editor = Editor::new(find);
                    self.editor.select_all();
                    self.find = Some(Box::new(FindSession {
                        form,
                        document,
                        other: Editor::new(replace),
                        replacing: false,
                    }));
                    self.sheet = Sheet::Edit(Form::Find);
                }
                TextTool::Next(back) => {
                    let needle = self.editor.last_find.0.clone();
                    if needle.is_empty() {
                        return self.text_tool(TextTool::Find);
                    }
                    if !self.editor.jump(&needle, back) {
                        self.say(self.t("没有找到匹配的文字", "No matches"));
                    }
                }
                TextTool::Undo => self.editor.undo(),
                TextTool::Redo => self.editor.redo(),
                _ => self.editor.transform(tool),
            }
            return Ok(());
        }
        if self.sheet != Sheet::Edit(Form::Find) {
            return Ok(());
        }
        let state = self.find.as_mut().context("find session")?;
        if tool == TextTool::Switch || (tool == TextTool::Find && state.replacing) {
            std::mem::swap(&mut self.editor, &mut state.other);
            state.replacing = !state.replacing;
        }
        let (needle, replacement) = if state.replacing {
            (&state.other.value, &self.editor.value)
        } else {
            (&self.editor.value, &state.other.value)
        };
        match tool {
            TextTool::Find => self.editor.select_all(),
            TextTool::Next(back) => {
                if !state.document.jump(needle, back) {
                    self.say(self.t("没有找到匹配的文字", "No matches"));
                }
            }
            TextTool::Replace(all) => {
                let count = state.document.substitute(needle, replacement, all)?;
                if count == 0 {
                    self.say(self.t("没有找到匹配的文字", "No matches"));
                } else {
                    self.say(format!("{} {count}", self.t("已替换", "Replaced")));
                }
            }
            TextTool::Undo => state.document.undo(),
            TextTool::Redo => state.document.redo(),
            _ => {}
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::{Editor, Result, TextTool};

    #[test]
    fn find_wraps_and_grouped_replacement_restores_the_selection() -> Result<()> {
        let mut e = Editor::new("前🦀é 中🦀é".into());
        assert!(e.jump("🦀é", false));
        let first = e.selection();
        assert_eq!(first, 3..9);
        assert!(e.jump("🦀é", true));
        let last = e.selection();
        assert!(last.start > first.start);
        assert!(e.jump("🦀é", false));
        assert_eq!(e.substitute("🦀é", "换", true)?, 2);
        assert_eq!(e.value, "前换 中换");
        e.undo();
        assert_eq!(e.selection(), first);
        assert_eq!(e.value, "前🦀é 中🦀é");
        e.redo();
        assert_eq!(e.value, "前换 中换");
        e.undo();
        assert_eq!(e.substitute("🦀é", "", false)?, 1);
        assert_eq!(e.value, "前 中🦀é");
        assert_eq!(&e.value[e.selection()], "🦀é");
        e.redo();
        assert_eq!(e.value, "前 中🦀é");
        Ok(())
    }

    #[test]
    fn empty_pattern_and_large_expansion_do_not_mutate_the_document() -> Result<()> {
        let mut e = Editor::new("a".repeat(65536));
        assert!(!e.jump("", true));
        assert_eq!(e.substitute("", "x", true)?, 0);
        assert!(e.substitute("a", &"b".repeat(4096), true).is_err());
        assert_eq!(e.value, "a".repeat(65536));
        Ok(())
    }

    #[test]
    fn case_changes_handle_expanding_unicode_and_grapheme_selections() {
        let mut e = Editor::new("🦀straße HELLO".into());
        e.select_bytes(4..11);
        e.transform(TextTool::Upper);
        assert_eq!(&e.value[e.selection()], "STRASSE");
        e.undo();
        assert_eq!(&e.value[e.selection()], "straße");
        e.select_all();
        e.transform(TextTool::Capitalize);
        assert_eq!(e.value, "🦀Straße Hello");
    }
}

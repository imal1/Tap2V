use super::*;
use std::{cell::RefCell, ops::Range, rc::Rc};
use unicode_segmentation::UnicodeSegmentation;

#[derive(Default)]
pub(super) struct Editor {
    pub value: String,
    anchor: usize,
    caret: usize,
    pub marked: Option<Range<usize>>,
    geometry: Rc<RefCell<Geometry>>,
    undo: Vec<(String, usize, usize)>,
    redo: Vec<(String, usize, usize)>,
    #[cfg(target_os = "macos")]
    pub(super) tools: writing::Tools,
    pub(super) last_find: (String, String),
}
#[derive(Default)]
struct Geometry {
    lines: Vec<(usize, Point<Pixels>, ShapedLine)>,
    height: Pixels,
    rows: Vec<Range<usize>>,
    wrap: Option<(usize, Pixels)>,
    top: usize,
    scroll_to: Option<usize>,
    scroll_remainder: f32,
}
impl Geometry {
    fn invalidate(&mut self) {
        self.wrap = None;
        self.rows.clear();
        self.follow_caret();
    }
    fn follow_caret(&mut self) {
        self.scroll_to = None;
        self.scroll_remainder = 0.;
    }
    // Bound the wrapping work even when a single copied paragraph is several MiB.
    // Around the active block we keep at least one block on either side, so
    // scrolling or arrow keys can always reach the next part of the document.
    fn wrap_lines(&mut self, text: &str, caret: usize, width: Pixels, w: &Window, cx: &App) {
        const BLOCK: usize = 16 * 1024;
        let center = self.scroll_to.unwrap_or(caret).min(text.len());
        let block = center / BLOCK;
        if self.wrap == Some((block, width)) {
            return;
        }
        self.rows.clear();
        let mut offset = text.floor_char_boundary(block.saturating_sub(1) * BLOCK);
        let end = text.floor_char_boundary(((block + 2) * BLOCK).min(text.len()));
        let mut wrapper = cx
            .text_system()
            .line_wrapper(w.text_style().font(), px(14.));
        for line in text[offset..end].split('\n') {
            let fragments = [LineFragment::Text { text: line }];
            let mut start = offset;
            for boundary in wrapper.wrap_line(&fragments, width, IndentAdjustment::NoIndent) {
                let stop = offset + boundary.ix;
                if stop > start && boundary.ix < line.len() {
                    self.rows.push(start..stop);
                    start = stop;
                }
            }
            self.rows.push(start..offset + line.len());
            offset += line.len() + 1;
        }
        self.wrap = Some((block, width));
    }
    fn row_at(&self, index: usize) -> usize {
        self.rows
            .partition_point(|r| r.start <= index)
            .saturating_sub(1)
    }
    fn scroll(&mut self, delta: Pixels) -> bool {
        let max = self.rows.len().saturating_sub(self.lines.len());
        if max == 0 || self.lines.is_empty() || self.height <= px(0.) {
            return false;
        }
        self.scroll_remainder -= f32::from(delta) / f32::from(self.height);
        let amount = self.scroll_remainder.trunc() as isize;
        let next = self.top.saturating_add_signed(amount).min(max);
        if (self.top == 0 && self.scroll_remainder < 0.)
            || (self.top == max && self.scroll_remainder > 0.)
        {
            self.scroll_remainder = 0.;
            return false;
        }
        self.scroll_remainder -= amount as f32;
        self.top = next;
        self.scroll_to = Some(self.rows[next].start);
        true
    }
    fn vertical(&self, text: &str, caret: usize, down: bool) -> Option<usize> {
        let current = self.row_at(caret);
        let row = self.rows.get(current)?;
        if !(row.start..=row.end).contains(&caret) {
            return None;
        }
        let target = if down {
            current + 1
        } else {
            current.checked_sub(1)?
        };
        let dest = self.rows.get(target)?;
        let column = text[row.start..caret].graphemes(true).count();
        let value = &text[dest.clone()];
        let mut end = dest.end;
        // A soft break belongs to the next visual row. Avoid jumping straight
        // back to the current row when moving up across a shorter line.
        if self
            .rows
            .get(target + 1)
            .is_some_and(|next| next.start == end)
            && let Some((i, _)) = value.grapheme_indices(true).next_back()
        {
            end = dest.start + i;
        }
        Some(
            value
                .grapheme_indices(true)
                .nth(column)
                .map_or(end, |(i, _)| dest.start + i),
        )
    }
    fn hit(&self, position: Point<Pixels>) -> usize {
        self.lines
            .iter()
            .rfind(|(_, p, _)| position.y >= p.y)
            .or(self.lines.first())
            .map_or(0, |(start, p, line)| {
                start + line.closest_index_for_x(position.x - p.x)
            })
    }
    fn caret(&self, index: usize, bounds: Bounds<Pixels>) -> Bounds<Pixels> {
        let p = self
            .lines
            .iter()
            .rfind(|(start, _, _)| *start <= index)
            .map(|(start, pos, line)| point(pos.x + line.x_for_index(index - start), pos.y))
            .unwrap_or(bounds.origin);
        Bounds::new(p, size(px(1.), self.height))
    }
}
fn byte_index(s: &str, units: usize) -> usize {
    let mut n = 0;
    for (i, c) in s.char_indices() {
        if n + c.len_utf16() > units {
            return i;
        }
        n += c.len_utf16();
    }
    s.len()
}
pub(super) fn bytes(s: &str, r: Range<usize>) -> Range<usize> {
    let start = byte_index(s, r.start);
    start..byte_index(s, r.end).max(start)
}
pub(super) fn units(s: &str, r: Range<usize>) -> Range<usize> {
    s[..r.start].encode_utf16().count()..s[..r.end].encode_utf16().count()
}

impl Editor {
    pub fn new(value: String) -> Self {
        let caret = value.len();
        Self {
            value,
            anchor: caret,
            caret,
            ..Default::default()
        }
    }
    pub fn selection(&self) -> Range<usize> {
        self.anchor.min(self.caret)..self.anchor.max(self.caret)
    }
    pub(super) fn select_bytes(&mut self, range: Range<usize>) {
        #[cfg(target_os = "macos")]
        self.tools.invalidate();
        self.geometry.borrow_mut().follow_caret();
        self.anchor = range.start;
        self.caret = range.end;
        self.marked = None;
    }
    pub fn select_all(&mut self) {
        #[cfg(target_os = "macos")]
        self.tools.invalidate();
        self.geometry.borrow_mut().follow_caret();
        self.anchor = 0;
        self.caret = self.value.len();
    }
    pub fn replace(&mut self, text: &str) {
        self.replace_range(None, text, None, false);
    }
    fn replace_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        selected: Option<Range<usize>>,
        mark: bool,
    ) {
        let r = range
            .map(|r| bytes(&self.value, r))
            .or_else(|| self.marked.clone())
            .unwrap_or_else(|| self.selection());
        self.replace_bytes(r, text, selected, mark);
    }
    // The edit range can differ from the selection (e.g. Replace All).
    // Snapshot the original caret and anchor before applying either range.
    pub(super) fn replace_bytes(
        &mut self,
        r: Range<usize>,
        text: &str,
        selected: Option<Range<usize>>,
        mark: bool,
    ) {
        if self.marked.is_none() {
            // All IME updates of one marked range are a single edit.
            self.redo.clear();
            let mut used = self.value.len()
                + self
                    .undo
                    .iter()
                    .map(|snapshot| snapshot.0.len())
                    .sum::<usize>();
            const BUDGET: usize = 8 * 1024 * 1024;
            while !self.undo.is_empty() && (self.undo.len() >= 32 || used > BUDGET) {
                used -= self.undo.remove(0).0.len();
            }
            if self.value.len() <= BUDGET {
                self.undo
                    .push((self.value.clone(), self.anchor, self.caret));
            }
        }
        #[cfg(target_os = "macos")]
        self.tools.invalidate();
        self.geometry.borrow_mut().invalidate();
        self.value.replace_range(r.clone(), text);
        let pos = selected
            .map(|u| bytes(text, u))
            .unwrap_or(text.len()..text.len());
        self.anchor = r.start + pos.start;
        self.caret = r.start + pos.end;
        self.marked = (mark && !text.is_empty()).then_some(r.start..r.start + text.len());
    }
    fn restore(&mut self, forward: bool) {
        let (from, to) = if forward {
            (&mut self.redo, &mut self.undo)
        } else {
            (&mut self.undo, &mut self.redo)
        };
        if let Some((text, anchor, caret)) = from.pop() {
            #[cfg(target_os = "macos")]
            self.tools.invalidate();
            self.geometry.borrow_mut().invalidate();
            to.push((
                std::mem::replace(&mut self.value, text),
                self.anchor,
                self.caret,
            ));
            self.anchor = anchor;
            self.caret = caret;
            self.marked = None;
        }
    }
    pub fn undo(&mut self) {
        self.restore(false);
    }
    pub fn redo(&mut self) {
        self.restore(true);
    }
    pub fn movement(&mut self, key: &str, extend: bool, cmd: bool) {
        let prev = || {
            self.value[..self.caret]
                .grapheme_indices(true)
                .next_back()
                .map_or(0, |(p, _)| p)
        };
        let next = || {
            self.value[self.caret..]
                .graphemes(true)
                .next()
                .map_or(self.caret, |g| self.caret + g.len())
        };
        let sel = self.selection();
        #[cfg(target_os = "macos")]
        self.tools.invalidate();
        self.geometry.borrow_mut().follow_caret();
        let at = match key {
            "left" if !cmd => {
                if !extend && !sel.is_empty() {
                    sel.start
                } else {
                    prev()
                }
            }
            "right" if !cmd => {
                if !extend && !sel.is_empty() {
                    sel.end
                } else {
                    next()
                }
            }
            "left" | "home" => self.value[..self.caret].rfind('\n').map_or(0, |i| i + 1),
            "right" | "end" => self.value[self.caret..]
                .find('\n')
                .map_or(self.value.len(), |i| self.caret + i),
            "up" | "down"
                if let Some(at) =
                    self.geometry
                        .borrow()
                        .vertical(&self.value, self.caret, key == "down") =>
            {
                at
            }
            "up" | "down" => {
                let v = &self.value;
                let first = v[..self.caret].rfind('\n').map_or(0, |i| i + 1);
                let column = v[first..self.caret].chars().count();
                let start = if key == "up" {
                    if first == 0 {
                        0
                    } else {
                        v[..first - 1].rfind('\n').map_or(0, |i| i + 1)
                    }
                } else {
                    v[self.caret..]
                        .find('\n')
                        .map_or(v.len(), |i| self.caret + i + 1)
                };
                start
                    + v[start..]
                        .chars()
                        .take_while(|c| *c != '\n')
                        .take(column)
                        .map(char::len_utf8)
                        .sum::<usize>()
            }
            _ => self.caret,
        };
        self.caret = at;
        if !extend {
            self.anchor = at;
        }
    }
    pub fn erase(&mut self, back: bool, cmd: bool) {
        if self.selection().is_empty() {
            self.movement(if back { "left" } else { "right" }, true, cmd);
        }
        self.replace("");
    }
    fn click(&mut self, pos: Point<Pixels>, extend: bool) {
        let ix = self.geometry.borrow().hit(pos).min(self.value.len());
        #[cfg(target_os = "macos")]
        self.tools.invalidate();
        self.geometry.borrow_mut().follow_caret();
        self.caret = self.value.floor_char_boundary(ix);
        if !extend {
            self.anchor = self.caret;
        }
    }
}

impl Panel {
    pub(super) fn input_changed(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.sheet == Sheet::Home {
            self.query = self.editor.value.clone();
            self.refresh(true);
        }
        w.notify_text_input_changed(&self.focus);
        cx.notify();
        #[cfg(target_os = "windows")]
        platform::request_repaint();
    }
    pub(super) fn input(
        &self,
        hint: &'static str,
        multi: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let view = cx.entity();
        let focus = self.focus.clone();
        // Use one ASCII mask per UTF-8 byte to keep GPUI's byte offsets valid.
        let text = if self.sheet == Sheet::Edit(Form::CloudKey) {
            "*".repeat(self.editor.value.len())
        } else {
            self.editor.value.clone()
        };
        let selection = self.editor.selection();
        let mark = self.editor.marked.clone();
        #[cfg(target_os = "android")]
        if self.typing || self.sheet != Sheet::Home {
            let mode = match self.sheet {
                Sheet::Edit(Form::CloudKey) => 2i32,
                Sheet::Edit(Form::Limit) => 3,
                Sheet::Edit(_) if multi => 1,
                Sheet::Home => 0,
                _ => 4,
            };
            let selected = units(&self.editor.value, selection.clone());
            let marked = mark.clone().map(|range| units(&self.editor.value, range));
            // Report only UTF-16 offsets to the Android IME, never document text.
            let mut info = [0; 20];
            for (dst, src) in info.as_chunks_mut::<4>().0.iter_mut().zip([
                mode,
                selected.start as i32,
                selected.end as i32,
                marked.as_ref().map_or(-1, |r| r.start as i32),
                marked.as_ref().map_or(-1, |r| r.end as i32),
            ]) {
                dst.copy_from_slice(&src.to_le_bytes());
            }
            let _ = crate::jvm::call(10, &info);
        }
        let cursor = self.editor.caret;
        let geometry = self.editor.geometry.clone();
        let p = self.colors;
        let editing = self.typing || self.sheet != Sheet::Home;
        div()
            .id("text-entry")
            .size_full()
            .min_w_0()
            .overflow_hidden()
            .cursor_text()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, e: &MouseDownEvent, w, cx| {
                    this.typing = true;
                    w.focus(&this.focus, cx);
                    w.request_virtual_keyboard();
                    if e.click_count >= 2 {
                        this.editor.select_all();
                    } else {
                        this.editor.click(e.position, e.modifiers.shift);
                    }
                    cx.notify();
                }),
            )
            .when(multi, |field| {
                field.on_scroll(cx.listener(|this, e: &ScrollEvent, _, cx| {
                    if this
                        .editor
                        .geometry
                        .borrow_mut()
                        .scroll(e.delta.pixel_delta(px(22.)).y)
                    {
                        cx.stop_propagation();
                        cx.notify();
                    }
                }))
            })
            .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, _, cx| {
                if e.dragging() && this.typing {
                    this.editor.click(e.position, true);
                    cx.notify();
                }
            }))
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, (), w, cx| {
                        // Assigning the first iOS text input handler makes it first
                        // responder. Leave the home search passive until the user taps.
                        if !cfg!(target_os = "ios") || editing {
                            w.handle_input(&focus, ElementInputHandler::new(bounds, view), cx);
                        }
                        let height = px(22.);
                        let mut geo = geometry.borrow_mut();
                        let previous_top = geo.lines.first().map(|(start, _, _)| *start);
                        geo.lines.clear();
                        geo.height = height;
                        let count = (f32::from(bounds.size.height) / 22.).floor().max(1.) as usize;
                        let (current, top, limit) = if multi {
                            geo.wrap_lines(
                                &text,
                                cursor,
                                (bounds.size.width - px(4.)).max(px(1.)),
                                w,
                                cx,
                            );
                            let current = geo.row_at(cursor);
                            let first = geo
                                .scroll_to
                                .map_or_else(
                                    || {
                                        let lowest = (current + 1).saturating_sub(count);
                                        previous_top.map_or(lowest, |at| {
                                            geo.row_at(at).clamp(lowest, current)
                                        })
                                    },
                                    |at| geo.row_at(at),
                                )
                                .min(geo.rows.len().saturating_sub(count));
                            geo.top = first;
                            (current, first, (first + count).min(geo.rows.len()))
                        } else {
                            (0, 0, 1)
                        };
                        let mut y = if multi {
                            bounds.origin.y
                        } else {
                            bounds.origin.y + (bounds.size.height - height) / 2.
                        };
                        for n in top..limit {
                            let range = if multi {
                                geo.rows[n].clone()
                            } else {
                                0..text.find('\n').unwrap_or(text.len())
                            };
                            let offset = range.start;
                            let row = &text[range];
                            let mut run = w.text_style().to_run(row.len());
                            run.color = rgb(p.ink).into();
                            let line = w.text_system().shape_line(
                                row.to_string().into(),
                                px(14.),
                                &[run],
                                None,
                            );
                            let end = offset + row.len();
                            let mut x = bounds.origin.x;
                            let has_caret = n == current && (offset..=end).contains(&cursor);
                            if has_caret {
                                x -= (line.x_for_index(cursor - offset) - bounds.size.width
                                    + px(4.))
                                .max(px(0.));
                            }
                            let origin = point(x, y);
                            let at = |i: usize| x + line.x_for_index(i.clamp(offset, end) - offset);
                            if !selection.is_empty()
                                && selection.start <= end
                                && selection.end > offset
                            {
                                w.paint_quad(fill(
                                    Bounds::new(
                                        point(at(selection.start), y),
                                        size(
                                            (at(selection.end) - at(selection.start)).max(px(1.)),
                                            height,
                                        ),
                                    ),
                                    rgb(p.selected),
                                ));
                            }
                            if text.is_empty() {
                                let mut r = w.text_style().to_run(hint.len());
                                r.color = rgb(p.muted).into();
                                let placeholder =
                                    w.text_system().shape_line(hint.into(), px(14.), &[r], None);
                                let _ = placeholder.paint(
                                    point(x + px(2.), y),
                                    height,
                                    TextAlign::Left,
                                    None,
                                    w,
                                    cx,
                                );
                            } else {
                                let _ = line.paint(origin, height, TextAlign::Left, None, w, cx);
                            }
                            if let Some(r) = &mark
                                && r.start <= end
                                && r.end >= offset
                            {
                                w.paint_quad(fill(
                                    Bounds::new(
                                        point(at(r.start), y + height - px(1.)),
                                        size(at(r.end) - at(r.start), px(1.)),
                                    ),
                                    rgb(p.accent),
                                ));
                            }
                            if editing && selection.is_empty() && has_caret {
                                w.paint_quad(fill(
                                    Bounds::new(
                                        point(at(cursor), y + px(2.)),
                                        size(px(1.5), height - px(4.)),
                                    ),
                                    rgb(p.accent),
                                ));
                            }
                            geo.lines.push((offset, origin, line));
                            y += height;
                        }
                    },
                )
                .size_full(),
            )
    }
}

impl EntityInputHandler for Panel {
    fn text_for_range(
        &mut self,
        r: Range<usize>,
        adjusted: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let v = &self.editor.value;
        let range = bytes(v, r);
        *adjusted = Some(units(v, range.clone()));
        if self.sheet == Sheet::Edit(Form::CloudKey) {
            Some("*".repeat(v[range].encode_utf16().count()))
        } else {
            Some(v[range].to_string())
        }
    }
    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: units(&self.editor.value, self.editor.selection()),
            reversed: self.editor.caret < self.editor.anchor,
        })
    }
    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.editor
            .marked
            .clone()
            .map(|r| units(&self.editor.value, r))
    }
    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.editor.marked = None;
        cx.notify();
    }
    fn replace_text_in_range(
        &mut self,
        r: Option<Range<usize>>,
        v: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if matches!(self.sheet, Sheet::Unsaved(..)) {
            return;
        }
        self.typing = true;
        let text = if self.multiline() {
            v.into()
        } else {
            v.replace(['\n', '\r'], " ")
        };
        self.editor.replace_range(r, &text, None, false);
        self.input_changed(w, cx)
    }
    fn replace_and_mark_text_in_range(
        &mut self,
        r: Option<Range<usize>>,
        v: &str,
        sel: Option<Range<usize>>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if matches!(self.sheet, Sheet::Unsaved(..)) {
            return;
        }
        self.typing = true;
        self.editor.replace_range(r, v, sel, true);
        self.input_changed(w, cx)
    }
    fn bounds_for_range(
        &mut self,
        r: Range<usize>,
        bounds: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        Some(
            self.editor
                .geometry
                .borrow()
                .caret(byte_index(&self.editor.value, r.start), bounds),
        )
    }
    fn character_index_for_point(
        &mut self,
        pos: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        let at = self
            .editor
            .geometry
            .borrow()
            .hit(pos)
            .min(self.editor.value.len());
        Some(
            self.editor.value[..self.editor.value.floor_char_boundary(at)]
                .encode_utf16()
                .count(),
        )
    }
    fn set_selected_text_range(&mut self, r: Range<usize>, _: &mut Window, cx: &mut Context<Self>) {
        let r = bytes(&self.editor.value, r);
        self.editor.geometry.borrow_mut().follow_caret();
        self.editor.anchor = r.start;
        self.editor.caret = r.end;
        cx.notify();
    }
    fn text_length_utf16(&mut self, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        Some(self.editor.value.encode_utf16().count())
    }
}
#[cfg(feature = "qa")]
pub(super) fn exercise_wrap(w: &Window, cx: &App) -> Result<()> {
    let mut geo = Geometry::default();
    let text = "中文 👨‍👩‍👧‍👧 e\u{301} 🧭 🌿 abcdefghijklmnopqrstuvwxyz\n\n尾行\n";
    geo.wrap_lines(text, 0, px(52.), w, cx);
    let narrow = geo.rows.len();
    ensure!(narrow > 4 && geo.rows.last() == Some(&(text.len()..text.len())));
    let mut boundaries = text
        .grapheme_indices(true)
        .map(|(i, _)| i)
        .collect::<Vec<_>>();
    boundaries.push(text.len());
    let mut pos = 0;
    for row in &geo.rows {
        ensure!(boundaries.contains(&row.start) && boundaries.contains(&row.end));
        ensure!(row.start == pos || &text[pos..row.start] == "\n");
        pos = row.end;
    }
    geo.wrap_lines(text, 0, px(900.), w, cx);
    ensure!(geo.rows.len() == 4 && geo.rows[1].is_empty());
    let long = "漫长的段落 👩‍💻·🦀".repeat(5000);
    for caret in [0, long.floor_char_boundary(65536), long.len()] {
        geo.invalidate();
        geo.wrap_lines(&long, caret, px(220.), w, cx);
        ensure!(geo.rows.len() > 12);
        let row = &geo.rows[geo.row_at(caret)];
        ensure!((row.start..=row.end).contains(&caret));
        ensure!(geo.rows.last().unwrap().end - geo.rows[0].start < 50_000);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{Editor, bytes, units};
    #[test]
    fn arrows_follow_wrapped_rows_and_edits_drop_stale_breaks() {
        let mut e = Editor::new("A🦀中文世界".into());
        e.geometry.borrow_mut().rows = vec![0..5, 5..11, 11..17];
        e.select_bytes(1..1);
        e.movement("down", false, false);
        assert_eq!(e.selection(), 8..8);
        e.movement("up", true, false);
        assert_eq!(&e.value[e.selection()], "🦀中");
        e.replace("x");
        assert_eq!(e.value, "Ax文世界");
        assert!(e.geometry.borrow().rows.is_empty());
        e.geometry.borrow_mut().rows = vec![0..2, 2..11];
        e.undo();
        assert_eq!(&e.value[e.selection()], "🦀中");
        assert!(e.geometry.borrow().rows.is_empty());
        e.redo();
        assert_eq!(e.value, "Ax文世界");
    }
    #[test]
    fn composition_replaces_the_marked_range_only() {
        let mut e = Editor::new("A🦀".into());
        e.replace_range(None, "pin", None, true);
        e.replace_range(None, "拼", None, false);
        assert_eq!(e.value, "A🦀拼");
        assert_eq!(units(&e.value, e.selection()), 4..4);
        e.erase(true, false);
        e.erase(true, false);
        assert_eq!(e.value, "A");
        e.undo();
        assert_eq!(e.value, "A🦀");
    }
    #[test]
    fn editing_at_surrogate_offsets_is_safe() {
        let mut e = Editor::new("🦀中文".into());
        e.replace_range(Some(2..3), "英", None, false);
        assert_eq!(e.value, "🦀英文");
        assert_eq!(bytes(&e.value, 1..2), 0..4);
        e.select_all();
        e.replace("👨‍👦");
        e.erase(true, false);
        assert!(e.value.is_empty());
    }
}

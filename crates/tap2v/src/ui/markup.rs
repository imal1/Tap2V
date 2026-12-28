//! GPUI overlay, source-space geometry and clipping shared by all four image editors.
use super::*;
use std::{cell::Cell, rc::Rc};

const SCALE: i32 = 10_000;
const MAX_MARKS: usize = 128;
type Loc = [i32; 2];
type Rect = [i32; 4];
type Fill = [u32; 5]; // left, top, right, bottom, ARGB in parts per 10,000

#[derive(Clone, Copy, PartialEq, Default)]
enum Tool {
    #[default]
    Crop,
    Outline,
    Highlight,
    Solid,
}
#[derive(Clone, Copy)]
enum Step {
    Crop(Rect),
    Mark(Rect, Tool),
}
#[derive(Default)]
pub(super) struct Markup {
    steps: Vec<Step>,
    tool: Tool,
    anchor: Option<Loc>,
    current: Option<Loc>,
    area: Rc<Cell<Option<Bounds<Pixels>>>>,
}
fn ordered([x, y]: Loc, [u, v]: Loc) -> Rect {
    [x.min(u), y.min(v), x.max(u), y.max(v)]
}
fn interior([l, t, r, b]: Rect) -> Rect {
    [l * 100, t * 100, SCALE - r * 100, SCALE - b * 100]
}
fn marks(tool: Tool, [l, t, r, b]: Rect, push: &mut impl FnMut(Rect, u32)) {
    match tool {
        Tool::Crop => {}
        Tool::Solid => push([l, t, r, b], 0xff151922),
        Tool::Highlight => push([l, t, r, b], 0x80ffce12),
        Tool::Outline => {
            let sx = ((r - l) / 2).clamp(1, 84);
            let sy = ((b - t) / 2).clamp(1, 84);
            for edge in [
                [l, t, r, t + sy],
                [l, b - sy, r, b],
                [l, t + sy, l + sx, b - sy],
                [r - sx, t + sy, r, b - sy],
            ] {
                push(edge, 0xffec3e4b)
            }
        }
    }
}
impl Markup {
    #[cfg(feature = "qa")]
    pub(super) fn sample_mark(&mut self, crop: &mut Rect) {
        self.tool = Tool::Solid;
        self.anchor = Some([3750, 1250]);
        self.finish([6250, 3750], crop);
    }
    fn point(&self, p: Point<Pixels>) -> Option<Loc> {
        let rect = self.area.get()?;
        let coord = |n: Pixels, side: Pixels| {
            ((f32::from(n) / f32::from(side)) * SCALE as f32)
                .round()
                .clamp(0., SCALE as f32) as i32
        };
        Some([
            coord(p.x - rect.origin.x, rect.size.width),
            coord(p.y - rect.origin.y, rect.size.height),
        ])
    }
    fn cancel(&mut self) {
        self.current = None;
        self.anchor = None;
    }
    pub(super) fn crop_change(&mut self, previous: Rect) {
        self.cancel();
        if self.steps.len() < MAX_MARKS {
            self.steps.push(Step::Crop(previous));
        }
    }
    fn undo(&mut self, crop: &mut Rect) {
        if self.anchor.is_some() {
            self.cancel();
        } else if let Some(Step::Crop(before)) = self.steps.pop() {
            *crop = before;
        }
    }
    fn finish(&mut self, end: Loc, crop: &mut Rect) {
        let Some(start) = self.anchor else { return };
        let rect = ordered(start, end);
        let [l, t, r, b] = rect;
        self.current = None;
        if r - l < 60 || b - t < 60 {
            return;
        }
        self.cancel();
        if self.steps.len() >= MAX_MARKS {
            return;
        }
        if self.tool == Tool::Crop {
            if r - l >= 500 && b - t >= 500 {
                self.crop_change(*crop);
                *crop = [l / 100, t / 100, (SCALE - r) / 100, (SCALE - b) / 100];
            }
        } else {
            self.steps.push(Step::Mark(rect, self.tool));
        }
    }
    pub(super) fn fills(&self, crop: Rect) -> Vec<Fill> {
        let [x, y, u, v] = interior(crop);
        let mut result = Vec::new();
        let mut push = |[l, t, r, b]: Rect, color: u32| {
            let (l, t, r, b) = (l.max(x), t.max(y), r.min(u), b.min(v));
            if l >= r || t >= b {
                return;
            }
            let relative = |p: i32, a: i32, z: i32| ((p - a) * SCALE / (z - a)) as u32;
            result.push([
                relative(l, x, u),
                relative(t, y, v),
                relative(r, x, u),
                relative(b, y, v),
                color,
            ]);
        };
        for step in &self.steps {
            if let Step::Mark(region, tool) = step {
                marks(*tool, *region, &mut push);
            }
        }
        result
    }
}
fn preview_bounds(area: Bounds<Pixels>, [width, height]: [f32; 2]) -> Bounds<Pixels> {
    let factor = (f32::from(area.size.width) / width).min(f32::from(area.size.height) / height);
    let dims = size(px(width * factor), px(height * factor));
    Bounds::new(
        point(
            area.origin.x + (area.size.width - dims.width) / 2.,
            area.origin.y + (area.size.height - dims.height) / 2.,
        ),
        dims,
    )
}
impl Panel {
    pub(super) fn markup_preview(&self, image: Arc<Image>, cx: &mut Context<Self>) -> Div {
        let p = self.colors;
        // All thumbnail backends deliver PNG. The IHDR dimensions include orientation.
        let dimension = |offset: usize| {
            image
                .bytes()
                .get(offset..offset + 4)
                .and_then(|b| b.try_into().ok())
                .map_or(1., |b| u32::from_be_bytes(b).max(1) as f32)
        };
        let dims = [dimension(16), dimension(20)];
        let area = self.markup.area.clone();
        let crop = interior(self.crop);
        let fills = self.markup.fills([0; 4]);
        let start = self.markup.anchor;
        let cursor = self.markup.current;
        let overlay = canvas(
            |_, _, _| (),
            move |bounds, (), w, _| {
                let rect = preview_bounds(bounds, dims);
                area.set(Some(rect));
                let draw = |w: &mut Window, [l, t, r, b]: Rect, color: u32| {
                    let x = |n: i32| rect.size.width * (n as f32 / SCALE as f32);
                    let y = |n: i32| rect.size.height * (n as f32 / SCALE as f32);
                    if l < r && t < b {
                        w.paint_quad(fill(
                            Bounds::new(
                                point(rect.origin.x + x(l), rect.origin.y + y(t)),
                                size(x(r - l).max(px(1.)), y(b - t).max(px(1.))),
                            ),
                            rgba(color.rotate_left(8)),
                        ));
                    }
                };
                for [l, t, r, b, c] in &fills {
                    draw(w, [*l as i32, *t as i32, *r as i32, *b as i32], *c);
                }
                let [l, t, r, b] = crop;
                for shade in [
                    [0, 0, l, SCALE],
                    [r, 0, SCALE, SCALE],
                    [l, 0, r, t],
                    [l, b, r, SCALE],
                ] {
                    draw(w, shade, 0xa30b1321);
                }
                if let Some([x, y]) = start {
                    if let Some(end) = cursor {
                        let region = ordered([x, y], end);
                        draw(w, region, 0x382556ff);
                        marks(Tool::Outline, region, &mut |r, _| draw(w, r, 0xff4275ff));
                    }
                    draw(
                        w,
                        [
                            (x - 125).max(0),
                            (y - 125).max(0),
                            (x + 125).min(SCALE),
                            (y + 125).min(SCALE),
                        ],
                        0xff4275ff,
                    );
                }
            },
        )
        .absolute()
        .inset_0();
        let mut bar = div().flex().flex_wrap().items_center().gap_1();
        for (i, (tool, label)) in [
            (Tool::Crop, self.t("裁剪", "Crop")),
            (Tool::Outline, self.t("方框", "Box")),
            (Tool::Highlight, self.t("高亮", "Highlight")),
            (Tool::Solid, self.t("遮盖", "Cover")),
        ]
        .into_iter()
        .enumerate()
        {
            let selected = tool == self.markup.tool;
            bar = bar.child(
                div()
                    .id(("mark", i))
                    .h(px(30.))
                    .px_2()
                    .flex()
                    .items_center()
                    .rounded_md()
                    .cursor_pointer()
                    .text_size(px(12.))
                    .text_color(rgb(if selected { p.accent } else { p.sub }))
                    .bg(rgb(if selected { p.selected } else { p.card }))
                    .child(label)
                    .on_click(cx.listener(move |s, _, w, cx| {
                        s.markup.tool = tool;
                        s.markup.cancel();
                        w.dismiss_virtual_keyboard();
                        cx.notify();
                    })),
            );
        }
        bar = bar.child(
            div()
                .id("undo-mark")
                .flex()
                .h(px(30.))
                .px_2()
                .items_center()
                .rounded_md()
                .cursor_pointer()
                .text_size(px(12.))
                .text_color(rgb(p.accent))
                .child(self.t("撤销", "Undo"))
                .on_click(cx.listener(|s, _, _, cx| {
                    s.markup.undo(&mut s.crop);
                    cx.notify();
                })),
        );
        let height = px(if self.narrow { 182. } else { 222. });
        let stage = div()
            .id("annotate")
            .relative()
            .flex()
            .items_center()
            .justify_center()
            .w_full()
            .h(height)
            .overflow_hidden()
            .flex_none()
            .bg(rgb(p.pane))
            .cursor(CursorStyle::Crosshair)
            .child(
                img(image)
                    .w_full()
                    .min_w(relative(1.))
                    .max_w(relative(1.))
                    .h(height)
                    .min_h(height)
                    .max_h(height)
                    .object_fit(ObjectFit::Contain),
            )
            .child(overlay)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|s, e: &MouseDownEvent, w, cx| {
                    w.dismiss_virtual_keyboard();
                    if s.markup.steps.len() >= MAX_MARKS {
                        s.say(s.t("请先撤销部分标注", "Undo a mark to make space"));
                    } else if let Some(pos) = s.markup.point(e.position) {
                        s.markup.anchor.get_or_insert(pos);
                        s.markup.current = Some(pos);
                    }
                    cx.notify();
                }),
            )
            .on_mouse_move(cx.listener(|s, e: &MouseMoveEvent, _, cx| {
                if s.markup.anchor.is_some() && e.dragging() {
                    s.markup.current = s.markup.point(e.position);
                    cx.notify();
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|s, e: &MouseUpEvent, _, cx| {
                    if let Some(pos) = s.markup.point(e.position) {
                        s.markup.finish(pos, &mut s.crop);
                        cx.notify();
                    }
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|s, _, _, cx| {
                    if s.markup.current.is_some() {
                        s.markup.cancel();
                        cx.notify();
                    }
                }),
            );
        div()
            .flex()
            .flex_col()
            .flex_none()
            .gap_2()
            .child(bar)
            .child(stage)
    }
}

#[cfg(test)]
mod tests {
    use super::{Bounds, Markup, Tool, point, preview_bounds, px, size};
    #[test]
    fn reverse_drag_crop_and_clip_overlay_then_undo() {
        let mut crop = [0; 4];
        let mut edit = Markup {
            tool: Tool::Solid,
            anchor: Some([6000, 6000]),
            ..Default::default()
        };
        edit.finish([1000, 2000], &mut crop);
        edit.tool = Tool::Crop;
        edit.anchor = Some([7500, 9000]);
        edit.finish([2500, 1000], &mut crop);
        assert_eq!(crop, [25, 10, 25, 10]);
        assert_eq!(edit.fills(crop), [[0, 1250, 7000, 6250, 0xff151922]]);
        edit.undo(&mut crop);
        assert_eq!(edit.fills(crop), [[1000, 2000, 6000, 6000, 0xff151922]]);
        edit.undo(&mut crop);
        assert!(edit.fills(crop).is_empty());
    }
    #[test]
    fn taps_on_two_corners_work_on_letterboxed_images() {
        let mut crop = [0; 4];
        let area = preview_bounds(
            Bounds::new(point(px(0.), px(0.)), size(px(400.), px(200.))),
            [200., 200.],
        );
        let mut state = Markup::default();
        state.area.set(Some(area));
        let start = state.point(point(px(150.), px(40.))).unwrap();
        state.anchor = Some(start);
        state.finish(start, &mut crop);
        assert_eq!(state.anchor, Some(start));
        state.finish(state.point(point(px(250.), px(140.))).unwrap(), &mut crop);
        assert_eq!(crop, [25, 20, 25, 30]);
    }
}

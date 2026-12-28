use super::*;

#[derive(Deserialize)]
pub(super) struct Span {
    text: String,
    color: Option<u32>,
    bold: bool,
    italic: bool,
    underline: bool,
    strike: bool,
}

fn contrast(color: u32, background: u32) -> f32 {
    fn luminance(c: u32) -> f32 {
        let channel = |v: u32| {
            let x = (v & 255) as f32 / 255.;
            if x <= 0.04045 {
                x / 12.92
            } else {
                ((x + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * channel(c >> 16) + 0.7152 * channel(c >> 8) + 0.0722 * channel(c)
    }
    let a = luminance(color) + 0.05;
    let b = luminance(background) + 0.05;
    a.max(b) / a.min(b)
}

impl Panel {
    pub(super) fn preview_family(&self) -> &'static str {
        if !self.prefs.monospaced {
            ".SystemUIFont"
        } else if cfg!(target_os = "windows") {
            "Consolas"
        } else if cfg!(target_vendor = "apple") {
            "Menlo"
        } else {
            "monospace"
        }
    }
    pub(super) fn rich_text(
        &mut self,
        row: &Arc<Summary>,
        cx: &mut Context<Self>,
    ) -> Option<StyledText> {
        if !cfg!(target_vendor = "apple")
            || row.kind != Kind::Rich
            || row.count != 1
            || !row
                .types
                .iter()
                .any(|t| t == "public.rtf" || t == "text/rtf")
        {
            self.rich = None;
            return None;
        }
        if self
            .rich
            .as_ref()
            .is_none_or(|(previous, _)| !Arc::ptr_eq(previous, row))
        {
            self.rich = Some((row.clone(), None));
            let key = row.clone();
            let id = row.id.clone();
            let root = self.db.dir().to_owned();
            let task = cx.background_spawn(async move {
                let clip = tap2v_core::read_clip(&root, &id).ok()?;
                let rtf = clip.items.first()?.formats.iter().find(|r| {
                    matches!(r.uti.as_str(), "public.rtf" | "text/rtf")
                        && r.data.len() <= 2 * 1024 * 1024
                })?;
                platform::invoke::<Vec<Span>>("rtf-preview", rtf).ok()
            });
            cx.spawn(async move |this, cx| {
                let spans = task.await;
                let _ = this.update(cx, |s, cx| {
                    if let Some((current, cache)) = &mut s.rich
                        && Arc::ptr_eq(current, &key)
                    {
                        *cache = spans;
                        cx.notify();
                    }
                });
            })
            .detach();
            return None;
        }
        let spans = self.rich.as_ref()?.1.as_ref()?;
        let mut text = String::new();
        let mut runs = Vec::with_capacity(spans.len());
        for span in spans.iter().filter(|s| !s.text.is_empty()) {
            text.push_str(&span.text);
            let mut font = font(self.preview_family());
            if span.bold {
                font.weight = FontWeight::BOLD;
            }
            if span.italic {
                font.style = FontStyle::Italic;
            }
            let color = span
                .color
                .filter(|c| !self.prefs.adaptive || contrast(*c, self.colors.pane) >= 4.5)
                .unwrap_or(self.colors.ink);
            runs.push(TextRun {
                len: span.text.len(),
                font,
                color: rgb(color).into(),
                background_color: None,
                underline: span.underline.then_some(UnderlineStyle {
                    thickness: px(1.),
                    color: None,
                    wavy: false,
                }),
                strikethrough: span.strike.then_some(StrikethroughStyle {
                    thickness: px(1.),
                    color: None,
                }),
            });
        }
        (!text.is_empty()).then(|| StyledText::new(text).with_runs(runs))
    }
}

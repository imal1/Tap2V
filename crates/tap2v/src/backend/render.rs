//! Hardware Canvas consumes GPUI's draw batches in order. We only upload a tile
//! when GPUI first requests it. A frame then only contains geometry and tile ids.
use crate::jvm;
use anyhow::{Result, ensure};
use gpui::*;
use std::{
    borrow::Cow,
    cell::{Cell, RefCell},
    collections::HashMap,
    sync::Mutex,
};
use unicode_segmentation::UnicodeSegmentation;

fn word(dst: &mut Vec<u8>, v: u32) {
    dst.extend_from_slice(&v.to_le_bytes());
}
fn float(dst: &mut Vec<u8>, v: f32) {
    word(dst, v.to_bits());
}
fn argb(c: Hsla) -> u32 {
    u32::from(Rgba::from(c)).rotate_right(8)
}

#[derive(Default)]
pub struct Text {
    clusters: Mutex<(HashMap<String, GlyphId>, Vec<String>)>,
}
impl Text {
    fn id(&self, s: &str) -> GlyphId {
        let mut chars = s.chars();
        let Some(c) = chars.next() else {
            return GlyphId(0);
        };
        if chars.next().is_none() {
            return GlyphId(c as u32);
        }
        let mut table = self.clusters.lock().unwrap();
        if let Some(id) = table.0.get(s) {
            return *id;
        }
        let id = GlyphId(0x110000 + table.1.len() as u32);
        table.0.insert(s.into(), id);
        table.1.push(s.into());
        id
    }
    fn string(&self, id: GlyphId) -> String {
        if let Some(ch) = char::from_u32(id.0) {
            return ch.to_string();
        }
        self.clusters
            .lock()
            .unwrap()
            .1
            .get(id.0.saturating_sub(0x110000) as usize)
            .cloned()
            .unwrap_or_default()
    }
    fn widths(&self, s: &str, font: FontId, sz: f32) -> Vec<f32> {
        let mut data = Vec::with_capacity(8 + s.len());
        word(&mut data, font.0 as u32);
        float(&mut data, sz);
        data.extend_from_slice(s.as_bytes());
        jvm::call(3, &data)
            .unwrap_or_default()
            .as_chunks::<4>()
            .0
            .iter()
            .copied()
            .map(f32::from_le_bytes)
            .collect()
    }
}
impl PlatformTextSystem for Text {
    fn add_fonts(&self, _: Vec<Cow<'static, [u8]>>) -> Result<()> {
        Ok(())
    }
    fn all_font_names(&self) -> Vec<String> {
        vec!["sans-serif".into(), "monospace".into()]
    }
    fn font_id(&self, descriptor: &Font) -> Result<FontId> {
        let mono = descriptor.family.as_ref() == "monospace";
        Ok(FontId(
            (descriptor.weight.0.round() as usize).clamp(1, 1000) + if mono { 1024 } else { 0 },
        ))
    }
    fn font_metrics(&self, _: FontId) -> FontMetrics {
        FontMetrics {
            units_per_em: 1000,
            ascent: 810.,
            descent: 210.,
            line_gap: 0.,
            underline_position: -90.,
            underline_thickness: 50.,
            cap_height: 710.,
            x_height: 530.,
            bounding_box: Bounds::new(point(-85., -960.), size(1300., 1260.)),
        }
    }
    fn typographic_bounds(&self, font: FontId, glyph: GlyphId) -> Result<Bounds<f32>> {
        Ok(Bounds::new(point(0., -810.), self.advance(font, glyph)?))
    }
    fn advance(&self, font: FontId, glyph: GlyphId) -> Result<Size<f32>> {
        let width = self
            .widths(&self.string(glyph), font, 1000.)
            .into_iter()
            .sum::<f32>();
        Ok(size(width, 1020.))
    }
    fn glyph_for_char(&self, _: FontId, ch: char) -> Option<GlyphId> {
        Some(GlyphId(ch as u32))
    }
    fn glyph_raster_bounds(&self, p: &RenderGlyphParams) -> Result<Bounds<DevicePixels>> {
        let em = (f32::from(p.font_size) * p.scale_factor).ceil() as i32;
        ensure!((1..=2048).contains(&em), "unsupported glyph size");
        Ok(Bounds::new(
            point(DevicePixels(-2), DevicePixels(-em - 1)),
            size(DevicePixels(em * 2 + 4), DevicePixels(em + em / 2 + 3)),
        ))
    }
    fn rasterize_glyph(
        &self,
        p: &RenderGlyphParams,
        bounds: Bounds<DevicePixels>,
    ) -> Result<(Size<DevicePixels>, Vec<u8>)> {
        let mut req = vec![];
        word(&mut req, p.font_id.0 as u32);
        float(&mut req, f32::from(p.font_size) * p.scale_factor);
        word(&mut req, bounds.size.width.0 as u32);
        word(&mut req, bounds.size.height.0 as u32);
        word(&mut req, (-bounds.origin.x.0) as u32);
        word(&mut req, (-bounds.origin.y.0) as u32);
        word(&mut req, u32::from(p.is_emoji));
        req.extend_from_slice(self.string(p.glyph_id).as_bytes());
        let bytes = jvm::call(4, &req)?;
        ensure!(
            bytes.len()
                == (bounds.size.width.0 * bounds.size.height.0) as usize
                    * if p.is_emoji { 4 } else { 1 },
            "glyph size"
        );
        Ok((bounds.size, bytes))
    }
    fn layout_line(&self, text: &str, font_size: Pixels, runs: &[FontRun]) -> LineLayout {
        let mut result = LineLayout {
            font_size,
            len: text.len(),
            ascent: font_size * 0.81,
            descent: font_size * 0.21,
            ..Default::default()
        };
        let mut base = 0;
        for run in runs {
            let end = base + run.len;
            let Some(s) = text.get(base..end) else { break };
            let widths = self.widths(s, run.font_id, font_size.into());
            let mut idx = 0;
            let mut shaped = ShapedRun {
                font_id: run.font_id,
                glyphs: Default::default(),
            };
            for (offset, grapheme) in s.grapheme_indices(true) {
                let n = grapheme.encode_utf16().count();
                let step = widths
                    .get(idx..idx + n)
                    .map(|a| a.iter().sum::<f32>())
                    .unwrap_or_else(|| f32::from(font_size) * 0.6);
                idx += n;
                let emoji = grapheme
                    .chars()
                    .any(|c| matches!(c as u32, 0x1f000..=0x1faff | 0xfe0f));
                shaped.glyphs.push(ShapedGlyph {
                    id: self.id(grapheme),
                    position: point(result.width, px(0.)),
                    index: base + offset,
                    is_emoji: emoji,
                });
                result.width += px(step);
            }
            result.runs.push(shaped);
            base = end;
        }
        result
    }
    fn recommended_rendering_mode(&self, _: FontId, _: Pixels) -> TextRenderingMode {
        TextRenderingMode::Grayscale
    }
}

#[derive(Default)]
pub struct Atlas {
    text: std::sync::Arc<Text>,
    entries: RefCell<HashMap<AtlasKey, AtlasTile>>,
    next: Cell<u32>,
    invalid: Cell<bool>,
}
impl PlatformAtlas for Atlas {
    fn get_or_insert_with<'a>(
        &self,
        key: AtlasKey,
        build: &mut dyn FnMut() -> Result<Option<(Size<DevicePixels>, Cow<'a, [u8]>)>>,
    ) -> Result<Option<AtlasTile>> {
        if let Some(t) = self.entries.borrow().get(&key) {
            return Ok(Some(*t));
        }
        let n = self.next.get();
        self.next.set(n.wrapping_add(1));
        let kind = key.texture_kind();
        // Android's text renderer maintains a shared GPU glyph atlas. Retain
        // GPUI's shaped positions and tile ids without one GPU texture per letter.
        let sz = if let AtlasKey::Glyph(p) = &key {
            let bounds = self.text.glyph_raster_bounds(p)?;
            let mut buf = Vec::with_capacity(32);
            word(&mut buf, n);
            word(&mut buf, p.font_id.0 as u32);
            float(&mut buf, f32::from(p.font_size) * p.scale_factor);
            word(&mut buf, (-bounds.origin.x.0) as u32);
            word(&mut buf, (-bounds.origin.y.0) as u32);
            buf.extend_from_slice(self.text.string(p.glyph_id).as_bytes());
            jvm::call(12, &buf)?;
            bounds.size
        } else {
            let Some((sz, pixels)) = build()? else {
                return Ok(None);
            };
            let mut buf = Vec::with_capacity(16 + pixels.len());
            for x in [n, sz.width.0 as u32, sz.height.0 as u32, kind as u32] {
                word(&mut buf, x)
            }
            buf.extend_from_slice(&pixels);
            jvm::call(5, &buf)?;
            sz
        };
        let tile = AtlasTile {
            texture_id: AtlasTextureId { index: n, kind },
            tile_id: TileId(n),
            padding: 0,
            bounds: Bounds::new(Point::default(), sz),
        };
        self.entries.borrow_mut().insert(key, tile);
        Ok(Some(tile))
    }
    fn remove(&self, key: &AtlasKey) {
        if let Some(t) = self.entries.borrow_mut().remove(key) {
            if matches!(key, AtlasKey::Glyph(_)) {
                self.invalid.set(true);
            }
            let _ = jvm::call(9, &t.tile_id.0.to_le_bytes());
        }
    }
    fn remove_where(&self, predicate: &mut dyn FnMut(&AtlasKey) -> bool) {
        let keys = self
            .entries
            .borrow()
            .keys()
            .filter(|k| predicate(k))
            .cloned()
            .collect::<Vec<_>>();
        for k in keys {
            self.remove(&k);
        }
    }
    fn texture_bytes(&self, id: AtlasTextureId) -> usize {
        self.entries
            .borrow()
            .values()
            .find(|t| t.texture_id == id)
            .map_or(0, |t| {
                let sz = t.bounds.size;
                (sz.width.0 * sz.height.0) as usize
                    * if id.kind == AtlasTextureKind::Monochrome {
                        1
                    } else {
                        4
                    }
            })
    }
    fn take_glyphs_invalidated(&self) -> bool {
        self.invalid.replace(false)
    }
}
fn rect(b: &mut Vec<u8>, r: Bounds<ScaledPixels>) {
    for v in [r.origin.x.0, r.origin.y.0, r.size.width.0, r.size.height.0] {
        float(b, v);
    }
}
fn start(b: &mut Vec<u8>, kind: u32, r: Bounds<ScaledPixels>, mask: ContentMask<ScaledPixels>) {
    word(b, kind);
    rect(b, r);
    rect(b, mask.bounds);
}
impl Atlas {
    pub fn new(text: std::sync::Arc<Text>) -> Self {
        Self {
            text,
            ..Default::default()
        }
    }
    pub fn draw(&self, scene: &Scene) {
        let mut buf = Vec::with_capacity(32768);
        Self::encode(scene, &mut buf, 0);
        let _ = jvm::call(6, &buf);
    }

    fn encode(scene: &Scene, b: &mut Vec<u8>, depth: usize) {
        if depth > 48 {
            return;
        }
        for batch in scene.batches() {
            match batch {
                PrimitiveBatch::Quads(range) => {
                    for q in &scene.quads[range] {
                        start(b, 1, q.bounds, q.content_mask);
                        word(b, q.background.as_solid().map_or(0, argb));
                        float(b, q.corner_radii.top_left.0);
                        word(b, argb(q.border_color));
                        let edges = q.border_widths;
                        for v in [edges.left.0, edges.top.0, edges.right.0, edges.bottom.0] {
                            float(b, v);
                        }
                    }
                }
                PrimitiveBatch::MonochromeSprites { range, .. } => {
                    for s in &scene.monochrome_sprites[range] {
                        start(b, 2, s.bounds, s.content_mask);
                        word(b, s.tile.tile_id.0);
                        word(b, argb(s.color));
                    }
                }
                PrimitiveBatch::PolychromeSprites { range, .. } => {
                    for s in &scene.polychrome_sprites[range] {
                        // gpui-fast 0.1.24 encodes rounded clips as virtual
                        // polychrome sprites. Their tile id zero is not an atlas tile.
                        let texture = s.tile.texture_id;
                        if texture.index >> 24 == 0xf1 {
                            let key = LayerKey(texture.index - LAYER_TILE_TEXTURE_BASE);
                            if let Some(child) = scene
                                .layers
                                .frames
                                .iter()
                                .find(|l| l.key == key && l.tile_size == 0)
                                .and_then(|l| l.content.scene())
                            {
                                start(b, 6, s.bounds, s.content_mask);
                                let r = s.corner_radii;
                                let y = child
                                    .layers
                                    .frames
                                    .iter()
                                    .find(|l| l.key.0 == u32::MAX)
                                    .map(|l| l.background);
                                for (i, radius) in
                                    [r.top_left, r.top_right, r.bottom_right, r.bottom_left]
                                        .into_iter()
                                        .enumerate()
                                {
                                    float(b, radius.0);
                                    float(b, y.map_or(radius.0, |v| [v.r, v.g, v.b, v.a][i]));
                                }
                                Self::encode(child, b, depth + 1);
                                word(b, 7);
                            }
                            continue;
                        }
                        if let Some((key, coord)) = decode_layer_tile(texture, s.tile.tile_id) {
                            if let Some(layer) = scene
                                .layers
                                .frames
                                .iter()
                                .find(|l| l.key == key && l.tile_size > 0)
                            {
                                start(b, 8, s.bounds, s.content_mask);
                                word(b, u32::from(layer.background).rotate_right(8));
                                Self::encode(&layer.tile_scene(coord), b, depth + 1);
                                word(b, 7);
                            }
                            continue;
                        }
                        start(b, 3, s.bounds, s.content_mask);
                        word(b, s.tile.tile_id.0);
                        float(b, s.opacity);
                        float(b, s.corner_radii.top_left.0);
                    }
                }
                PrimitiveBatch::Underlines(range) => {
                    for u in &scene.underlines[range] {
                        start(b, 4, u.bounds, u.content_mask);
                        word(b, argb(u.color));
                    }
                }
                PrimitiveBatch::Shadows(range) => {
                    for s in &scene.shadows[range] {
                        start(b, 5, s.shape_bounds, s.content_mask);
                        word(b, argb(s.color));
                        float(b, s.shape_corner_radii.top_left.0);
                        float(b, s.blur_radius.0);
                    }
                }
                // The shared UI uses SVG tiles, grayscale text and image sprites.
                _ => {}
            }
        }
    }
}

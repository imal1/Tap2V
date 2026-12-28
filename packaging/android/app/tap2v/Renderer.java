package app.tap2v;

import android.graphics.*;
import android.util.SparseArray;
import java.nio.ByteBuffer;
import java.nio.ByteOrder;
import java.nio.charset.StandardCharsets;

// The host consumes GPUI primitives. All geometry, layout and controls live in Rust.
final class Renderer {
    private final SparseArray<Bitmap> tiles = new SparseArray<>();
    private final SparseArray<Glyph> glyphs = new SparseArray<>();
    private static final class Glyph {
        Typeface face;
        float em;
        int dx, dy;
        String text;
    }
    void cacheGlyph(ByteBuffer in) {
        int id = in.getInt();
        font(in);
        Glyph g = new Glyph();
        g.face = font.getTypeface();
        g.em = font.getTextSize();
        g.dx = in.getInt();
        g.dy = in.getInt();
        g.text = StandardCharsets.UTF_8.decode(in).toString();
        glyphs.put(id, g);
    }
    void remove(int id) {
        glyphs.remove(id);
        tiles.remove(id);
    }
    private final SparseArray<Typeface> faces = new SparseArray<>();
    private final Paint ink = new Paint(Paint.ANTI_ALIAS_FLAG | Paint.FILTER_BITMAP_FLAG);
    private final Paint font = new Paint(Paint.ANTI_ALIAS_FLAG | Paint.SUBPIXEL_TEXT_FLAG);
    private final RectF r = new RectF();
    private final Path crop = new Path();
    private final float[] radii = new float[8];
    byte[] scene;

    Renderer() {
        // GPUI rasterizes one grapheme per cache tile. Inter-grapheme ligatures
        // otherwise assign all the advance of e.g. "fi" to the first tile.
        font.setFontFeatureSettings("'liga' 0, 'clig' 0");
        font.setHinting(Paint.HINTING_OFF);
    }

    private void font(ByteBuffer in) {
        int id = in.getInt();
        Typeface face = faces.get(id);
        if (face == null) {
            face = Typeface.create(
                id >= 1024 ? Typeface.MONOSPACE : Typeface.DEFAULT, Math.max(1, id % 1024), false);
            faces.put(id, face);
        }
        font.setTypeface(face);
        font.setColor(Color.WHITE);
        font.setTextSize(in.getFloat());
    }
    byte[] measure(ByteBuffer in) {
        font(in);
        String value = StandardCharsets.UTF_8.decode(in).toString();
        float[] widths = new float[value.length()];
        font.getTextWidths(value, widths);
        ByteBuffer output = ByteBuffer.allocate(widths.length * 4).order(ByteOrder.LITTLE_ENDIAN);
        output.asFloatBuffer().put(widths);
        return output.array();
    }
    byte[] glyph(ByteBuffer in) {
        font(in);
        int w = in.getInt(), h = in.getInt(), x = in.getInt(), y = in.getInt();
        boolean emoji = in.getInt() != 0;
        String value = StandardCharsets.UTF_8.decode(in).toString();
        Bitmap bitmap = Bitmap.createBitmap(w, h, Bitmap.Config.ARGB_8888);
        new Canvas(bitmap).drawText(value, x, y, font);
        int[] pixels = new int[w * h];
        bitmap.getPixels(pixels, 0, w, 0, 0, w, h);
        bitmap.recycle();
        byte[] output = new byte[w * h * (emoji ? 4 : 1)];
        if (emoji)
            ByteBuffer.wrap(output).order(ByteOrder.LITTLE_ENDIAN).asIntBuffer().put(pixels);
        else
            for (int i = 0; i < pixels.length; i++) output[i] = (byte) (pixels[i] >>> 24);
        return output;
    }
    void cache(ByteBuffer in) {
        int id = in.getInt(), w = in.getInt(), h = in.getInt(), kind = in.getInt();
        if (w <= 0 || h <= 0 || w > 8192 || h > 8192)
            return;
        Bitmap image;
        if (kind == 0) {
            image = Bitmap.createBitmap(w, h, Bitmap.Config.ALPHA_8);
            int stride = image.getRowBytes();
            if (stride == w)
                image.copyPixelsFromBuffer(in);
            else {
                byte[] padded = new byte[stride * h];
                for (int row = 0; row < h; row++) in.get(padded, row * stride, w);
                image.copyPixelsFromBuffer(ByteBuffer.wrap(padded));
            }
        } else {
            int[] argb = new int[w * h];
            in.asIntBuffer().get(argb);
            image = Bitmap.createBitmap(argb, w, h, Bitmap.Config.ARGB_8888);
        }
        tiles.put(id, image);
    }
    private void edges(Canvas c, float radius, int color, ByteBuffer in) {
        float left = in.getFloat(), top = in.getFloat(), right = in.getFloat(), bottom = in.getFloat();
        if ((color >>> 24) == 0)
            return;
        ink.setColor(color);
        if (left == top && right == left && bottom == left) {
            if (left <= 0)
                return;
            ink.setStyle(Paint.Style.STROKE);
            ink.setStrokeWidth(left);
            r.inset(left / 2, left / 2);
            c.drawRoundRect(r, radius, radius, ink);
            ink.setStyle(Paint.Style.FILL);
        } else {
            if (left > 0)
                c.drawRect(r.left, r.top, r.left + left, r.bottom, ink);
            if (top > 0)
                c.drawRect(r.left, r.top, r.right, r.top + top, ink);
            if (right > 0)
                c.drawRect(r.right - right, r.top, r.right, r.bottom, ink);
            if (bottom > 0)
                c.drawRect(r.left, r.bottom - bottom, r.right, r.bottom, ink);
        }
    }
    void draw(Canvas canvas) {
        if (scene == null)
            return;
        ByteBuffer in = ByteBuffer.wrap(scene).order(ByteOrder.LITTLE_ENDIAN);
        while (in.hasRemaining()) {
            int op = in.getInt();
            if (op == 7) {
                canvas.restore();
                continue;
            }
            float x = in.getFloat(), y = in.getFloat(), width = in.getFloat(), height = in.getFloat();
            float cx = in.getFloat(), cy = in.getFloat(), cw = in.getFloat(), ch = in.getFloat();
            r.set(x, y, x + width, y + height);
            // Most glyphs are fully inside the content mask. Avoid creating a
            // save layer or a clip for these. Layer begin/end remain balanced.
            boolean clip = op == 6 || op == 8 || op == 3 || op == 5 || cx > x || cy > y || cx + cw < x + width
                || cy + ch < y + height;
            if (clip) {
                canvas.save();
                canvas.clipRect(cx, cy, cx + cw, cy + ch);
            }
            if (op == 6) {
                for (int i = 0; i < radii.length; ++i) radii[i] = in.getFloat();
                crop.reset();
                crop.addRoundRect(r, radii, Path.Direction.CW);
                canvas.clipPath(crop);
                continue;
            } else if (op == 8) {
                canvas.clipRect(r);
                int color = in.getInt();
                if ((color >>> 24) != 0)
                    canvas.drawColor(color);
                canvas.translate(x, y);
                continue;
            } else if (op == 1) {
                ink.setColor(in.getInt());
                float radius = in.getFloat();
                if (ink.getAlpha() != 0)
                    canvas.drawRoundRect(r, radius, radius, ink);
                edges(canvas, radius, in.getInt(), in);
            } else if (op == 2 || op == 3) {
                int id = in.getInt();
                Glyph glyph = glyphs.get(id);
                if (op == 2)
                    ink.setColor(in.getInt());
                else {
                    ink.setColor(Color.WHITE);
                    ink.setAlpha(Math.round(in.getFloat() * 255));
                    float radius = in.getFloat();
                    if (radius > 0) {
                        crop.reset();
                        crop.addRoundRect(r, radius, radius, Path.Direction.CW);
                        canvas.clipPath(crop);
                    }
                }
                if (glyph != null) {
                    font.setTypeface(glyph.face);
                    font.setTextSize(glyph.em);
                    font.setColor(ink.getColor());
                    canvas.drawText(glyph.text, x + glyph.dx, y + glyph.dy, font);
                } else {
                    Bitmap tile = tiles.get(id);
                    if (tile != null)
                        canvas.drawBitmap(tile, null, r, ink);
                }
            } else if (op == 4) {
                ink.setColor(in.getInt());
                canvas.drawRect(r, ink);
            } else if (op == 5) {
                int color = in.getInt();
                float radius = in.getFloat(), blur = in.getFloat();
                ink.setColor(color);
                if (blur > 0)
                    ink.setShadowLayer(blur, 0, 0, color);
                canvas.drawRoundRect(r, radius, radius, ink);
                ink.clearShadowLayer();
            } else {
                if (clip)
                    canvas.restore();
                return;
            }
            if (clip)
                canvas.restore();
        }
    }
}

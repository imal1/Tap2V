package app.tap2v;

import android.content.*;
import android.graphics.*;
import android.net.Uri;
import android.os.PersistableBundle;
import android.text.Html;
import android.text.Spanned;
import android.text.style.CharacterStyle;
import android.util.Base64;
import java.io.*;
import java.nio.charset.StandardCharsets;
import java.util.*;
import org.json.*;

final class Clips {
    static final String PRIVATE = "android.content.extra.IS_SENSITIVE";
    static final int CAP = 32 * 1024 * 1024;
    final MainActivity activity;
    final ClipboardManager board;
    long generation;
    volatile String directory;

    Clips(MainActivity activity) {
        this.activity = activity;
        directory = activity.root().getPath();
        board = activity.getSystemService(ClipboardManager.class);
    }
    static byte[] read(InputStream stream, int cap) throws IOException {
        if (stream == null)
            throw new IOException();
        try (InputStream input = stream; ByteArrayOutputStream output = new ByteArrayOutputStream()) {
            byte[] buffer = new byte[32768];
            for (int n; (n = input.read(buffer)) != -1;) {
                if (output.size() + n > cap)
                    throw new IOException("item too large");
                output.write(buffer, 0, n);
            }
            return output.toByteArray();
        }
    }
    boolean sensitive(ClipDescription d) {
        return d != null && d.getExtras() != null && d.getExtras().getBoolean(PRIVATE, false);
    }
    static String uti(String mime) {
        if (mime == null)
            return "public.data";
        switch (mime) {
            case "text/plain":
                return "public.utf8-plain-text";
            case "text/html":
                return "public.html";
            case "image/png":
                return "public.png";
            case "image/jpeg":
                return "public.jpeg";
            case "image/webp":
                return "org.webmproject.webp";
            case "application/pdf":
                return "com.adobe.pdf";
            default:
                return mime;
        }
    }
    static String mime(String uti) {
        switch (uti) {
            case "public.png":
                return "image/png";
            case "public.jpeg":
                return "image/jpeg";
            case "org.webmproject.webp":
                return "image/webp";
            case "com.adobe.pdf":
                return "application/pdf";
            default:
                return uti.startsWith("image/") ? uti : null;
        }
    }
    static JSONObject format(String name, byte[] bytes) throws JSONException {
        return new JSONObject().put("uti", name).put("data", Base64.encodeToString(bytes, Base64.NO_WRAP));
    }
    JSONObject header() throws Exception {
        return header(board.getPrimaryClipDescription());
    }
    JSONObject header(ClipDescription description) throws Exception {
        if (description == null || !activity.hasWindowFocus())
            return null;
        JSONArray types = new JSONArray();
        if (sensitive(description))
            types.put(PRIVATE);
        for (int i = 0; i < description.getMimeTypeCount(); i++) types.put(uti(description.getMimeType(i)));
        return new JSONObject()
            .put("types", types)
            .put("app", "Android")
            .put("source", "android.clipboard")
            .put("generation", generation);
    }
    private static boolean hasStyle(ClipData.Item item) {
        CharSequence text = item.getText();
        return text instanceof Spanned && text.length() > 0
            && ((Spanned) text).getSpans(0, text.length(), CharacterStyle.class).length != 0;
    }
    JSONObject capture(ClipData data, String source) throws Exception {
        if (data == null || data.getItemCount() > 128 || sensitive(data.getDescription()))
            return null;
        JSONArray entries = new JSONArray();
        ContentResolver content = activity.getContentResolver();
        // Gather types from every item before opening *any* external stream.
        // A share can advertise text even though it also contains an image.
        HashMap<Uri, String> attachments = new HashMap<>();
        ClipDescription description = data.getDescription();
        JSONArray types = new JSONArray();
        for (int i = 0; i < description.getMimeTypeCount(); i++) types.put(uti(description.getMimeType(i)));
        for (int i = 0; i < data.getItemCount(); i++) {
            ClipData.Item item = data.getItemAt(i);
            if (item.getHtmlText() != null || hasStyle(item))
                types.put("public.html");
            Uri uri = item.getUri();
            if (uri != null && "content".equals(uri.getScheme())) {
                String type = content.getType(uri);
                if (type == null)
                    type = "application/octet-stream";
                attachments.put(uri, type);
                types.put(uti(type));
            }
        }
        JSONObject meta = new JSONObject().put("source", source).put("app", "Android").put("types", types);
        int budget = Bridge.providerBudget(Bridge.bytes(directory), Bridge.bytes(meta.toString()));
        if (budget <= 0)
            return null;
        int total = 0;
        for (int i = 0; i < data.getItemCount(); i++) {
            ClipData.Item item = data.getItemAt(i);
            String plain = item.getText() == null ? "" : item.getText().toString();
            JSONArray formats = new JSONArray();
            if (plain.length() > budget - total)
                return null;
            String markup = item.getHtmlText();
            if (markup == null && hasStyle(item))
                markup = Html.toHtml((Spanned) item.getText(), Html.TO_HTML_PARAGRAPH_LINES_CONSECUTIVE);
            if (markup != null) {
                byte[] html = Bridge.bytes(markup);
                if (html.length > budget - total)
                    return null;
                total += html.length;
                formats.put(format("public.html", html));
            }
            Uri uri = item.getUri();
            if (uri != null) {
                if ("content".equals(uri.getScheme())) {
                    String type = attachments.get(uri);
                    if (type == null || total >= budget)
                        return null;
                    byte[] value = read(content.openInputStream(uri), budget - total);
                    if ("text/plain".equals(type) && plain.isEmpty()) {
                        plain = Bridge.string(value);
                    } else {
                        total += value.length;
                        if ("text/html".equals(type) && markup == null)
                            markup = Bridge.string(value);
                        formats.put(format(uti(type), value));
                    }
                } else if ("https".equals(uri.getScheme()) || "http".equals(uri.getScheme())) {
                    if (plain.isEmpty())
                        plain = uri.toString();
                }
            }
            if (plain.isEmpty() && markup != null)
                plain = Html.fromHtml(markup, Html.FROM_HTML_MODE_COMPACT).toString().trim();
            total += plain.getBytes(StandardCharsets.UTF_8).length;
            if (total > budget)
                return null;
            if (!plain.isEmpty() || formats.length() > 0)
                entries.put(new JSONObject().put("text", plain).put("formats", formats));
        }
        if (entries.length() == 0)
            return null;
        return new JSONObject().put("app", "Android").put("source", source).put("items", entries);
    }
    static byte[] value(JSONObject f) throws JSONException {
        return Base64.decode(f.getString("data"), Base64.DEFAULT);
    }
    static String label(JSONObject item) throws Exception {
        String text = item.optString("text", "");
        JSONArray files = item.optJSONArray("files");
        if (text.isEmpty() && files != null)
            for (int i = 0; i < files.length(); i++) text += (i == 0 ? "" : "\n") + files.getString(i);
        return text;
    }
    ClipData make(JSONObject payload) throws Exception {
        JSONArray entries = payload.getJSONArray("items");
        ArrayList<ClipData.Item> items = new ArrayList<>();
        HashSet<String> types = new HashSet<>();
        boolean secret = false;
        for (int i = 0; i < entries.length(); i++) {
            JSONObject item = entries.getJSONObject(i);
            String text = label(item);
            String html = null;
            Uri uri = null;
            JSONArray formats = item.optJSONArray("formats");
            for (int j = 0; formats != null && j < formats.length(); j++) {
                JSONObject format = formats.getJSONObject(j);
                String name = format.getString("uti");
                if ("org.nspasteboard.ConcealedType".equalsIgnoreCase(name)
                    || PRIVATE.equalsIgnoreCase(name) || "app.tap2v.private".equalsIgnoreCase(name))
                    secret = true;
                if ("public.html".equals(name) || "text/html".equals(name)) {
                    html = Bridge.string(value(format));
                    types.add("text/html");
                }
                String mime = mime(name);
                if (uri == null && mime != null) {
                    uri = SharedFile.create(activity, value(format), mime);
                    types.add(mime);
                }
            }
            if (!text.isEmpty() || html != null)
                types.add("text/plain");
            if (uri != null || !text.isEmpty() || html != null)
                items.add(new ClipData.Item(text, html, null, uri));
        }
        if (items.isEmpty())
            throw new IOException("unsupported representation");
        ClipData result = new ClipData("Tap2V", types.toArray(new String[0]), items.get(0));
        for (int i = 1; i < items.size(); i++) result.addItem(items.get(i));
        if (secret) {
            PersistableBundle extras = new PersistableBundle();
            extras.putBoolean(PRIVATE, true);
            result.getDescription().setExtras(extras);
        }
        return result;
    }
    String image(JSONObject args) throws Exception {
        JSONObject item = args.getJSONObject("clip").getJSONArray("items").getJSONObject(0);
        JSONArray formats = item.getJSONArray("formats");
        Bitmap image = null;
        for (int j = 0; j < formats.length() && image == null; j++) {
            JSONObject f = formats.getJSONObject(j);
            String mime = mime(f.getString("uti"));
            if (mime == null || !mime.startsWith("image/"))
                continue;
            byte[] bytes = value(f);
            BitmapFactory.Options options = new BitmapFactory.Options();
            options.inJustDecodeBounds = true;
            BitmapFactory.decodeByteArray(bytes, 0, bytes.length, options);
            int max = Math.min(4096, Math.max(32, args.optInt("max", 4096)));
            options.inSampleSize = 1;
            while (Math.max(options.outWidth, options.outHeight) / options.inSampleSize > max)
                options.inSampleSize *= 2;
            options.inJustDecodeBounds = false;
            image = BitmapFactory.decodeByteArray(bytes, 0, bytes.length, options);
        }
        if (image == null)
            throw new IOException("unsupported image");
        JSONArray crop = args.optJSONArray("crop");
        if (crop != null) {
            int w = image.getWidth(), h = image.getHeight();
            image = Bitmap.createBitmap(image, crop.getInt(0) * w / 100, crop.getInt(1) * h / 100,
                Math.max(1, crop.getInt(2) * w / 100), Math.max(1, crop.getInt(3) * h / 100));
        }
        String label = args.optString("label", "");
        JSONArray marks = args.optJSONArray("marks");
        if (!label.isEmpty() || (marks != null && marks.length() > 0)) {
            image = image.copy(Bitmap.Config.ARGB_8888, true);
            Canvas canvas = new Canvas(image);
            Paint paint = new Paint(Paint.ANTI_ALIAS_FLAG);
            float width = image.getWidth(), height = image.getHeight();
            if (marks != null) {
                for (int i = 0; i < marks.length(); i++) {
                    JSONArray mark = marks.getJSONArray(i);
                    paint.setColor((int) mark.getLong(4));
                    canvas.drawRect((float) Math.floor(width * mark.getInt(0) / 10000),
                        (float) Math.floor(height * mark.getInt(1) / 10000),
                        (float) Math.ceil(width * mark.getInt(2) / 10000),
                        (float) Math.ceil(height * mark.getInt(3) / 10000), paint);
                }
            }
            if (!label.isEmpty()) {
                float em = Math.max(12, Math.min(width, height) * 0.055f);
                float x = width * 0.04f, y = height * 0.96f;
                paint.setTextSize(em);
                paint.setColor(0xad000000);
                canvas.drawRect(x, y - em * 1.4f, x + paint.measureText(label) + 12, y, paint);
                paint.setColor(Color.WHITE);
                canvas.drawText(label, x + 6, y - em * 0.32f, paint);
            }
        }
        ByteArrayOutputStream out = new ByteArrayOutputStream();
        image.compress(Bitmap.CompressFormat.PNG, 100, out);
        return Base64.encodeToString(out.toByteArray(), Base64.NO_WRAP);
    }
}

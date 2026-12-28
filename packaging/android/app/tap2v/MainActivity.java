package app.tap2v;

import android.app.Activity;
import android.content.*;
import android.content.res.Configuration;
import android.graphics.Insets;
import android.net.Uri;
import android.os.Bundle;
import android.view.*;
import java.io.*;
import java.lang.ref.WeakReference;
import java.nio.file.Files;
import java.util.*;
import java.util.concurrent.*;
import org.json.*;

public final class MainActivity extends Activity {
    PanelView surface;
    private Clips clips;
    private boolean testing;
    private String theme = "system";
    private boolean offerOnFocus;
    private long lastOffered = -1;
    private ClipData testClip;
    private boolean debugBuild() {
        return (getApplicationInfo().flags & android.content.pm.ApplicationInfo.FLAG_DEBUGGABLE) != 0;
    }
    private final ExecutorService io = Executors.newSingleThreadExecutor();
    private File export;
    private final ClipboardManager.OnPrimaryClipChangedListener listener = () -> clips.generation++;
    private static final int EXPORT = 21, RULES = 22, HISTORY = 23;
    File root() {
        return new File(getFilesDir(), "Tap2V");
    }
    @Override
    public void onCreate(Bundle state) {
        super.onCreate(state);
        if (!debugBuild())
            getWindow().addFlags(WindowManager.LayoutParams.FLAG_SECURE);
        if (android.os.Build.VERSION.SDK_INT >= 33)
            getOnBackInvokedDispatcher().registerOnBackInvokedCallback(
                android.window.OnBackInvokedDispatcher.PRIORITY_DEFAULT, () -> Bridge.event("back"));
        getWindow().setSoftInputMode(WindowManager.LayoutParams.SOFT_INPUT_ADJUST_RESIZE
            | WindowManager.LayoutParams.SOFT_INPUT_STATE_ALWAYS_HIDDEN);
        Bridge.current = new WeakReference<>(this);
        clips = new Clips(this);
        surface = new PanelView(this);
        if (android.os.Build.VERSION.SDK_INT >= 30) {
            getWindow().setDecorFitsSystemWindows(false);
            android.widget.FrameLayout frame = new android.widget.FrameLayout(this);
            frame.addView(surface);
            frame.setOnApplyWindowInsetsListener((view, insets) -> {
                Insets i = insets.getInsets(WindowInsets.Type.systemBars() | WindowInsets.Type.ime()
                    | WindowInsets.Type.displayCutout());
                view.setPadding(i.left, i.top, i.right, i.bottom);
                return WindowInsets.CONSUMED;
            });
            setContentView(frame);
        } else {
            setContentView(surface);
        }
        if (state == null)
            handle(getIntent());
    }
    @Override
    protected void onNewIntent(Intent intent) {
        super.onNewIntent(intent);
        setIntent(intent);
        handle(intent);
    }
    @SuppressWarnings("deprecation")
    private void applyBars() {
        int mode = getResources().getConfiguration().uiMode & Configuration.UI_MODE_NIGHT_MASK;
        boolean dark = theme.equals("dark")
            || (theme.equals("system") && mode == Configuration.UI_MODE_NIGHT_YES);
        Window window = getWindow();
        int color = dark ? 0xff1d2026 : 0xffffffff;
        window.setBackgroundDrawable(new android.graphics.drawable.ColorDrawable(color));
        if (android.os.Build.VERSION.SDK_INT >= 30) {
            WindowInsetsController controller = window.getInsetsController();
            int flags = WindowInsetsController.APPEARANCE_LIGHT_STATUS_BARS
                | WindowInsetsController.APPEARANCE_LIGHT_NAVIGATION_BARS;
            if (controller != null)
                controller.setSystemBarsAppearance(dark ? 0 : flags, flags);
        } else {
            window.setStatusBarColor(color);
            window.setNavigationBarColor(color);
            View decor = window.getDecorView();
            int flags = View.SYSTEM_UI_FLAG_LIGHT_STATUS_BAR | View.SYSTEM_UI_FLAG_LIGHT_NAVIGATION_BAR;
            decor.setSystemUiVisibility((decor.getSystemUiVisibility() & ~flags) | (dark ? 0 : flags));
        }
    }
    @Override
    public void onConfigurationChanged(Configuration config) {
        super.onConfigurationChanged(config);
        applyBars();
    }
    @Override
    protected void onResume() {
        super.onResume();
        applyBars();
        Bridge.current = new WeakReference<>(this);
        offerOnFocus = true;
        clips.board.addPrimaryClipChangedListener(listener);
        Bridge.dispatch(13, 1, 0, 0, 0, null);
        surface.post(surface::update);
    }
    @Override
    public void onWindowFocusChanged(boolean focused) {
        super.onWindowFocusChanged(focused);
        if (focused && offerOnFocus && !testing) {
            offerOnFocus = false;
            Bridge.event("foreground");
        }
    }
    @Override
    protected void onPause() {
        offerOnFocus = false;
        clips.board.removePrimaryClipChangedListener(listener);
        Bridge.dispatch(13, 0, 0, 0, 0, null);
        super.onPause();
    }
    @Override
    protected void onDestroy() {
        if (Bridge.current.get() == this)
            Bridge.current.clear();
        io.shutdown();
        super.onDestroy();
    }
    @Override
    public void onBackPressed() {
        Bridge.event("back");
    }
    private void incoming(ClipData data, String source) {
        incoming(data, source, false);
    }
    private void incoming(ClipData data, String source, boolean automatic) {
        if (data == null || clips.sensitive(data.getDescription())) {
            if (!automatic)
                Bridge.event("cannot-import");
            return;
        }
        io.execute(() -> {
            try {
                JSONObject payload = clips.capture(data, source);
                if (payload != null)
                    Bridge.event((automatic ? "automatic:" : "incoming:") + payload);
                else if (!automatic)
                    Bridge.event("cannot-import");
            } catch (Exception ignored) {
                if (!automatic)
                    Bridge.event("cannot-import");
            }
        });
    }
    @SuppressWarnings("deprecation")
    private void handle(Intent i) {
        try {
            receive(i);
        } catch (RuntimeException e) {
            Bridge.event("cannot-import");
        }
    }
    private void receive(Intent i) {
        if (i == null)
            return;
        String action = i.getAction();
        if (Intent.ACTION_VIEW.equals(action) && i.getData() != null && "tap2v".equals(i.getScheme())) {
            String url = i.getData().toString();
            if (url.matches("tap2v://item/[0-9a-fA-F]{32}"))
                Bridge.event(url);
            return;
        }
        if (!Intent.ACTION_SEND.equals(action) && !Intent.ACTION_SEND_MULTIPLE.equals(action))
            return;
        ClipData data = i.getClipData();
        // Preserve the sensitivity signal even when an app supplies only
        // EXTRA_TEXT or EXTRA_STREAM and Android constructs the clip later.
        if (i.getBooleanExtra(Clips.PRIVATE, false)
            || (data != null && clips.sensitive(data.getDescription()))) {
            Bridge.event("cannot-import");
            return;
        }
        if (data == null) {
            ArrayList<Uri> uris = new ArrayList<>();
            if (Intent.ACTION_SEND_MULTIPLE.equals(action)) {
                ArrayList<Uri> streams = i.getParcelableArrayListExtra(Intent.EXTRA_STREAM);
                if (streams != null)
                    uris.addAll(streams);
            } else {
                Uri stream = i.getParcelableExtra(Intent.EXTRA_STREAM);
                if (stream != null)
                    uris.add(stream);
            }
            CharSequence text = i.getCharSequenceExtra(Intent.EXTRA_TEXT);
            String html = i.getStringExtra(Intent.EXTRA_HTML_TEXT);
            if (text != null || html != null)
                data = html == null ? ClipData.newPlainText("share", text)
                                    : ClipData.newHtmlText("share", text == null ? "" : text, html);
            for (Uri uri : uris) {
                if (data == null)
                    data = ClipData.newRawUri("share", uri);
                else
                    data.addItem(new ClipData.Item(uri));
            }
        }
        final ClipData shared = data;
        if (shared == null)
            return;
        boolean zh = getPreferences(MODE_PRIVATE).getBoolean("zh", true);
        new android.app.AlertDialog.Builder(this)
            .setTitle("Tap2V")
            .setMessage(zh ? "将分享内容保存到历史？" : "Save the shared item to history?")
            .setNegativeButton(android.R.string.cancel, null)
            .setPositiveButton(android.R.string.ok, (dialog, button) -> incoming(shared, "android.share"))
            .show();
    }
    private void share(ClipData data) {
        ArrayList<Uri> streams = new ArrayList<>();
        StringBuilder text = new StringBuilder();
        for (int i = 0; i < data.getItemCount(); i++) {
            ClipData.Item item = data.getItemAt(i);
            if (item.getUri() != null)
                streams.add(item.getUri());
            if (item.getText() != null) {
                if (text.length() > 0)
                    text.append('\n');
                text.append(item.getText());
            }
        }
        Intent send = new Intent(streams.size() > 1 ? Intent.ACTION_SEND_MULTIPLE : Intent.ACTION_SEND);
        send.setType(streams.isEmpty() ? "text/plain"
                : streams.size() > 1   ? "*/*"
                                       : getContentResolver().getType(streams.get(0)));
        if (text.length() > 0)
            send.putExtra(Intent.EXTRA_TEXT, text.toString());
        if (data.getItemCount() == 1 && data.getItemAt(0).getHtmlText() != null) {
            send.putExtra(Intent.EXTRA_HTML_TEXT, data.getItemAt(0).getHtmlText());
            if (streams.isEmpty())
                send.setType("text/html");
        }
        if (streams.size() > 1)
            send.putParcelableArrayListExtra(Intent.EXTRA_STREAM, streams);
        else if (streams.size() == 1)
            send.putExtra(Intent.EXTRA_STREAM, streams.get(0));
        send.setClipData(data);
        send.addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION);
        startActivity(Intent.createChooser(send, "Tap2V"));
    }
    String invoke(String op, String raw) throws Exception {
        JSONObject args = new JSONObject(raw);
        if (debugBuild() && op.equals("qa-home"))
            return JSONObject.quote(getCacheDir().getPath());
        if (debugBuild() && op.equals("qa-settled"))
            return Boolean.toString(getIntent().getBooleanExtra("tap2v.qa.settled", false));
        if (debugBuild() && op.equals("qa-rows"))
            return Integer.toString(getIntent().getIntExtra("tap2v.qa.rows", 0));
        if (testing) {
            switch (op) {
                case "write":
                    testClip = clips.make(args);
                    return Long.toString(++clips.generation);
                case "clear":
                    testClip = null;
                    return Long.toString(++clips.generation);
                case "header":
                    return String.valueOf(testClip == null ? null : clips.header(testClip.getDescription()));
                case "read":
                    return args.getLong("generation") == clips.generation
                        ? String.valueOf(clips.capture(testClip, "android.qa"))
                        : "null";
                case "import":
                case "share":
                    return "false";
            }
        }
        switch (op) {
            case "home":
                return JSONObject.quote(root().getPath());
            case "init":
                testing = debugBuild() && args.optBoolean("testing");
                // Fall through, the share intent can arrive before the first draw.
            case "config":
                String selectedTheme = args.optString("theme", "system");
                if (!theme.equals(selectedTheme)) {
                    theme = selectedTheme;
                    applyBars();
                }
                clips.directory = args.optString("directory", root().getPath());
                if (!testing
                    && getPreferences(MODE_PRIVATE).getBoolean("zh", true) != args.optBoolean("zh", true))
                    getPreferences(MODE_PRIVATE).edit().putBoolean("zh", args.optBoolean("zh", true)).apply();
                return "true";
            case "show":
            case "shutdown":
                return "true";
            case "keyboard-settings":
                if (testing)
                    return "false";
                try {
                    startActivity(new Intent(android.provider.Settings.ACTION_INPUT_METHOD_SETTINGS));
                    return "true";
                } catch (android.content.ActivityNotFoundException | SecurityException ignored) {
                    return "false";
                }
            case "visible":
                return Boolean.toString(hasWindowFocus());
            case "hide":
                moveTaskToBack(true);
                return "true";
            case "restart":
                recreate();
                return "true";
            case "generation":
                return Long.toString(clips.generation);
            case "header":
                return String.valueOf(clips.header());
            case "read":
                if (!hasWindowFocus() || clips.generation != args.getLong("generation")
                    || clips.sensitive(clips.board.getPrimaryClipDescription()))
                    return "null";
                return String.valueOf(clips.capture(clips.board.getPrimaryClip(), "android.clipboard"));
            case "import-active":
            case "import": {
                if (testing || !hasWindowFocus())
                    return "false";
                boolean automatic = op.equals("import-active");
                ClipDescription desc = clips.board.getPrimaryClipDescription();
                if (desc == null || clips.sensitive(desc))
                    return "false";
                if (automatic
                    && (args.getLong("generation") != clips.generation
                        || desc.getTimestamp() > 0 && desc.getTimestamp() == lastOffered))
                    return "false";
                ClipData clip = clips.board.getPrimaryClip();
                if (clip == null || clip.getDescription().getTimestamp() != desc.getTimestamp())
                    return "false";
                lastOffered = desc.getTimestamp();
                incoming(clip, "android.clipboard", automatic);
                return "true";
            }
            case "write":
                clips.board.setPrimaryClip(clips.make(args));
                ClipDescription own = clips.board.getPrimaryClipDescription();
                if (own != null)
                    lastOffered = own.getTimestamp();
                return Long.toString(++clips.generation);
            case "clear":
                clips.board.clearPrimaryClip();
                return Long.toString(++clips.generation);
            case "share":
                share(clips.make(args));
                return "true";
            case "edit-image":
                return JSONObject.quote(clips.image(args));
            case "open-url":
                Uri uri = Uri.parse(args.getString("url"));
                if (!("http".equals(uri.getScheme()) || "https".equals(uri.getScheme()))
                    || uri.getHost() == null)
                    return "false";
                startActivity(new Intent(Intent.ACTION_VIEW, uri));
                return "true";
            case "export-file":
                export = new File(args.getString("path")).getCanonicalFile();
                if (!new File(root(), "transfer").getCanonicalFile().equals(export.getParentFile()))
                    throw new SecurityException();
                String name = args.getString("name");
                String mime = android.webkit.MimeTypeMap.getSingleton().getMimeTypeFromExtension(
                    name.substring(name.lastIndexOf('.') + 1));
                startActivityForResult(new Intent(Intent.ACTION_CREATE_DOCUMENT)
                                           .addCategory(Intent.CATEGORY_OPENABLE)
                                           .setType(mime == null ? "application/octet-stream" : mime)
                                           .putExtra(Intent.EXTRA_TITLE, name),
                    EXPORT);
                return "true";
            case "import-file":
                startActivityForResult(new Intent(Intent.ACTION_OPEN_DOCUMENT)
                                           .addCategory(Intent.CATEGORY_OPENABLE)
                                           .setType("application/json"),
                    args.getBoolean("rules") ? RULES : HISTORY);
                return "true";
            default:
                return "false";
        }
    }
    @Override
    protected void onActivityResult(int request, int code, Intent result) {
        super.onActivityResult(request, code, result);
        File source = export;
        if (request == EXPORT)
            export = null;
        if (code != RESULT_OK || result == null || result.getData() == null) {
            if (request == EXPORT && source != null)
                source.delete();
            return;
        }
        Uri uri = result.getData();
        if (!"content".equals(uri.getScheme()))
            return;
        io.execute(() -> {
            try {
                if (request == EXPORT && source != null) {
                    try (OutputStream stream = getContentResolver().openOutputStream(uri, "wt")) {
                        if (stream == null)
                            throw new IOException();
                        Files.copy(source.toPath(), stream);
                    }
                } else if (request == RULES || request == HISTORY) {
                    File tmp = File.createTempFile("import-", ".json", getCacheDir());
                    try (InputStream stream = getContentResolver().openInputStream(uri)) {
                        if (stream == null)
                            throw new IOException();
                        Files.copy(stream, tmp.toPath(), java.nio.file.StandardCopyOption.REPLACE_EXISTING);
                    }
                    Bridge.event((request == RULES ? "import-rules:" : "import-archive:") + tmp.getPath());
                }
            } catch (Exception ignored) {
                Bridge.event("cannot-import");
            } finally {
                if (request == EXPORT && source != null)
                    source.delete();
            }
        });
    }
}

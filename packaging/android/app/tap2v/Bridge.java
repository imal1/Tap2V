package app.tap2v;

import android.os.Handler;
import android.os.Looper;
import android.view.inputmethod.InputMethodManager;
import java.lang.ref.WeakReference;
import java.nio.ByteBuffer;
import java.nio.ByteOrder;
import java.nio.charset.StandardCharsets;

final class Bridge {
    static {
        System.loadLibrary("tap2v");
    }
    static final Handler main = new Handler(Looper.getMainLooper());
    static final byte[] empty = new byte[0];
    static final Renderer renderer = new Renderer();
    static WeakReference<MainActivity> current = new WeakReference<>(null);

    static native boolean dispatch(int op, float a, float b, float c, float d, byte[] text);
    static native byte[] recent(byte[] root, byte[] active);
    static native int providerBudget(byte[] root, byte[] header);

    static byte[] bytes(String s) {
        return s.getBytes(StandardCharsets.UTF_8);
    }
    static String string(byte[] data) {
        return new String(data, StandardCharsets.UTF_8);
    }
    static void event(String s) {
        main.post(() -> dispatch(12, 0, 0, 0, 0, bytes(s)));
    }
    static void send(int code, String s) {
        dispatch(code, 0, 0, 0, 0, bytes(s));
    }
    static void signal(int code) {
        dispatch(code, 0, 0, 0, 0, null);
    }
    private static void invalidate() {
        MainActivity activity = current.get();
        if (activity != null && activity.surface != null) {
            PanelView surface = activity.surface;
            if (Looper.myLooper() == Looper.getMainLooper())
                surface.requestFrame();
            else
                main.post(surface::requestFrame);
        }
    }
    // Called from Rust. Only paint commands and glyph uploads run on the UI looper.
    // Timer wakes may come from either GPUI task pool.
    static byte[] call(int op, byte[] data) {
        try {
            ByteBuffer buffer = ByteBuffer.wrap(data).order(ByteOrder.LITTLE_ENDIAN);
            MainActivity activity = current.get();
            switch (op) {
                case 0:
                    int split = 0;
                    while (split < data.length && data[split] != 0) split++;
                    String command = new String(data, 0, split, StandardCharsets.UTF_8);
                    String args =
                        new String(data, split + 1, data.length - split - 1, StandardCharsets.UTF_8);
                    if (activity == null)
                        return null;
                    return bytes(activity.invoke(command, args));
                case 1:
                    main.postDelayed(() -> signal(2), buffer.getInt());
                    break;
                case 2:
                    invalidate();
                    break;
                case 3:
                    return renderer.measure(buffer);
                case 4:
                    return renderer.glyph(buffer);
                case 5:
                    renderer.cache(buffer);
                    break;
                case 6:
                    renderer.scene = data;
                    if (activity != null && activity.surface != null)
                        activity.surface.submit();
                    break;
                case 7:
                case 8:
                    if (activity != null) {
                        boolean show = op == 7;
                        activity.surface.post(() -> {
                            InputMethodManager manager = activity.getSystemService(InputMethodManager.class);
                            if (show) {
                                activity.surface.requestFocus();
                                manager.showSoftInput(activity.surface, InputMethodManager.SHOW_IMPLICIT);
                            } else
                                manager.hideSoftInputFromWindow(activity.surface.getWindowToken(), 0);
                        });
                    }
                    break;
                case 9:
                    renderer.remove(buffer.getInt());
                    break;
                case 10:
                    if (activity != null && activity.surface != null)
                        activity.surface.selection(buffer);
                    break;
                case 11:
                    if (activity == null
                        || (activity.getApplicationInfo().flags
                               & android.content.pm.ApplicationInfo.FLAG_DEBUGGABLE)
                            == 0
                        || !activity.surface.isHardwareAccelerated())
                        return null;
                    int token = buffer.getInt();
                    activity.surface.getViewTreeObserver().registerFrameCommitCallback(
                        () -> dispatch(15, token, 0, 0, 0, null));
                    break;
                case 12:
                    renderer.cacheGlyph(buffer);
                    break;
                default:
                    return null;
            }
            return empty;
        } catch (Exception ignored) {
            // Never log text or file names received from a clipboard operation.
            return null;
        }
    }
}

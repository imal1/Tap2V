package app.tap2v;

import android.content.Context;
import android.content.res.Configuration;
import android.graphics.Canvas;
import android.text.InputType;
import android.util.SparseIntArray;
import android.view.*;
import android.view.inputmethod.*;
import java.nio.ByteBuffer;

final class PanelView extends View {
    private boolean started;
    private boolean scheduled;
    private boolean submitted;
    private long pendingFrame;
    // Build only the latest invalidated scene before Android's view traversal.
    // When the GPU is still submitting the previous frame, coalesce updates
    // for one refresh at most. A lost callback must never stall the panel.
    void requestFrame() {
        if (scheduled)
            return;
        scheduled = true;
        Choreographer.getInstance().postFrameCallback(this::frame);
    }
    private void frame(long time) {
        scheduled = false;
        if (!started || !isAttachedToWindow())
            return;
        Display display = getDisplay();
        if (pendingFrame != 0 && display != null
            && time - pendingFrame < 1_500_000_000.0 / Math.max(30, display.getRefreshRate())) {
            requestFrame();
            return;
        }
        submitted = false;
        Bridge.signal(1);
        if (submitted && isHardwareAccelerated()) {
            pendingFrame = time;
            getViewTreeObserver().registerFrameCommitCallback(() -> {
                if (pendingFrame == time)
                    pendingFrame = 0;
            });
        }
    }
    void submit() {
        submitted = true;
        invalidate();
    }
    private int serial;
    private final SparseIntArray touches = new SparseIntArray();
    PanelView(Context context) {
        super(context);
        setFocusableInTouchMode(true);
        setFocusable(true);
        setImportantForAutofill(IMPORTANT_FOR_AUTOFILL_NO_EXCLUDE_DESCENDANTS);
        setContentDescription("Tap2V");
    }
    void update() {
        if (getWidth() <= 0 || getHeight() <= 0)
            return;
        int mode = getResources().getConfiguration().uiMode & Configuration.UI_MODE_NIGHT_MASK;
        boolean success = Bridge.dispatch(started ? 3 : 0, getWidth(), getHeight(),
            getResources().getDisplayMetrics().density, mode == Configuration.UI_MODE_NIGHT_YES ? 1 : 0,
            null);
        if (success)
            started = true;
        requestFrame();
    }
    @Override
    protected void onSizeChanged(int w, int h, int oldW, int oldH) {
        super.onSizeChanged(w, h, oldW, oldH);
        update();
    }
    @Override
    protected void onConfigurationChanged(Configuration config) {
        super.onConfigurationChanged(config);
        update();
    }
    @Override
    protected void onDraw(Canvas canvas) {
        super.onDraw(canvas);
        if (!started)
            return;
        Bridge.renderer.draw(canvas);
    }
    @Override
    public boolean onTouchEvent(MotionEvent event) {
        int op = event.getActionMasked();
        int step;
        switch (op) {
            case MotionEvent.ACTION_POINTER_DOWN:
            case MotionEvent.ACTION_DOWN:
                step = 4;
                break;
            case MotionEvent.ACTION_MOVE:
                step = 5;
                break;
            case MotionEvent.ACTION_POINTER_UP:
            case MotionEvent.ACTION_UP:
                step = 6;
                break;
            case MotionEvent.ACTION_CANCEL:
                step = 7;
                break;
            default:
                return false;
        }
        for (int i = 0; i < event.getPointerCount(); i++) {
            if (step != 5 && step != 7 && i != event.getActionIndex())
                continue;
            int key = event.getPointerId(i);
            if (step == 4)
                touches.put(key, ++serial);
            Bridge.dispatch(step, event.getX(i), event.getY(i), touches.get(key), 0, null);
            if (step >= 6)
                touches.delete(key);
        }
        return true;
    }
    @Override
    public boolean onCheckIsTextEditor() {
        return true;
    }
    private int mode, start, end, markStart = -1, markEnd = -1;
    private boolean selectionQueued, restart;
    void selection(ByteBuffer data) {
        int next = data.getInt(), a = data.getInt(), b = data.getInt(), c = data.getInt(), d = data.getInt();
        if (mode == next && start == a && end == b && markStart == c && markEnd == d)
            return;
        restart |= mode != next;
        mode = next;
        start = a;
        end = b;
        markStart = c;
        markEnd = d;
        if (selectionQueued)
            return;
        selectionQueued = true;
        post(() -> {
            selectionQueued = false;
            if (!isAttachedToWindow())
                return;
            InputMethodManager input = getContext().getSystemService(InputMethodManager.class);
            if (restart) {
                restart = false;
                input.restartInput(this);
            }
            input.updateSelection(this, start, end, markStart, markEnd);
        });
    }
    @Override
    public InputConnection onCreateInputConnection(EditorInfo info) {
        info.inputType = InputType.TYPE_CLASS_TEXT;
        int action = EditorInfo.IME_ACTION_DONE;
        switch (mode) {
            case 0:
                action = EditorInfo.IME_ACTION_SEARCH;
                break;
            case 1:
                info.inputType |= InputType.TYPE_TEXT_FLAG_MULTI_LINE;
                action = EditorInfo.IME_ACTION_NONE;
                break;
            case 2:
                info.inputType |=
                    InputType.TYPE_TEXT_VARIATION_PASSWORD | InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS;
                break;
            case 3:
                info.inputType = InputType.TYPE_CLASS_NUMBER;
                break;
        }
        info.imeOptions =
            EditorInfo.IME_FLAG_NO_EXTRACT_UI | EditorInfo.IME_FLAG_NO_PERSONALIZED_LEARNING | action;
        info.initialSelStart = start;
        info.initialSelEnd = end;
        return new BaseInputConnection(this, false) {
            @Override
            public boolean commitText(CharSequence s, int cursor) {
                Bridge.send(8, s.toString());
                return true;
            }
            @Override
            public boolean setComposingText(CharSequence s, int cursor) {
                Bridge.send(9, s.toString());
                return true;
            }
            @Override
            public boolean finishComposingText() {
                Bridge.signal(10);
                return true;
            }
            @Override
            public boolean deleteSurroundingText(int before, int after) {
                for (int i = 0; i < Math.min(1024, before); i++) Bridge.send(11, "backspace");
                for (int i = 0; i < Math.min(1024, after); i++) Bridge.send(11, "delete");
                return true;
            }
            @Override
            public boolean deleteSurroundingTextInCodePoints(int before, int after) {
                return deleteSurroundingText(before, after);
            }
            @Override
            public boolean setSelection(int a, int b) {
                if (a < 0 || b < 0)
                    return false;
                if (a != start || b != end)
                    Bridge.dispatch(14, a, b, 0, 0, null);
                return true;
            }
            @Override
            public boolean sendKeyEvent(KeyEvent e) {
                return PanelView.this.dispatchKeyEvent(e);
            }
            @Override
            public boolean performEditorAction(int action) {
                getContext()
                    .getSystemService(InputMethodManager.class)
                    .hideSoftInputFromWindow(getWindowToken(), 0);
                return true;
            }
        };
    }
    @Override
    public boolean onKeyDown(int code, KeyEvent e) {
        switch (code) {
            case KeyEvent.KEYCODE_DEL:
                Bridge.send(11, "backspace");
                return true;
            case KeyEvent.KEYCODE_FORWARD_DEL:
                Bridge.send(11, "delete");
                return true;
            case KeyEvent.KEYCODE_ENTER:
                Bridge.send(11, "enter");
                return true;
            case KeyEvent.KEYCODE_DPAD_UP:
                Bridge.send(11, "up");
                return true;
            case KeyEvent.KEYCODE_DPAD_DOWN:
                Bridge.send(11, "down");
                return true;
            case KeyEvent.KEYCODE_DPAD_LEFT:
                Bridge.send(11, "left");
                return true;
            case KeyEvent.KEYCODE_DPAD_RIGHT:
                Bridge.send(11, "right");
                return true;
            case KeyEvent.KEYCODE_ESCAPE:
                Bridge.send(11, "escape");
                return true;
            default:
                int cp = e.getUnicodeChar();
                if (cp > 0 && !e.isCtrlPressed()) {
                    Bridge.send(8, new String(Character.toChars(cp)));
                    return true;
                }
                return super.onKeyDown(code, e);
        }
    }
}

package app.tap2v;

import android.inputmethodservice.InputMethodService;
import android.text.InputType;
import android.view.*;
import android.view.inputmethod.*;
import android.widget.*;
import java.io.File;
import java.util.ArrayList;
import org.json.JSONObject;
import java.util.concurrent.*;
import org.json.JSONArray;

public final class Keyboard extends InputMethodService {
    private ArrayAdapter<String> adapter;
    private final ExecutorService reader = Executors.newSingleThreadExecutor();
    private int revision;
    private LinearLayout tools, view;
    private Button menu;
    private ListView list;
    private String active = "";
    private String history = "History";
    private JSONArray lists = new JSONArray();
    private boolean dark;
    private int dp(int n) {
        return Math.round(n * getResources().getDisplayMetrics().density);
    }
    private void selectList() {
        PopupMenu chooser = new PopupMenu(this, menu);
        chooser.getMenu().add(0, 0, 0, history);
        for (int i = 0; i < lists.length(); i++) {
            JSONArray group = lists.optJSONArray(i);
            if (group != null)
                chooser.getMenu().add(0, i + 1, i + 1, group.optString(1));
        }
        chooser.setOnMenuItemClickListener(item -> {
            JSONArray group = lists.optJSONArray(item.getItemId() - 1);
            active = group == null ? "" : group.optString(0);
            load(getCurrentInputEditorInfo());
            return true;
        });
        chooser.show();
    }
    private Button key(String label, View.OnClickListener listener) {
        Button b = new Button(this);
        b.setText(label);
        b.setAllCaps(false);
        b.setTextSize(15);
        b.setTextColor(dark ? 0xFFB5C4FF : 0xFF2C4ED5);
        b.setSingleLine(true);
        b.setElevation(0);
        b.setStateListAnimator(null);
        b.setBackgroundResource(android.R.drawable.list_selector_background);
        b.setPadding(dp(4), 0, dp(4), 0);
        b.setEllipsize(android.text.TextUtils.TruncateAt.END);
        b.setOnClickListener(listener);
        return b;
    }
    @Override
    public View onCreateInputView() {
        dark = (getResources().getConfiguration().uiMode & 0x30) == 0x20;
        view = new LinearLayout(this);
        view.setBackgroundColor(dark ? 0xFF181D29 : 0xFFFFFFFF);
        tools = new LinearLayout(this);
        tools.setBackgroundColor(dark ? 0xFF242B3D : 0xFFEEF3FF);
        menu = key("Tap2V ▾", v -> selectList());
        Button[] keys = {key("🌐", v -> getSystemService(InputMethodManager.class).showInputMethodPicker()),
            menu, key("↻", v -> load(getCurrentInputEditorInfo())), key("⌫", v -> {
                InputConnection c = getCurrentInputConnection();
                if (c != null)
                    c.deleteSurroundingTextInCodePoints(1, 0);
            }), key("↵", v -> sendKeyChar('\n'))};
        for (Button b : keys) tools.addView(b, new LinearLayout.LayoutParams(0, -1, b == menu ? 2.6f : 1));
        view.addView(tools);
        list = new ListView(this);
        adapter =
            new ArrayAdapter<String>(this, android.R.layout.simple_list_item_1, new ArrayList<String>()) {
                @Override
                public View getView(int pos, View convert, ViewGroup parent) {
                    TextView row = (TextView) super.getView(pos, convert, parent);
                    row.setSingleLine(true);
                    row.setEllipsize(android.text.TextUtils.TruncateAt.END);
                    row.setTextColor(dark ? 0xFFF2F4FF : 0xFF192339);
                    row.setTextSize(15);
                    row.setMinHeight(dp(46));
                    row.setPadding(dp(16), 0, dp(16), 0);
                    return row;
                }
            };
        list.setAdapter(adapter);
        list.setOnItemClickListener((parent, row, index, id) -> {
            InputConnection c = getCurrentInputConnection();
            if (c != null && allowed(getCurrentInputEditorInfo()))
                c.commitText(adapter.getItem(index), 1);
        });
        view.addView(list);
        // In edge-to-edge IME windows the system navigation bar overlays the
        // bottom of the input view. Inset the scrolling viewport, not each row.
        view.setOnApplyWindowInsetsListener((v, insets) -> {
            applyInsets(insets);
            return insets;
        });
        view.addOnLayoutChangeListener((v, l, t, r, b, oldL, oldT, oldR, oldB) -> {
            if (v.getRootWindowInsets() != null)
                applyInsets(v.getRootWindowInsets());
        });
        layout(false);
        return view;
    }
    private void applyInsets(WindowInsets insets) {
        int bottom = android.os.Build.VERSION.SDK_INT >= 30
            ? insets.getInsets(WindowInsets.Type.navigationBars()).bottom
            : insets.getSystemWindowInsetBottom();
        bottom = Math.min(dp(60), bottom);
        boolean compact = view.getOrientation() == LinearLayout.HORIZONTAL;
        list.setPadding(0, 0, 0, bottom);
        tools.setPadding(0, 0, 0, compact ? bottom : 0);
    }
    private void layout(boolean compact) {
        view.setOrientation(compact ? LinearLayout.HORIZONTAL : LinearLayout.VERTICAL);
        for (int i = 1; i < tools.getChildCount(); i++)
            tools.getChildAt(i).setVisibility(compact ? View.GONE : View.VISIBLE);
        tools.setLayoutParams(
            new LinearLayout.LayoutParams(compact ? dp(44) : -1, compact ? dp(148) : dp(48)));
        list.setLayoutParams(
            new LinearLayout.LayoutParams(compact ? 0 : -1, dp(compact ? 148 : 200), compact ? 1 : 0));
    }
    private boolean allowed(EditorInfo info) {
        if (info == null)
            return false;
        int field = info.inputType & InputType.TYPE_MASK_CLASS;
        int v = info.inputType & InputType.TYPE_MASK_VARIATION;
        if (field == InputType.TYPE_CLASS_NUMBER && v == InputType.TYPE_NUMBER_VARIATION_PASSWORD)
            return false;
        return field != InputType.TYPE_CLASS_TEXT
            || (v != InputType.TYPE_TEXT_VARIATION_PASSWORD && v != InputType.TYPE_TEXT_VARIATION_WEB_PASSWORD
                && v != InputType.TYPE_TEXT_VARIATION_VISIBLE_PASSWORD);
    }
    private void load(EditorInfo info) {
        if (adapter == null)
            return;
        adapter.clear();
        int token = ++revision;
        lists = new JSONArray();
        menu.setText("Tap2V ▾");
        if (!allowed(info))
            return;
        File root = new File(getFilesDir(), "Tap2V");
        String filter = active;
        reader.execute(() -> {
            ArrayList<String> items = new ArrayList<>();
            JSONObject page = new JSONObject();
            try {
                page = new JSONObject(
                    Bridge.string(Bridge.recent(Bridge.bytes(root.getPath()), Bridge.bytes(filter))));
                JSONArray arr = page.getJSONArray("items");
                for (int i = 0; i < arr.length(); i++) items.add(arr.getString(i));
            } catch (Exception ignored) {
            }
            JSONObject result = page;
            Bridge.main.post(() -> {
                if (token == revision && adapter != null && allowed(getCurrentInputEditorInfo())) {
                    history = result.optBoolean("zh", true) ? "历史" : "History";
                    active = result.optString("active");
                    JSONArray groups = result.optJSONArray("lists");
                    if (groups != null)
                        lists = groups;
                    String label = history;
                    for (int i = 0; i < lists.length(); i++) {
                        JSONArray group = lists.optJSONArray(i);
                        if (group != null && group.optString(0).equals(active))
                            label = group.optString(1);
                    }
                    menu.setText(label + " ▾");
                    layout(result.optBoolean("compact"));
                    adapter.addAll(items);
                }
            });
        });
    }
    @Override
    public void onStartInputView(EditorInfo info, boolean restarting) {
        super.onStartInputView(info, restarting);
        load(info);
    }
    @Override
    public void onFinishInputView(boolean finishing) {
        revision++;
        if (adapter != null) {
            adapter.clear();
            menu.setText("Tap2V ▾");
            lists = new JSONArray();
        }
        super.onFinishInputView(finishing);
    }
    @Override
    public void onDestroy() {
        revision++;
        reader.shutdownNow();
        super.onDestroy();
    }
}

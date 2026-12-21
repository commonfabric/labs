package dev.commonfabric.ui;

import android.app.*;
import android.graphics.Color;
import android.graphics.Typeface;
import android.os.Bundle;
import android.view.*;
import android.widget.*;
import androidx.activity.ComponentActivity;
import org.json.*;
import java.util.ArrayList;
import java.util.HashMap;

public final class Panel extends ComponentActivity {
    private static final int ACCENT = Color.rgb(14, 89, 79);
    private Session owner;
    private kotlinx.coroutines.Job startup;
    private FabricScreen screen;
    private Session.Surface widget;
    private Widget.Publisher publisher;
    private String app = "topics";
    private long focus;
    private AlertDialog picker;
    private ScrollView scroll;
    private final ArrayList<RenderPage> pages = new ArrayList<>();
    private final HashMap<String, EditText> drafts = new HashMap<>();
    private final HashMap<String, String> submitted = new HashMap<>();

    public void onCreate(Bundle state) {
        super.onCreate(state);
        setTitle("Common Fabric");
        if (state != null) app = state.getString("app", "topics");
        focus = (state == null) ? getIntent().getLongExtra("focus", 0) : state.getLong("focus");
        scroll = new ScrollView(this);
        scroll.setBackgroundColor(Color.WHITE);
        screen = new FabricScreen(this, scroll, this::switchTo);
    }

    // Keep one foreground session even when a widget opens another item.
    @Override
    protected void onNewIntent(android.content.Intent intent) {
        super.onNewIntent(intent);
        setIntent(intent);
        if (Replica.closing(this) || !intent.hasExtra("focus")) return;
        focus = intent.getLongExtra("focus", 0);
        app = "topics";
        if (owner != null) connect();
    }

    private void switchTo(String next) {
        if (owner == null || Replica.closing(this) || app.equals(next)) return;
        app = next;
        focus = 0;
        connect();
    }

    public void onSaveInstanceState(Bundle state) {
        super.onSaveInstanceState(state);
        state.putString("app", app);
        state.putLong("focus", focus);
    }

    public void onStart() {
        super.onStart();
        startup = Replica.open(this, this::started);
    }

    private void started(Session active) {
        owner = active;
        Widget.Publisher current = new Widget.Publisher();
        publisher = current;
        if (Replica.closing(this)) {
            app = "storage";
        } else {
            widget = active.new Surface("card", "widget", 0, raw ->
                runOnUiThread(() -> current.update(this, raw)));
        }
        connect();
    }

    boolean owns(Session active) { return owner == active; }

    void withdraw(Session active) {
        if (active != owner) throw new IllegalStateException("Session closed");
        if (widget != null) widget.close();
        widget = null;
        publisher.withdraw(this);
    }

    public void onStop() {
        if (publisher != null) publisher.stop();
        publisher = null;
        disconnect();
        startup.cancel(null);
        if (widget != null) widget.close();
        widget = null;
        if (owner != null) Replica.release(this, owner);
        owner = null;
        super.onStop();
    }

    private static boolean isInside(View root, View field) {
        for (ViewParent parent = field.getParent(); parent != null; parent = parent.getParent()) {
            if (parent == root) return true;
        }
        return false;
    }

    private void retirePages() {
        for (RenderPage page : pages) page.close();
        pages.clear();
    }

    private void disconnect() {
        screen.stop();
        retirePages();
        if (picker != null) picker.dismiss();
        drafts.clear();
        submitted.clear();
        scroll.removeAllViews();
    }

    private void connect() {
        disconnect();
        scroll.addView(label("Opening…", 18, false));
        screen.observe(owner, app, focus, this::draw);
    }

    private void draw(String raw) {
        retirePages();
        if (picker != null) picker.dismiss();
        scroll.removeAllViews();
        try {
            if (raw == null) throw new JSONException("Subscription closed");
            JSONObject frame = new JSONObject(raw);
            LinearLayout body = new LinearLayout(this);
            body.setOrientation(LinearLayout.VERTICAL);
            if ("stored".equals(frame.getString("status")))
                body.addView(label("Stored snapshot", 16, false));
            if (frame.has("actionError"))
                body.addView(label(frame.getString("actionError"), 16, true));
            if (!frame.has("actionError")) {
                submitted.forEach((token, value) -> {
                    EditText field = drafts.get(token);
                    if (field != null && value.contentEquals(field.getText())) field.setText("");
                });
            }
            submitted.clear();
            body.addView(render(frame.getJSONObject("root"), "current".equals(frame.getString("status"))));
            drafts.values().removeIf(field -> field.getParent() == null
                    || !isInside(body, field));
            scroll.addView(body);
        } catch (JSONException ex) {
            disconnect();
            scroll.addView(label("View unavailable. Reconnect to the demo.", 18, false));
        }
    }

    private int dp(int n) { return Math.round(n * getResources().getDisplayMetrics().density); }

    private TextView label(String text, int size, boolean accent) {
        TextView v = new TextView(this);
        v.setPadding(dp(8), dp(7), dp(8), dp(7));
        v.setTextColor(accent ? ACCENT : Color.rgb(20, 30, 36));
        v.setTextSize(size);
        v.setText(text);
        if (accent || size > 20) v.setTypeface(Typeface.DEFAULT_BOLD);
        return v;
    }

    private boolean activate(JSONObject node, String text) {
        if (text.codePointCount(0, text.length()) > 500) {
            Toast.makeText(this, "Use up to 500 characters", Toast.LENGTH_SHORT).show();
            return false;
        }
        try {
            if ("trusted-android-button".equals(node.getString("kind"))) {
                if (screen.confirm(node, node.getString("reviewSurface"))) return true;
            } else {
                JSONObject event = new JSONObject().put("action", node.getString("action"))
                    .put("value", node.getLong("value")).put("text", text);
                if (screen.send(event.toString())) return true;
            }
        } catch (JSONException ignored) {}
        Toast.makeText(this, "Control unavailable", Toast.LENGTH_SHORT).show();
        return false;
    }

    private Button control(JSONObject node, String caption) {
        Button b = new Button(this);
        b.setAllCaps(false);
        b.setText(caption);
        b.setEnabled(!node.optString("action").isEmpty());
        b.setOnClickListener(v -> activate(node, ""));
        return b;
    }

    private View render(JSONObject node, boolean current) throws JSONException {
        String text = node.getString("text");
        String style = node.getString("style");
        JSONArray children = node.getJSONArray("children");
        LinearLayout group = new LinearLayout(this);
        group.setOrientation(LinearLayout.VERTICAL);
        group.setPadding(dp(12), dp(10), dp(12), dp(10));
        switch (node.getString("kind")) {
            case "android-column":
                if ("card".equals(style)) group.setBackgroundColor(0xffeff7f4);
                if (!text.isEmpty()) group.addView(label(text, 18, true));
                for (int i=0; i<children.length(); i++) group.addView(render(children.getJSONObject(i), current));
                return group;
            case "web-view":
                // Only the host can resolve this leaf. Its authored text and
                // key are never interpreted as navigation destinations.
                if (!current || children.length() != 0 || !(node.opt("web") instanceof String)
                        || node.getString("web").trim().isEmpty()) return label(text, 16, false);
                int height = Math.max(120, Math.min(node.getInt("size"), 640));
                RenderPage page = new RenderPage(this, owner, null, node.getString("web"));
                page.setLayoutParams(new LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.MATCH_PARENT, dp(height)));
                page.setAccessibilityPaneTitle(text);
                pages.add(page);
                return page;
            case "android-title":
                TextView title = label(text, 27, false);
                title.setAccessibilityHeading(true);
                return title;
            case "android-text": return label(text, 16, "accent".equals(style));
            case "android-button": return control(node, text);
            case "android-picker":
                Button open = new Button(this);
                open.setText(text);
                String[] labels = new String[children.length()];
                for (int i=0; i<labels.length; i++) labels[i] = children.getJSONObject(i).getString("text");
                open.setEnabled(labels.length > 0 && !children.getJSONObject(0).optString("action").isEmpty());
                open.setOnClickListener(v -> picker = new AlertDialog.Builder(this).setTitle(text)
                    .setItems(labels, (d,index) -> {
                        JSONObject selected = children.optJSONObject(index);
                        focus = selected.optLong("value");
                        activate(selected, "");
                        scroll.scrollTo(0,0);
                    }).show());
                return open;
            case "android-input":
                String token = node.getString("action");
                EditText field = new EditText(this);
                field.setHint(text);
                field.setEnabled(!token.isEmpty());
                field.setTextColor(Color.BLACK);
                field.setHintTextColor(Color.DKGRAY);
                if (!token.isEmpty()) {
                    EditText old = drafts.put(token, field);
                    if (old != null) field.setText(old.getText());
                }
                group.addView(field);
                Button submit = control(node, "Send");
                submit.setOnClickListener(v -> {
                    String value = field.getText().toString();
                    if (!value.trim().isEmpty() && activate(node, value)) {
                        submitted.put(token, value);
                        submit.setEnabled(false);
                    }
                });
                group.addView(submit);
                return group;
            case "trusted-android-button":
                String badge = node.getString("reviewBadge");
                if (badge.isEmpty()) throw new JSONException("Missing review binding");
                group.setBackgroundColor(0xffdaf3e9);
                group.addView(label(badge, 14, true));
                group.addView(label(style, 18, false));
                if (!text.isEmpty()) group.addView(control(node, text));
                return group;
            default: throw new JSONException("Unsupported component");
        }
    }
}

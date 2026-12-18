package dev.commonfabric.ui;

import android.app.*;
import android.graphics.Color;
import android.graphics.Typeface;
import android.os.Bundle;
import android.view.*;
import android.widget.*;
import org.json.*;

public final class Panel extends Activity {
    private static final int ACCENT = Color.rgb(14, 89, 79);
    private Session owner;
    private Session.Surface session;
    private Session.Surface widget;
    private int generation;
    private String app = "topics";
    private long focus;
    private AlertDialog picker;
    private ScrollView scroll;
    private EditText draft;
    private String binding;

    public void onCreate(Bundle state) {
        super.onCreate(state);
        setTitle("Common Fabric");
        if (state != null) app = state.getString("app", "topics");
        focus = (state == null) ? getIntent().getLongExtra("focus", 0) : state.getLong("focus");
        scroll = new ScrollView(this);
        scroll.setBackgroundColor(Color.WHITE);
        setContentView(scroll);
    }

    public boolean onCreateOptionsMenu(Menu menu) {
        menu.add("Topics").setOnMenuItemClickListener(item -> switchTo("topics"));
        menu.add("Studio light").setOnMenuItemClickListener(item -> switchTo("studio"));
        return true;
    }

    private boolean switchTo(String next) {
        app = next;
        focus = 0;
        connect();
        return true;
    }

    public void onSaveInstanceState(Bundle state) {
        super.onSaveInstanceState(state);
        state.putString("app", app);
        state.putLong("focus", focus);
    }

    public void onStart() {
        super.onStart();
        Session active = new Session(getFilesDir().getPath());
        owner = active;
        widget = active.new Surface("card", "widget", 0, raw ->
            runOnUiThread(() -> {
                if (active == owner) Widget.publish(this, raw);
            }));
        connect();
    }

    public void onStop() {
        disconnect();
        widget.close();
        owner.close();
        owner = null;
        super.onStop();
    }

    private void disconnect() {
        generation++;
        if (session != null) session.close();
        if (picker != null) picker.dismiss();
        draft = null;
        binding = null;
        scroll.removeAllViews();
    }

    private void connect() {
        disconnect();
        int current = generation;
        scroll.addView(label("Opening…", 18, false));
        session = owner.new Surface(app, "android", focus, raw ->
            runOnUiThread(() -> {
                if (current != generation) return;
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
                    body.addView(render(frame.getJSONObject("root")));
                    scroll.addView(body);
                } catch (JSONException ex) {
                    disconnect();
                    scroll.addView(label("View unavailable. Reconnect to the demo.", 18, false));
                }
            }));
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
            JSONObject event = new JSONObject().put("action", node.getString("action"))
                .put("value", node.getLong("value")).put("text", text);
            if (session.send(event.toString())) return true;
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

    private View render(JSONObject node) throws JSONException {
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
                for (int i=0; i<children.length(); i++) group.addView(render(children.getJSONObject(i)));
                return group;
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
                if (draft != null && token.equals(binding)) field.setText(draft.getText());
                binding = token;
                draft = field;
                group.addView(field);
                Button submit = control(node, "Send");
                submit.setOnClickListener(v -> {
                    String value = field.getText().toString();
                    if (!value.trim().isEmpty() && activate(node, value)) {
                        field.setText("");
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

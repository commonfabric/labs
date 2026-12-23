package dev.commonfabric.ui;

import android.app.PendingIntent;
import android.appwidget.*;
import android.content.*;
import android.os.Bundle;
import android.widget.RemoteViews;
import androidx.core.util.AtomicFile;
import java.io.*;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import org.json.*;

public final class Widget extends AppWidgetProvider {
    private static final String REFRESH = "dev.commonfabric.ui.REFRESH_WIDGET";

    static boolean current(long saved, long now) {
        return saved >= 0 && saved <= now && now - saved < 3600000L;
    }

    @Override
    public void onReceive(Context context, Intent intent) {
        if (!REFRESH.equals(intent.getAction())) {
            super.onReceive(context, intent);
            return;
        }
        AppWidgetManager manager = AppWidgetManager.getInstance(context);
        int[] ids = manager.getAppWidgetIds(new ComponentName(context, Widget.class));
        if (ids.length > 0) onUpdate(context, manager, ids);
    }

    public void onAppWidgetOptionsChanged(Context context, AppWidgetManager manager, int id, Bundle opts) {
        onUpdate(context, manager, new int[]{id});
    }

    private static AtomicFile snapshot(Context context) {
        return new AtomicFile(new File(context.getFilesDir(), "widget.json"));
    }

    // The activity owns one publisher per started session. Retire it on the
    // main thread before a queued frame from that session can run.
    static final class Publisher {
        private boolean stopped;

        void stop() { stopped = true; }

        void update(Context context, String raw) {
            if (!stopped) publish(context, raw);
        }

        void withdraw(Context context) {
            stop();
            publish(context, null);
            if (snapshot(context).getBaseFile().exists())
                throw new IllegalStateException("Could not remove widget snapshot");
        }
    }

    private static JSONObject projection(JSONObject root) throws JSONException {
        if (!"widget-stack".equals(root.getString("kind"))) throw new JSONException("Unexpected root");
        JSONArray rows = new JSONArray();
        JSONArray items = root.getJSONArray("children");
        for (int i = 0; i < Math.min(3, items.length()); i++) {
            JSONObject item = items.getJSONObject(i);
            if (!"widget-link".equals(item.getString("kind"))) throw new JSONException("Unexpected item");
            rows.put(new JSONObject().put("kind", "widget-link").put("text", item.getString("text"))
                .put("key", item.getString("key")).put("value", item.getLong("value")));
        }
        return new JSONObject().put("text", root.getString("text")).put("children", rows);
    }

    private static void publish(Context context, String raw) {
        AtomicFile file = snapshot(context);
        FileOutputStream stream = null;
        try {
            if (raw == null) throw new JSONException("Withdrawn");
            JSONObject frame = new JSONObject(raw);
            if (!"current".equals(frame.getString("status"))) throw new JSONException("Unavailable");
            JSONObject saved = new JSONObject().put("time", System.currentTimeMillis())
                .put("root", projection(frame.getJSONObject("root")));
            stream = file.startWrite();
            stream.write(saved.toString().getBytes(StandardCharsets.UTF_8));
            file.finishWrite(stream);
        } catch (IOException | JSONException e) {
            if (stream != null) file.failWrite(stream);
            file.delete();
        }
        // Serialize refreshes and resize callbacks in the widget process.
        // Re-read the latest file there so a queued update cannot undo removal.
        context.sendBroadcast(new Intent(context, Widget.class).setAction(REFRESH));
    }

    // Only the publisher may recover or discard a pending AtomicFile write.
    static String readPublished(File file) throws IOException {
        return new String(Files.readAllBytes(file.toPath()), StandardCharsets.UTF_8);
    }

    static JSONObject readCurrent(File file, long now) throws IOException, JSONException {
        JSONObject saved = new JSONObject(readPublished(file));
        if (!current(saved.getLong("time"), now)) throw new JSONException("Expired snapshot");
        return saved.getJSONObject("root");
    }

    public void onUpdate(Context context, AppWidgetManager manager, int[] ids) {
        try {
            JSONObject root = readCurrent(snapshot(context).getBaseFile(), System.currentTimeMillis());
            for (int id : ids) {
                int height = manager.getAppWidgetOptions(id).getInt(AppWidgetManager.OPTION_APPWIDGET_MIN_HEIGHT);
                manager.updateAppWidget(id, render(context, root, height >= 205 ? 3 : height >= 145 ? 2 : 1));
            }
        } catch (IOException | JSONException e) {
            manager.updateAppWidget(ids, empty(context));
        }
    }

    private RemoteViews empty(Context context) {
        RemoteViews view = new RemoteViews(context.getPackageName(), R.layout.widget);
        view.setTextViewText(R.id.heading, "Open Fabric to reconnect");
        view.removeAllViews(R.id.items);
        return view;
    }

    private RemoteViews render(Context context, JSONObject root, int limit) throws JSONException {
        RemoteViews view = empty(context);
        view.setTextViewText(R.id.heading, root.getString("text"));
        JSONArray items = root.getJSONArray("children");
        for (int i=0; i<Math.min(limit,items.length()); i++) {
            JSONObject item = items.getJSONObject(i);
            if (!"widget-link".equals(item.getString("kind"))) throw new JSONException("Unexpected element");
            RemoteViews row = new RemoteViews(context.getPackageName(), R.layout.item);
            row.setTextViewText(R.id.title, item.getString("text"));
            row.setTextViewText(R.id.detail, item.getString("key"));
            long focus = item.getLong("value");
            Intent open = new Intent(context, Panel.class).setIdentifier(Long.toString(focus))
                .putExtra("focus", focus);
            row.setOnClickPendingIntent(R.id.row, PendingIntent.getActivity(context, 0, open,
                PendingIntent.FLAG_IMMUTABLE | PendingIntent.FLAG_UPDATE_CURRENT));
            view.addView(R.id.items, row);
        }
        return view;
    }
}

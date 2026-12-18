package dev.commonfabric.ui;

import android.app.PendingIntent;
import android.appwidget.*;
import android.content.*;
import android.os.Bundle;
import android.widget.RemoteViews;
import android.util.AtomicFile;
import java.io.*;
import java.nio.charset.StandardCharsets;
import org.json.*;

public final class Widget extends AppWidgetProvider {
    public void onAppWidgetOptionsChanged(Context context, AppWidgetManager manager, int id, Bundle opts) {
        onUpdate(context, manager, new int[]{id});
    }

    private static AtomicFile snapshot(Context context) {
        return new AtomicFile(new File(context.getFilesDir(), "widget.json"));
    }

    // The foreground app publishes only the public presentation and its time.
    static void publish(Context context, String raw) {
        AtomicFile file = snapshot(context);
        FileOutputStream stream = null;
        try {
            if (raw == null) throw new JSONException("Withdrawn");
            JSONObject frame = new JSONObject(raw);
            if (!"current".equals(frame.getString("status"))) throw new JSONException("Unavailable");
            JSONObject saved = new JSONObject().put("time", System.currentTimeMillis())
                .put("root", frame.getJSONObject("root"));
            stream = file.startWrite();
            stream.write(saved.toString().getBytes(StandardCharsets.UTF_8));
            file.finishWrite(stream);
        } catch (IOException | JSONException e) {
            if (stream != null) file.failWrite(stream);
            file.delete();
        }
        AppWidgetManager manager = AppWidgetManager.getInstance(context);
        int[] ids = manager.getAppWidgetIds(new ComponentName(context, Widget.class));
        if (ids.length > 0) new Widget().onUpdate(context, manager, ids);
    }

    public void onUpdate(Context context, AppWidgetManager manager, int[] ids) {
        try {
            String raw = new String(snapshot(context).readFully(), StandardCharsets.UTF_8);
            JSONObject root = new JSONObject(raw).getJSONObject("root");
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

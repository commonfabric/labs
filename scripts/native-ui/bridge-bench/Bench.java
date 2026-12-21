/** Measures Android WebMessagePort round trips with a bundled page. */

package dev.commonfabric.bridgebench;

import android.app.Activity;
import android.net.Uri;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.view.WindowManager;
import android.webkit.WebMessage;
import android.webkit.WebMessagePort;
import android.webkit.WebView;
import android.webkit.WebViewClient;
import android.widget.GridLayout;

import java.io.File;
import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.HashMap;

public final class Bench extends Activity {
    private static final String ORIGIN = "https://bridge.invalid";
    private final ArrayList<WebView> views = new ArrayList<>();
    private final Handler main = new Handler(Looper.getMainLooper());
    private final HashMap<String, Flight> pending = new HashMap<>();
    private final StringBuilder rows = new StringBuilder(
        "views,load,target_hz,bytes,origin,samples,actual_hz,peak,median_ms,p95_ms,max_ms,over_frame\n");
    private GridLayout grid;
    private WebMessagePort port;
    private String page;
    private String suffix = "";
    private boolean smoke;
    private int loading;
    private long nextTick;

    private static final class Flight {
        final String payload;
        final long start;

        Flight(String payload) {
            this.payload = payload;
            this.start = System.nanoTime();
        }
    }

    // Apply synthetic work on the activity's main thread, away from JS.
    private final Runnable tick = new Runnable() {
        @Override public void run() {
            long until = System.nanoTime() + 4_000_000;
            while (System.nanoTime() < until) {}
            nextTick = Math.max(nextTick + 1_000_000_000 / 60, System.nanoTime());
            main.postDelayed(this, Math.max(0, nextTick - System.nanoTime()) / 1_000_000);
        }
    };

    @Override protected void onCreate(Bundle state) {
        super.onCreate(state);
        smoke = getIntent().getBooleanExtra("smoke", false);
        getWindow().addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON);
        grid = new GridLayout(this);
        setContentView(grid);
        try (var input = new java.util.Scanner(getAssets().open("bench.html"), "UTF-8")) {
            page = input.useDelimiter("\\A").next();
            Files.deleteIfExists(new File(getFilesDir(), "results.csv").toPath());
        } catch (IOException e) {
            throw new IllegalStateException(e);
        }
        addGroup(1);
    }

    private void addGroup(int count) {
        int side = (int)Math.sqrt(count);
        grid.removeAllViews();
        grid.setColumnCount(side);
        grid.setRowCount(side);
        loading = count - views.size();
        for (int i = 0; i < count; i++) {
            if (i == views.size()) {
                WebView view = new WebView(this);
                views.add(view);
                view.getSettings().setJavaScriptEnabled(true);
                view.getSettings().setBlockNetworkLoads(true);
                view.getSettings().setAllowFileAccess(false);
                view.getSettings().setAllowContentAccess(false);
                view.setWebViewClient(new WebViewClient() {
                    private boolean ready;

                    @Override public void onPageFinished(WebView v, String url) {
                        if (!ready && --loading == 0) startGroup();
                        ready = true;
                    }
                });
                view.loadDataWithBaseURL(ORIGIN + "/", page, "text/html", "UTF-8", null);
            }
            GridLayout.LayoutParams size = new GridLayout.LayoutParams(
                GridLayout.spec(i / side, 1f), GridLayout.spec(i % side, 1f));
            size.width = size.height = 0;
            grid.addView(views.get(i), size);
        }
    }

    private void startGroup() {
        WebView first = views.get(0);
        WebMessagePort[] pair = first.createWebMessageChannel();
        port = pair[0];
        port.setWebMessageCallback(new WebMessagePort.WebMessageCallback() {
            @Override public void onMessage(WebMessagePort sender, WebMessage message) {
                accept(message.getData());
            }
        });
        String settings = "[" + views.size() + "," + (smoke ? 4 : 60) + "]";
        first.postWebMessage(new WebMessage(settings, new WebMessagePort[]{ pair[1] }),
                             Uri.parse(ORIGIN));
    }

    private void accept(String text) {
        long received = System.nanoTime();
        String id = text.substring(0, 8);
        switch (text.charAt(8)) {
            case 'P':
                port.postMessage(new WebMessage(text));
                return;
            case 'N':
                int bytes = Integer.parseInt(text.substring(9));
                if (bytes < 9 || bytes > 1048576) throw new IllegalArgumentException();
                if (suffix.length() != bytes - 9) {
                    char[] chars = new char[bytes - 9];
                    Arrays.fill(chars, 'A');
                    suffix = new String(chars);
                }
                String payload = id + "E" + suffix;
                pending.put(id, new Flight(payload));
                port.postMessage(new WebMessage(payload));
                return;
            case 'E':
                Flight flight = pending.remove(id);
                if (flight == null || !text.equals(flight.payload)) {
                    throw new IllegalStateException("Native echo mismatch");
                }
                String timing = flight.start / 1e6 + "," + (received - flight.start) / 1e6;
                port.postMessage(new WebMessage(id + timing));
                return;
            case 'L':
                main.removeCallbacks(tick);
                if (text.substring(9).equals("busy")) {
                    nextTick = System.nanoTime();
                    main.post(tick);
                }
                break;
            case 'R':
                rows.append(text.substring(9)).append('\n');
                break;
            case 'D':
                main.removeCallbacks(tick);
                port.postMessage(new WebMessage(id));
                if (!smoke && views.size() < 16) {
                    addGroup(views.size() * 4);
                } else {
                    try (var out = openFileOutput("results.csv", MODE_PRIVATE)) {
                        out.write(rows.toString().getBytes(StandardCharsets.UTF_8));
                    } catch (IOException e) {
                        throw new IllegalStateException(e);
                    }
                    getWindow().clearFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON);
                    views.get(0).loadData("Finished. See results.csv", "text/html", "UTF-8");
                }
                return;
            default:
                throw new IllegalStateException(text);
        }
        port.postMessage(new WebMessage(id));
    }

    @Override protected void onDestroy() {
        main.removeCallbacks(tick);
        if (port != null) port.close();
        grid.removeAllViews();
        for (WebView view : views) view.destroy();
        super.onDestroy();
    }
}

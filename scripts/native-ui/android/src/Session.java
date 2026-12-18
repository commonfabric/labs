package dev.commonfabric.ui;

import java.nio.charset.StandardCharsets;
import java.util.function.Consumer;

// The reader owns the native allocation. Closing cancels a blocked read.
final class Session implements AutoCloseable {
    static { System.loadLibrary("fabric"); }
    private static native long open(String directory, String app, String target, long focus);
    private static native byte[] next(long host);
    private static native boolean event(long host, byte[] data);
    private static native void stop(long host);
    private static native void release(long host);
    private long handle;
    private boolean closed;

    Session(String directory, String app, String target, long focus, Consumer<String> receive) {
        new Thread(() -> {
            long host = 0;
            try {
                host = open(directory, app, target, focus);
                synchronized (this) {
                    if (closed || host == 0) return;
                    handle = host;
                }
                byte[] data;
                while ((data = next(host)) != null) {
                    receive.accept(new String(data, StandardCharsets.UTF_8));
                }
            } finally {
                synchronized (this) { handle = 0; }
                if (host != 0) release(host);
                receive.accept(null);
            }
        }, "Fabric reader").start();
    }

    synchronized boolean send(String message) {
        return !closed && handle != 0 && event(handle, message.getBytes(StandardCharsets.UTF_8));
    }

    public synchronized void close() {
        if (!closed && handle != 0) stop(handle);
        closed = true;
    }
}

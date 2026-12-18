package dev.commonfabric.ui;

import java.nio.charset.StandardCharsets;
import java.util.function.Consumer;

// The reader owns the native allocation. Closing cancels a blocked read.
final class Session implements AutoCloseable {
    static { System.loadLibrary("fabric"); }
    private static native long start(String directory);
    private static native void end(long session);
    private static native long open(long session, String app, String target, long focus);
    private static native byte[] next(long host);
    private static native boolean event(long host, byte[] data);
    private static native void stop(long host);
    private static native void release(long host);
    private long session;

    Session(String directory) { session = start(directory); }

    private synchronized long openSurface(String app, String target, long focus) {
        return session == 0 ? 0 : open(session, app, target, focus);
    }

    public synchronized void close() {
        if (session != 0) end(session);
        session = 0;
    }

    final class Surface implements AutoCloseable {
        private long handle;
        private boolean closed;

        Surface(String app, String target, long focus, Consumer<String> receive) {
            new Thread(() -> {
                long host = 0;
                try {
                    host = openSurface(app, target, focus);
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
}

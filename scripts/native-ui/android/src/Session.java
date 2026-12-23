package dev.commonfabric.ui;

import java.nio.charset.StandardCharsets;
import java.util.function.Consumer;
import java.util.function.LongSupplier;

// The reader owns the native allocation. Closing cancels a blocked read.
final class Session implements AutoCloseable {
    static { System.loadLibrary("fabric"); }
    private static native long start(String directory);
    private static native long withReplica(String directory, byte[] key, boolean erase);
    private static native boolean forget(long session);
    private static native void end(long session);
    private static native long open(long session, String app, String target, long focus);
    private static native long web(long session, String address);
    private static native boolean decide(long host, long seq, long id, boolean confirmed);
    private static native byte[] next(long host);
    private static native boolean event(long host, byte[] data);
    private static native void stop(long host);
    private static native void release(long host);
    private static native long request(long session, byte[] request);
    private static native byte[] receive(long feed);
    private static native void cancel(long feed);
    private static native void finish(long feed);
    private long session;

    final String storageSlot;
    final boolean attached;

    static boolean eraseLocal(String directory, byte[] key) {
        return withReplica(directory, key, true) != 0;
    }

    // A failed cleanup can outlive the activity. This owner has no live handle.
    Session(String slot) {
        storageSlot = slot;
        attached = false;
    }

    Session(String directory, String slot, byte[] key) {
        storageSlot = slot;
        session = key == null ? start(directory) : withReplica(directory, key, false);
        attached = key != null && session != 0;
    }

    synchronized boolean available() { return session != 0; }

    synchronized boolean forgetReplica() {
        return session != 0 && forget(session);
    }

    private synchronized long openSurface(String app, String target, long focus) {
        return session == 0 ? 0 : open(session, app, target, focus);
    }

    private synchronized long openWeb(String address) {
        return session == 0 ? 0 : web(session, address);
    }

    private synchronized long openFeed(String json) {
        return session == 0 ? 0 : request(session, json.getBytes(StandardCharsets.UTF_8));
    }

    public synchronized void close() {
        if (session != 0) end(session);
        session = 0;
    }

    // Only the blocking reader releases its handle. Close requests a wakeup
    // and returns so the main thread never has to join a blocked reader.
    private abstract class Reader implements AutoCloseable {
        private long handle;
        private boolean closed;

        abstract byte[] read(long handle);
        abstract void interrupt(long handle);
        abstract void free(long handle);

        final void listen(LongSupplier open, Consumer<String> receive, Runnable ready) {
            new Thread(() -> {
                long host = 0;
                try {
                    synchronized (this) {
                        if (closed) return;
                        host = open.getAsLong();
                        if (host == 0) return;
                        handle = host;
                    }
                    if (ready != null) ready.run();
                    byte[] data;
                    while ((data = read(host)) != null) {
                        receive.accept(new String(data, StandardCharsets.UTF_8));
                    }
                } finally {
                    synchronized (this) { handle = 0; }
                    if (host != 0) free(host);
                    receive.accept(null);
                }
            }, "Fabric reader").start();
        }

        final synchronized long active() {
            return closed ? 0 : handle;
        }

        public final synchronized void close() {
            if (active() != 0) interrupt(handle);
            closed = true;
        }
    }

    final class Surface extends Reader {
        Surface(String app, String target, long focus, Consumer<String> receive) {
            listen(() -> openSurface(app, target, focus), receive, null);
        }

        Surface(String address, Consumer<String> receive, Runnable ready) {
            listen(() -> openWeb(address), receive, ready);
        }

        synchronized boolean answer(long seq, long id, boolean confirmed) {
            long handle = active();
            return handle != 0 && decide(handle, seq, id, confirmed);
        }

        byte[] read(long handle) { return next(handle); }
        void interrupt(long handle) { stop(handle); }
        void free(long handle) { release(handle); }

        synchronized boolean send(String message) {
            long handle = active();
            return handle != 0 && event(handle, message.getBytes(StandardCharsets.UTF_8));
        }
    }

    final class Feed extends Reader {
        Feed(String json, Consumer<String> output) {
            listen(() -> openFeed(json), output, null);
        }

        byte[] read(long handle) { return receive(handle); }
        void interrupt(long handle) { cancel(handle); }
        void free(long handle) { finish(handle); }
    }
}

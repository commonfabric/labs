"""Single-tab loopback display for the same renderer transport as the native hosts."""

from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from lab import *
import ctypes as c
import secrets, threading


def bindings():
    name = "libfabric_ui_host" + (".dylib" if sys.platform == "darwin" else ".so")
    lib = c.CDLL(str(D / "build/debug" / name))
    for symbol, result, *arguments in [
        ("ui_session_open", c.c_void_p, c.c_char_p),
        ("ui_session_close", None, c.c_void_p),
        ("ui_surface_open", c.c_void_p, c.c_void_p, c.c_char_p, c.c_char_p, c.c_uint64),
        ("ui_next", c.c_void_p, c.c_void_p),
        ("ui_release", None, c.c_void_p),
        ("ui_event", c.c_bool, c.c_void_p, c.c_char_p, c.c_size_t),
        ("ui_stop", None, c.c_void_p),
        ("ui_surface_close", None, c.c_void_p),
    ]:
        fn = getattr(lib, symbol)
        fn.restype = result
        fn.argtypes = arguments
    return lib


path = "/" + secrets.token_urlsafe(24) + "/"
nonce = secrets.token_urlsafe(24)
page = (E / "web.html").read_text().replace("HOST_NONCE", nonce).encode()
ready = threading.Condition()
frame = None
closed = False


def listen():
    global frame, closed
    try:
        while ptr := lib.ui_next(host):
            try:
                line = c.string_at(ptr) + b"\n"
            finally:
                lib.ui_release(ptr)
            with ready:
                frame = line
                ready.notify_all()
    finally:
        with ready:
            closed = True
            ready.notify_all()


class Display(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def do_GET(self):
        if self.headers["Host"] != authority or self.path not in (
            path,
            path + "frames",
        ):
            return self.send_error(404)
        self.send_response(200)
        self.send_header("Cache-Control", "no-store")
        self.send_header("Referrer-Policy", "no-referrer")
        self.send_header(
            "Content-Security-Policy",
            f"default-src 'none'; frame-ancestors 'none'; script-src 'nonce-{nonce}'; style-src 'nonce-{nonce}'; connect-src 'self'",
        )
        if self.path == path:
            self.send_header("Content-Type", "text/html; charset=utf-8")
            self.end_headers()
            self.wfile.write(page)
            return
        self.send_header("Content-Type", "text/event-stream")
        self.end_headers()
        last = None
        while True:
            with ready:
                ready.wait_for(lambda: closed or frame != last)
                if closed:
                    return
                last = frame
            self.wfile.write(b"data: " + last + b"\n")
            self.wfile.flush()

    def do_POST(self):
        if (
            self.headers["Host"] != authority
            or self.headers["Origin"] != origin
            or self.path != path + "press"
            or self.headers["Content-Type"] != "application/json"
        ):
            return self.send_error(403)
        try:
            size = int(self.headers.get("Content-Length", "0"))
            if not 0 < size < 4096:
                return self.send_error(400)
            event = json.loads(self.rfile.read(size))
        except (ValueError, RecursionError):
            return self.send_error(400)
        if not isinstance(event, dict):
            return self.send_error(400)
        with ready:
            if not frame or closed:
                return self.send_error(409)
            options = json.loads(frame)["root"]["children"]
            if not any(
                n["action"]
                and n["action"] == event.get("action")
                and n["value"] == event.get("value")
                and n.get("reviewSurface") == event.get("implementedUI")
                for n in options
            ):
                return self.send_error(409)
            data = json.dumps(dict(action=event["action"], value=event["value"], text="",
                                   implementedUI=event.get("implementedUI"))).encode()
            if not lib.ui_event(host, data, len(data)):
                return self.send_error(409)
        self.send_response(204)
        self.end_headers()


if __name__ == "__main__":
    with ThreadingHTTPServer(("127.0.0.1", 0), Display) as server:
        lib = bindings()
        session = lib.ui_session_open(os.fsencode(D))
        try:
            host = lib.ui_surface_open(session, sys.argv[1].encode(), b"web", 0)
        finally:
            lib.ui_session_close(session)
        if not host:
            raise RuntimeError("Web subscription unavailable")
        authority = "127.0.0.1:" + str(server.server_port)
        origin = "http://" + authority
        reader = threading.Thread(target=listen)
        reader.start()
        print(origin + path, flush=True)
        try:
            server.timeout = 0.25
            while not closed:
                server.handle_request()
        finally:
            with ready:
                closed = True
                ready.notify_all()
            lib.ui_stop(host)
            reader.join()
            lib.ui_surface_close(host)

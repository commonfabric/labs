"""Single-tab loopback display for the same renderer transport as the native hosts."""

from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from lab import *
import secrets, threading

path = "/" + secrets.token_urlsafe(24) + "/"
nonce = secrets.token_urlsafe(24)
page = (E / "web.html").read_text().replace("HOST_NONCE", nonce).encode()
ready = threading.Condition()
frame = None
closed = False


def listen():
    global frame, closed
    try:
        for line in host.stdout:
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
        size = int(self.headers.get("Content-Length", "0"))
        if not 0 < size < 4096:
            return self.send_error(400)
        event = json.loads(self.rfile.read(size))
        with ready:
            if not frame or closed:
                return self.send_error(409)
            options = json.loads(frame)["root"]["children"]
            if not any(
                n["action"]
                and n["action"] == event.get("action")
                and n["value"] == event.get("value")
                for n in options
            ):
                return self.send_error(409)
            host.stdin.write(json.dumps(event).encode() + b"\n")
            host.stdin.flush()
        self.send_response(204)
        self.end_headers()


if __name__ == "__main__":
    with ThreadingHTTPServer(("127.0.0.1", 0), Display) as server, sp.Popen(
        [sys.executable, "render.py", sys.argv[1], "web"], stdin=sp.PIPE, stdout=sp.PIPE
    ) as host:
        authority = "127.0.0.1:" + str(server.server_port)
        origin = "http://" + authority
        threading.Thread(target=listen, daemon=True).start()
        print(origin + path, flush=True)
        try:
            server.serve_forever()
        finally:
            host.stdin.close()

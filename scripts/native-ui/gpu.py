"""Local browser transport. Each open view owns a distinct signed stream."""

from package_ui import html, package, E
from http.server import ThreadingHTTPServer, BaseHTTPRequestHandler
import json, subprocess as sp, sys, secrets, threading, queue, re

alias = sys.argv[1]
asset = package(sys.argv[2])
asset["directory"] = json.loads((E.parent / "directory.json").read_text())
allowed = {e[0] for e in asset["directory"]}
routes = {"split": (alias, "web"), "card": ("card", "web"), "scene": (alias, "gpu")}
if package("card/main.tsx.assets")["digest"] != asset["digest"]:
    raise ValueError("Mismatched scene packages")
asset["css"] = (E / "sky.css").read_text()
page = html(asset)
channels = {}
lock = threading.Lock()
prefix = "/" + secrets.token_urlsafe(20) + "/"


def valid(node):
    if node["kind"] == "gpu-surface":
        return node["style"] == asset["digest"] and all(
            c["kind"] == "gpu-point" for c in node["children"]
        )
    return node["kind"].startswith("web-") and all(valid(c) for c in node["children"])


class Connection:
    def __init__(self, focus, mode):
        self.stream = sp.Popen(
            [sys.executable, "render.py", *routes[mode], str(focus)],
            cwd=E,
            stdin=sp.PIPE,
            stdout=sp.PIPE,
            text=True,
        )
        self.writer = threading.Lock()
        self.inbox = queue.Queue(maxsize=16)
        self.closed = threading.Event()
        self.controls = {}
        threading.Thread(target=self.listen, daemon=True).start()

    def enqueue(self, frame):
        while not self.closed.is_set():
            try:
                self.inbox.put(frame, timeout=1)
                return
            except queue.Full:
                continue

    def listen(self):
        try:
            for raw in self.stream.stdout:
                packet = json.loads(raw)
                if "actionError" in packet:
                    self.enqueue({"actionError": packet["actionError"]})
                    continue
                frame = packet["root"]
                if not valid(frame):
                    break
                self.enqueue(frame)
        finally:
            self.enqueue(None)

    def public(self, node):
        if "actionError" in node:
            return node
        actions = {}

        def rewrite(n):
            if n["kind"] == "web-text" and re.fullmatch(
                r"\[local attachment [a-f0-9]{64}\]", n["text"]
            ):
                path = E.parent / "attachments" / n["text"]
                try:
                    n["text"] = path.read_text(encoding="utf-8")
                except (OSError, UnicodeDecodeError):
                    pass
            if n["action"]:
                token = secrets.token_urlsafe(16)
                actions[token] = (n["action"], n["value"])
                n["action"] = token
            for c in n["children"]:
                rewrite(c)

        rewrite(node)
        with lock:
            self.controls = actions
        return node

    def event(self, msg):
        with lock:
            pair = self.controls.get(msg["action"])
            if not pair or pair[1] != msg["value"]:
                return False
        with self.writer:
            print(
                json.dumps(
                    dict(action=pair[0], value=pair[1], text=msg.get("text", ""))
                ),
                file=self.stream.stdin,
                flush=True,
            )
            return True

    def close(self):
        self.closed.set()
        self.stream.stdin.close()
        try:
            self.stream.wait(timeout=4)
        except sp.TimeoutExpired:
            self.stream.terminate()
            self.stream.wait(timeout=5)


class Handler(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def start(self, t, code=200):
        self.send_response(code)
        self.send_header("Content-Type", t)
        self.send_header("Cache-Control", "no-store")
        self.send_header("X-Frame-Options", "DENY")
        self.send_header("X-Content-Type-Options", "nosniff")
        self.end_headers()

    def matches(self, kind):
        if self.headers.get("Host") != address:
            return None
        return re.fullmatch(re.escape(prefix) + kind + r"/([a-f0-9-]{36})", self.path)

    def do_GET(self):
        if self.path == prefix and self.headers.get("Host") == address:
            self.start("text/html; charset=utf-8")
            self.wfile.write(page)
            return
        m = self.matches("stream/(split|card|scene)/([0-9]{1,9})")
        if not m or int(m[2]) not in allowed:
            return self.send_error(404)
        with lock:
            if m[3] in channels or len(channels) >= 8:
                return self.send_error(409)
            c = channels[m[3]] = Connection(int(m[2]), m[1])
        try:
            self.start("text/event-stream")
            while True:
                try:
                    n = c.inbox.get(timeout=3)
                    if n is None:
                        break
                    data = "data: " + json.dumps(c.public(n)) + "\n\n"
                except queue.Empty:
                    data = ": keepalive\n\n"
                self.wfile.write(data.encode())
                self.wfile.flush()
        except (BrokenPipeError, ConnectionResetError):
            pass
        finally:
            with lock:
                channels.pop(m[3], None)
            c.close()

    def do_POST(self):
        m = self.matches("event")
        if (
            not m
            or self.headers.get("Origin") != "http://" + address
            or self.headers.get("Content-Type") != "application/json"
        ):
            return self.send_error(403)
        try:
            size = int(self.headers["Content-Length"])
            if not 0 < size < 8192:
                raise ValueError()
            payload = json.loads(self.rfile.read(size))
            if not channels[m[1]].event(payload):
                return self.send_error(409)
            self.start("text/plain", 204)
        except (ValueError, KeyError, TypeError, BrokenPipeError):
            self.send_error(400)


http = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
address = "127.0.0.1:" + str(http.server_port)
url = "http://" + address + prefix
print(url, flush=True)
http.timeout = 0.25
try:
    while not (E.parent / "close").exists():
        http.handle_request()
except KeyboardInterrupt:
    pass
finally:
    http.server_close()
    for c in list(channels.values()):
        c.close()

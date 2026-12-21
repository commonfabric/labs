"""Installer and test utilities. Native sessions do not import these helpers."""

from lab import *
import atexit, secrets, select, queue, threading


class Lines:
    """Wait for complete lines, including those already buffered by TextIO."""

    def __init__(self, stream):
        self.lines = queue.Queue()

        def pump():
            try:
                for line in stream:
                    self.lines.put(line)
            finally:
                self.lines.put("")

        threading.Thread(target=pump, daemon=True).start()

    def get(self, timeout):
        try:
            return self.lines.get(timeout=timeout)
        except queue.Empty as exc:
            raise TimeoutError("No native frame") from exc



class FuelLimit(RuntimeError):
    pass


class Session:
    """One signed transport per process. Requests are serialized in this demo."""

    def __init__(self):
        self.child = sp.Popen(
            [cf, "session"], env=env, stdin=sp.PIPE, stdout=sp.PIPE, text=True
        )
        self.counter = 0
        atexit.register(self.close)

    def close(self):
        if self.child.poll() is None:
            self.child.terminate()
            self.child.wait(timeout=5)

    def request(self, op, address, **args):
        self.counter += 1
        self.child.stdin.write(
            json.dumps(dict(id=self.counter, op=op, address=address, **args)) + "\n"
        )
        self.child.stdin.flush()
        if not select.select([self.child.stdout], [], [], 30)[0]:
            self.close()
            raise TimeoutError("Session timed out and was closed")
        data = json.loads(self.child.stdout.readline())
        if data.get("id") != self.counter or data["reply"]["status"] not in (
            "first",
            "committed",
        ):
            reply = data.get("reply", {})
            detail = reply.get("detail")
            if (
                data.get("id") == self.counter
                and reply.get("status") == "refused"
                and isinstance(detail, dict)
                and detail.get("Limit", {}).get("limit") == "fuel"
            ):
                raise FuelLimit("Batch exceeded the operation budget")
            message = reply.get("message")
            reason = f" {message[:240]!r}" if isinstance(message, str) else ""
            raise RuntimeError(f"Session {op} failed ({reply.get('status', 'missing status')}){reason}")
        return data["reply"]


_session = None


def session():
    global _session
    if _session is None or _session.child.poll() is not None:
        _session = Session()
    return _session


def dispatch(address, payload):
    return session().request("call", address, event=secrets.token_hex(32), args=payload)


def u(n):
    return struct.pack("<I", n)


def encode(x):
    if x is None:
        return bytes([6])
    if isinstance(x, bool):
        return bytes([1, int(x)])
    if isinstance(x, list):
        return bytes([8]) + u(len(x)) + b"".join(map(encode, x))
    if isinstance(x, str):
        data = x.encode("utf-16le")
        return bytes([4]) + u(len(data) // 2) + data
    if isinstance(x, dict):
        fields = []
        for key, value in x.items():
            if not key.isdecimal() or str(int(key)) != key:
                raise ValueError("Expected a numeric field ID")
            fields.append((int(key), value))
        return bytes([9]) + u(len(x)) + b"".join(
            u(i) + encode(value) for i, value in sorted(fields)
        )
    return bytes([3]) + struct.pack("<d", x)


def params(arg):
    return (u(1) + encode(arg)).hex()


def read(address, arg=None, count=50):
    args = {"parameters": params(arg)} if arg is not None else {}
    edits = session().request("read", address, count=count, **args)["edits"]
    slots = {}
    fields = {}
    for edit in edits:
        if edit["op"] == "place":
            slots[edit["at"]] = edit["address"]
        if edit["op"] == "update":
            fields[edit["address"]] = edit["fields"]
    return [fields[slots[i]] for i in sorted(slots)]


def one(rows):
    (row,) = rows
    (value,) = row.values()
    return value

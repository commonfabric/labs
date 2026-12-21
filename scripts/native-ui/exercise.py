"""Two long-lived native hosts. Only their incoming UI frames advance the test."""

from guards import *
from review_test import guards, web_test, config
import contextlib, hashlib, tempfile

term = D / "build/debug/fabric-tui"
swift = D / "build/fabric-swift"
out = D / "captures"
out.mkdir(exist_ok=True)


def write(p, s):
    print(s, file=p.stdin, flush=True)


class Pair:
    def __init__(self, app):
        self.app = app
        self.index = 0
        self.trace = []
        self.clients = []
        for binary in [term, swift]:
            log = tempfile.TemporaryFile(mode="w+t")
            self.trace.append(log)
            self.clients.append(
                sp.Popen(
                    [binary, app, "--watch", out / app],
                    text=True,
                    stdin=sp.PIPE,
                    stdout=sp.PIPE,
                    stderr=log,
                    env=dict(os.environ, LAB_TRACE="1"),
                )
            )
        self.t, self.s = self.clients
        self.outputs = [Lines(p.stdout) for p in self.clients]

    def frame(self, key, expected, swiftExpected=None):
        self.index += 1
        images = []
        for i, lines in enumerate(self.outputs):
            raw = lines.get(15)
            assert raw, ("Stopped", key, i)
            result = json.loads(raw)
            images.append(result if i == 0 else " ".join(result))
        for actual, want in zip(images, [expected, swiftExpected or expected]):
            assert want in actual, (key, want, actual[:700])
        (out / f"{key}.txt").write_text(images[0] + "\n")
        (out / f"{self.app}-{self.index}.png").replace(out / f"{key}.png")
        print(self.app, key, "both hosts rendered", expected, flush=True)

    def close(self):
        for p in self.clients:
            if p.poll() is None:
                write(p, "quit")
        for p, log in zip(self.clients, self.trace):
            try:
                p.wait(timeout=7)
            except sp.TimeoutExpired:
                p.terminate()
                p.wait()
            log.seek(0)
            trace = log.read()
            print(trace.strip(), flush=True)
            assert p.returncode == 0 and "read " not in trace
            assert trace.count("follow ") == (3 if self.app == "topics" else 1)
            assert trace.count("delta ") >= 2
            assert "committed" in trace
            log.close()


def hashes():
    return [hashlib.sha256(p.read_bytes()).hexdigest() for p in [term, swift]]


def revoke():
    cfg = json.loads((D / "topics-terminal.json").read_text())
    file = D / "native" / cfg["follow"].split("cfrow1:")[1].split("/")[0]
    orig = file.read_text()
    other = call("keygen", str(Path(env["HOME"]) / secrets.token_hex(8)))["did"]
    with contextlib.ExitStack() as stack:
        clients = [
            stack.enter_context(
                sp.Popen(
                    [t, "topics", "--watch", out / "revoked"],
                    stdin=sp.PIPE,
                    stdout=sp.PIPE,
                    stderr=sp.DEVNULL,
                    text=True,
                )
            )
            for t in [term,swift]
        ]
        try:
            for c in clients:
                assert (
                    select.select([c.stdout], [], [], 12)[0]
                    and "draft" in c.stdout.readline()
                )
            file.write_text(json.dumps(dict(json.loads(orig), test_reader=other)))
            board = json.loads((D / "catalog.json").read_text())["sources"]["topics"]
            assert (
                call(
                    "call",
                    board + "/file",
                    json.dumps(
                        {
                            "rows": [
                                {
                                    "0": "Z",
                                    "1": "private message",
                                    "2": [],
                                    "3": "hidden",
                                }
                            ]
                        }
                    ),
                )["status"]
                == "committed"
            )
            for c in clients:
                assert c.wait(timeout=12) != 0
                assert not c.stdout.read()
            print(
                "Restriction at next invalidation terminated both streams without another frame"
            )
        finally:
            file.write_text(orig)
            for c in clients:
                if c.poll() is None:
                    c.terminate()


initial = hashes()
restrict()
with contextlib.closing(Pair("topics")) as pair:
    pair.frame("1", "Where should drafts live?")
    write(pair.t, "c Keep a draft per thread. Esc should discard it.")
    pair.frame("2", "Keep a draft per thread.")
    write(pair.s, "Write a reply…\tLet’s save it locally until I press Send.")
    pair.frame("3", "Let’s save it locally")
    for n, title in [(2, "Reading on a train"), (1, "Notes from the field")]:
        write(pair.t, str(n))
        # Exercise the scene's action, then the native picker.
        write(pair.s, title if n == 2 else title + "  ›")
        pair.frame("other" + str(n), "› #" + str(n), "Topics   /   #" + str(n))
    assert (
        "Noor >" in (out / "3.txt").read_text()
        and "Eli >" in (out / "3.txt").read_text()
    )
    assert "rev 3" in (out / "other1.txt").read_text()
guards()
headless = sp.run(
    [term, "studio", "--press", "k"], capture_output=True, text=True, timeout=20
)
assert headless.returncode and "Review requires a displayed control" in headless.stderr
print("Headless terminal review refused", flush=True)
with contextlib.closing(Pair("studio")) as pair:
    pair.frame("low", "20%")
    write(pair.t, "h")
    pair.frame("high", "90%")
    write(pair.s, "Low")
    pair.frame("reset", "20%")
    write(pair.t, "k")
    pair.frame("terminal-lock", "Locked at 20%")
with contextlib.closing(Pair("desk")) as pair:
    pair.frame("desk-low", "Keep 20%")
    write(pair.t, "h")
    pair.frame("desk-high", "Keep 90%")
    write(pair.s, "Lock brightness")
    pair.frame("swift-lock", "Locked at 90%")
web_test("office")
for app, level in [("studio", 20), ("desk", 90), ("office", 20)]:
    cfg = json.loads(config(app, "terminal").read_text())
    source = cfg["grant"]["source"]
    assert one(read(source + "/locked")) is True
    denied = response(
        cfg["verbs"]["setLevel"],
        env,
        op="call",
        event=secrets.token_hex(32),
        args={"0": 45},
    )
    assert denied["class"] == "handler", denied
    assert one(read(source + "/level")) == level
print("All three locks persisted and rejected subsequent writes")
assert initial == hashes()
print("Ratatui and SwiftUI SHA-256", *initial)
sp.run([D / "build/debug/examples/mobile"],check=True,timeout=60)
revoke()
print("PASS")

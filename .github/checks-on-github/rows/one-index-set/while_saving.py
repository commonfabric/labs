#!/usr/bin/env python3
"""while_saving.py OLD NEW

What somebody else in a space notices while a save builds an index of a long
list. During the save, further sessions each call a verb of the same page, one
every 200 ms. Prints the time of the save and the longest time until one of the
calls has its answer, with 2,000 and with 200,000 lines:

- OLD stores a page and a card with different indexes on one list, and NEW saves
  the same source again, which adds the card's index.
- OLD and NEW each save a source that shows the same list in one more order.

Ends with status 1 if a save or a call fails.
"""
import atexit, json, os, socket, subprocess, sys, tempfile, threading, time
from pathlib import Path

OLD, NEW = (str(Path(p).resolve()) for p in sys.argv[1:3])
SIZES = [int(n) for n in os.environ.get("LINES", "2000 200000").split()]
SEED = {k: v for k, v in os.environ.items() if not k.startswith("CF_")} | {"CF_SEED": "01" * 32}
source = (Path(__file__).parent / "shared.tsx").read_text()

def once(text, before, after):
    assert text.count(before) == 1, before
    return text.replace(before, after)

FIRST = once(source, "const lend = ", '''const one = handler<{}, Pick<Page, "lines">>((_, s) => {
  s.lines.push({ text: "one", rank: 1, group: "b" });
});
const lend = ''')
FIRST = once(FIRST, "fill: fill(s),", "fill: fill(s), one: one(s),")
SECOND = once(FIRST, "  [UI]: <p>page</p>,", '''  last: s.lines.filter((l) => l.group === "b").toSorted((x, y) => y.rank - x.rank).slice(0, 5).map((l) => ({ text: l.text })),
  [UI]: <p>page</p>,''')
failed = []

class Site:
    def __init__(self):
        self.root = Path(tempfile.mkdtemp(prefix="while-saving-")) / "d"
        self.sessions = 0
        run = lambda *a: json.loads(subprocess.run([OLD, *a], env=SEED, capture_output=True, check=True).stdout)
        did = run("identity")["did"]
        self.deployment = run("init", str(self.root), "--creator-key", did, "--any-creator-limit", "9")["deployment"]
        with socket.socket() as free: free.bind(("127.0.0.1", 0)); self.port = free.getsockname()[1]

    def serve(self, program):
        self.program = program
        self.process = subprocess.Popen([program, "serve", str(self.root)], env={**SEED, "CF_LISTEN": f"127.0.0.1:{self.port}"}, stderr=subprocess.PIPE, text=True)
        atexit.register(self.process.kill)
        lines = self.process.stderr
        for line in lines:
            if "listening on " in line:
                self.address = "ws://" + line.split("listening on ")[1].strip()
                threading.Thread(target=lambda: [print("   |", l.rstrip()[:240], flush=True) for l in lines], daemon=True).start()
                return
        raise SystemExit("FAIL the server ended")

    def stop(self): self.process.terminate(); self.process.wait()

    def cf(self, *args, journal="journal"):
        env = {**SEED, "CF_SERVER": self.address, "CF_DEPLOYMENT": self.deployment, "CF_JOURNAL": str(self.root / journal)}
        out = subprocess.run([self.program, *args], env=env, cwd=self.root, stdin=subprocess.DEVNULL, capture_output=True, text=True, timeout=900)
        try: return json.loads(out.stdout)
        except ValueError: return {"failed": (out.stdout + out.stderr)[-600:]}

    def done(self, *args):
        reply = self.cf(*args)
        if reply.get("status") != "committed": raise SystemExit(f"FAIL {args[0]}: {str(reply)[:700]}")
        return reply

    def calls_until(self, end, page, times):
        """Calls the verb every 200 ms, each time with a session of its own."""
        def call(journal):
            start = time.monotonic()
            reply = self.cf("call", page + "/one", journal=journal)
            times.append(time.monotonic() - start)
            if reply.get("status") != "committed": failed.append("call"); print("FAIL a call:", str(reply)[:400], flush=True)
        threads = []
        while not end.is_set():
            self.sessions += 1
            threads.append(threading.Thread(target=call, args=(f"journal-{self.sessions}",)))
            threads[-1].start()
            end.wait(0.2)
        for thread in threads: thread.join()

def measure(what, lines, first, second, text):
    site = Site(); site.serve(first)
    file = site.root / "main.tsx"; file.write_text(FIRST)
    space = site.cf("create")["address"]
    save = ["save", space, str(file), "--lock", "main.lock"]
    page = site.done("instantiate", space, site.done(*save)["lineage"])["instance"]
    for _ in range(lines // 500): site.done("call", page + "/fill")
    site.stop(); site.serve(second)
    site.done("call", page + "/one")
    quiet, during = [], []
    end = threading.Event(); threading.Timer(4, end.set).start()
    site.calls_until(end, page, quiet)
    file.write_text(text)
    end = threading.Event()
    caller = threading.Thread(target=site.calls_until, args=(end, page, during)); caller.start()
    time.sleep(1)
    start = time.monotonic(); reply = site.cf(*save, "--update-lock"); saved = time.monotonic() - start
    if reply.get("status") != "committed": failed.append("save"); print("FAIL the save:", str(reply)[:600], flush=True)
    time.sleep(1); end.set(); caller.join(); site.stop()
    longest = lambda times: f"{max(times) * 1000:.0f} ms of {len(times)} calls"
    print(f"== {what}, {lines:,} lines: the save {saved * 1000:.0f} ms, the longest answer {longest(during)}, without a save {longest(quiet)}", flush=True)

for lines in SIZES:
    measure("new, the card's index", lines, OLD, NEW, FIRST)
    measure("old, one more order", lines, OLD, OLD, SECOND)
    measure("new, one more order", lines, NEW, NEW, SECOND)
print("FAILED" if failed else "ALL OK")
sys.exit(bool(failed))

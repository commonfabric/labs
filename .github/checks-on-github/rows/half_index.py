#!/usr/bin/env python3
"""half_index.py OLD NEW

A server is killed while it builds the text index of a long list. OLD stores a
list without a search and fills it. In copies of that store, NEW saves a source
that searches the list, and is killed after a part of the rows has a number, or
after a part has its entries. Then OLD or NEW opens the copy and the source is
saved again. The search has to find the same lines as in a copy that nobody
interrupted, also after one more line and after another start.

Ends with status 1 if a line starts with FAIL. LINES sets the length of the list.
"""
import atexit, json, os, shutil, socket, sqlite3, subprocess, sys, tempfile, threading, time
from pathlib import Path

OLD, NEW = (str(Path(p).resolve()) for p in sys.argv[1:3])
LINES = int(os.environ.get("LINES", 60000))
WORK = Path(tempfile.mkdtemp(prefix="half-index-"))
ENV = {k: v for k, v in os.environ.items() if not k.startswith("CF_") and "TOKEN" not in k} | {"CF_SEED": "01" * 32}
FIRST = '''import { type Default, handler, pattern, type PatternState, searchText } from "@commonfabric/pattern-language";
interface Line { text: string }
interface State { lines: Default<Line[], []> }
const fill = handler<{ from: number }, State>(({ from }, s) => {
  for (let i = 0; i < 500; i++) {
    const n = from + i;
    s.lines.push({ text: n % 2500 === 0 ? `seldom ${n}` : `common ${n}` });
  }
});
const add = handler<{ text: string }, State>(({ text }, s) => { s.lines.push({ text }); });
export default pattern((s: PatternState<State>) => ({
  first: s.lines.slice(0, 1).map((l) => l.text),
  fill: fill(s), add: add(s),
}));'''
SECOND = FIRST.replace("  fill: fill(s),", '''  found: searchText(s.lines, "seldom", { fields: (l) => [l.text] }).map((h) => h.row.text),
  fill: fill(s),''')
assert SECOND != FIRST
FIRST = FIRST.replace(", searchText }", " }")
failed = []

def check(name, ok, detail=""):
    print("ok  " if ok else "FAIL", name, "" if ok else str(detail)[:900], flush=True)
    if not ok: failed.append(name)

with socket.socket() as free: free.bind(("127.0.0.1", 0)); PORT = free.getsockname()[1]

class Site:
    """A folder with a store and the source, and the server that runs on it."""
    def __init__(self, name): self.root = WORK / name
    def serve(self, program):
        self.program = program
        self.process = subprocess.Popen([program, "serve", str(self.root / "deployment")], env={**ENV, "CF_LISTEN": f"127.0.0.1:{PORT}"}, stderr=subprocess.PIPE, text=True)
        atexit.register(self.process.kill)
        while "listening on" not in (line := self.process.stderr.readline()):
            if not line: raise SystemExit("FAIL the server ended")
        lines = self.process.stderr
        threading.Thread(target=lambda: [print("   |", l.rstrip()[:240], flush=True) for l in lines], daemon=True).start()
    def cf(self, *args):
        env = {**ENV, "CF_SERVER": f"ws://127.0.0.1:{PORT}", "CF_JOURNAL": str(self.root / "journal")}
        try: out = subprocess.run([self.program, *args], env=env, cwd=self.root, stdin=subprocess.DEVNULL, capture_output=True, text=True, timeout=600)
        except subprocess.TimeoutExpired: return {"failed": "no answer within 600 s"}
        try: return json.loads(out.stdout)
        except ValueError: return {"failed": (out.stdout + out.stderr)[-600:]}
    def done(self, *args):
        reply = self.cf(*args)
        if reply.get("status") != "committed": raise SystemExit(f"FAIL {args[0]}: {str(reply)[:900]}")
        return reply
    def save(self): return self.cf("save", space, "main.tsx", "--lock", "main.lock", "--update-lock")
    def found(self):
        reply = self.cf("read", f"{instance}/found", "--count", "200")
        if "edits" not in reply: return reply
        return sorted(str(v) for edit in reply["edits"] for v in edit.get("fields", {}).values())
    def stop(self): self.process.terminate(); self.process.wait()
    def kill(self): self.process.kill(); self.process.wait()

def counts(root):
    """The rows with a number and the entries, in the space with most of them."""
    best = (0, 0)
    for file in root.rglob("space.sqlite"):
        db = sqlite3.connect(f"file:{file}?mode=ro", uri=True, timeout=5)
        try: best = max(best, tuple(db.execute(f"SELECT count(*) FROM {t}").fetchone()[0] for t in ("search_rows", "search_members")))
        except sqlite3.OperationalError: pass
        finally: db.close()
    return best

base = Site("base"); base.root.mkdir()
did = json.loads(subprocess.run([OLD, "identity"], env=ENV, capture_output=True, check=True).stdout)["did"]
subprocess.run([OLD, "init", str(base.root / "deployment"), "--creator-key", did, "--any-creator-limit", "9"], env=ENV, capture_output=True, check=True)
base.serve(OLD)
space = base.cf("create")["address"]
(base.root / "main.tsx").write_text(FIRST)
instance = base.done("instantiate", space, base.done("save", space, "main.tsx", "--lock", "main.lock")["lineage"])["instance"]
start = time.monotonic()
for n in range(0, LINES, 500): base.done("call", instance + "/fill", json.dumps({"from": n}))
base.stop()
print(f"== {LINES:,} lines by the release before in {time.monotonic() - start:.0f} s; numbers and entries {counts(base.root)}", flush=True)

def copy(name):
    shutil.copytree(base.root, WORK / name)
    site = Site(name)
    (site.root / "main.tsx").write_text(SECOND)
    return site

want = [f"seldom {n}" for n in range(0, LINES, 2500)]
def finish(site, program, name, interrupted):
    """Saves the source and compares what the search finds with `want`."""
    site.serve(program)
    if interrupted: print("   before the save again:", str(site.found())[:160], flush=True)
    start = time.monotonic(); reply = site.save()
    check(f"{name}: the save", reply.get("status") == "committed", reply)
    seen = site.found()
    print(f"   {name}: the save and the first search {(time.monotonic() - start) * 1000:.0f} ms", flush=True)
    check(f"{name}: finds the {len(want)} lines", seen == sorted(want), seen)
    site.done("call", instance + "/add", json.dumps({"text": "seldom new"}))
    more = sorted([*want, "seldom new"])
    seen = site.found(); check(f"{name}: finds one more line", seen == more, seen)
    site.stop(); site.serve(program)
    seen = site.found(); check(f"{name}: finds the same after another start", seen == more, seen)
    site.stop()
    return counts(site.root)

whole = {}
for program, name in ((OLD, "the release before"), (NEW, "the new release")):
    whole[name] = finish(copy("whole-" + ("old" if program == OLD else "new")), program, f"{name}, not interrupted", False)
    print(f"   numbers and entries at the end {whole[name]}", flush=True)
check("both releases store as many numbers and entries", len(set(whole.values())) == 1, whole)

for stage, part in ((0, "numbers"), (1, "entries")):
    half = copy(f"half-{part}")
    half.serve(NEW)
    file = max(half.root.rglob("space.sqlite"), key=lambda f: f.stat().st_size)
    ended = threading.Event()
    def build(): half.save(); half.found(); ended.set()
    threading.Thread(target=build, daemon=True).start()
    table = ("search_rows", "search_members")[stage]
    enough = LINES // 8 if stage == 0 else LINES // 2
    db = sqlite3.connect(f"file:{file}?mode=ro", uri=True, timeout=5)
    while not ended.is_set():
        try:
            if db.execute(f"SELECT count(*) FROM {table}").fetchone()[0] >= enough: break
        except sqlite3.OperationalError: pass
        time.sleep(0.001)
    half.kill(); db.close()
    ended.wait(60)
    left = counts(half.root)
    print(f"== Killed while it wrote the {part}: numbers and entries {left}", flush=True)
    check(f"the kill left only a part of the {part}", 0 < left[stage] < LINES and (stage == 1 or left[1] == 0), left)
    for program, name in ((OLD, "the release before"), (NEW, "the new release")):
        again = f"again-{part}-" + ("old" if program == OLD else "new")
        shutil.copytree(half.root, WORK / again)
        end = finish(Site(again), program, f"{name}, after a part of the {part}", True)
        check(f"{name}, after a part of the {part}: as many numbers and entries as without the kill", end == whole[name], (end, whole[name]))
print("FAILED:" if failed else "ALL OK", *failed, sep=" | ")
sys.exit(bool(failed))

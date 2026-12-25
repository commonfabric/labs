#!/usr/bin/env python3
"""removed_rows.py OLD NEW

A list has a reference to a removed row. OLD writes that store and cannot read
the list any more. NEW reads it, writes to it and starts again. OLD opens the
store afterwards. Ends with status 1 if a line starts with FAIL. With SEARCH=1
the pattern also searches that list, by a text of its own and by the title
behind the optional reference.
"""
import atexit, json, os, re, socket, subprocess, sys, tempfile, threading
from pathlib import Path

OLD, NEW = (str(Path(p).resolve()) for p in sys.argv[1:3])
WORK = Path(tempfile.mkdtemp(prefix="removed-"))
SEED = {"CF_SEED": "01" * 32}
SOURCE = '''import { type Default, handler, pattern, type PatternState } from "@commonfabric/pattern-language";
interface Task { title: string }
interface Link { task: Task; also?: Task; note: string }
interface State { tasks: Default<Task[], []>; links: Default<Link[], []> }
const add = handler<{ title: string }, State>(({ title }, s) => { s.tasks.push({ title }); });
const link = handler<{ task: Task; note: string }, State>(({ task, note }, s) => { s.links.push({ task, note, also: task }); });
const remove = handler<{ task: Task }, State>(({ task }, s) => { s.tasks.remove(task); });
const label = handler<{ note: string }, State>(({ note }, s) => { for (const l of s.links) l.note = note + " " + l.note; });
export default pattern((s: PatternState<State>) => ({
  tasks: s.tasks.map((t) => t.title), rows: s.tasks,
  notes: s.links.map((l) => l.note),
  also: s.links.map((l) => l.also?.title ?? "none"),
  add: add(s), link: link(s), remove: remove(s), label: label(s),
}));'''
SEARCH = os.environ.get("SEARCH") == "1"
if SEARCH:
    SOURCE = SOURCE.replace("pattern, type PatternState }", "pattern, type PatternState, searchText }").replace(
        "  add: add(s),", """  byNote: searchText(s.links, "second", { fields: (l) => [l.note] }).map((h) => h.row.note),
  byTitle: searchText(s.links, "bread", { fields: (l) => [l.also?.title ?? "none"] }).map((h) => h.row.note),
  gone: searchText(s.links, "milk", { fields: (l) => [l.also?.title ?? "none"] }).map((h) => h.row.note),
  add: add(s),""")
failed = []

def check(name, ok, detail=""):
    print("ok  " if ok else "FAIL", name, "" if ok else str(detail)[:900], flush=True)
    if not ok: failed.append(name)

def run(program, *args, env=None):
    out = subprocess.run([program, *args], env={**os.environ, **SEED, **(env or {})}, cwd=WORK, stdin=subprocess.DEVNULL, capture_output=True, text=True, timeout=120)
    lines = [l for l in out.stdout.splitlines() if l.startswith("{")]
    try: return json.loads(out.stdout)
    except ValueError: return json.loads(lines[-1]) if lines else {"failed": (out.stdout + out.stderr)[-600:]}

with socket.socket() as free: free.bind(("127.0.0.1", 0)); PORT = free.getsockname()[1]

class Server:
    def __init__(self, program):
        self.program = program
        self.process = subprocess.Popen([program, "serve", str(WORK / "deployment")], env={**os.environ, "CF_LISTEN": f"127.0.0.1:{PORT}"}, stderr=subprocess.PIPE, text=True)
        atexit.register(self.process.kill)
        while "listening on" not in (line := self.process.stderr.readline()):
            if not line: raise SystemExit("FAIL the server ended")
        threading.Thread(target=lambda: [print("   |", l.rstrip()[:240]) for l in self.process.stderr], daemon=True).start()
    def cf(self, *args): return run(self.program, *args, env={"CF_SERVER": f"ws://127.0.0.1:{PORT}", "CF_JOURNAL": str(WORK / "journal")})
    def call(self, verb, **argument): return self.cf("call", f"{instance}/{verb}", json.dumps(argument))
    def read(self, view): return self.cf("read", f"{instance}/{view}")
    def stop(self): self.process.kill(); self.process.wait()

def values(reply):
    """The values of a list that a read returned, or nothing if it was refused."""
    if "edits" not in reply: return None
    order, fields = [], {}
    for edit in reply["edits"]:
        if edit["op"] == "place": order.insert(edit["at"], edit["address"])
        elif edit["op"] == "update": fields.setdefault(edit["address"], {}).update(edit["fields"])
    first = lambda row: next(iter(fields.get(row, {}).values()), None)
    return [first(row) for row in order]

committed = lambda reply: reply.get("status") == "committed"
did = run(OLD, "identity")["did"]
run(OLD, "init", str(WORK / "deployment"), "--creator-key", did, "--any-creator-limit", "3")
server = Server(OLD)
space = server.cf("create")["address"]
(WORK / "main.tsx").write_text(SOURCE)
lineage = server.cf("save", space, "main.tsx", "--lock", "main.lock")["lineage"]
instance = server.cf("instantiate", space, lineage)["instance"]
print("== the older program writes the store")
for title in ("milk", "bread"): check(f"add {title}", committed(r := server.call("add", title=title)), r)
tasks = values(server.read("rows"))[0]
check("two tasks have addresses", len(tasks) == 2, server.read("rows"))
for note, task in zip(("first", "second"), tasks): check(f"link {note}", committed(r := server.call("link", task=task, note=note)), r)
before = {view: server.read(view) for view in ("notes", "also")}
if SEARCH:
    for view, want in (("byNote", ["second"]), ("byTitle", ["second"]), ("gone", ["first"])):
        got = server.read(view); check(f"before the removal: the search {view}", values(got) == want, values(got) or got)
print("   before the removal:", {view: values(reply) for view, reply in before.items()})
check("remove the first task", committed(r := server.call("remove", task=tasks[0])), r)
broken = server.read("notes")
check("the older program cannot read the list any more", values(broken) != ["first", "second"], broken)
server.stop()

def look(name, notes, also):
    got = server.read("notes"); check(f"{name}: the notes", values(got) == notes, values(got) or got)
    got = server.read("also"); check(f"{name}: the optional references", values(got) == also, values(got) or got)
    if not SEARCH: return
    for view, want in (("byNote", notes[1:]), ("byTitle", notes[1:]), ("gone", [])):
        got = server.read(view); check(f"{name}: the search {view}", values(got) == want, values(got) or got)

print("== the newer program opens it")
server = Server(NEW)
look("at the first start", ["first", "second"], ["none", "bread"])
check("add a task", committed(r := server.call("add", title="salt")), r)
check("edit both links", committed(r := server.call("label", note="new")), r)
look("after an edit", ["new first", "new second"], ["none", "bread"])
server.stop(); server = Server(NEW)
look("after a restart", ["new first", "new second"], ["none", "bread"])
server.stop()

print("== the older program opens it again")
server = Server(OLD)
got = server.read("tasks"); check("the tasks", values(got) == ["bread", "salt"], got)
check("add a task", committed(r := server.call("add", title="oil")), r)
server.stop(); server = Server(NEW)
look("the newer program after that", ["new first", "new second"], ["none", "bread"])
got = server.read("tasks"); check("the tasks", values(got) == ["bread", "salt", "oil"], got)
server.stop()
print("FAILED:" if failed else "ALL OK", *failed)
sys.exit(bool(failed))

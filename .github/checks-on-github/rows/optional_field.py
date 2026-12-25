#!/usr/bin/env python3
"""optional_field.py OLD NEW

A page has a list with two lines. A save in OLD adds a field with a default to
the lines, and a save in NEW makes the field optional. Then OLD opens the space
again. The list has to be read and written there, also after OLD has refused an
undo, a branch or a recovery from before the first save. A second space has no
save in NEW, to compare with. Ends with status 1 if a line starts with FAIL.
"""
import atexit, json, os, socket, subprocess, sys, tempfile, threading
from pathlib import Path

OLD, NEW = (str(Path(p).resolve()) for p in sys.argv[1:3])
ROOT = Path(tempfile.mkdtemp(prefix="optional-field-")) / "d"
SEED = {k: v for k, v in os.environ.items() if not k.startswith("CF_")} | {"CF_SEED": "01" * 32}
PAGE = '''import {handler,pattern,type Default,type PatternState,UI} from "@commonfabric/pattern-language";
interface Line {text:string FIELD}
type State = {lines:Line[]};
const add = handler<void,State>((_,s)=>{ s.lines.push({text:"added"}); });
const change = handler<void,State>((_,s)=>{ for (const line of s.lines) line.text = line.text + "!"; });
export const Page = pattern((s:PatternState<State>)=>({
    add:add(s), change:change(s), lines:s.lines.map(line=>({text:line.text SHOWN})), [UI]: <main>page</main>
}));
'''
def source(space, field, shown=""):
    path = ROOT / f"{space}.tsx"
    path.write_text(PAGE.replace("FIELD", field).replace("SHOWN", shown))
    return str(path)

failed = []

def check(name, ok, detail=""):
    print("ok  " if ok else "FAIL", name, "" if ok else str(detail)[:900], flush=True)
    if not ok: failed.append(name)

def cf(*args):
    env = {**SEED, "CF_SERVER": address, "CF_DEPLOYMENT": deployment, "CF_JOURNAL": str(ROOT / "journal")}
    try:
        out = subprocess.run([program, *args], env=env, cwd=ROOT, stdin=subprocess.DEVNULL, capture_output=True, text=True, timeout=90)
    except subprocess.TimeoutExpired:
        return {"failed": "no answer within 90 s"}
    try: return json.loads(out.stdout)
    except ValueError: return {"failed": (out.stdout + out.stderr)[-600:]}

def done(*args):
    reply = cf(*args)
    check(" ".join(a.rsplit("/", 1)[-1][-24:] for a in args[:3]), reply.get("status") == "committed", reply)
    return reply

def serve(which):
    global program, address
    program = which
    process = subprocess.Popen([program, "serve", str(ROOT)], env={**SEED, "CF_LISTEN": f"127.0.0.1:{port}"}, stderr=subprocess.PIPE, text=True)
    atexit.register(process.kill)
    for line in process.stderr:
        print("   |", line.rstrip()[:240])
        if "listening on " in line:
            address = "ws://" + line.split("listening on ")[1].strip()
            threading.Thread(target=lambda: [print("   |", l.rstrip()[:240]) for l in process.stderr], daemon=True).start()
            return process
    raise SystemExit("FAIL the server ended")

def stop(process): process.terminate(); process.wait()

did = json.loads(subprocess.run([OLD, "identity"], env=SEED, capture_output=True, check=True).stdout)["did"]
deployment = json.loads(subprocess.run([OLD, "init", str(ROOT), "--creator-key", did, "--any-creator-limit", "3"], env=SEED, capture_output=True, check=True).stdout)["deployment"]
with socket.socket() as free: free.bind(("127.0.0.1", 0)); port = free.getsockname()[1]
def short(reply):
    return {k: reply[k] for k in ("status", "class", "reason", "failed") if k in reply}

def lines(page, *branch):
    reply = cf("read", page + "/lines", *branch)
    if "edits" not in reply: return reply
    return sorted(str(list(edit["fields"].values())) for edit in reply["edits"] if edit.get("fields"))

print("== The release before writes", flush=True)
server = serve(OLD)
spaces = {}
for name in ("optional", "compared"):
    space = cf("create")["address"]
    lineage = done("save", space, source(name, ""), "--lock", name + ".lock")["lineage"]
    page = done("instantiate", space, lineage)["instance"]
    first = done("call", page + "/add")
    done("save", space, source(name, '; note:Default<string,"none">', ", note:line.note"), "--lock", name + ".lock", "--update-lock")
    done("call", page + "/add")
    spaces[name] = (space, page, first)
stop(server)

print("== The new cf makes the field optional", flush=True)
server = serve(NEW)
space, page, _ = spaces["optional"]
done("save", space, source("optional", "; note?:string", ', note:line.note ?? "absent"'), "--lock", "optional.lock", "--update-lock")
done("call", page + "/add")
expected = {name: lines(page) for name, (_, page, _) in spaces.items()}
print("   Lines:", expected, flush=True)
stop(server)

print("== The release before goes on", flush=True)
server = serve(OLD)
for name, (space, page, first) in spaces.items():
    def usable(when):
        before = lines(page)
        check(f"{name}: the lines can be read {when}", isinstance(before, list), before)
        done("call", page + "/add")
        after = lines(page)
        check(f"{name}: a line can be added {when}", isinstance(after, list) and isinstance(before, list) and len(after) == len(before) + 1, after)
    check(f"{name}: the lines are the same", lines(page) == expected[name], lines(page))
    usable("after the way back")
    done("call", page + "/change")
    batch = str(first["position"])
    print("   undo:", short(cf("undo", space, first["client_event_id"])), flush=True)
    usable("after the undo")
    made = cf("branch", space, batch)
    print("   branch:", short(made), flush=True)
    number = str(made.get("branch", 1))
    print("   its lines:", str(lines(page, "--branch", number))[:400], flush=True)
    print("   a write on it:", short(cf("call", page + "/add", "--branch", number)), flush=True)
    print("   its merge:", short(cf("merge", space, number)), flush=True)
    usable("after the branch")
    print("   recovery:", short(cf("recover", space, batch)), flush=True)
    usable("after the recovery")
stop(server)
server = serve(OLD)
for name, (space, page, _) in spaces.items():
    check(f"{name}: the lines can be read after another start", isinstance(lines(page), list), lines(page))
stop(server)
print("FAILED:" if failed else "ALL OK", *failed)
sys.exit(bool(failed))

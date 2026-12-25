#!/usr/bin/env python3
"""branch_refusal.py OLD NEW

A version that is saved on a branch declares one more field, and NEW refuses an
event of the branch that writes this field and records the refusal in the log
of the branch. Then OLD opens the space, as after going back to the release
before. It has to show the page on the main line and on the branch, list the
branches, take another event on the branch, and merge the branch. A second
branch of the same kind is merged by NEW, after OLD had the space open. What
the field has after each merge is printed. Ends with status 1 on a FAIL.
"""
import atexit, json, os, re, socket, subprocess, sys, tempfile, threading, time
from pathlib import Path

OLD, NEW = (str(Path(p).resolve()) for p in sys.argv[1:3])
ROOT = Path(tempfile.mkdtemp(prefix="branch-refusal-")) / "d"
SEED = {k: v for k, v in os.environ.items() if not k.startswith("CF_")} | {"CF_SEED": "01" * 32}
failed = []

def check(name, ok, detail=""):
    print("ok  " if ok else "FAIL", name, "" if ok else str(detail)[:700], flush=True)
    if not ok: failed.append(name)

def cf(*args):
    env = {**SEED, "CF_SERVER": address, "CF_DEPLOYMENT": deployment, "CF_JOURNAL": str(ROOT / "journal")}
    try:
        out = subprocess.run([program, *args], env=env, cwd=ROOT, stdin=subprocess.DEVNULL, capture_output=True, text=True, timeout=90)
    except subprocess.TimeoutExpired:
        return {"failed": "no answer within 90 s"}
    try: return json.loads(out.stdout)
    except ValueError: return {"failed": (out.stdout + out.stderr)[-600:]}

def short(reply): return {k: reply[k] for k in ("status", "class", "detail", "failed") if k in reply}

def done(*args):
    reply = cf(*args)
    if reply.get("status") != "committed": check(" ".join(a[-30:] for a in args[:3]), False, reply)
    return reply

def serve(which):
    global program, address
    program = which
    process = subprocess.Popen([program, "serve", str(ROOT)], env={**SEED, "CF_LISTEN": f"127.0.0.1:{port}"}, stderr=subprocess.PIPE, text=True)
    atexit.register(process.kill)
    for line in process.stderr:
        if "listening on " in line:
            address = "ws://" + line.split("listening on ")[1].strip()
            threading.Thread(target=lambda: [print("   |", l.rstrip()[:240], flush=True) for l in process.stderr], daemon=True).start()
            return process
    raise SystemExit("FAIL the server ended")

def stop(process): process.terminate(); process.wait()

def values(view):
    reply = cf("read", view)
    if "edits" not in reply: return short(reply) or reply
    return [v for edit in reply["edits"] for v in edit.get("fields", {}).values()]

ROOT_PAGE = '''import {pattern,type PatternState,UI} from "@commonfabric/pattern-language";
export default pattern((s:PatternState<{title:string}>)=>({title:s.title, [UI]: <h1>{s.title}</h1>}));
'''
PAGE = '''import {handler,pattern,type Default,type PatternState,UI} from "@commonfabric/pattern-language";
type State = {/*field*/before:Default<number,0>; count:Default<number,0>};
const add = handler<void,State>((_,s)=>{ s.count = s.count + 1; });
/*verb*/
export default pattern((s:PatternState<State>)=>({ /*exports*/add:add(s), count:s.count, before:s.before, [UI]: <p>{s.count}{s.before}</p> }));
'''
NEXT = (PAGE.replace("/*field*/", "level:Default<number,0>; ")
    .replace("/*verb*/", "const raise = handler<void,State>((_,s)=>{ s.level = s.level + 7; });")
    .replace("/*exports*/", "raise:raise(s), level:s.level, "))

def on(branch): return ["--branch", str(branch)]

def count(wanted, when, *more):
    reply = cf("read", page + "/count", *more)
    seen = [v for edit in reply.get("edits", []) for v in edit.get("fields", {}).values()]
    check(f"the count is {wanted} {when}", seen == [wanted], seen or reply)

def rest(when):
    shown = values(root + "/title")
    check(f"the space answers {when}", "Root" in str(shown), shown)

def branch_with_refusal(name):
    """A branch whose log holds a refused event and then a stored one."""
    branch = done("branch", space, str(position)).get("branch")
    files["page"].write_text(NEXT)
    lock = ROOT / f"{name}.lock"
    lock.write_bytes((ROOT / "page.lock").read_bytes())
    done("save", space, str(files["page"]), *on(branch), "--revision", "1", "--lock", str(lock), "--update-lock")
    for turn in ("first", "second"):
        reply = cf("call", page + "/raise", *on(branch))
        check(f"{name}: the {turn} write of the new field is refused as unavailable", reply.get("class") == "unavailable", short(reply) or reply)
        rest("after the refusal")
    done("call", page + "/add", *on(branch))
    count(1, f"on {name}", *on(branch))
    return branch

did = json.loads(subprocess.run([OLD, "identity"], env=SEED, capture_output=True, check=True).stdout)["did"]
deployment = json.loads(subprocess.run([OLD, "init", str(ROOT), "--creator-key", did, "--any-creator-limit", "9"], env=SEED, capture_output=True, check=True).stdout)["deployment"]
with socket.socket() as free: free.bind(("127.0.0.1", 0)); port = free.getsockname()[1]

print("== The new release writes", flush=True)
server = serve(NEW)
files = {}
for name, text in (("root", ROOT_PAGE), ("page", PAGE)):
    files[name] = ROOT / name / "main.tsx"
    files[name].parent.mkdir(); files[name].write_text(text)
# The genesis of a space names the lineage of its root, so a first space gives the lock.
save = ["save", "", str(files["root"]), "--first", "--lock", str(ROOT / "root.lock")]
save[1] = cf("create")["address"]
lineage = done(*save)["lineage"]
space = save[1] = cf("create", "--root", lineage)["address"]
done(*save)
root = done("instantiate", space, lineage, "--bindings", '{"title":"Root"}', "--root")["instance"]
made = done("instantiate", space, done("save", space, str(files["page"]), "--first", "--lock", str(ROOT / "page.lock"))["lineage"])
page, position = made["instance"], made["position"]
first, second = branch_with_refusal("branch-1"), branch_with_refusal("branch-2")
count(0, "on the main line")
stop(server)

print("== The release before opens the space", flush=True)
server = serve(OLD)
rest("after the way back")
count(0, "on the main line")
for branch in (first, second): count(1, f"on branch {branch}", *on(branch))
print("   branches:", str(cf("branches", space))[:900], flush=True)
done("call", page + "/add", *on(first))
count(2, "on the first branch after another event", *on(first))
rest("before the merge")
print("   merge:", str(done("merge", space, str(first)))[:900], flush=True)
rest("after the merge")
count(2, "on the main line after the merge")
print("   the new field after the merge:", values(page + "/level"), flush=True)
stop(server)
server = serve(OLD)
rest("after another start")
count(2, "on the main line after another start")
stop(server)

print("== The new release opens it again", flush=True)
server = serve(NEW)
rest("with the new release")
count(2, "on the main line")
count(1, "on the second branch", *on(second))
print("   merge of the second branch:", str(cf("merge", space, str(second)))[:900], flush=True)
rest("after the second merge")
print("   the count, the new field:", values(page + "/count"), values(page + "/level"), flush=True)
stop(server)
print("FAILED:" if failed else "ALL OK", *failed)
sys.exit(bool(failed))

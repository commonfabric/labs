#!/usr/bin/env python3
"""way_back_beside_a_wish.py OLD NEW

A page has a required wish beside a stored text. NEW lets its handler write the
text, so the page's row has a label and no value for the wish. Then OLD opens
the space, as after going back to the release before. It has to show the page
with the text that NEW stored, and the space has to answer further requests.
What OLD does at the next write is printed; on releases without the repair the
write closes the space for a moment and stores nothing. Last, NEW opens the
space again and writes. Ends with status 1 on a FAIL.
"""
import atexit, json, os, re, socket, subprocess, sys, tempfile, threading, time
from pathlib import Path

OLD, NEW = (str(Path(p).resolve()) for p in sys.argv[1:3])
ROOT = Path(tempfile.mkdtemp(prefix="beside-a-wish-")) / "d"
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

def pieces(value):
    """The addresses of the cards in a reply."""
    if isinstance(value, dict):
        if isinstance(value.get("piece"), str): yield value["piece"]
        value = list(value.values())
    if isinstance(value, list):
        for item in value: yield from pieces(item)

ROOT_PAGE = '''import {pattern,type PatternState,UI} from "@commonfabric/pattern-language";
export default pattern((s:PatternState<{title:string}>)=>({title:s.title, [UI]: <h1>{s.title}</h1>}));
'''
PAGE = '''import {handler,pattern,type Default,type PatternState,type Wish,UI} from "@commonfabric/pattern-language";
type State = {title:Wish<string,"space","title">; seen:Default<string,"nothing">};
const note = handler<{},Pick<State,"seen">>((_,s)=>{ s.seen = s.seen + "!"; });
export default pattern((s:PatternState<State>)=>({ note:note(s), seen:s.seen, shown:`${s.title} ${s.seen}`, [UI]: <p>{`${s.title} ${s.seen}`}</p> }));
'''

def shows(text, when):
    seen = values(page + "/seen")
    check(f"the page has {text!r} {when}", text == "".join(seen) if isinstance(seen, list) else False, seen)
    print("   with the wish:", values(page + "/shown"), flush=True)

def rest(when):
    shown = values(root + "/title")
    check(f"the space answers {when}", "Root" in str(shown), shown)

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
page = done("instantiate", space, done("save", space, str(files["page"]), "--first", "--lock", str(ROOT / "page.lock"))["lineage"])["instance"]
shows("nothing", "before a write")
done("call", page + "/note")
shows("nothing!", "after a write")
stop(server)

print("== The release before opens the space", flush=True)
server = serve(OLD)
shows("nothing!", "after the way back")
rest("after the way back")
print("   a write:", short(cf("call", page + "/note")), flush=True)
print("   the page then:", values(page + "/seen"), flush=True)
rest("after that write")
stop(server)
server = serve(OLD)
rest("after another start")
stop(server)

print("== The new release opens it again", flush=True)
server = serve(NEW)
before = str(values(page + "/seen"))
check("the page still shows its text", "nothing!" in before, before)
done("call", page + "/note")
after = str(values(page + "/seen"))
check("the page stores a further write", after.count("!") == before.count("!") + 1, after)
stop(server)
print("FAILED:" if failed else "ALL OK", *failed)
sys.exit(bool(failed))

#!/usr/bin/env python3
"""older_card.py OLD NEW

A page that OLD serves makes a card with a list of its own. A save adds a field
with a default to the lines of the list, and then the card adds a line, which
can close the space. NEW opens the space without another save, and the card has
to add a line. Ends with status 1 if a line starts with FAIL.
"""
import atexit, json, os, socket, subprocess, sys, tempfile, threading
from pathlib import Path

OLD, NEW = (str(Path(p).resolve()) for p in sys.argv[1:3])
ROOT = Path(tempfile.mkdtemp(prefix="older-card-")) / "d"
SEED = {k: v for k, v in os.environ.items() if not k.startswith("CF_")} | {"CF_SEED": "01" * 32}
PAGE = '''import {handler,pattern,type Default,type InstanceRef,type JSX,type PatternState,type Verb,UI} from "@commonfabric/pattern-language";
interface Bare {}
interface Line {text:string; rank:number FIELD}
interface Shown { add:Verb<void>; change:Verb<void>; turns:number; lines:{text:string; rank:number}[]; whole:Line[]; [UI]:JSX.Element }
type CardInput = {lines:Line[]; turns:Default<number,0>};
const add = handler<void,CardInput>((_,s)=>{ s.lines.push({text:"added", rank:5}); });
const change = handler<void,CardInput>((_,s)=>{
    s.turns = s.turns + 1;
    for (const line of s.lines) if (line.text === "first") line.rank = line.rank + 1;
});
export const Card = pattern<CardInput,Shown>((s:PatternState<CardInput>)=>({
    add:add(s), change:change(s), turns:s.turns, lines:s.lines.map(line=>({text:line.text, rank:line.rank})), whole:s.lines, [UI]: <p>card</p>
}));
type State = {lines:Line[]; cards:Default<{piece:InstanceRef<Bare>}[],[]>};
const keep = handler<void,State>((_,s)=>{
    const piece:InstanceRef<Bare> = Card({lines:[{text:"first", rank:7}]});
    s.cards.push({piece});
});
const lend = handler<void,State>((_,s)=>{
    const piece:InstanceRef<Bare> = Card({lines:s.lines});
    s.cards.push({piece});
});
export const Page = pattern((s:PatternState<State>)=>({
    keep:keep(s), lend:lend(s), found:s.lines.map(line=>({text:line.text})), [UI]: <main>page</main>
}));
'''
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

def lines():
    """The lines of the card as (text, rank), or the reply of a refused read."""
    reply = cf("read", card + "/lines")
    if "edits" not in reply: return reply
    fields = (value for edit in reply["edits"] for value in edit.get("fields", {}).values())
    return [(line["1"], line["0"]) for line in fields]

def kept(when):
    """The line that the release before stored is there, with its value."""
    shown = lines()
    check(f"the first line can be read {when}", isinstance(shown, list), shown)
    if isinstance(shown, list): check(f"the first line has its rank {when}", shown.count(("first", 7)) == 1, f"DATA LOST: {shown}")
    return shown if isinstance(shown, list) else []

did = json.loads(subprocess.run([OLD, "identity"], env=SEED, capture_output=True, check=True).stdout)["did"]
deployment = json.loads(subprocess.run([OLD, "init", str(ROOT), "--creator-key", did, "--any-creator-limit", "3"], env=SEED, capture_output=True, check=True).stdout)["deployment"]
with socket.socket() as free: free.bind(("127.0.0.1", 0)); port = free.getsockname()[1]
source = ROOT / "main.tsx"
print("== The release before writes", flush=True)
server = serve(OLD)
space = cf("create")["address"]
source.write_text(PAGE.replace("FIELD", ""))
lineage = done("save", space, str(source), "--lock", "page.lock")["lineage"]
page = done("instantiate", space, lineage)["instance"]
def instances():
    return {edit["address"] for edit in cf("instances", space).get("edits", []) if edit["op"] == "update"}
before = instances()
done("call", page + "/keep")
made = instances() - before - {page}
check("the page made one card", len(made) == 1, (made, cf("instances", space)))
if failed: sys.exit(1)
card = made.pop()
kept("before the save")
source.write_text(PAGE.replace("FIELD", '; color:Default<string,"red">'))
done("save", space, str(source), "--lock", "page.lock", "--update-lock")
print("   The card after the save, in the release before:", lines(), flush=True)
print("   The release before adds a line:", str(cf("call", card + "/add"))[:400], flush=True)
stop(server)

print("== The new cf goes on", flush=True)
server = serve(NEW)
count = kept("in the new cf").count(("added", 5))
done("call", card + "/add")
check("the card has one more line", kept("after another line").count(("added", 5)) == count + 1)
stop(server)
server = serve(NEW)
check("the added line is there after another start", kept("after another start").count(("added", 5)) == count + 1)
stop(server)
print("FAILED:" if failed else "ALL OK", *failed)
sys.exit(bool(failed))

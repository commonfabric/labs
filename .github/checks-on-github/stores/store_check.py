"""Two `cf` programs use the same deployment folder one after the other.

    python3 store_check.py homes   OLD NEW DIR            #11186
    python3 store_check.py reasons OLD NEW DIR            #11208
    python3 store_check.py scans   NEW NEW DIR [WRITES]   #11186, a measurement

OLD is the `cf` of an earlier release and NEW the `cf` of the pull request. DIR
is created. The script makes new keys, and its servers listen on 127.0.0.1. It
ends with 0 if everything holds. It needs the standard library, and `reasons`
also needs `deno` and the file grant.ts beside this one.

homes    OLD makes a home and a shared space with a rule that reads the home.
         NEW takes over the folder. While the home cannot be opened, the rule
         waits, also over a restart. Then OLD takes over the folder with the
         waiting rule, and after it NEW again.
reasons  NEW writes refusals into a space of OLD. OLD then opens that space.
scans    Changes a space many times while the home cannot be opened, and
         measures what waits and how long the server needs afterwards.
"""
import json, os, pathlib, shutil, signal, socket, sqlite3, subprocess, sys, time

mode, old, new = sys.argv[1], *map(os.path.abspath, sys.argv[2:4])
base = pathlib.Path(sys.argv[4]).resolve()
writes = int(sys.argv[5]) if len(sys.argv) > 5 else 1000
assert not base.exists(), "give a new directory"
(base / "user").mkdir(parents=True)
with socket.socket() as s:
    s.bind(("127.0.0.1", 0)); port = s.getsockname()[1]
site, spaces = base / "site", base / "site/data/spaces/data"
faults, server, runs, journals = [], None, 0, 0

HOME = '''import {pattern, handler, type PatternState} from "@commonfabric/pattern-language";
type State = {alias?:string};
const name = handler<{text:string},State>(({text},s)=>{s.alias=text;});
export default pattern((s:PatternState<State>)=>({name:name(s), alias:s.alias}));
'''
RECORD = '''import {pattern, handler, once, type PatternState, type Default, type PerUser,
    type Wish} from "@commonfabric/pattern-language";
type State = {alias?:Wish<string,"home","alias">; topic:Default<string,"">;
    kept:Default<{text:string}[],[]>};
const write = handler<{text:string},State>(({text},s)=>{s.topic=text;});
const sign = handler<{text:string},State>(({text},s)=>{
    s.kept.push({text:`${text} by ${s.alias ?? "nobody"}`});
});
const keep = handler<{text:string},State>(({text},s)=>{s.kept.push({text});});
export default pattern((s:PatternState<State>)=>({
    write:write(s), sign:sign(s), keep:keep(s), kept:s.kept.map(k=>k.text),
    signed:once<boolean>(sign(s), s.topic ? {text:s.topic} : undefined, s.topic).pending,
    marked:once<PerUser<boolean>>(keep(s), s.topic
        ? {text:`${s.topic} for ${s.alias ?? "nobody"}`} : undefined, s.topic).pending
}));
'''
SIGNED = '    signed:once<boolean>(sign(s), s.topic ? {text:s.topic} : undefined, s.topic).pending,\n'
assert SIGNED in RECORD
SHOPS = '''import {pattern, handler, UI, type PatternState, type Default, type InstanceRef,
    type RequiresOwner} from "@commonfabric/pattern-language";
type ShopState = {name:string};
export const Shop = pattern((s:PatternState<ShopState>)=>({name:s.name, [UI]:<h2>{s.name}</h2>}));
type ShopRef = InstanceRef<{name:string}>;
type State = {kept:Default<{text:string}[],[]>; shops:Default<{shop:ShopRef}[],[]>};
const write = handler<{text:string},State>(({text},s)=>{s.kept.push({text});});
const clear = handler<RequiresOwner<{text:string}>,State>(({text},s)=>{s.kept.push({text});});
const open = handler<{name:string},State>(({name},s)=>{
    const shop:ShopRef = Shop({name});
    s.shops.push({shop});
});
export default pattern((s:PatternState<State>)=>({write:write(s), clear:clear(s),
    open:open(s), kept:s.kept.map(k=>k.text), shops:s.shops.map(r=>r.shop.name)}));
'''
# A later version of the same pattern, whose shops have one more field.
SHOPS_2 = SHOPS.replace("{name:string};\nexport", "{name:string; stars:Default<number,5>};\nexport")
assert SHOPS_2 != SHOPS

def say(*words): print(*words, flush=True)

def expect(what, ok, seen=""):
    say("   ok   " if ok else "   FAULT", what, "" if ok else str(seen)[:600])
    if not ok: faults.append(what)
    return ok

def environment(journal):
    return {"HOME": str(base / "user"), "PATH": os.environ["PATH"], "CF_JOURNAL": str(base / journal)}

def source(name, text):
    folder = base / "src" / name; folder.mkdir(parents=True)
    (folder / "main.tsx").write_text(text)
    return folder / "main.tsx"

def parse(text):
    for line in reversed(text.strip().splitlines()):
        try: reply = json.loads(line)
        except ValueError: continue
        if isinstance(reply, dict): return reply
    return {"raw": text[-600:]}

def cf(program, *args, key="owner", journal="journal", timeout=120):
    """Runs one command. Returns its reply and its exit code."""
    command = [program, "--server", f"ws://127.0.0.1:{port}", "--key", str(base / f"{key}.key"), *map(str, args)]
    r = subprocess.run(command, env=environment(journal), cwd=base, capture_output=True, text=True, timeout=timeout)
    reply = parse(r.stdout)
    return (reply if len(reply) > 1 else {**reply, "error": r.stderr[-600:]}), r.returncode

def grant(space, subject, role):
    """Gives a role as the owner. Returns what went wrong, and the exit code."""
    here = pathlib.Path(__file__).resolve().parent
    r = subprocess.run(["deno", "run", "-A", here / "grant.ts", f"http://127.0.0.1:{port}", site,
                        base / "owner.key", space, subject, role],
                       cwd=here, capture_output=True, text=True, timeout=120)
    return r.stderr[-600:], r.returncode

def made(field, program, *args):
    """Runs a command that has to work, and returns a field of its reply."""
    reply, code = cf(program, *args)
    if code or field not in reply: raise SystemExit(f"{' '.join(map(str, args))}: {json.dumps(reply)[:2000]}")
    return reply[field]

def fresh(program, *args, **options):
    """Runs a command whose journal is empty, so that nothing is answered from it."""
    global journals
    journals += 1
    (base / f"journal-{journals}").mkdir(mode=0o700)
    return cf(program, *args, journal=f"journal-{journals}", **options)

def start(program, name):
    global server, runs
    runs += 1
    log = base / f"{runs}.log"
    say(f"== {runs}. {name}")
    server = subprocess.Popen([program, "serve", site], cwd=base, env=environment("journal"),
                              stdout=log.open("w"), stderr=subprocess.STDOUT)
    for _ in range(1200):
        if "listening on" in log.read_text(): return
        if server.poll() is not None: break
        time.sleep(0.1)
    raise SystemExit(f"the server does not listen: {log.read_text()[-2000:]}")

def stop():
    server.send_signal(signal.SIGINT); server.wait(60)
    lines = [l for l in (base / f"{runs}.log").read_text().splitlines() if "listening on" not in l]
    for line in dict.fromkeys(lines[-6:]): say("   log:", line[:300])

def files(): return set(spaces.glob("*/*/*/space.sqlite"))

def place(program, text, name):
    """A new space with an instance of a pattern. Returns both and its file."""
    before = files()
    space = made("address", program, "create")
    lock = ("--lock", base / f"{name}.lock")
    lineage = made("lineage", program, "save", "--first", space, source(name, text), *lock)
    instance = made("instance", program, "instantiate", space, lineage)
    return space, instance, (files() - before).pop()

def texts(program, address):
    reply, code = cf(program, "read", address, "--count", 1000)
    if code: return None, reply
    return [v for e in reply.get("edits", []) for v in (e.get("fields") or {}).values() if isinstance(v, str)], reply

def shows(program, address, wanted, seconds=90):
    until = time.time() + seconds
    while True:
        found, reply = texts(program, address)
        if found is not None and wanted in found: return expect(f"shows {wanted!r}", True)
        if time.time() > until: return expect(f"shows {wanted!r}", False, reply if found is None else found)
        time.sleep(0.5)

def write(program, instance, text):
    reply, code = cf(program, "call", f"{instance}/write", json.dumps({"text": text}))
    return expect(f"writes {text!r}", not code and reply.get("status") == "committed", reply)

def close(file): file.rename(file.with_suffix(".aside")); file.mkdir()

def repair(file): file.rmdir(); file.with_suffix(".aside").rename(file)

def scans(file):
    with sqlite3.connect(f"file:{file}?mode=ro", uri=True, timeout=30) as db:
        return db.execute("SELECT count(*), coalesce(sum(length(scan)), 0) FROM deferred_issue_scans").fetchone()

def cpu():
    """The processor time of the server, in seconds."""
    text = subprocess.run(["ps", "-o", "time=", "-p", str(server.pid)], capture_output=True, text=True).stdout.strip()
    days, _, rest = text.rpartition("-")
    total = 0.0
    for part in rest.split(":"): total = total * 60 + float(part)
    return total + 86400 * int(days or 0)

def identity(key):
    reply, code = cf(old, "identity", key=key)
    if "did" not in reply: raise SystemExit(f"identity: {reply}")
    return reply["did"]

def home(program):
    """Makes the person's home with the name Ada. Returns its file."""
    before = files()
    instance = made("instance", program, "home", "setup", source("home", HOME))
    named = cf(program, "call", instance + "/name", '{"text":"Ada"}')[0]
    expect("the home has a name", named.get("status") == "committed", named)
    return (files() - before).pop()

def homes():
    start(old, "OLD makes the spaces")
    ada = home(old)
    _, record, file = place(old, RECORD, "record")
    kept = record + "/kept"
    write(old, record, "one"); shows(old, kept, "one for Ada"); stop()

    start(new, "NEW opens them")
    shows(new, kept, "one for Ada"); write(new, record, "two"); shows(new, kept, "two for Ada"); stop()

    close(ada); start(new, "NEW, and the home cannot be opened")
    write(new, record, "three"); time.sleep(3)
    found, reply = texts(new, kept)
    expect("the space can be read", found is not None, reply)
    expect("nothing is signed without the home", not any("three" in t for t in found or []), found)
    expect("the rule waits", scans(file)[0] > 0, scans(file)); stop()

    start(new, "NEW starts again, and then the home is repaired")
    time.sleep(3); expect("the rule still waits", scans(file)[0] > 0, scans(file))
    repair(ada); shows(new, kept, "three for Ada"); shows(new, kept, "three by Ada")
    time.sleep(1); expect("nothing waits any more", scans(file)[0] == 0, scans(file)); stop()

    close(ada); start(new, "NEW, and the home is closed again")
    write(new, record, "four"); time.sleep(3)
    expect("the rule waits", scans(file)[0] > 0, scans(file)); stop()
    shutil.copytree(site, base / "waiting", symlinks=True)

    repair(ada); start(old, "OLD takes over the waiting rule, and the home is repaired")
    shows(old, kept, "three for Ada"); write(old, record, "five"); shows(old, kept, "five for Ada")
    say("        the waiting change was signed too:", "four for Ada" in (texts(old, kept)[0] or [])); stop()

    shutil.rmtree(site); (base / "waiting").rename(site)
    start(old, "OLD takes over the waiting rule, and the home is still closed")
    time.sleep(3); say("        it reads:", texts(old, kept)[0]); stop()
    repair(ada); start(old, "OLD, and the home is repaired")
    shows(old, kept, "three for Ada"); write(old, record, "seven"); shows(old, kept, "seven for Ada"); stop()

    start(new, "NEW again")
    shows(new, kept, "seven for Ada"); write(new, record, "eight"); shows(new, kept, "eight for Ada"); stop()

def answer(reply, code):
    text = json.dumps(reply)
    said = [w for w in ("role", "unsupported", "unavailable", "policy", "committed") if f'"{w}"' in text]
    return f"exit {code}, {' '.join(said)}"

def reasons():
    for name in ("writer", "reader"): cf(old, "keygen", base / f"{name}.key")
    did = {n: identity(n) for n in ("writer", "reader")}
    start(old, "OLD makes a space, and then a version with one more field")
    space, instance, _ = place(old, SHOPS, "shops")
    for name in did:
        reply, code = grant(space, did[name], name)
        expect(f"{name} has a role", not code, reply)
    first = cf(old, "call", instance + "/open", '{"name":"Fig"}', key="writer")[0]
    expect("the first version opens a shop", first.get("status") == "committed", first)
    lock = ("--lock", base / "shops.lock", "--update-lock")
    reply, code = cf(old, "save", space, source("shops-2", SHOPS_2), *lock)
    expect("the second version is saved", not code, reply)
    before = fresh(old, "call", instance + "/open", '{"name":"Lime"}', key="writer")
    say("        OLD answers the creation with", answer(*before)); stop()

    def refused(what, program, *args, wanted, **options):
        reply, code = fresh(program, *args, **options)
        expect(f"{what}: {answer(reply, code)}", wanted(json.dumps(reply), code), reply)
        return reply

    start(new, "NEW on that space")
    first = refused("a creation that the tables do not fit", new, "call", instance + "/open", '{"name":"Lime"}',
                    key="writer", wanted=lambda t, c: c and '"unsupported"' in t)
    event, target = first.get("client_event_id"), first.get("outcome_target")
    again = ("--event-id", event, "call", instance + "/open", '{"name":"Lime"}')
    policy = lambda t, c: c and '"policy"' in t
    role = lambda t, c: c and '"role"' in t
    refused("the same event again", new, *again, key="writer", wanted=policy)
    refused("its outcome", new, "outcome", event, "--space", space, "--target", target, key="writer", wanted=policy)
    refused("a writer uses an owner's verb", new, "call", instance + "/clear", '{"text":"x"}', key="writer", wanted=role)
    refused("a reader uses a writer's verb", new, "call", instance + "/write", '{"text":"x"}', key="reader", wanted=role)
    write(new, instance, "by the new one"); stop()

    start(old, "OLD on the space with those refusals")
    shows(old, instance + "/kept", "by the new one")
    refused("the refused event again", old, *again, key="writer", wanted=policy)
    refused("its outcome", old, "outcome", event, "--space", space, "--target", target, key="writer", wanted=policy)
    write(old, instance, "by the old one"); stop()

    start(new, "NEW again, with the client of OLD")
    shows(old, instance + "/kept", "by the old one")
    refused("a new word in an old client", old, "call", instance + "/open", '{"name":"Lime"}', key="writer", wanted=lambda t, c: c)
    refused("a writer uses an owner's verb", old, "call", instance + "/clear", '{"text":"x"}', key="writer", wanted=lambda t, c: c)
    write(old, instance, "by the old client"); stop()

def measure():
    for name, text in (("one event for each change", RECORD), ("no event of the creator", RECORD.replace(SIGNED, ""))):
        start(new, f"NEW, {name}")
        folder = name.replace(" ", "-")
        ada = homes_file[0] if homes_file else home(new)
        homes_file[:] = [ada]
        _, record, file = place(new, text, folder); kept = record + "/kept"
        write(new, record, "first"); shows(new, kept, "first for Ada"); stop()
        close(ada); start(new, f"{writes} changes while the home is closed")
        begun, bad = time.time(), 0
        for n in range(writes):
            reply, code = cf(new, "call", record + "/write", json.dumps({"text": f"n{n}"}))
            if code: bad += 1; last = reply
        expect("every change is written", not bad, (bad, bad and last))
        say(f"        {writes} changes in {time.time() - begun:.1f} s")
        time.sleep(5); count, size = scans(file); before = cpu(); time.sleep(60)
        say(f"        {count} waiting scans with {size} bytes; the server uses {cpu() - before:.2f} s of processor time in 60 s")
        begun = time.time(); found, reply = texts(new, kept)
        say(f"        one read takes {time.time() - begun:.2f} s, {len(found or [])} texts"); stop()
        begun = time.time(); start(new, "the server starts again, the home is still closed")
        found, reply = texts(new, kept)
        say(f"        the first read is answered {time.time() - begun:.2f} s after the start, {len(found or [])} texts")
        before, begun = cpu(), time.time(); repair(ada)
        while scans(file)[0] and time.time() - begun < 900: time.sleep(0.25)
        say(f"        {scans(file)[0]} scans are left {time.time() - begun:.1f} s after the repair, which used {cpu() - before:.1f} s of processor time")
        shows(new, kept, f"n{writes - 1} for Ada"); stop()

homes_file = []
for program in dict.fromkeys((old, new)):
    say(program, subprocess.run([program, "--version"], capture_output=True, text=True).stdout.strip())
cf(old, "keygen", base / "owner.key")
reply, code = cf(old, "init", site, "--creator-key", base / "owner.key", "--listen", f"127.0.0.1:{port}")
if code: raise SystemExit(f"init: {reply}")
try: {"homes": homes, "reasons": reasons, "scans": measure}[mode]()
finally:
    if server and server.poll() is None: server.kill()
say("== RESULT:", "no fault" if not faults else f"{len(faults)} faults")
for fault in faults: say("  -", fault)
sys.exit(bool(faults))

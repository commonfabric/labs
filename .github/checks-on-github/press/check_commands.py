"""Checks the second half of change 8.5 (#11150) against the release before it.

    python3 check_commands.py OLD NEW DIR

OLD is the `cf` of a release that contains #11219 (e9e0837d5d), NEW the `cf` of
#11150. DIR is created. `board.tsx` and `press-space.tar.gz` lie beside this file.
The archive is a space that a test of #11150 wrote, in which somebody pressed a
control. Its evidence is in the label of a text and in the plan.

1. OLD makes a space and reads the space with the press.
2. NEW goes on with both. A change that waits for a rule keeps its press in a new
   column of the queue.
3. OLD goes on with both, and takes that change out of the queue.
4. NEW goes on once more, with another waiting change.

Ends with 0 if all of this holds. Needs only the standard library.
"""
import json, os, pathlib, re, shutil, signal, socket, sqlite3, subprocess, sys, tarfile, time

old, new, base = os.path.abspath(sys.argv[1]), os.path.abspath(sys.argv[2]), pathlib.Path(sys.argv[3]).resolve()
here = pathlib.Path(__file__).resolve().parent
assert not base.exists(), "give a new directory"
base.mkdir(parents=True)
shutil.copy(here / "board.tsx", base)
with tarfile.open(here / "press-space.tar.gz") as archive:
    archive.extractall(base / "kept", filter="data")
with socket.socket() as s:
    s.bind(("127.0.0.1", 0)); port = s.getsockname()[1]
# The person who owns both spaces. The key is the one of the test.
(base / "owner").write_bytes(bytes([1] * 32)); (base / "owner").chmod(0o600)
(base / "home").mkdir()
env = {**os.environ, "HOME": str(base / "home"), "CF_KEY_FILE": str(base / "owner"),
       "CF_SERVER": f"ws://127.0.0.1:{port}", "CF_JOURNAL": str(base / "journal")}
faults, server, current = [], None, None

def expect(what, ok, seen=""):
    print("   ok   " if ok else "   FAULT", what, "" if ok else str(seen)[:800], flush=True)
    if not ok: faults.append(what)

def cf(*args):
    """Runs a command of the program whose server runs. Returns its reply and its exit code."""
    r = subprocess.run([current, *map(str, args)], env=env, cwd=base, capture_output=True, text=True, timeout=300)
    try: reply = json.loads(r.stdout.strip().splitlines()[-1])
    except (ValueError, IndexError): reply = {"raw": r.stdout[-600:], "error": r.stderr[-600:]}
    return reply, r.returncode

def start(binary, name):
    global server, current
    current, log = binary, base / f"{name}.log"
    print(f"== {name}", flush=True)
    server = subprocess.Popen([binary, "serve", "deployment", "--listen", f"127.0.0.1:{port}", "--compile-mode", "in-process"],
                              cwd=base, env=env, stdout=log.open("w"), stderr=subprocess.STDOUT)
    for _ in range(1200):
        if "listening on" in log.read_text(): return
        if server.poll() is not None: break
        time.sleep(0.1)
    raise SystemExit(f"{name} does not listen: {log.read_text()[-2000:]}")

def stop(name):
    server.send_signal(signal.SIGINT); server.wait(60)
    lines = [l for l in (base / f"{name}.log").read_text().splitlines() if "listening on" not in l]
    for line in sorted(set(lines))[:10]: print("   log:", line[:400])
    return lines

def rows(address, count=20):
    """The fields of the rows that a view shows, or None if the read is refused."""
    reply, code = cf("read", address, "--count", count)
    if code or "edits" not in reply: return None, reply
    return [e["fields"] for e in reply["edits"] if e.get("fields")], reply

def shows(what, address, wanted):
    end = time.time() + 60
    while True:
        found, reply = rows(address)
        text = json.dumps(found)
        if found is not None and all(w in text for w in wanted): return expect(what, True)
        if time.time() > end: return expect(what, False, reply if found is None else text)
        time.sleep(0.5)

def add(who, board, title):
    reply, code = cf("call", f"{board}/add", json.dumps({"title": title, "room": "red", "note": "n"}))
    expect(f"{who} writes {title!r}", not code and reply.get("status") == "committed", reply)

def queue():
    """A change of one kept space that waits for a rule of the other, with a press."""
    db = sqlite3.connect(spaces / "catalog.sqlite")
    writer = b"\x93\xdc\x00\x20" + b"\x07" * 32 + b"\xc0\xc0"
    db.execute("INSERT INTO rule_queue(consumer,source,generation,position,writer,presses) VALUES(?,?,0,1,?,?)",
               (*sorted(keepers), writer, b"\x91\xa2/7"))
    db.commit(); db.close()

def waiting():
    db = sqlite3.connect(spaces / "catalog.sqlite")
    found = db.execute("SELECT count(*) FROM rule_queue").fetchone()[0]
    db.close(); return found

def turn(who, binary, title, before):
    """One program goes on with both spaces, reads everything and writes."""
    name = f"{len(turns) + 1} {who}"; turns.append(name)
    start(binary, name)
    for view, address in kept.items():
        end = time.time() + 60
        while not (found := (reply := rows(address))[0]) and time.time() < end: time.sleep(1)
        expect(f"{who} reads {view!r} of the space with the press", bool(found), reply)
        seen.setdefault(view, found)
        expect(f"{view!r} has the values of the first time", found == seen[view], found)
    shows(f"{who} reads its own space", f"{board}/titles", before)
    add(who, board, title)
    shows(f"{who} reads what it wrote", f"{board}/titles", [*before, title])
    end = time.time() + 60
    while waiting() and time.time() < end: time.sleep(1)
    expect("no change waits any longer", not waiting(), waiting())
    lines = stop(name)
    expect("no space is closed", not any("fenced" in line for line in lines), lines)

current, turns, seen = old, [], {}
made, code = cf("init", "deployment", "--creator-key", "owner", "--listen", "127.0.0.1:0")
if code: raise SystemExit(f"init: {made}")
env["CF_DEPLOYMENT"] = made["deployment"]
start(old, "0 old makes a space")
space = cf("create")[0]["address"]
saved = cf("save", space, "board.tsx", "--first", "--lock", "board.lock")[0]
board = cf("instantiate", space, saved["lineage"])[0]["instance"]
add("old", board, "alpha one")
stop("0 old makes a space")

# The space of #11150 joins this deployment while no server runs.
spaces = base / "deployment/data/spaces"
for part in ("data", "records", "restore"):
    shutil.copytree(base / "kept/spaces" / part, spaces / part, dirs_exist_ok=True)
db = sqlite3.connect(spaces / "catalog.sqlite")
db.execute("ATTACH ? AS kept", [str(base / "kept/spaces/catalog.sqlite")])
for table in ("active", "charged", "creators"):
    db.execute(f"INSERT OR IGNORE INTO {table} SELECT * FROM kept.{table}")
keepers = {row[0] for row in db.execute("SELECT space_id FROM kept.active")}
db.commit(); db.close()
addresses = [re.sub(r"cf://[^/]+", f"cf://127.0.0.1:{port}", line) for line in (base / "kept/addresses").read_text().split()]
# `order` is the verb of the pressed control. The other addresses are views.
kept = {a.rsplit("/", 1)[1]: a for a in addresses if not a.endswith("/order")}
assert kept.keys() == {"baked", "run", "requests"} and len(keepers) == 2, (kept, keepers)

turn("old", old, "alpha two", ["alpha one"])
turn("new", new, "alpha three", ["alpha one", "alpha two"])
queue()
expect("a change with a press waits", waiting() == 1, waiting())
turn("old", old, "alpha four", ["alpha one", "alpha two", "alpha three"])
queue()
turn("new", new, "alpha five", ["alpha one", "alpha two", "alpha three", "alpha four"])

print("== RESULT:", "no fault" if not faults else f"{len(faults)} faults")
for fault in faults: print("  -", fault)
sys.exit(bool(faults))

#!/usr/bin/env python3
"""one_index_set.py OLD NEW

A source has a page and a card that read one list with different indexes. OLD
saves it and fills the list. NEW opens the space, saves the same source again
and creates the card, which reads and writes the page's list. After each step
the script stops the server and looks into the space's file: the indexes may
change once, at the save, and a second save or start must leave them alone.
Ends with status 1 on a FAIL.
"""
import atexit, glob, json, os, socket, sqlite3, subprocess, sys, tempfile, threading, time
from pathlib import Path

OLD, NEW = (str(Path(p).resolve()) for p in sys.argv[1:3])
SOURCE = Path(__file__).parent / "shared.tsx"
ROOT = Path(tempfile.mkdtemp(prefix="one-index-set-")) / "d"
SEED = {k: v for k, v in os.environ.items() if not k.startswith("CF_")} | {"CF_SEED": "01" * 32}
failed = []
# Each call adds 500 lines, five of them "wanted". The page shows at most 50.
FILL = int(os.environ.get("FILL", 4))
FOUND, MORE = min(50, 5 * FILL), min(50, 5 * FILL + 1)

def check(name, ok, detail=""):
    print("ok  " if ok else "FAIL", name, "" if ok else str(detail)[:700], flush=True)
    if not ok: failed.append(name)

def cf(*args):
    env = {**SEED, "CF_SERVER": address, "CF_DEPLOYMENT": deployment, "CF_JOURNAL": str(ROOT / "journal")}
    try:
        out = subprocess.run([program, *args], env=env, cwd=ROOT, stdin=subprocess.DEVNULL, capture_output=True, text=True, timeout=900)
    except subprocess.TimeoutExpired:
        return {"failed": "no answer within 900 s"}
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

def indexes():
    """Each index of a list with its root page. A new one gets another page or
    changes the schema version."""
    found = []
    for file in sorted(ROOT.rglob("space.sqlite")):
        db = sqlite3.connect(f"file:{file}?mode=ro", uri=True)
        rows = db.execute("SELECT name, rootpage, sql FROM sqlite_schema WHERE type='index' AND sql LIKE '%v_x%' ORDER BY name").fetchall()
        found.append((db.execute("PRAGMA schema_version").fetchone()[0], rows))
        db.close()
    return found

def restart(which, what):
    global server
    stop(server)
    state = indexes()
    print(f"   {what}: schema version and number of indexes", [(v, len(rows)) for v, rows in state], flush=True)
    server = serve(which)
    return state

def many(view, count, when):
    shown = values(page + view if view.startswith("/") else view)
    check(f"{view[-6:]} has {count} lines {when}", isinstance(shown, list) and len(shown) == count, str(shown)[:300])

did = json.loads(subprocess.run([OLD, "identity"], env=SEED, capture_output=True, check=True).stdout)["did"]
deployment = json.loads(subprocess.run([OLD, "init", str(ROOT), "--creator-key", did, "--any-creator-limit", "9"], env=SEED, capture_output=True, check=True).stdout)["deployment"]
with socket.socket() as free: free.bind(("127.0.0.1", 0)); port = free.getsockname()[1]


print("== The release before writes", flush=True)
server = serve(OLD)
space = cf("create")["address"]
save = ["save", space, str(SOURCE), "--lock", "shared.lock"]
lineage = done(*save)["lineage"]
page = done("instantiate", space, lineage)["instance"]
for _ in range(FILL): done("call", page + "/fill")
many("/found", FOUND, "with the release before")
print("   a card:", short(cf("call", page + "/lend")), flush=True)
restart(OLD, "stored by the release before")
before = restart(NEW, "after another start of the release before")

print("== The new release opens it", flush=True)
many("/found", FOUND, "after the release")
opened = restart(NEW, "opened by the new release")
check("opening the space builds no index", [rows for _, rows in opened] == [rows for _, rows in before], opened)
start = time.monotonic(); done(*save, "--update-lock")
print(f"   the save with {500 * FILL:,} lines: {round((time.monotonic() - start) * 1000)} ms", flush=True)
saved = restart(NEW, "after the save")
new = {n for _, rows in saved for n, _, _ in rows} - {n for _, rows in before for n, _, _ in rows}
kept = {r for _, rows in before for r in rows} <= {r for _, rows in saved for r in rows}
check("the save adds the card's index and keeps those of the page", bool(new) and kept, (len(new), kept))
again = restart(NEW, "after another start")
check("another start builds no index", again == saved, again)
done(*save, "--update-lock")
twice = restart(NEW, "after the same save again")
check("the same save again builds no index", [rows for _, rows in twice] == [rows for _, rows in saved], twice)

done("call", page + "/lend")
cards = list(pieces(cf("read", page + "/cards", "--named")))
check("the card is made", len(cards) >= 1, cards)
if cards:
    card = cards[-1]
    many(card + "/top", 3, "on the card")
    done("call", card + "/add", '{"text":"wanted"}')
    many("/found", MORE, "after the card added one")
    check("the card shows its line first", "wanted" in str(values(card + "/top")[:1]), values(card + "/top"))
    last = restart(NEW, "at the end")
    check("the card builds no index", [rows for _, rows in last] == [rows for _, rows in saved], last)
    many("/found", MORE, "after the last start")
stop(server)
print("FAILED:" if failed else "ALL OK", *failed)
sys.exit(bool(failed))

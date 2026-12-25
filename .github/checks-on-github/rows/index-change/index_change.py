#!/usr/bin/env python3
"""index_change.py OLD NEW [CASE...]

A page that OLD serves makes a card with a list of its own. A save then changes
the indexes that the page declares for its lists. NEW opens the space without
another save, and the card has to work: its view, its verbs, and a line that it
adds. The space `large` has a card with 2,000 lines and one with 10 lines beside
those of the page, and NEW's times are printed. Ends with status 1 on a FAIL.
"""
import atexit, json, os, re, socket, subprocess, sys, tempfile, threading, time
from pathlib import Path

OLD, NEW = (str(Path(p).resolve()) for p in sys.argv[1:3])
HERE = Path(__file__).parent
ALL = ["oadd", "orm", "vown", "vgone", "large"]
CASES = [name for name in sys.argv[3:] or ALL if name != "large"]
LARGE = "large" in (sys.argv[3:] or ALL)
ROOT = Path(tempfile.mkdtemp(prefix="index-change-")) / "d"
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

def timed(what, *args):
    start = time.monotonic(); reply = what(*args)
    return reply, round((time.monotonic() - start) * 1000)

def use(name, card, when, before):
    """The view, the verbs and a new line of the card."""
    shown = values(card + "/texts")
    check(f"{name}: the view has {before} lines {when}", isinstance(shown, list) and len(shown) == before, shown)
    done("call", card + "/raise", '{"text":"own"}')
    hit = values(card + "/hit")
    check(f"{name}: a verb finds the line {when}", "own found" in str(hit), hit)
    done("call", card + "/add", '{"text":"own"}')
    shown = values(card + "/texts")
    check(f"{name}: the view has the added line {when}", isinstance(shown, list) and len(shown) == before + 1, shown)

did = json.loads(subprocess.run([OLD, "identity"], env=SEED, capture_output=True, check=True).stdout)["did"]
deployment = json.loads(subprocess.run([OLD, "init", str(ROOT), "--creator-key", did, "--any-creator-limit", "9"], env=SEED, capture_output=True, check=True).stdout)["deployment"]
with socket.socket() as free: free.bind(("127.0.0.1", 0)); port = free.getsockname()[1]

print("== The release before writes", flush=True)
server = serve(OLD)
spaces = {}
GROW = '''const grow = handler<{}, CardInput>((_, s) => { for (let i = 0; i < 500; i++) s.lines.push({ text: `mine ${i}`, rank: 0 }); });
export const Card'''
for name in CASES + ["large"] * LARGE:
    first, second = ((HERE / f"{'vown' if name == 'large' else name}-{n}.tsx").read_text() for n in (1, 2))
    if name == "large":
        first, second = (s.replace("export const Card", GROW).replace("add: add(s), hit", "add: add(s), grow: grow(s), hit")
            .replace("{ raise: Verb", "{ grow: Verb<{}>; raise: Verb") for s in (first, second))
    first, second = (s.replace("(0, 3)", "(0, 30)") for s in (first, second))
    # A page with several instances shows the cards by their own addresses.
    source = ROOT / f"{name}.tsx"; source.write_text(first)
    space = cf("create")["address"]
    lineage = done("save", space, str(source), "--lock", f"{name}.lock")["lineage"]
    page = done("instantiate", space, lineage)["instance"]
    for _ in range(int(os.environ.get("FILL", 8)) if name == "large" else 1): done("call", page + "/fill")
    done("call", page + "/keep")
    if name == "large": done("call", page + "/keep")
    cards = list(pieces(cf("read", page + "/cards", "--named")))
    if name == "large":
        for _ in range(4): done("call", cards[0] + "/grow")
        for _ in range(9): done("call", cards[1] + "/add", '{"text":"own"}')
    source.write_text(second)
    done("save", space, str(source), "--lock", f"{name}.lock", "--update-lock")
    print(f"   {name}: view", str(values(cards[0] + "/texts"))[:120], "| add", short(cf("call", cards[0] + "/add", '{"text":"own"}')), "| verb", short(cf("call", cards[0] + "/raise", '{"text":"own"}')), flush=True)
    spaces[name] = (page, cards)
stop(server)

print("== The new release opens it", flush=True)
server = serve(NEW)
if LARGE:
    page, cards = spaces["large"]
    (shown, first), (_, again) = timed(values, cards[0] + "/texts"), timed(values, cards[0] + "/texts")
    print(f"   2,000 own lines: the first opening {first} ms, the next {again} ms", flush=True)
    check("large: the card with 2,000 lines shows its own line", isinstance(shown, list) and len(shown) >= 1, shown)
    small, ms = timed(values, cards[1] + "/texts")
    print(f"   10 own lines beside those of others: {ms} ms", flush=True)
    check("large: the small card shows its 10 lines", isinstance(small, list) and len(small) == 10, small)
    for card, what in zip(cards, ("2,000 own lines", "10 own lines")):
        for verb in ("raise", "add"):
            reply, ms = timed(cf, "call", card + "/" + verb, '{"text":"own"}')
            check(f"large: {verb} with {what}: {ms} ms", reply.get("status") == "committed", reply)
counts = {}
for name in CASES:
    page, [card, *_] = spaces[name]
    shown = values(card + "/texts")
    counts[name] = len(shown) if isinstance(shown, list) else 1
    use(name, card, "after the release", counts[name])
stop(server)
server = serve(NEW)
for name in CASES:
    page, [card, *_] = spaces[name]
    use(name, card, "after another start", counts[name] + 1)
    check(f"{name}: the page can be read", isinstance(values(page + "/found"), list), values(page + "/found"))
stop(server)
print("FAILED:" if failed else "ALL OK", *failed)
sys.exit(bool(failed))

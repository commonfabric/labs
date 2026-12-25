#!/usr/bin/env python3
"""positions_check.py OLD NEW MAIN DIR

Reads the page of a long list that numbers its rows with `indexOf`. OLD is a `cf`
without the shared positions, NEW is one with them. MAIN is
patterns/product/primitives/check-list/main.tsx, and DIR is created. The servers
listen on 127.0.0.1 with new keys. Ends with status 1 if NEW refuses a page.
"""
import json, os, pathlib, signal, socket, subprocess, sys, time

old, new, main, base = sys.argv[1], sys.argv[2], pathlib.Path(sys.argv[3]), pathlib.Path(sys.argv[4]).resolve()
old, new = os.path.abspath(old), os.path.abspath(new)
SIZES = (100, 200, 250, 300, 450, 1000)
CALL = "s.items.indexOf(item) + 1"
FILL = '''const fill = handler<{ from: number; count: number }, BoundInput>((e, s) => {
  for (let i = 0; i < e.count; i++) {
    s.items.push({ title: `Item ${e.from + i}`, done: false, quantity: 1 });
  }
});

'''
text = main.read_text()
assert text.count(CALL) == 3 and text.count("const toggle = ") == 1 and text.count("    addItem: add(s),\n") == 1
text = text.replace("const toggle = ", FILL + "const toggle = ").replace("    addItem: add(s),\n", "    addItem: add(s),\n    fill: fill(s),\n")
assert not base.exists(), "give a new directory"
failed = []

def run(program, name):
    home = base / name; (home / "user").mkdir(parents=True)
    env = {"HOME": str(home / "user"), "PATH": os.environ["PATH"], "CF_JOURNAL": str(home / "journal")}
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0)); port = s.getsockname()[1]

    def cf(*args):
        command = [program, "--server", f"ws://127.0.0.1:{port}", "--key", str(home / "owner.key"), *map(str, args)]
        r = subprocess.run(command, env=env, cwd=home, capture_output=True, text=True, timeout=300)
        reply = {}
        for line in reversed(r.stdout.strip().splitlines()):
            try: reply = json.loads(line)
            except ValueError: continue
            if isinstance(reply, dict): break
        return reply, r.returncode, r.stdout, r.stderr

    def made(field, *args):
        reply, code, out, err = cf(*args)
        if code or field not in reply: raise SystemExit(f"{args}: {out[-800:]} {err[-800:]}")
        return reply[field]

    cf("keygen", home / "owner.key")
    reply, code, out, err = cf("init", home / "site", "--creator-key", home / "owner.key", "--listen", f"127.0.0.1:{port}")
    if code: raise SystemExit(f"init: {out} {err}")
    log = home / "server.log"
    server = subprocess.Popen([program, "serve", home / "site"], cwd=home, env=env, stdout=log.open("w"), stderr=subprocess.STDOUT)
    try:
        for _ in range(600):
            if "listening on" in log.read_text(): break
            if server.poll() is not None: raise SystemExit(log.read_text()[-2000:])
            time.sleep(0.1)
        for calls in (3, 1, 0):
            folder = home / f"calls-{calls}"; folder.mkdir()
            source = text
            for _ in range(3 - calls): source = source.replace(CALL, "item.quantity", 1)
            (folder / "main.tsx").write_text(source)
            space = made("address", "create")
            lineage = made("lineage", "save", "--first", space, folder / "main.tsx", "--lock", folder / "lock")
            instance = made("instance", "instantiate", space, lineage)
            rows = 0
            for size in SIZES:
                while rows < size:
                    count = min(50, size - rows)
                    reply, code, out, err = cf("call", f"{instance}/fill", json.dumps({"from": rows + 1, "count": count}))
                    if code: raise SystemExit(f"fill at {rows}: {out[-800:]} {err[-800:]}")
                    rows += count
                begun = time.time()
                reply, code, out, err = cf("read", f"{instance}/%5BUI%5D")
                took = time.time() - begun
                said = f"REFUSED {(out + err)[-160:]!r}" if code else "answered"
                if not code and f"{size} left" not in out: raise SystemExit(f"not the page: {out[-800:]}")
                print(f"{name:4} {calls} calls {size:5} rows {took:6.2f} s  {said}", flush=True)
                if name == "new" and code: failed.append((calls, size))
    finally:
        server.send_signal(signal.SIGINT)
        try: server.wait(60)
        except subprocess.TimeoutExpired: server.kill()

run(old, "old")
run(new, "new")
print("== RESULT:", "no fault" if not failed else f"the new program refuses {failed}")
sys.exit(bool(failed))

#!/usr/bin/env python3
"""spaces.py PROGRAM N [--services]

Times how long a restarted server needs to open N spaces, without and with a
service. Ends with status 1 if a space does not open.
"""
import atexit, json, os, socket, subprocess, sys, tempfile, time
from pathlib import Path
CF, N = sys.argv[1], int(sys.argv[2]) if len(sys.argv) > 2 else 1000
SERVICES = "--services" in sys.argv
root = Path(tempfile.mkdtemp(prefix="spaces-")) / "d"
SEED = {**os.environ, "CF_SEED": "01" * 32}
did = json.loads(subprocess.run([CF, "identity"], env=SEED, capture_output=True).stdout)["did"]
dep = json.loads(subprocess.run([CF, "init", str(root), "--creator-key", did, "--any-creator-limit", str(N + 5)], capture_output=True, check=True).stdout)["deployment"]
with socket.socket() as s: s.bind(("127.0.0.1", 0)); port = s.getsockname()[1]
def serve(services):
    path = root / "server.json"; config = json.loads(path.read_text()); config.pop("services", None)
    if services:
        (root / "model.json").write_text(json.dumps({"origin": "http://127.0.0.1:9", "bearer": "TOKEN"}))
        config["services"] = {"model": {"kind": "model", "address": "http://127.0.0.1:9/v1/chat/completions", "credential_file": "model.json", "models": ["small"]}}
    path.write_text(json.dumps(config)); began = time.time()
    p = subprocess.Popen([CF, "serve", str(root)], env={**os.environ, "CF_LISTEN": f"127.0.0.1:{port}"}, stderr=subprocess.PIPE, text=True); atexit.register(p.kill)
    while True:
        line = p.stderr.readline()
        if not line: raise SystemExit("ended")
        if "listening on " in line: break
    import threading; threading.Thread(target=lambda: [None for _ in p.stderr], daemon=True).start()
    return p, time.time() - began, {**SEED, "CF_SERVER": "ws://" + line.split("listening on ")[1].strip(), "CF_DEPLOYMENT": dep, "CF_JOURNAL": str(root / "journal")}
p, _, env = serve(False)
spaces = []
for i in range(N):
    r = subprocess.run([CF, "create"], env=env, capture_output=True, text=True)
    spaces.append(json.loads(r.stdout)["address"])
p.kill(); p.wait()
print(N, "spaces created", flush=True)
failures = 0
def round(services):
    global failures
    p, started, env = serve(services)
    c = subprocess.Popen([CF, "session"], env=env, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True)
    began = time.time(); bad = 0; first = None
    for i, a in enumerate(spaces):
        c.stdin.write(json.dumps({"id": i + 1, "op": "describe", "address": a}) + "\n"); c.stdin.flush()
        r = c.stdout.readline()
        if first is None: first = r[:160]
        if '"error"' in r or not r: bad += 1
    took = time.time() - began; failures += bad
    rss = int(subprocess.run(["ps", "-o", "rss=", "-p", str(p.pid)], capture_output=True, text=True).stdout) // 1024
    c.kill(); p.kill(); p.wait()
    print(f"service={services} start {started:.2f}s, open {took:.2f}s, {took / N * 1000:.2f} ms each, {rss} MiB, failed {bad}", first if bad else "", flush=True)
for services in ([False, True, False, True] if SERVICES else [False, False]): round(services)
sys.exit(bool(failures))

#!/usr/bin/env python3
"""services.py OLD NEW MAIN

Stores of one program opened by another, with requests that still wait. NEW knows
services by name, OLD does not. MAIN is patterns/examples/llm/main.tsx. A local
web server plays the model. Ends with status 1 if a line starts with FAIL.
"""
import atexit, http.server, json, os, socket, sqlite3, subprocess, sys, tempfile, threading, time
from pathlib import Path

OLD, NEW = (str(Path(p).resolve()) for p in sys.argv[1:3])
ROOT = Path(tempfile.mkdtemp(prefix="services-"))
LLM = Path(sys.argv[3]).resolve()
failed = []
AGENT = '''import { agent, handler, pattern, type Default, type PatternState } from "@commonfabric/pattern-language";
interface State { tasks: Default<{ text: string }[], []>; count: Default<number, 0> }
const add = handler<{ text: string }, State>(({ text }, s) => { s.tasks.push({ text }); s.count = s.count + 1; });
export const Tasks = pattern((s: PatternState<State>) => {
  const answer = agent<{ answer: string }>({ prompt: ["Summarize", `${s.count}`], ceiling: [] });
  return { add: add(s), count: s.count, answer: answer.result?.answer ?? "none", failed: answer.error ?? "no" };
});'''
silent, requests = threading.Event(), []

def check(name, ok, detail=""):
    print("ok  " if ok else "FAIL", name, "" if ok else str(detail)[:900], flush=True)
    if not ok: failed.append(name)

class Model(http.server.BaseHTTPRequestHandler):
    def do_POST(self):
        body = json.loads(self.rfile.read(int(self.headers["content-length"])))
        asked = body["messages"][-1]["content"]
        requests.append(asked)
        while silent.is_set():
            time.sleep(0.05)
        reply = json.dumps({"id": "1", "object": "chat.completion", "choices": [{"index": 0, "finish_reason": "stop", "message": {"role": "assistant", "content": f"Answer to {asked}"}}]}).encode()
        try:
            self.send_response(200); self.send_header("content-type", "application/json"); self.send_header("content-length", str(len(reply))); self.end_headers(); self.wfile.write(reply)
        except OSError:
            pass
    def log_message(self, *a): pass

web = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Model); web.daemon_threads = True
threading.Thread(target=web.serve_forever, daemon=True).start()
ORIGIN = f"http://127.0.0.1:{web.server_port}"
SEED = {"CF_SEED": "01" * 32}

class Host:
    def __init__(self, root, program):
        self.root, self.program, self.process = root, program, None
        with socket.socket() as free: free.bind(("127.0.0.1", 0)); self.port = free.getsockname()[1]
        did = json.loads(subprocess.run([program, "identity"], env={**os.environ, **SEED}, capture_output=True).stdout)["did"]
        self.deployment = json.loads(subprocess.run([program, "init", str(root), "--creator-key", did, "--any-creator-limit", "3"], capture_output=True, check=True).stdout)["deployment"]
    def serve(self, program):
        self.stop(); self.program = program
        path = self.root / "server.json"; config = json.loads(path.read_text())
        config.pop("services", None)
        if program == NEW :
            (self.root / "model.json").write_text(json.dumps({"origin": ORIGIN, "bearer": "TOKEN"}))
            config["services"] = {"model": {"kind": "model", "address": ORIGIN + "/v1/chat/completions", "credential_file": "model.json", "models": ["small"]}}
        path.write_text(json.dumps(config))
        self.process = subprocess.Popen([program, "serve", str(self.root)], env={**os.environ, "CF_LISTEN": f"127.0.0.1:{self.port}"}, stderr=subprocess.PIPE, text=True)
        atexit.register(self.process.kill)
        while True:
            line = self.process.stderr.readline()
            if not line: raise SystemExit("the server ended")
            print("   |", line.rstrip()[:200])
            if "listening on " in line:
                self.address = "ws://" + line.split("listening on ")[1].strip(); break
        threading.Thread(target=lambda e: [print("   |", l.rstrip()[:240]) for l in e], args=(self.process.stderr,), daemon=True).start()
    def stop(self):
        if self.process: self.process.kill(); self.process.wait(); self.process = None
    def cf(self, *args):
        env = {**os.environ, **SEED, "CF_SERVER": self.address, "CF_DEPLOYMENT": self.deployment, "CF_JOURNAL": str(self.root / "journal")}
        out = subprocess.run([self.program, *args], env=env, cwd=self.root, stdin=subprocess.DEVNULL, capture_output=True, text=True, timeout=120)
        try: return json.loads(out.stdout)
        except ValueError: return {"failed": (out.stdout + out.stderr)[-400:]}
    def done(self, *args):
        r = self.cf(*args); ok = r.get("status") == "committed"
        check(f"{args[0]} {args[1].rsplit('/', 1)[-1][:20]}", ok, r)
        return r
    def view(self, address):
        reply = self.cf("read", address)
        values = [v for e in reply.get("edits", []) for v in e.get("fields", {}).values()]
        return str(values[0]) if values else json.dumps(reply)[:400]
    def outbox(self, note):
        for db in self.root.glob("**/space.sqlite"):
            c = sqlite3.connect(f"file:{db}?mode=ro", uri=True)
            if c.execute("select 1 from sqlite_schema where name='outbox'").fetchone():
                named = [r[1] for r in c.execute("pragma table_info(outbox)")]
                size = "group_concat(length(binding))" if "binding" in named else "'no request yet'"
                rows = c.execute(f"select state,count(*),{size} from outbox group by state").fetchall()
                if rows: print(f"   outbox {note}: {rows}")

def install(h):
    space = h.cf("create")["address"]; made = {}
    for name, source in (("llm", LLM.read_text()), ("agent", AGENT)):
        d = h.root / name; d.mkdir(); (d / "main.tsx").write_text(source)
        lineage = h.done("save", space, str(d / "main.tsx"), "--lock", f"{name}.lock")["lineage"]
        made[name] = h.done("instantiate", space, lineage)["instance"]
    return made

def look(h, made, count, answer=None):
    """`count` questions are stored. The page shows `answer` if NEW runs."""
    for _ in range(60):
        shown = h.view(made["llm"] + "/response")
        if answer is None or answer in shown: break
        time.sleep(0.5)
    if answer: check("the page shows the answer", answer in shown, shown)
    print("   llm  ", shown); print("   agent", h.view(made["agent"] + "/failed"))
    counted = h.view(made["agent"] + "/count"); check(f"{count} questions are stored", counted in (str(count), f"{count}.0"), counted)

def ask(h, made, text):
    h.done("call", made["llm"] + "/ask", json.dumps({"detail": {"message": text}}))
    h.done("call", made["agent"] + "/add", json.dumps({"text": text}))

def use(h, made, text, count):
    follow = subprocess.Popen([h.program, "session"], env={**os.environ, **SEED, "CF_SERVER": h.address, "CF_DEPLOYMENT": h.deployment, "CF_JOURNAL": str(h.root / "journal2")}, stdin=subprocess.PIPE, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, text=True)
    for i, v in enumerate((made["llm"] + "/response", made["agent"] + "/answer")):
        follow.stdin.write(json.dumps({"id": i + 1, "op": "follow", "address": v}) + "\n")
    follow.stdin.flush(); time.sleep(2); ask(h, made, text)
    answered = h.program == NEW and not silent.is_set()
    look(h, made, count, f"Answer to {text}" if answered else None); follow.kill()

for direction, first, second in (("NEW, then OLD, then NEW", NEW, OLD), ("OLD, then NEW, then OLD", OLD, NEW)):
    print("==", direction); root = ROOT / direction[:3].lower(); root.mkdir(); h = Host(root, first)
    silent.set(); h.serve(first); made = install(h); use(h, made, "One?", 1); h.outbox("while it waits"); h.stop(); silent.clear()
    print("-- the other server"); h.serve(second); h.outbox("at its start"); look(h, made, 1); use(h, made, "Two?", 2); h.outbox("after a question"); h.stop()
    print("-- the first server again"); h.serve(first); look(h, made, 2); use(h, made, "Three?", 3); h.outbox("at the end"); h.stop()
print("the model received", requests)
# Each scenario asks "Two?", and only the first one asks "Three?" where NEW runs.
for asked, times in (("Two?", 2), ("Three?", 1)): check(f"the model received {asked} {times} times", requests.count(asked) == times, requests)
print("FAILED:" if failed else "ALL OK", *failed)
sys.exit(bool(failed))

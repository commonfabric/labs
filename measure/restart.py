"""restart.py <new cf> <old cf> <work dir> <pattern> <rounds>

A server is killed in the middle of an import, and an older one opens the
folder. Each round prints the length of the log at the kill, in pages, and
whether the older server reads every row that the importer got an answer for."""
import json, os, random, subprocess, sys, threading, time
new, old, work, pattern, rounds = *sys.argv[1:5], int(sys.argv[5])
BATCH, FRAME, PORT = 400, 4096 + 24, '18977'
os.makedirs(work)
key, deployment = f'{work}/owner.key', f'{work}/deployment'
env = {**os.environ, 'CF_SERVER': f'ws://127.0.0.1:{PORT}', 'CF_KEY_FILE': key, 'CF_JOURNAL': f'{work}/journal'}
def cf(*arguments, check=True):
    r = subprocess.run([old, *arguments], env=env, capture_output=True, text=True)
    if check and r.returncode: raise SystemExit(f'{arguments[0]}: {r.stderr[-800:]}{r.stdout[-300:]}')
    return r
def start(program):
    log = f'{work}/server.err'
    server = subprocess.Popen([program, 'serve', deployment], stdout=subprocess.DEVNULL, stderr=open(log, 'w'))
    while 'listening' not in open(log).read():
        if server.poll() is not None: raise SystemExit(open(log).read()[-800:])
        time.sleep(.05)
    return server
cf('keygen', key); cf('init', deployment, '--creator-key', key, '--creator-limit', '64', '--listen', f'127.0.0.1:{PORT}')
server = start(old)
space = json.loads(cf('create').stdout)['address']
lineage = json.loads(cf('save', space, pattern, '--first').stdout)['lineage']
app = json.loads(cf('instantiate', space, lineage).stdout)['instance']
rng, count = random.Random(1), 0
def batch():
    def row(n):
        text = lambda size: ''.join(rng.choice('abcdefghij klmnop') for _ in range(size))
        return dict(key=f'{rng.getrandbits(64):x}{n}', conversation=f'c{rng.randrange(n + 1)}', sender=text(8), subject=text(30), snippet=text(50), body='', sentAt=1700000000 + rng.randrange(10**8), fromMe=False)
    return json.dumps(dict(batch=[row(count + n) for n in range(BATCH)]))
def stored():
    r = cf('read', f'{app}/ingested', check=False)
    return r.stdout.strip() if not r.returncode else 'REFUSED ' + r.stderr[-300:]
def logs():
    return {os.path.join(d, f): os.path.getsize(os.path.join(d, f)) // FRAME for d, _, fs in os.walk(deployment) for f in fs if f.endswith('-wal')}
def value(text):
    """The count that the view's one row shows."""
    return max(int(v) for e in json.loads(text)['edits'] for v in e.get('fields', {}).values())
for _ in range(50): cf('call', f'{app}/append', batch()); count += BATCH
server.terminate(); server.wait()
largest, bad = 0, 0
for round in range(rounds):
    server, answered, dead = start(new), count, threading.Event()
    def importing():
        global count
        while not dead.is_set():
            if cf('call', f'{app}/append', batch(), check=False).returncode: return
            count += BATCH
    importer = threading.Thread(target=importing); importer.start()
    # Kills at a different length in each round, or after the longest time.
    want, end, seen = 4000 + 16000 * round // max(1, rounds - 1), time.time() + 60, 0
    while time.time() < end:
        now = max(logs().values(), default=0); seen = max(seen, now)
        if now >= want: break
        time.sleep(.001)
    server.kill(); server.wait(); dead.set(); importer.join()
    left = max(logs().values(), default=0); largest = max(largest, left, seen)
    server = start(old); text = stored(); server.terminate(); server.wait()
    said = [l for l in open(f'{work}/server.err').read().splitlines() if 'listening' not in l][:3]
    try: rows = value(text)
    except Exception: rows = None
    # The batch without an answer can be stored too.
    ok = rows is not None and int(rows) in (count, count + BATCH); bad += not ok
    print(f'round {round}: wanted {want}, log {left} pages at the kill, answered {count}, the older server reads {rows if ok else text}', 'OK' if ok else 'WRONG', *said, flush=True)
    if ok: count = int(rows)
print(f'largest log {largest} pages, {bad} of {rounds} rounds wrong')
sys.exit(bad > 0)

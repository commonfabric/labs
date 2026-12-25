"""Presses and openings in five quiet spaces beside a space that imports or reads a lot, on one server.
memory.py <folder with cf-shared and cf-separate> <main.ts> <work folder>
Each program: three runs in turns. Prints one JSON line for each program, run and load."""
import json, os, random, shutil, statistics, subprocess, sys, threading, time
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import stores as m
P, pattern, S = sys.argv[1:4]; LARGE, QUIET, ROWS = 60000, 5, 4000
os.makedirs(S, exist_ok=True)
rng = random.Random(1); words = [''.join(rng.choice('abcdefghijklmnoprstuvw') for _ in range(rng.randint(3, 9))) for _ in range(20000)]
text = lambda n: ' '.join(words[int(rng.paretovariate(1)) % 20000] for _ in range(n))
message = lambda i, c: dict(key=f'k{i:08}{rng.getrandbits(64):x}', conversation=f'c{rng.randrange(c)}', sender=text(2), subject=text(8), snippet=text(22), body='', sentAt=1700000000 + i * 60, fromMe=False)
def deploy(cf, work, port): d = m.Deployment(cf, work, port); return d
def append(d, app, start, n, c, stop=None):
    for i in range(start, start + n, 250):
        if stop and stop.is_set(): return i - start
        d.run('call', f'{app}/append', json.dumps(dict(batch=[message(k, c) for k in range(i, i + 250)])))
    return n
base = f'{S}/base'; port0 = m.free_port(); os.makedirs(base); d = deploy(f'{P}/cf-shared', base, port0)
d.run('keygen', f'{base}/owner.key'); d.run('init', f'{base}/deployment', '--creator-key', f'{base}/owner.key', '--creator-limit', '64', '--listen', f'127.0.0.1:{port0}'); d.start(); apps = []
for k in range(QUIET + 1):
    space = json.loads(d.run('create'))['address']; lineage = json.loads(d.run('save', space, pattern, '--first'))['lineage']
    apps.append(json.loads(d.run('instantiate', space, lineage))['instance']); append(d, apps[k], 0, ROWS if k else LARGE, 200 if k else 20000)
d.stop(); shutil.rmtree(f'{base}/journal', ignore_errors=True); print('filled', flush=True)
def proc(pid):
    io = dict(l.split(': ') for l in open(f'/proc/{pid}/io').read().split('\n') if l); st = open(f'/proc/{pid}/stat').read().rsplit(')', 1)[1].split()
    rss = next(int(l.split()[1]) for l in open(f'/proc/{pid}/status') if l.startswith('VmRSS'))
    return dict(cpu_s=(int(st[11]) + int(st[12])) / 100, read_mib=int(io['rchar']) / 2**20, rss_mib=rss // 1024)
def summary(v): v = sorted(v); return [round(statistics.median(v), 1), round(v[int(.95 * len(v))], 1), round(v[-1], 1)] if v else None
def one(label, run):
    port = m.free_port(); work = f'{S}/run-{port}'; m.copy(base, work); f = f'{work}/deployment/server.json'
    t = open(f).read(); open(f, 'w').write(t.replace(port0, port)); d = deploy(f'{P}/cf-{label}', work, port); log = f'{work}/work.jsonl'; d.start(log)
    mine = [a.replace(port0, port) for a in apps]; pid = d.server.pid; added = [0]
    beside = {**d.env, 'CF_JOURNAL': f'{work}/journal-large'}
    def importing(stop):
        o = deploy(d.cf, work, port); o.env = beside; k = 0
        while not stop.is_set(): added[0] += append(o, mine[0], 10**6 + added[0] + run * 10**7, 250, 20000)
    def reading(stop):
        while not stop.is_set(): subprocess.run([d.cf, 'read', f'{mine[0]}/threads', '--count', '50'], env=beside, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL); added[0] += 1
    try:
        for load, work_of in (('none', None), ('import', importing), ('large read', reading)):
            for k in range(2):  # every space is open and warm
                for app in mine[1:]: d.run('call', f'{app}/select', json.dumps(dict(conversation=f'c{k}'))); d.run('read', f'{app}/thread', '--count', '50'); d.run('read', f'{app}/recent')
            stop = threading.Event(); added[0] = 0; other = threading.Thread(target=work_of, args=(stop,)) if work_of else None
            if other: other.start(); time.sleep(2)
            before, seen, start, times = proc(pid), len(open(log).readlines()), time.time(), dict(press=[], opening=[])
            k = 0
            while time.time() - start < 45:
                app = mine[1 + k % QUIET]; k += 1
                for what, args in (('press', ('call', f'{app}/select', json.dumps(dict(conversation=f'c{rng.randrange(200)}')))), ('opening', ('read', f'{app}/thread', '--count', '50'))):
                    t = time.time(); d.run(*args); times[what].append(1000 * (time.time() - t))
                time.sleep(.1)
            seconds = time.time() - start; after = proc(pid); amount = added[0]; stop.set()
            if other: other.join()
            # The large space reads and writes far more rows in a request than a quiet one.
            lines = [json.loads(l) for l in open(log).readlines()[seen:]]; small = [l for l in lines if l['rows_read'] + l['writer']['rows_read'] < 1000 and l['writer']['bytes_written'] < 400000]
            by = {}
            for l in small: by.setdefault(l['request'], []).append(l)
            print(json.dumps(dict(build=label, run=run, load=load, amount_beside=amount, seconds=round(seconds, 1), press_ms=summary(times['press']), opening_ms=summary(times['opening']), n=len(times['press']),
                server_ms={r: summary([l['micros'] / 1000 for l in v]) for r, v in by.items()}, pages_read={r: summary([l['pages_read'] + l['writer']['pages_read'] for l in v]) for r, v in by.items()},
                cpu_s=round(after['cpu_s'] - before['cpu_s'], 2), read_mib=round(after['read_mib'] - before['read_mib']), rss_mib=after['rss_mib'])), flush=True)
    finally: d.stop(); shutil.rmtree(work, ignore_errors=True)
for run in (1, 2, 3):
    for label in (('shared', 'separate') if run % 2 else ('separate', 'shared')): one(label, run)

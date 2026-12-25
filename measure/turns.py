"""Saves while the text index of a mailbox is built in turns.
turns.py <folder with cf-old, cf-base, cf-turns> <main.ts> <work folder>"""
import json, os, re, shutil, signal, statistics, sys, time
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import stores as m
P, pattern, m.STORES = sys.argv[1:4]
os.makedirs(m.STORES, exist_ok=True)
say = lambda **j: print(json.dumps(j), flush=True)
def place(size):
    port = m.free_port(); work = f'{m.STORES}/run-{port}'
    m.copy(f'{m.STORES}/mailbox-{size}', work)
    old = open(f'{work}/port').read(); settings = f'{work}/deployment/server.json'
    text = open(settings).read(); open(settings, 'w').write(text.replace(old, port))
    return work, port, open(f'{work}/app').read().replace(old, port)
def patient(d, *args):
    began = time.time()
    while True:
        try: d.run(*args); return round(1000 * (time.time() - began), 1)
        except SystemExit as error:
            if 'timed out' not in str(error) or time.time() - began > 3000: raise
select = lambda app, k: ('call', f'{app}/select', json.dumps({'conversation': f'q{k}'}))
def summary(times):
    t = sorted(times)
    return dict(n=len(t), median=statistics.median(t), p95=t[int(len(t) * .95)], longest=t[-1]) if t else None
def steps(d):
    found = {}
    for line in open(f'{d.work}/err.log'):
        s = re.match(r'STEP (\w+) (\d+) us done (\w+) pages (\d+)', line)
        if s: found.setdefault(s[1], []).append((int(s[2]) / 1000, int(s[4])))
    return {k: dict(steps=len(v), sum_ms=round(sum(t for t, _ in v)), longest_ms=max(t for t, _ in v), pages=max(p for _, p in v)) for k, v in found.items()}
done = lambda d: 'done true' in open(f'{d.work}/err.log').read()
def hits(d, app):
    r = __import__('subprocess').run([d.cf, 'read', f'{app}/hits', '--count', '50'], capture_output=True, text=True, env=d.env)
    return r.returncode, re.sub(d.port, '', r.stdout), r.stderr[-300:]
K = [0]
def presses(d, app, until, pause=.05):
    times = []
    while not until():
        K[0] += 1; times.append(patient(d, *select(app, K[0]))); time.sleep(pause)
    return times
def after(seconds):
    end = time.time() + seconds
    return lambda: time.time() > end
for size in (1000, 10000, 100000):
    m.fill(f'{P}/cf-old', pattern, 'mailbox', size)
    for run in (1, 2, 3):
        work, port, app = place(size); word = open(f'{work}/words').read().split()[3]
        old = m.Deployment(f'{P}/cf-old', work, port); old.start()
        try:
            patient(old, 'call', f'{app}/search', json.dumps({'text': word})); before = presses(old, app, after(8)); expected = hits(old, app)
        finally: old.stop()
        d = m.Deployment(f'{P}/cf-turns', work, port); d.start()
        try:
            began = time.time(); first = patient(d, *select(app, 'first')); early = hits(d, app)
            during = presses(d, app, lambda: done(d) or time.time() - began > 1500); whole = round(time.time() - began, 1)
            late = [presses(d, app, after(10)) for _ in range(3)]; found = hits(d, app)
            say(what='built in turns', rows=size, run=run, before=summary(before), first=first, during=summary(during), whole_s=whole, after=[summary(t) for t in late], steps=steps(d),
                search_early=[early[0], len(early[1]), early[2]], search_same=found[1] == expected[1], search=len(expected[1]))
        finally: d.stop(); shutil.rmtree(work, ignore_errors=True)
    if size == 1000: continue
    # The server is killed in the middle; then the version before it opens the space.
    for next_cf in ('turns', 'base'):
        work, port, app = place(size); word = open(f'{work}/words').read().split()[3]
        d = m.Deployment(f'{P}/cf-old', work, port); d.start()
        try: patient(d, 'call', f'{app}/search', json.dumps({'text': word})); expected = hits(d, app)
        finally: d.stop()
        d = m.Deployment(f'{P}/cf-turns', work, port); d.start(); began = time.time(); patient(d, *select(app, 'a'))
        try: presses(d, app, lambda: steps(d).get('Fill', {}).get('steps', 0) > 20 or done(d))
        finally: cut = round(time.time() - began, 1); d.server.send_signal(signal.SIGKILL); d.server.wait()
        d = m.Deployment(f'{P}/cf-{next_cf}', work, port); d.start()
        try:
            began = time.time(); first = patient(d, *select(app, 'b')); times = presses(d, app, lambda: next_cf == 'base' or done(d)); whole = round(time.time() - began, 1); found = hits(d, app)
            say(what='killed in the middle', rows=size, killed_after_s=cut, then=next_cf, first=first, during=summary(times), whole_s=whole, steps=steps(d), search_same=found[1] == expected[1], error=found[2])
        finally: d.stop()
        if next_cf == 'base':
            d = m.Deployment(f'{P}/cf-turns', work, port); d.start()
            try: say(what='and back', rows=size, first=patient(d, *select(app, 'c')), search_same=hits(d, app)[1] == expected[1], builds=steps(d))
            finally: d.stop()
        shutil.rmtree(work, ignore_errors=True)

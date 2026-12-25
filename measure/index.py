"""How long a text index takes that has to be built again, with three programs, and what an import undoes.
index.py <folder with cf-old, cf-base, cf-first, cf-second> <main.ts> <work folder>"""
import collections, json, os, shutil, statistics, sys, time, random
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import stores as m
P, pattern, m.STORES = sys.argv[1:4]
os.makedirs(m.STORES, exist_ok=True)
say = lambda **j: print(json.dumps(j), flush=True)
def deployment(size, cf):
    port = m.free_port(); work = f'{m.STORES}/run-{port}'
    m.copy(f'{m.STORES}/mailbox-{size}', work)
    old = open(f'{work}/port').read(); settings = f'{work}/deployment/server.json'
    text = open(settings).read(); open(settings, 'w').write(text.replace(old, port))
    return m.Deployment(cf, work, port), open(f'{work}/app').read().replace(old, port)
def patient(d, *args):
    began = time.time()
    while True:
        try: d.run(*args); return round(1000 * (time.time() - began))
        except SystemExit as error:
            if 'timed out' not in str(error) or time.time() - began > 3000: raise
def said(d):
    lines = [l.strip() for l in open(f'{d.work}/err.log') if l.startswith('TEXT')]
    pages = [l.split() for l in open(f'{d.work}/err.log') if l.startswith(('PAGES', 'TEXT build'))]; end = next((i for i, l in enumerate(pages) if l[0] == 'TEXT'), 0)
    return dict(largest_pages_in_build=max((int(l[1]) for l in pages[:end]), default=0), largest_pages_later=max((int(l[1]) for l in pages[end:] if l[0] == 'PAGES'), default=0), undone=dict(collections.Counter(l for l in lines if 'undone at' in l)), steps=[l for l in lines if 'undone at' not in l])
select = lambda app, k: ('call', f'{app}/select', json.dumps({'conversation': f'q{k}'}))
for size in (10000, 100000):
    m.fill(f'{P}/cf-old', pattern, 'mailbox', size)
    for run in (1, 2, 3):
        for label in ('base', 'second'):
            d, app = deployment(size, f'{P}/cf-{label}'); d.start()
            try:
                written = lambda: int(next(l for l in open(f'/proc/{d.server.pid}/io') if l.startswith('write_bytes')).split()[1]); start = written()
                first = patient(d, *select(app, 0)); disk = written() - start; later = [patient(d, *select(app, k)) for k in range(1, 21)]
                say(what='index built again', rows=size, run=run, build=label, first_save_ms=first, written_mib=disk >> 20, later_median_ms=statistics.median(later), later_max_ms=max(later), **said(d))
                windows = []; k = 20
                for window in range(12):
                    until, times = time.time() + 5, []
                    while time.time() < until: k += 1; times.append(patient(d, *select(app, k))); time.sleep(.2)
                    windows.append([statistics.median(times), max(times)])
                say(what='saves in each of the next 5 seconds, median and longest', rows=size, run=run, build=label, ms=windows, undone=said(d)['undone'])
                if size == 100000 and run < 3:
                    words = open(f'{d.work}/words').read().split(); rng = random.Random(run); before = said(d)['undone']
                    pick = lambda n: ' '.join(rng.choice(words[:20000]) for _ in range(n)); began = time.time()
                    for b in range(20):
                        d.run('call', f'{app}/append', json.dumps({'batch': [dict(key=f'y{b:04}{i:04}', conversation=f'c{rng.randrange(20000)}', sender=pick(2), subject=pick(8), snippet=pick(22), body='', sentAt=1800000000 + b * 200 + i, fromMe=False) for i in range(200)]}))
                    say(what='4,000 messages more', build=label, rows_per_s=round(4000 / (time.time() - began)), undone_before=before, undone_after=said(d)['undone'])
            finally: d.stop(); shutil.rmtree(d.work, ignore_errors=True)

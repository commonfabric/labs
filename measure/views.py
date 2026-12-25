"""Three measurements with generated mail: the text index built again, a save after a reader has left, a short catch-up.
views.py <folder with cf-old, cf-before, cf-after and catchup> <main.ts> <work folder>"""
import glob, json, os, shutil, statistics, subprocess, sys, time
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
    """The time of a call. The CLI gives up after 60 s, and the server goes on."""
    began = time.time()
    while True:
        try: d.run(*args); return round(1000 * (time.time() - began))
        except SystemExit as error:
            if 'timed out' not in str(error) or time.time() - began > 3000: raise

select = lambda app, k: ('call', f'{app}/select', json.dumps({'conversation': f'q{k}'}))
for size in (1000, 10000, 100000):
    m.fill(f'{P}/cf-old', pattern, 'mailbox', size)
    for run in (1, 2, 3):
        d, app = deployment(size, f'{P}/cf-before'); d.start()
        try:
            first = patient(d, *select(app, 0)); later = [patient(d, *select(app, k)) for k in range(1, 21)]
        finally: d.stop()
        say(what='index built again by the first save', rows=size, run=run, first_save_ms=first, later_saves_median_ms=statistics.median(later), later_max_ms=max(later), load=round(os.getloadavg()[0], 1))
        if size == 100000 and run == 3:
            open(f'{d.work}/app', 'w').write(app); open(f'{d.work}/port', 'w').write(d.port)
            shutil.rmtree(f'{d.work}/journal', ignore_errors=True); shutil.rmtree(f'{m.STORES}/mailbox-100000'); os.rename(d.work, f'{m.STORES}/mailbox-100000')
        else: shutil.rmtree(d.work)

for label in ('before', 'after') * 2:
    cf = f'{P}/cf-{label}'; d, app = deployment(100000, cf); alone, after, whole, done = [], [], [], 0
    def read():
        return subprocess.Popen([cf, 'read', f'{app}/threads', '--count', '50'], env={**d.env, 'CF_JOURNAL': f'{d.work}/journal-read'},
                                stdout=open(f'{d.work}/answer', 'w'), stderr=open(f'{d.work}/read.err', 'w'))
    try:
        for k in range(15):
            d.start(); patient(d, *select(app, 10 * k)); alone += [patient(d, *select(app, 10 * k + i)) for i in (1, 2, 3)]
            p = read(); time.sleep(.3); early = p.poll() is None; p.kill(); p.wait()
            if early: after.append(patient(d, *select(app, 10 * k + 4)))
            else: done += 1
            d.stop(); d.start(); patient(d, *select(app, 10 * k + 5))
            began = time.time(); assert read().wait(600) == 0; whole.append(round(1000 * (time.time() - began))); d.stop()
    finally: d.stop(); shutil.rmtree(d.work, ignore_errors=True)
    say(what='save after the reader has left', build=label, save_alone_median_ms=statistics.median(alone), save_after_ms=sorted(after), reads_that_were_done=done, whole_read_ms=sorted(whole))

d, app = deployment(100000, f'{P}/cf-before'); d.start()
for i in range(80):
    d.run('call', f'{app}/append', json.dumps({'batch': [dict(key=f'z{i:08}', conversation='busy', sender='a b', subject='c d', snippet='e f', body='', sentAt=1800000000 + i * 60, fromMe=False)]}))
d.stop()
space = max(glob.glob(f'{d.work}/deployment/data/spaces/data/*/*/*/space.sqlite'), key=os.path.getsize)
import sqlite3
relation = sqlite3.connect(space).execute('SELECT relation FROM change_index WHERE idx=1 GROUP BY relation ORDER BY count(*) DESC').fetchone()[0]
for run in (1, 2, 3):
    print(subprocess.run([f'{P}/catchup', space, str(relation), '1', '1', '5', '20', '64', '65', '79'], capture_output=True, text=True).stdout, flush=True)

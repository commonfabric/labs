"""Which transactions merge the segments of a text index after it was built again, and whether it stays in use.
merges.py <folder with cf-old, cf-base, cf-second> <main.ts> <work folder>"""
import glob, json, os, re, shutil, sqlite3, sys, time
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import stores as m
P, pattern, m.STORES = sys.argv[1:4]
os.makedirs(m.STORES, exist_ok=True)
say = lambda **j: print(json.dumps(j), flush=True)
def patient(d, *args):
    began = time.time()
    while True:
        try: d.run(*args); return round(1000 * (time.time() - began))
        except SystemExit as error:
            if 'timed out' not in str(error) or time.time() - began > 3000: raise
for size in (100000, 200000, 400000):
    m.fill(f'{P}/cf-old', pattern, 'mailbox', size)
    for label in ('base', 'second'):
        port = m.free_port(); work = f'{m.STORES}/run-{port}'; m.copy(f'{m.STORES}/mailbox-{size}', work)
        old = open(f'{work}/port').read(); settings = f'{work}/deployment/server.json'
        text = open(settings).read(); open(settings, 'w').write(text.replace(old, port))
        d = m.Deployment(f'{P}/cf-{label}', work, port); app = open(f'{work}/app').read().replace(old, port); d.start()
        try:
            press = lambda k: patient(d, 'call', f'{app}/select', json.dumps({'conversation': f'q{k}'}))
            first = press(0); later = [press(k) for k in range(1, 200)]; time.sleep(20)
        finally: d.stop()
        lines = [l.strip() for l in open(f'{work}/err.log')]
        merges = [tuple(map(int, re.match(r'MERGE step (\d+) limit (\d+) ok (?:true|false) in (\d+) ms', l).groups())) + ('ok true' in l,) for l in lines if l.startswith('MERGE')]
        big = [l for a, b in zip(lines, lines[1:]) for l in (a + ' | ' + b,) if a.startswith('PAGES') and int(a.split()[1]) > 600]
        formats = []
        for f in glob.glob(f'{work}/deployment/**/*.sqlite', recursive=True):
            c = sqlite3.connect(f)
            if c.execute("select 1 from sqlite_master where name='search_formats'").fetchall(): formats += c.execute('select * from search_formats').fetchall()
        say(rows=size, build=label, first_save_ms=first, later_max=max(later), merges=len(merges), not_done=sum(not x[3] for x in merges), longest_merges=sorted(merges, key=lambda x: -x[2])[:6],
            single_term=[x for x in merges if x[1] > 512], big=big[:12], retired=lines.count('RETIRED'), formats=formats, tail=lines[-3:])
        shutil.rmtree(work, ignore_errors=True)
    shutil.rmtree(f'{m.STORES}/mailbox-{size}', ignore_errors=True)

"""Which transactions merge the segments of a text index after it was built again, and whether it stays in use.
merges.py <folder with cf-old, cf-base, cf-second> <main.ts> <work folder>"""
import glob, json, os, re, shutil, sqlite3, statistics, sys, threading, time
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import stores as m
P, pattern, m.STORES = sys.argv[1:4]
os.makedirs(m.STORES, exist_ok=True)
PARTS = [(0, 300), (300, 1200), (1200, 2400)]
at = lambda values, part: sorted(values)[min(len(values) - 1, int(part * len(values)))]
say = lambda **j: print(json.dumps(j), flush=True)
def patient(d, *args):
    began = time.time()
    while True:
        try: d.run(*args); return round(1000 * (time.time() - began))
        except SystemExit as error:
            if 'timed out' not in str(error) or time.time() - began > 3000: raise
for size in (100000, 200000, 400000):
    m.fill(f'{P}/cf-old', pattern, 'mailbox', size)
    for run, label in [(run, label) for run in range(1, 6) for label in ('base', 'second')]:
        port = m.free_port(); work = f'{m.STORES}/run-{port}'; m.copy(f'{m.STORES}/mailbox-{size}', work)
        old = open(f'{work}/port').read(); settings = f'{work}/deployment/server.json'
        text = open(settings).read(); open(settings, 'w').write(text.replace(old, port))
        d = m.Deployment(f'{P}/cf-{label}', work, port); app = open(f'{work}/app').read().replace(old, port); d.start()
        try:
            press = lambda k: patient(d, 'call', f'{app}/select', json.dumps({'conversation': f'q{k}'}))
            beside = []
            other = threading.Thread(target=lambda: (time.sleep(.3), beside.append(press(1000))))
            other.start(); first = press(0); other.join()
            # The saves after the rebuild, and how much of the log each part of them wrote.
            later, marks = [], []
            for a, b in PARTS:
                marks.append(len(open(f'{work}/err.log').readlines()))
                later += [press(k) for k in range(a + 1, b + 1)]
            marks.append(len(open(f'{work}/err.log').readlines())); time.sleep(20)
        finally: d.stop()
        lines = [l.strip() for l in open(f'{work}/err.log')]
        merges = [tuple(map(int, re.match(r'MERGE step (\d+) limit (\d+) ok (?:true|false) in (\d+) ms', l).groups())) + ('ok true' in l,) for l in lines if l.startswith('MERGE')]
        end = next((i for i, l in enumerate(lines) if l.startswith('TEXT build')), 0)
        pages = lambda part: sorted((int(l.split()[1]) for l in part if l.startswith('PAGES')), reverse=True)
        # A merge prints its line just after the pages of its transaction.
        merged = sorted(((int(a.split()[1]), int(b.split()[2])) for a, b in zip(lines, lines[1:]) if a.startswith('PAGES') and b.startswith('MERGE') and 'ok true' in b), reverse=True)
        formats = []
        for f in glob.glob(f'{work}/deployment/**/*.sqlite', recursive=True):
            c = sqlite3.connect(f)
            if c.execute("select 1 from sqlite_master where name='search_formats'").fetchall(): formats += c.execute('select * from search_formats').fetchall()
        parts = []
        for (a, b), x, y in zip(PARTS, marks, marks[1:]):
            own, mine = later[a:b], [l for l in lines[x:y] if l.startswith('MERGE')]
            took = [int(re.search(r' in (\d+) ms', l).group(1)) for l in mine]
            parts.append(dict(saves=[a, b], median=statistics.median(own), p95=at(own, .95), p99=at(own, .99), max=max(own), merges=len(mine), merge_ms=sum(took), longest_merge_ms=max(took, default=0), pages=sum(pages(lines[x:y])), largest_transaction=max(pages(lines[x:y]), default=0)))
        say(rows=size, run=run, build=label, first_save_ms=first, another_save_ms=beside[0], parts=parts, all_saves=later)
        shutil.rmtree(work, ignore_errors=True)
    shutil.rmtree(f'{m.STORES}/mailbox-{size}', ignore_errors=True)

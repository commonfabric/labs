"""Which transactions merge the segments of a text index after it was built again, and whether it stays in use.
merges.py <folder with cf-old, cf-base, cf-second> <main.ts> <work folder>"""
import glob, json, os, re, shutil, sqlite3, statistics, sys, threading, time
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
    for run, label in [(run, label) for run in range(1, 4) for label in ('base', 'second')]:
        port = m.free_port(); work = f'{m.STORES}/run-{port}'; m.copy(f'{m.STORES}/mailbox-{size}', work)
        old = open(f'{work}/port').read(); settings = f'{work}/deployment/server.json'
        text = open(settings).read(); open(settings, 'w').write(text.replace(old, port))
        d = m.Deployment(f'{P}/cf-{label}', work, port); app = open(f'{work}/app').read().replace(old, port); d.start()
        try:
            press = lambda k: patient(d, 'call', f'{app}/select', json.dumps({'conversation': f'q{k}'}))
            beside = []
            other = threading.Thread(target=lambda: (time.sleep(.3), beside.append(press(1000))))
            other.start(); first = press(0); other.join()
            later = [press(k) for k in range(1, 800)]; time.sleep(20)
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
        say(rows=size, run=run, build=label, first_save_ms=first, another_save_ms_begun_300_ms_later=beside[0], later_median=statistics.median(later), later_95=sorted(later)[int(.95 * len(later))], later_99=sorted(later)[int(.99 * len(later))], later_max=max(later), slow_ones=[(k, v) for k, v in enumerate(later) if v > 60][:20], pages_in_build=pages(lines[:end])[:5], transactions_in_build=len(pages(lines[:end])), pages_later=pages(lines[end:])[:8], merge_pages_and_step=merged[:8], merges=len(merges), not_done=sum(not x[3] for x in merges), longest_merges=sorted(merges, key=lambda x: -x[2])[:6],
            single_term=[x for x in merges if x[1] > 512], retired=lines.count('RETIRED'), formats=formats)
        shutil.rmtree(work, ignore_errors=True)
    shutil.rmtree(f'{m.STORES}/mailbox-{size}', ignore_errors=True)

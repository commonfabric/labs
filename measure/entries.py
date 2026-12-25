"""What the entries for changes cost each save, with two programs in turns.
entries.py <folder with cf-base and cf-new> <work folder> [sizes] [samples] [turns] [indexes]"""
import glob, json, os, random, shutil, sqlite3, sys, time
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import stores as m
P, m.STORES = sys.argv[1:3]
arg = lambda n, d: sys.argv[n] if len(sys.argv) > n else d
SIZES, SAMPLES, TURNS = [int(n) for n in arg(3, '10000,100000').split(',')], int(arg(4, '60')), int(arg(5, '5'))
INDEXES = [int(n) for n in arg(6, '1,3,6').split(',')]
os.makedirs(m.STORES, exist_ok=True)
say = lambda **j: print('RESULT ' + json.dumps(j), flush=True)
LABELS = ('base', 'new')


def pattern(indexes):
    """A list with the owner's index and one for each order that a view reads."""
    orders = range(indexes - 1); path = f'{m.STORES}/list-{indexes}.tsx'
    views = ''.join(f'by{n}:s.items.toSorted((a,b)=>b.o{n}-a.o{n}).slice(0,20),' for n in orders)
    # The orders are spread over the list, as senders and topics are.
    row = 'title:`Message ${n}`,body:`This is the generated text of message ${n}, as long as a short mail.`,marks:0,' + ','.join(
        f'o{n}:(n*{7919 + 2 * n}+{n})%1000003' for n in range(5))
    open(path, 'w').write(f'''
import {{pattern,handler,type PatternState,type Default}} from '@commonfabric/pattern-language';
interface Item {{title:string; body:string; marks:number; {';'.join(f'o{n}:number' for n in range(5))}}}
interface State {{items:Default<Item[],[]>}}
const fill=handler<{{from:number;count:number}},State>(({{from,count}},s)=>{{
    for(let n=from;n<from+count;n++) s.items.push({{{row}}});
}});
const mark=handler<{{item:Item}},State>(({{item}})=>{{ item.marks+=1; }});
const move=handler<{{item:Item;to:number}},State>(({{item,to}})=>{{ item.o0=to; }});
export const List=pattern((s:PatternState<State>)=>({{fill:fill(s),mark:mark(s),move:move(s),{views}
    first:s.items.filter(i=>i.title==="Message 1").slice(0,1)}}));
''')
    return path


size_of = lambda work: sum(os.path.getsize(f) for f in glob.glob(f'{work}/deployment/**/space.sqlite', recursive=True))
records = lambda path: [e for e in map(json.loads, open(path)) if e['request'] == 'event']


def entries(work):
    """Entries of each index, and the bytes that they take in the file."""
    found = {}, 0
    for file in glob.glob(f'{work}/deployment/**/space.sqlite', recursive=True):
        db = sqlite3.connect(file)
        counts = dict(db.execute('SELECT idx, count(*) FROM change_index GROUP BY idx').fetchall())
        held = db.execute('SELECT total(length(key)+length(id)+16) FROM change_index').fetchone()[0]
        db.close()
        if held > found[1]: found = counts, held
    return found


def fill(label, indexes, rows):
    port = m.free_port(); work = f'{m.STORES}/{label}-{indexes}-{rows}'
    shutil.rmtree(work, ignore_errors=True); os.makedirs(work)
    d = m.Deployment(f'{P}/cf-{label}', work, port)
    d.run('keygen', f'{work}/owner.key')
    d.run('init', f'{work}/deployment', '--creator-key', f'{work}/owner.key', '--creator-limit', '64', '--listen', f'127.0.0.1:{port}')
    d.start(f'{work}/fill.log')
    try:
        space = json.loads(d.run('create'))['address']
        lineage = json.loads(d.run('save', space, pattern(indexes), '--first'))['lineage']
        app = json.loads(d.run('instantiate', space, lineage))['instance']
        start, began = len(records(f'{work}/fill.log')), time.time()
        for n in range(0, rows, 200): d.run('call', f'{app}/fill', json.dumps({'from': n, 'count': min(200, rows - n)}))
        took = time.time() - began
    finally: d.stop()
    log = records(f'{work}/fill.log')[start:]
    open(f'{work}/app', 'w').write(app); open(f'{work}/port', 'w').write(port)
    counts, held = entries(work)
    mean = lambda rows, f: round(sum(map(f, rows)) / len(rows), 1)
    say(what='fill', build=label, indexes=indexes, rows=rows, rows_per_second=round(rows / took), batch_ms=mean(log, lambda e: e['micros'] / 1000), last_batches_ms=mean(log[-50:], lambda e: e['micros'] / 1000),
        last_batches_mb=round(sum(e['writer']['bytes_written'] for e in log[-50:]) / 50 / 1e6, 2), last_batches_pages=mean(log[-50:], lambda e: e['writer']['pages_read']), file_bytes=size_of(work), entries=counts, entry_bytes=held)
    return work


def run(label, store, indexes, rows, turn):
    port = m.free_port(); work = f'{m.STORES}/run-{port}'; m.copy(store, work)
    old = open(f'{work}/port').read(); settings = f'{work}/deployment/server.json'
    text = open(settings).read(); open(settings, 'w').write(text.replace(old, port))
    app = open(f'{work}/app').read().replace(old, port); log = f'{work}/run.log'
    d = m.Deployment(f'{P}/cf-{label}', work, port); d.start(log)
    rng, figures = random.Random(turn), {}
    try:
        view = json.loads(d.run('read', f'{app}/' + ('by0' if indexes > 1 else 'first')))
        refs = [e['address'] for e in view['edits'] if e.get('fields')]
        steps = [('add', lambda n: ('fill', {'from': rows + n + 1000 * turn, 'count': 1})), ('add 20', lambda n: ('fill', {'from': rows + 100 * n + 100000 * turn, 'count': 20})),
                 ('change a field', lambda n: ('mark', {'item': rng.choice(refs)})), ('change an order', lambda n: ('move', {'item': rng.choice(refs), 'to': rng.randrange(1000003)}))]
        for n in range(SAMPLES + 3):
            for name, call in steps:
                verb, value = call(n); d.run('call', f'{app}/{verb}', json.dumps(value))
        log = records(log)
    finally: d.stop()
    assert len(log) == (SAMPLES + 3) * len(steps), len(log)
    for k, (name, _) in enumerate(steps):
        own = log[3 * len(steps) + k::len(steps)]
        say(what=name, build=label, indexes=indexes, rows=rows, turn=turn, ms=[round(e['micros'] / 1000, 2) for e in own], pages=sum(e['writer']['pages_read'] + e['pages_read'] for e in own) / len(own), written=sum(e['writer']['bytes_written'] for e in own) / len(own))
    shutil.rmtree(work, ignore_errors=True)


print('cores', os.cpu_count(), 'load', os.getloadavg(), flush=True)
for rows in SIZES:
    for indexes in INDEXES:
        for label in LABELS + LABELS[::-1]: fill(label, indexes, rows)
        for turn in range(1, TURNS + 1):
            for label in LABELS if turn % 2 else LABELS[::-1]: run(label, f'{m.STORES}/{label}-{indexes}-{rows}', indexes, rows, turn)
        for label in LABELS: shutil.rmtree(f'{m.STORES}/{label}-{indexes}-{rows}', ignore_errors=True)

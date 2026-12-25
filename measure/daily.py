"""What everyday saves and reads cost, with two programs in turns.
daily.py <folder with cf-base and cf-new> <work folder> [sizes] [samples] [turns]"""
import glob, json, os, random, shutil, sys, time
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import stores as m
P, m.STORES = sys.argv[1:3]
SIZES = [int(n) for n in (sys.argv[3] if len(sys.argv) > 3 else '10000,100000').split(',')]
SAMPLES, TURNS = int(sys.argv[4]) if len(sys.argv) > 4 else 200, int(sys.argv[5]) if len(sys.argv) > 5 else 5
os.makedirs(m.STORES, exist_ok=True)
say = lambda **j: print('RESULT ' + json.dumps(j), flush=True)
LABELS = ('base', 'new')
SOURCE = f'{m.STORES}/daily.tsx'
open(SOURCE, 'w').write('''
import {pattern,handler,type PatternState,type Default,type PerUser} from '@commonfabric/pattern-language';
interface Item {title:string; body:string; at:number; marks:Default<number,0>}
interface State {items:Default<Item[],[]>; selected:PerUser<Default<string,"">>}
const row=(n:number)=>({title:`Message ${n}`,body:`This is the generated text of message ${n}, about as long as the first lines of a mail.`,at:n});
const fill=handler<{from:number;count:number},State>(({from,count},s)=>{ for(let i=0;i<count;i++) s.items.push(row(from+i)); });
const add=handler<{n:number},State>(({n},s)=>{ s.items.push(row(n)); });
const mark=handler<{item:Item},State>(({item})=>{ item.marks+=1; });
const open=handler<{item:Item},State>(({item},s)=>{ s.selected=item.body; });
export const List=pattern((s:PatternState<State>)=>({
    fill:fill(s),add:add(s),mark:mark(s),open:open(s),
    newest:s.items.toSorted((a,b)=>b.at-a.at).slice(0,50),
    oldest:s.items.toSorted((a,b)=>a.at-b.at).slice(0,50),
    shown:s.selected,
}));
''')
size_of = lambda work: sum(os.path.getsize(f) for f in glob.glob(f'{work}/deployment/**/space.sqlite', recursive=True))
records = lambda path: [json.loads(l) for l in open(path)] if os.path.exists(path) else []


def fill(label, rows):
    port = m.free_port(); work = f'{m.STORES}/{label}-{rows}'
    shutil.rmtree(work, ignore_errors=True); os.makedirs(work)
    d = m.Deployment(f'{P}/cf-{label}', work, port)
    d.run('keygen', f'{work}/owner.key')
    d.run('init', f'{work}/deployment', '--creator-key', f'{work}/owner.key', '--creator-limit', '64', '--listen', f'127.0.0.1:{port}')
    d.start()
    try:
        space = json.loads(d.run('create'))['address']
        lineage = json.loads(d.run('save', space, SOURCE, '--first'))['lineage']
        app = json.loads(d.run('instantiate', space, lineage))['instance']
        began = time.time()
        for start in range(0, rows, 100):
            d.run('call', f'{app}/fill', json.dumps({'from': start, 'count': min(100, rows - start)}))
        took = time.time() - began
    finally: d.stop()
    open(f'{work}/app', 'w').write(app); open(f'{work}/port', 'w').write(port)
    say(what='fill', build=label, rows=rows, rows_per_second=round(rows / took), file_bytes=size_of(work))
    return work


def run(label, store, rows, turn):
    port = m.free_port(); work = f'{m.STORES}/run-{port}'; m.copy(store, work)
    old = open(f'{work}/port').read(); settings = f'{work}/deployment/server.json'
    text = open(settings).read(); open(settings, 'w').write(text.replace(old, port))
    app = open(f'{work}/app').read().replace(old, port); log = f'{work}/run.log'
    d = m.Deployment(f'{P}/cf-{label}', work, port); d.start(log)
    rng = random.Random(turn); figures = {}
    try:
        # Ten rounds of saves and reads must not need the whole list.
        views = [json.loads(d.run('read', f'{app}/{v}', '--named')) for v in ('newest', 'oldest')]
        refs = [[e['address'] for e in v['edits'] if e.get('fields')] for v in views]
        assert all(len(r) == 50 for r in refs), [len(r) for r in refs]
        steps = [('add a row after a change', 'event', lambda: ('call', f'{app}/add', json.dumps({'n': rows + 2 * n}))),
                 ('add a row after an added one', 'event', lambda: ('call', f'{app}/add', json.dumps({'n': rows + 2 * n + 1}))),
                 ('newest 50', 'subscribe', lambda: ('read', f'{app}/newest')),
                 ('change a new row', 'event', lambda: ('call', f'{app}/mark', json.dumps({'item': rng.choice(refs[0])}))),
                 ('change an old row', 'event', lambda: ('call', f'{app}/mark', json.dumps({'item': rng.choice(refs[1])}))),
                 ('choose a row', 'event', lambda: ('call', f'{app}/open', json.dumps({'item': rng.choice(refs[n % 2])}))),
                 ('open the row', 'subscribe', lambda: ('read', f'{app}/shown'))]
        for n in range(SAMPLES + 5):
            for name, kind, command in steps:
                seen = len(records(log)) if n == 0 else at
                began = time.time(); d.run(*command()); client = 1000 * (time.time() - began)
                with open(log) as f: lines = f.readlines()
                at = len(lines); own = [json.loads(l) for l in lines[seen:]]
                own = [e for e in own if e['request'] == kind]
                assert len(own) == 1, (name, own)
                e = own[0]
                # The first rounds open the store.
                if n >= 5: figures.setdefault(name, []).append((e['micros'] / 1000, e['pages_read'] + e['writer']['pages_read'], e['writer']['bytes_written'], e['rows_read'] + e['writer']['rows_read'], client, e['rows_decoded'] + e['writer']['rows_decoded']))
    finally: d.stop()
    for name, values in figures.items():
        ms, pages, written, read, client, decoded = zip(*values)
        say(what=name, build=label, rows=rows, turn=turn, ms=[round(v, 2) for v in ms], pages=sum(pages) / len(pages), written=sum(written) / len(written), rows_read=sum(read) / len(read), decoded=sum(decoded) / len(decoded), client=sorted(client)[len(client) // 2])
    shutil.rmtree(work, ignore_errors=True)


print('cores', os.cpu_count(), 'load', os.getloadavg(), flush=True)
for rows in SIZES:
    for label in LABELS + LABELS[::-1]: fill(label, rows)
    for turn in range(1, TURNS + 1):
        for label in LABELS if turn % 2 else LABELS[::-1]: run(label, f'{m.STORES}/{label}-{rows}', rows, turn)
    for label in LABELS: shutil.rmtree(f'{m.STORES}/{label}-{rows}', ignore_errors=True)

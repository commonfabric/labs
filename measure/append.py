"""What it costs to add a row to a list, with two programs in turns.
append.py <folder with cf-base and cf-new> <work folder>"""
import glob, json, os, shutil, statistics, sys, time
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import stores as m
P, m.STORES = sys.argv[1:3]
os.makedirs(m.STORES, exist_ok=True)
say = lambda **j: print('RESULT ' + json.dumps(j), flush=True)
LABELS = ('base', 'new')


def pattern(fields):
    names = [f'f{n}' for n in range(fields)]
    row = lambda i: '{' + ','.join(f'{f}:`value {n} of row ${{{i}}}`' for n, f in enumerate(names)) + '}'
    path = f'{m.STORES}/list-{fields}.tsx'
    open(path, 'w').write(f'''
import {{pattern,handler,type PatternState,type Default}} from '@commonfabric/pattern-language';
interface Item {{{';'.join(f + ':string' for f in names)}}}
interface State {{items:Default<Item[],[]>; other:Default<number,0>}}
const fill=handler<{{from:number;count:number}},State>(({{from,count}},s)=>{{
    for(let i=0;i<count;i++) s.items.push({row('from+i')});
}});
const add=handler<{{n:number}},State>(({{n}},s)=>{{ s.items.push({row('n')}); }});
const edit=handler<{{n:number}},State>(({{n}},s)=>{{ const i=s.items.find(x=>x.f0===`value 0 of row ${{n}}`); if(i) i.{names[-1]}=`edited ${{n}}`; }});
const touch=handler<void,State>((_,s)=>{{ s.other=s.other+1; }});
export const List=pattern((s:PatternState<State>)=>({{fill:fill(s),add:add(s),touch:touch(s),edit:edit(s),other:s.other}}));
''')
    return path


def size_of(work):
    return sum(os.path.getsize(f) for f in glob.glob(f'{work}/deployment/**/space.sqlite', recursive=True))


def fill(label, fields, rows):
    port = m.free_port(); work = f'{m.STORES}/{label}-{fields}-{rows}'
    shutil.rmtree(work, ignore_errors=True); os.makedirs(work)
    d = m.Deployment(f'{P}/cf-{label}', work, port)
    d.run('keygen', f'{work}/owner.key')
    d.run('init', f'{work}/deployment', '--creator-key', f'{work}/owner.key', '--creator-limit', '64', '--listen', f'127.0.0.1:{port}')
    d.start(f'{work}/fill.log')
    try:
        space = json.loads(d.run('create'))['address']
        lineage = json.loads(d.run('save', space, pattern(fields), '--first'))['lineage']
        app = json.loads(d.run('instantiate', space, lineage))['instance']
        empty = sum(1 for _ in open(f'{work}/fill.log')); began = time.time()
        for start in range(0, rows, 200):
            d.run('call', f'{app}/fill', json.dumps({'from': start, 'count': min(200, rows - start)}))
        took = time.time() - began
    finally: d.stop()
    log = events(f'{work}/fill.log', empty)
    open(f'{work}/app', 'w').write(app); open(f'{work}/port', 'w').write(port)
    say(what='fill', build=label, fields=fields, rows=rows, rows_per_second=round(rows / took), server_ms_per_batch=statistics.median(e['micros'] for e in log) / 1000,
        last_batches_ms=statistics.median(e['micros'] for e in log[-50:]) / 1000, bytes_written_per_row=round(sum(e['writer']['bytes_written'] for e in log) / rows), file_bytes=size_of(work))
    return work


def events(path, skip=0):
    return [e for e in [json.loads(l) for l in open(path)][skip:] if e['request'] == 'event']


def run(label, store, fields, rows, turn):
    port = m.free_port(); work = f'{m.STORES}/run-{port}'; m.copy(store, work)
    old = open(f'{work}/port').read(); settings = f'{work}/deployment/server.json'
    text = open(settings).read(); open(settings, 'w').write(text.replace(old, port))
    app = open(f'{work}/app').read().replace(old, port); log = f'{work}/run.log'
    before = size_of(work)
    d = m.Deployment(f'{P}/cf-{label}', work, port); d.start(log)
    try:
        began = time.time(); d.run('call', f'{app}/touch', '{}'); opened = time.time() - began
        client, marks = {}, {}
        for part, touch in (('adds in a row', None), ('adds between other saves', 'touch'), ('adds after an edit of the list', 'edit')):
            marks[part] = len(events(log)); client[part] = []
            for n in range(60):
                if touch: d.run('call', f'{app}/{touch}', json.dumps({'n': n}) if touch == 'edit' else '{}')
                began = time.time(); d.run('call', f'{app}/add', json.dumps({'n': n})); client[part].append(1000 * (time.time() - began))
        log = events(log)
    finally: d.stop()
    for part, at in marks.items():
        own = log[at:at + 60] if part == 'adds in a row' else log[at + 1:at + 120:2]
        assert len(own) == 60, (part, len(own))
        pick = lambda f: statistics.median(map(f, own))
        say(what=part, build=label, store=os.path.basename(store).split('-')[0], fields=fields, rows=rows, turn=turn, server_ms=pick(lambda e: e['micros'] / 1000), server_ms_95=sorted(e['micros'] for e in own)[56] / 1000,
            client_ms=round(statistics.median(client[part]), 1), first_ms=own[0]['micros'] / 1000, bytes_written=pick(lambda e: e['writer']['bytes_written']), pages_read=pick(lambda e: e['writer']['pages_read'] + e['pages_read']), transactions=pick(lambda e: e['writer']['transactions']))
    say(what='open', build=label, store=os.path.basename(store).split('-')[0], fields=fields, rows=rows, turn=turn, first_save_ms=round(1000 * opened), file_before=before, file_after=size_of(work))
    shutil.rmtree(work, ignore_errors=True)


print('cores', os.cpu_count(), 'load', os.getloadavg(), flush=True)
for fields in (2, 20):
    for rows in (100, 10000, 100000):
        for label in LABELS + LABELS[::-1]: fill(label, fields, rows)
        stores = {label: f'{m.STORES}/{label}-{fields}-{rows}' for label in LABELS}
        for turn in range(1, 6):
            for label in LABELS if turn % 2 else LABELS[::-1]: run(label, stores[label], fields, rows, turn)
        for store in stores.values(): shutil.rmtree(store, ignore_errors=True)

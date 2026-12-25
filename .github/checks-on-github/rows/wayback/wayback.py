"""Checks that two builds of the server agree about a text index whose build was stopped.

  wayback.py <new cf> <old cf> <main.ts> <messages>

The store is filled with generated mail by the new build. Its index is then marked as out of date,
as after an update of the text index. One build begins to build the index again and is killed. The
other build opens the store, saves a message and searches. The results have to be those of the
index before. All data is generated.
"""
import json, os, random, shutil, signal, sqlite3, subprocess, sys, time
import stores as m

NEW, OLD, PATTERN, SIZE = sys.argv[1], sys.argv[2], sys.argv[3], int(sys.argv[4])
ROOT = m.STORES = os.path.join(os.path.dirname(os.path.abspath(__file__)), 'wayback-stores')


def database(work):
    found = []
    for folder, _, names in os.walk(f'{work}/deployment'):
        for name in names:
            path = os.path.join(folder, name)
            if name.endswith(('-wal', '-shm')) or os.path.getsize(path) < 100000:
                continue
            with open(path, 'rb') as file:
                if file.read(15) == b'SQLite format 3':
                    found.append(path)
    return max(found, key=os.path.getsize)


def state(path):
    db = sqlite3.connect(f'file:{path}?mode=ro', uri=True, timeout=1)
    try:
        return db.execute('SELECT idx, format, ready FROM search_formats').fetchall()
    finally:
        db.close()


def entries(path):
    """The rows that have an entry in the index, whatever its state."""
    db = sqlite3.connect(f'file:{path}?mode=ro', uri=True, timeout=1)
    try:
        names = [n for (n,) in db.execute("SELECT name FROM sqlite_schema WHERE name LIKE '%docsize'")]
        return {n: db.execute(f'SELECT count(*) FROM "{n}"').fetchone()[0] for n in names}
    finally:
        db.close()


def message(number, word):
    return {'batch': [dict(key=f'late{number}', conversation='late', sender='late', subject=word, snippet='late',
                           body='', sentAt=1700000000, fromMe=False)]}


def results(d, app, words):
    found = {}
    for word in words:
        d.run('call', f'{app}/search', json.dumps({'text': word}))
        found[word] = d.run('read', f'{app}/hits', '--count', '50')
    return found


def deployment(cf, work):
    return m.Deployment(cf, work, open(f'{work}/port').read())


def stopped(name, cf, source, app, share):
    """Lets `cf` begin to build the index of a copy, and kills it when `share` of the rows has an entry."""
    work = f'{ROOT}/{name}'
    m.copy(source, work)
    path = database(work)
    db = sqlite3.connect(path)
    db.execute("UPDATE search_formats SET format = 0")
    db.commit()
    db.close()
    d = deployment(cf, work)
    d.start()
    save = subprocess.Popen([cf, 'call', f'{app}/append', json.dumps(message(1, 'lost'))], env=d.env,
                            stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
    began, seen = time.time(), None
    while time.time() - began < 600:
        try:
            now, count = state(path), max(entries(path).values())
        except sqlite3.OperationalError:
            continue
        if any(ready == 0 for _, _, ready in now) and SIZE * share < count < SIZE * .97:
            d.server.send_signal(signal.SIGKILL)
            d.server.wait()
            seen = count
            break
        if save.poll() is not None:
            break
        time.sleep(.005)
    save.kill()
    save.wait()
    d.stop()
    if seen is None:
        raise SystemExit(f'{name}: the build ended before it could be stopped')
    now = state(path)
    print(f'STOPPED {name}: at {seen}, after it {now} {entries(path)}', flush=True)
    assert any(ready != 1 for _, _, ready in now), 'the index counts as finished'
    return work


def opened(name, cf, work, app, words, expected):
    d = deployment(cf, work)
    d.start()
    try:
        began = time.time()
        d.run('call', f'{app}/append', json.dumps(message(2, 'afterwards')))
        took = time.time() - began
        found = results(d, app, words)
        late = results(d, app, ['afterwards'])['afterwards']
    finally:
        d.stop()
    different = [word for word in words if found[word] != expected[word]]
    path = database(work)
    print(f'OPENED {name}: first save {took:.1f} s, {len(words)} searches, {len(different)} differ, '
          f'state {state(path)} {entries(path)}', flush=True)
    assert not different, different[:5]
    assert late != expected['zzzzz'], 'the message saved afterwards is not found'


def main():
    shutil.rmtree(ROOT, ignore_errors=True)
    os.makedirs(ROOT)
    m.fill(NEW, PATTERN, 'many', SIZE)
    source = f'{ROOT}/many-{SIZE}'
    app = open(f'{source}/app').read()
    words = open(f'{source}/words').read().split()
    # The first words are frequent, and the later ones are in a few messages.
    words = [*words[:20], *random.Random(2).sample(words[20:3000], 80), 'zzzzz']
    d = deployment(NEW, source)
    d.start()
    expected = results(d, app, words)
    d.stop()
    shutil.rmtree(f'{source}/journal', ignore_errors=True)
    print('STORE', state(database(source)), entries(database(source)),
          'different results', len(set(expected.values())), flush=True)
    for share in (0, .4, .8):
        for name, first, second in [('new then old', NEW, OLD), ('new then new', NEW, NEW), ('old then new', OLD, NEW)]:
            label = f'{name} {share}'
            work = stopped(label.replace(' ', '-'), first, source, app, share)
            opened(label, second, work, app, words, expected)
            shutil.rmtree(work)
    print('PASSED')


main()

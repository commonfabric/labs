"""Measures the reads of a conversation list, and a save beside one, in a row server on this computer.

  measure.py fill <cf> <main.ts> <shape> <size>   fills one store with generated mail
  measure.py run  <shape> <size> <label>=<cf> ... reads it with each build and prints one JSON line per build
  measure.py leave <shape> <size> <label>=<cf> ... the reader of `threads` is stopped after a second, then somebody saves

<main.ts> is runtime/core/workloads/mail/main.ts of a labs checkout. The stores are kept in
./stores beside this file. A run works on a copy, so a store can be used again.
Shapes: few      10 conversations
        many     2,000 conversations, used evenly
        busy     as many, but the newest 600 messages are in one conversation
        mailbox  20,000 conversations, the newest 600 messages in one of them
        crowd    as mailbox, but the newest 10,000 messages are in 10 conversations
"""
import hashlib, json, os, random, shutil, socket, statistics, subprocess, sys, time

HERE = os.path.dirname(os.path.abspath(__file__))
STORES = os.path.join(HERE, 'stores')
READS = 5          # reads of each view
LIMIT = 600        # seconds until a read is stopped; the CLI itself gives up after 60
OLD_PORT = 'port'  # file with the port that a store was filled with


def free_port():
    with socket.socket() as s:
        s.bind(('127.0.0.1', 0))
        return str(s.getsockname()[1])


def copy(source, target):
    shutil.rmtree(target, ignore_errors=True)
    clone = ['cp', '-c', '-r'] if sys.platform == 'darwin' else ['cp', '--reflink=auto', '-r']
    subprocess.run([*clone, source, target], check=True)


class Deployment:
    """One server process on the files in `work`."""

    def __init__(self, cf, work, port):
        self.cf, self.work, self.port = cf, work, port
        self.env = {**os.environ, 'CF_SERVER': f'ws://127.0.0.1:{port}', 'CF_KEY_FILE': f'{work}/owner.key',
                    'CF_JOURNAL': f'{work}/journal'}
        self.server = None

    def start(self, log=None):
        env = {**os.environ, **({'CF_WORK_LOG': log} if log else {})}
        errors = f'{self.work}/err.log'
        self.server = subprocess.Popen([self.cf, 'serve', f'{self.work}/deployment'], env=env,
                                       stdout=open(f'{self.work}/out.log', 'w'), stderr=open(errors, 'w'))
        while 'listening' not in open(errors).read():
            time.sleep(.1)
            if self.server.poll() is not None:
                raise SystemExit('the server ended: ' + open(errors).read()[-500:])

    def stop(self):
        if self.server and self.server.poll() is None:
            self.server.terminate()
            try:
                self.server.wait(120)
            except subprocess.TimeoutExpired:
                self.server.kill()
                self.server.wait()

    def run(self, *args):
        r = subprocess.run([self.cf, *args], capture_output=True, text=True, env=self.env)
        if r.returncode:
            raise SystemExit(f'cf {args[0]} failed: {r.stdout[-500:]} {r.stderr[-500:]}')
        return r.stdout


def conversation(rng, shape, i, size):
    if shape == 'few':
        return f'c{rng.randrange(10)}'
    if shape == 'crowd' and i >= size - 10000:
        return f'crowd{rng.randrange(10)}'
    if shape in ('busy', 'mailbox') and i >= size - 600:
        return 'busy'
    return f'c{rng.randrange(20000 if shape in ("mailbox", "crowd") else 2000)}'


def fill(cf, pattern, shape, size):
    work, port = f'{STORES}/filling-{shape}-{size}', free_port()
    shutil.rmtree(work, ignore_errors=True)
    os.makedirs(work)
    d = Deployment(cf, work, port)
    d.run('keygen', f'{work}/owner.key')
    d.run('init', f'{work}/deployment', '--creator-key', f'{work}/owner.key', '--creator-limit', '64',
          '--listen', f'127.0.0.1:{port}')
    d.start()
    try:
        space = json.loads(d.run('create'))['address']
        lineage = json.loads(d.run('save', space, pattern, '--first'))['lineage']
        app = json.loads(d.run('instantiate', space, lineage))['instance']
        rng = random.Random(1)
        words = [''.join(rng.choice('abcdefghijklmnoprstuvw') for _ in range(rng.randint(3, 9)))
                 for _ in range(20000)]
        text = lambda n: ' '.join(words[int(rng.paretovariate(1)) % 20000] for _ in range(n))
        began = time.time()
        for start in range(0, size, 200):
            d.run('call', f'{app}/append', json.dumps({'batch': [
                dict(key=f'k{i:08}{rng.getrandbits(64):x}', conversation=conversation(rng, shape, i, size),
                     sender=text(2), subject=text(8), snippet=text(22), body='',
                     sentAt=1700000000 + i * 60, fromMe=False)
                for i in range(start, min(start + 200, size))]}))
        print(f'{shape} {size}: {size / (time.time() - began):.0f} rows/s')
    finally:
        d.stop()
    open(f'{work}/app', 'w').write(app)
    open(f'{work}/words', 'w').write(' '.join(words))
    open(f'{work}/{OLD_PORT}', 'w').write(port)
    shutil.rmtree(f'{work}/journal', ignore_errors=True)
    shutil.rmtree(f'{STORES}/{shape}-{size}', ignore_errors=True)
    os.rename(work, f'{STORES}/{shape}-{size}')


def instructions(pid):
    """Millions of instructions that a process has executed, on macOS, or None."""
    if not os.path.exists(f'{HERE}/once'):
        if sys.platform != 'darwin' or subprocess.run(['cc', '-o', f'{HERE}/once', f'{HERE}/once.c']).returncode:
            return None
    return int(subprocess.run([f'{HERE}/once', str(pid)], capture_output=True, text=True).stdout) / 1e6


def leave(shape, size, label, cf):
    port = free_port()
    work = f'{STORES}/run-{port}'
    copy(f'{STORES}/{shape}-{size}', work)
    old = open(f'{work}/{OLD_PORT}').read()
    settings = f'{work}/deployment/server.json'
    text = open(settings).read()
    open(settings, 'w').write(text.replace(old, port))
    app = open(f'{work}/app').read().replace(old, port)
    d = Deployment(cf, work, port)
    result = dict(build=label, shape=shape, size=size, load=round(os.getloadavg()[0]), save_after_leaving_ms=[])

    def read():
        return subprocess.Popen([cf, 'read', f'{app}/threads', '--count', '50'],
                                env={**d.env, 'CF_JOURNAL': f'{work}/journal-read'},
                                stdout=open(f'{work}/answer', 'w'), stderr=open(f'{work}/read.err', 'w'))

    def save(k):
        began = time.time()
        d.run('call', f'{app}/select', json.dumps({'conversation': f'q{k}'}))
        return round(1000 * (time.time() - began))

    def answer():
        began = time.time()
        assert read().wait(LIMIT) == 0, open(f'{work}/read.err').read()
        plain = json.dumps(json.load(open(f'{work}/answer'))['edits']).replace(port, '')
        return hashlib.sha256(plain.encode()).hexdigest()[:10], round(1000 * (time.time() - began))

    d.start(f'{work}/work.jsonl')
    try:
        save(0)
        result['save_alone_ms'] = statistics.median(save(k) for k in range(1, 6))
        whole, result['whole_read_ms'] = answer()
        for k in range(5):
            save(10 + k)  # an image that a read left in memory no longer fits
            p = read()
            time.sleep(1)
            assert p.poll() is None, 'the read was done within a second'
            p.kill()
            p.wait()
            began = time.time()
            while True:  # the CLI gives up after 60 s
                try:
                    save(20 + k)
                    break
                except SystemExit as error:
                    if 'timed out' not in str(error) or time.time() - began > LIMIT:
                        raise
            result['save_after_leaving_ms'].append(round(1000 * (time.time() - began)))
        result['next_read_is_whole'] = answer()[0] == whole
    finally:
        d.stop()
        shutil.rmtree(work, ignore_errors=True)
    print(json.dumps(result), flush=True)


def run(shape, size, label, cf):
    port = free_port()
    work = f'{STORES}/run-{port}'
    copy(f'{STORES}/{shape}-{size}', work)
    old = open(f'{work}/{OLD_PORT}').read()
    settings = f'{work}/deployment/server.json'
    text = open(settings).read()
    open(settings, 'w').write(text.replace(old, port))
    app = open(f'{work}/app').read().replace(old, port)
    log = f'{work}/work.jsonl'
    d = Deployment(cf, work, port)
    result = dict(build=label, shape=shape, size=size, load=round(os.getloadavg()[0]))

    def entries():
        return [json.loads(line) for line in open(log)] if os.path.exists(log) else []

    def save(k):
        began = time.time()
        d.run('call', f'{app}/select', json.dumps({'conversation': f'q{k}'}))
        return round(1000 * (time.time() - began))

    def read(view):
        return subprocess.Popen([cf, 'read', f'{app}/{view}', '--count', '50'],
                                env={**d.env, 'CF_JOURNAL': f'{work}/journal-read'},
                                stdout=open(f'{work}/answer', 'w'), stderr=open(f'{work}/read.err', 'w'))

    def finished(mark):
        """The entry of the read: the one of the new entries that passed most rows."""
        while len(entries()) == mark:
            time.sleep(.1)
        time.sleep(.2)
        return max(entries()[mark:], key=lambda e: e['rows_read'])

    d.start(log)
    try:
        save(0)
        result['save_alone_ms'] = statistics.median(save(k) for k in range(1, 6))
        for view in ('recent', 'threads'):
            result[f'{view}_ms'], result[f'{view}_minsn'] = [], []
            for _ in range(READS):
                mark, before, began = len(entries()), instructions(d.server.pid), time.time()
                p = read(view)
                try:
                    p.wait(LIMIT)
                except subprocess.TimeoutExpired:
                    p.kill()
                    p.wait()
                if p.returncode:
                    # The server goes on with the read. Its time is in the work log once it has ended.
                    result[f'{view}_gave_up_ms'] = round(1000 * (time.time() - began))
                entry = finished(mark)
                result[f'{view}_ms'].append(round(entry['micros'] / 1000, 1))
                result[f'{view}_rows'] = entry['rows_read']
                if before is not None:
                    result[f'{view}_minsn'].append(round(instructions(d.server.pid) - before))
                if p.returncode:
                    break
                answer = json.load(open(f'{work}/answer'))
                assert answer['edits']
                plain = json.dumps(answer['edits']).replace(port, '')
                result[f'{view}_answer'] = hashlib.sha256(plain.encode()).hexdigest()[:10]
        mark = len(entries())
        p = read('threads')
        time.sleep(.15)
        result['save_beside_ms'] = save(99)
        p.wait()
        result['read_beside_ms'] = round(finished(mark)['micros'] / 1000, 1)
    finally:
        d.stop()
        shutil.rmtree(work, ignore_errors=True)
    print(json.dumps(result), flush=True)


if __name__ == '__main__':
    if len(sys.argv) == 6 and sys.argv[1] == 'fill':
        fill(sys.argv[2], os.path.abspath(sys.argv[3]), sys.argv[4], int(sys.argv[5]))
    elif len(sys.argv) >= 5 and sys.argv[1] in ('run', 'leave'):
        for build in sys.argv[4:]:
            globals()[sys.argv[1]](sys.argv[2], int(sys.argv[3]), *build.split('=', 1))
    else:
        raise SystemExit(__doc__)

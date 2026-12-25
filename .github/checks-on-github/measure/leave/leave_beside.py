"""How long saves wait when the reader of a slow list leaves.

  leave_beside.py <tries> <label>=<cf> ...   uses stores/mailbox-100000 beside this file (measure.py fills it)

The server is restarted before each try, so the store reads the list and it is not in memory. A try:
  1. One person starts to read `threads` of 100,000 messages.
  2. 0.3 s later somebody else saves from a process of their own. The save waits for the read. It uses the same
     key, because a role for a second person has to be confirmed by hand. The server has one turn per space for
     all sessions, whoever they belong to.
  3. 0.4 s later the reader's process is stopped.
  4. When that save has ended, there is one more save, and then somebody reads the whole list.
`other_after_leaving_ms` is the time from 3 until the save of step 2 has ended. It is what a person notices.
Prints one JSON line per build. The times contain the start of a `cf` process (see the `alone` figures).
"""
import json, os, shutil, statistics, subprocess, sys, time

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import measure as m

for name in ('CF_KEY_FILE', 'CF_SERVER', 'CF_DEPLOYMENT', 'CF_JOURNAL'):
    os.environ.pop(name, None)


def measure(tries, label, cf):
    port = m.free_port()
    work = f'{m.STORES}/run-{port}'
    m.copy(f'{m.STORES}/mailbox-100000', work)
    old = open(f'{work}/{m.OLD_PORT}').read()
    settings = f'{work}/deployment/server.json'
    text = open(settings).read()
    open(settings, 'w').write(text.replace(old, port))
    app = open(f'{work}/app').read().replace(old, port)
    d = m.Deployment(cf, work, port)
    owner = d.env
    other = {**owner, 'CF_JOURNAL': f'{work}/journal-other'}

    def start(env, *args):
        return subprocess.Popen([cf, *args], env=env, stdout=subprocess.DEVNULL, stderr=open(f'{work}/call.err', 'w'))

    def save(env, k):
        return start(env, 'call', f'{app}/select', json.dumps({'conversation': f'q{k}'}))

    def done(process, began):
        assert process.wait(m.LIMIT) == 0, open(f'{work}/call.err').read()[-500:]
        return round(1000 * (time.time() - began))

    def read():
        return start({**owner, 'CF_JOURNAL': f'{work}/journal-read'}, 'read', f'{app}/threads', '--count', '50')

    result = dict(build=label, load=round(os.getloadavg()[0]), alone_ms=[], other_after_leaving_ms=[],
                  next_save_ms=[], whole_read_ms=[], read_was_done=0)
    try:
        for k in range(tries):
            d.start()
            for i in range(3):
                began = time.time()
                spent = done(save(other, 10 * k + i), began)
                if i:
                    result['alone_ms'].append(spent)
            reader = read()
            time.sleep(.3)
            waiting = save(other, 10 * k + 5)
            time.sleep(.4)
            early = reader.poll() is None
            reader.kill()
            reader.wait()
            left = time.time()
            spent = done(waiting, left)
            if early:
                result['other_after_leaving_ms'].append(spent)
            else:
                result['read_was_done'] += 1
            began = time.time()
            result['next_save_ms'].append(done(save(owner, 10 * k + 6), began))
            began = time.time()
            result['whole_read_ms'].append(done(read(), began))
            d.stop()
    finally:
        d.stop()
        shutil.rmtree(work, ignore_errors=True)
    result['alone_ms'] = statistics.median(result['alone_ms'])
    print(json.dumps(result), flush=True)


if __name__ == '__main__':
    if len(sys.argv) < 3 or not sys.argv[1].isdigit():
        raise SystemExit(__doc__)
    for build in sys.argv[2:]:
        measure(int(sys.argv[1]), *build.split('=', 1))

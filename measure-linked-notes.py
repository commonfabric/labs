"""Measures notes that link to each other in both directions.

    python3 -I measure-linked-notes.py NEW_DIR main=CF part1=CF part2=CF [CASE ...]

Each CF is the path of a `cf`. For each one and each case, the script starts a
private server on this machine with a new key of its own. It prints one table:
the time to save one more link, the time to read one title, and the longest
time that another write in the same space waited meanwhile. A CASE is a number
of notes that all link to each other, or `ring` for 50 notes of which each links
to three others, and these back. Two cases are ordinary pages: `none` is a note
without links, and `once` a note that links to 200 others, which have no links.
There, saving is a new title for the page or the 200th link, and reading is the
list of the linked titles. Each time is the median of 15 there, because a time
is short. `--rounds=N` repeats all cases N times, with the builds in turns, and
then prints the medians. The case `spaces` prints a second table: how
long a read in an idle space waits while titles are read in other spaces, by the
number of those spaces, of the requests in each, and of the server's workers.
"""

import json
import os
import pathlib
import signal
import socket
import statistics
import subprocess
import sys
import threading
import time

LIMIT = 120
NOTE = """import {handler,isUnavailable,pattern,UI,type Default,type InstanceRef,type PatternState,type RequiresOwner} from "@commonfabric/pattern-language";
type Note = InstanceRef<{shown:string}>;
type State = {title:string;notes:Default<{note:Note}[],[]>};
const rename = handler<{to:string},State>(({to},s)=>{s.title=to;});
const link = handler<RequiresOwner<{links:{note:Note}[]}>,State>(({links},s)=>{for(const {note} of links) s.notes.push({note});});
export const Page = pattern((s:PatternState<State>)=>({
    link:link(s),
    rename:rename(s),
    shown:s.title,
    titles:s.notes.map(n=>({title:isUnavailable(n.note.shown)?"gone":n.note.shown})),
    [UI]:<ul>{s.notes.map(n=><li>{isUnavailable(n.note.shown)?"gone":n.note.shown}</li>)}</ul>
}));
"""


class Late(Exception):
    """`cf` gave up waiting, or a request took longer than LIMIT."""


class Server:
    def __init__(self, binary, base, **settings):
        self.binary, self.base = os.path.abspath(binary), base
        base.mkdir(parents=True)
        with socket.socket() as probe:
            probe.bind(("127.0.0.1", 0))
            port = probe.getsockname()[1]
        address = f"127.0.0.1:{port}"
        key = base / "owner"
        key.write_bytes(os.urandom(32))
        key.chmod(0o600)
        (base / "home").mkdir()
        (base / "note.tsx").write_text(NOTE)
        kept = {k: v for k, v in os.environ.items() if not k.startswith("CF_")}
        self.env = kept | {
            "HOME": str(base / "home"),
            "CF_KEY_FILE": str(key),
            "CF_SERVER": f"ws://{address}",
            "CF_JOURNAL": str(base / "journal"),
            **settings,
        }
        self.cf("init", "deployment", "--creator-key", key, "--listen", address)
        log = base / "log"
        command = ["serve", "deployment", "--listen", address, "--compile-mode", "in-process"]
        with log.open("w") as out:
            self.process = subprocess.Popen(
                [self.binary, *command], cwd=base, env=self.env, stdout=out, stderr=out
            )
        for _ in range(300):
            if "listening on" in log.read_text():
                break
            assert self.process.poll() is None, log.read_text()[-1500:]
            time.sleep(0.1)
        self.add_space()

    def add_space(self):
        self.space = self.cf("create")["address"]
        lock = f"note{time.monotonic_ns()}.lock"
        saved = self.cf("save", self.space, "note.tsx", "--first", "--lock", lock)
        self.lineage = saved["lineage"]

    def cf(self, *arguments):
        try:
            done = subprocess.run(
                [self.binary, *map(str, arguments)],
                env=self.env,
                cwd=self.base,
                capture_output=True,
                text=True,
                timeout=LIMIT,
            )
        except subprocess.TimeoutExpired:
            raise Late from None
        if "timed out" in done.stdout + done.stderr:
            raise Late
        assert done.returncode == 0, (arguments[0], done.stdout[-900:], done.stderr[-900:])
        return json.loads(done.stdout.strip().splitlines()[-1])

    def note(self, n):
        title = json.dumps({"title": f"note {n} "})
        return self.cf("instantiate", self.space, self.lineage, "--bindings", title)["instance"]

    def link(self, note, others):
        links = json.dumps({"links": [{"note": other} for other in others]})
        assert self.cf("call", f"{note}/link", links)["status"] == "committed"

    def title(self, note):
        reply = self.cf("read", f"{note}/shown", "--count", 20)
        assert any(edit.get("fields") for edit in reply.get("edits", [])), reply

    def titles(self, note, count):
        reply = self.cf("read", f"{note}/titles", "--count", 250)
        assert sum(bool(edit.get("fields")) for edit in reply["edits"]) == count, reply

    def rename(self, note, title):
        reply = self.cf("call", f"{note}/rename", json.dumps({"to": title}))
        assert reply["status"] == "committed"

    def stop(self):
        self.process.send_signal(signal.SIGINT)
        try:
            self.process.wait(10)
        except subprocess.TimeoutExpired:
            self.process.kill()
            self.process.wait()


def timed(work):
    start = time.monotonic()
    try:
        work()
    except Late:
        return None
    return time.monotonic() - start


def shown(seconds):
    return "`cf` gave up" if seconds is None else f"{seconds:.3f} s" if seconds < 1 else f"{seconds:.2f} s"


def beside(work, other):
    """The time of `work`, and the longest time of `other` that runs meanwhile."""
    waits, failed, done = [], [], threading.Event()

    def repeat():
        time.sleep(0.05)
        while True:
            try:
                waits.append(timed(other))
            except Exception as error:
                failed.append(error)
                return
            if done.is_set() or waits[-1] is None:
                return

    thread = threading.Thread(target=repeat)
    thread.start()
    try:
        seconds = timed(work)
    finally:
        done.set()
        thread.join()
    if failed:
        raise failed[0]
    return seconds, None if None in waits else max(waits)


def ordinary(server, count):
    """The times of a page that links to `count` notes, which have no links."""
    page, alone = server.note(98), server.note(99)
    notes = [server.note(n) for n in range(count)]
    if count:
        server.link(page, notes[:-1])
        # The last link, once: a second one would make the page longer.
        saves = [beside(lambda: server.link(page, notes[-1:]), lambda: server.link(alone, []))]
    else:
        renames = [lambda n=n: server.rename(page, f"title {n}") for n in range(15)]
        saves = [beside(rename, lambda: server.link(alone, [])) for rename in renames]
    read = lambda: server.titles(page, count)
    read()
    reads = [beside(read, lambda: server.link(alone, [])) for _ in range(15)]
    middle = lambda times: [*map(statistics.median, zip(*times))]
    return middle(saves) + middle(reads)


def measure(server, case):
    if case in ("none", "once"):
        return ordinary(server, 200 if case == "once" else 0)
    if case == "ring":
        count = 50
        links = {n: [] for n in range(count)}
        for n in range(count):
            for step in (1, 5, 11):
                links[n].append((n + step) % count)
                links[(n + step) % count].append(n)
    else:
        count = int(case)
        links = {n: [m for m in range(count) if m != n] for n in range(count)}
    alone = server.note(99)
    notes = [server.note(n) for n in range(count)]
    others = lambda n: [notes[m] for m in links[n]]
    for n in range(count - 1):
        if timed(lambda: server.link(notes[n], others(n))) is None:
            print(f"`cf` gave up already for note {n + 1} of {count}", file=sys.stderr)
            return [None] * 4
    write = lambda: server.link(alone, [])
    save = beside(lambda: server.link(notes[-1], others(count - 1)), write)
    if None in save:
        return [*save, None, None]
    return [*save, *beside(lambda: server.title(notes[0]), write)]


def spaces(server, count, requests):
    """Reads a title among eight linked notes in `count` spaces at once, `requests` times in each."""
    slow = []
    for _ in range(count):
        notes = [server.note(n) for n in range(8)]
        for note in notes[:-1]:
            server.link(note, [other for other in notes if other != note])
        slow.append(notes[0])
        server.add_space()
    idle = server.note(99)
    server.title(idle)

    def together():
        times = []
        run = lambda note: times.append(timed(lambda: server.title(note)))
        threads = [threading.Thread(target=run, args=[note]) for note in slow * requests]
        [thread.start() for thread in threads]
        [thread.join() for thread in threads]
        if None in times or len(times) < count * requests:
            raise Late

    return map(shown, beside(together, lambda: server.title(idle)))


def main():
    base = pathlib.Path(sys.argv[1]).resolve()
    binaries = [part.split("=", 1) for part in sys.argv[2:] if "=" in part]
    cases = [part for part in sys.argv[2:] if "=" not in part]
    cases = cases or ["none", "once", "4", "6", "8", "10", "14", "ring", "spaces"]
    rounds = [int(part[9:]) for part in sys.argv[2:] if part.startswith("--rounds=")]
    binaries = [(build, binary) for build, binary in binaries if build != "--rounds"]
    rounds = rounds[0] if rounds else 1
    names = {
        "none": "a page without links",
        "once": "a page with 200 links",
        "ring": "50, three links each and back",
    }
    found = {}
    print("| Notes | Build | Save one more link | Another write meanwhile "
          "| Read one title | Another write meanwhile |")
    print("| --- | --- | --- | --- | --- | --- |", flush=True)
    for turn in range(rounds):
        for case in [case for case in cases if case != "spaces"]:
            for build, binary in binaries:
                server = Server(binary, base / f"{case}-{build}-{turn}")
                try:
                    times = measure(server, case)
                finally:
                    server.stop()
                found.setdefault((case, build), []).append(times)
                cells = map(shown, times)
                print("|", " | ".join([names.get(case, case), build, *cells]), "|", flush=True)
    if rounds > 1:
        print(f"\nMedians of {rounds} rounds:\n")
        for (case, build), all_times in found.items():
            late = lambda column: None in column
            columns = [*zip(*all_times)]
            cells = [shown(None if late(c) else statistics.median(c)) for c in columns]
            print("|", " | ".join([names.get(case, case), build, *cells]), "|", flush=True)
    if "spaces" not in cases:
        return
    print("\n| Workers | Slow spaces | Requests in each | Build | The slow reads | A read in an idle space |")
    print("| --- | --- | --- | --- | --- | --- |", flush=True)
    for workers, count, requests in [(2, 0, 1), (2, 1, 1), (2, 2, 1), (2, 2, 3), (1, 1, 1)]:
        for build, binary in binaries:
            folder = base / f"spaces-{workers}-{count}-{requests}-{build}"
            server = Server(binary, folder, CF_DIRECTORY_WORKERS=str(workers))
            try:
                cells = [workers, count, requests, build, *spaces(server, count, requests)]
                print("|", " | ".join(map(str, cells)), "|", flush=True)
            finally:
                server.stop()


main()

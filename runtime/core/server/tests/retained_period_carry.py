"""Exercise a digest-pinned civil carry for an independently installed source."""

import argparse
from contextlib import closing
import hashlib
import json
from pathlib import Path
import sqlite3
import subprocess
from tempfile import TemporaryDirectory
from uuid import uuid4

from checklist_lifecycle import run
from http_acceptance import Actor, running_server
from installed_pattern import ROOT, host, loader

WORKLOAD = "workshop-priorities"

PRIOR = """
import { handler, pattern, type PerSpace, type Statement, type Verb } from "@commonfabric/pattern-language";
import { compareRowKeys, compositeKey, type Integer, type LocalRelation, requestId, rowKey } from "@commonfabric/pattern-language/prototype";
interface Choice extends Statement {
  project: string;
  score: Integer;
}
interface State {
  available: PerSpace<LocalRelation<Choice, "issuer">>;
}
interface Public {
  day: Integer;
  marks: { $key: string; project: string; score: Integer }[];
  cast: Verb<{project: string; score: Integer}>;
}
const cast = handler<{project: string; score: Integer}, Pick<State, "available">>((event, {available}, {issuer}) => {
  available.putKey(compositeKey(issuer, event.project), {project: event.project, score: event.score});
});
export default pattern<State, Public>(({available}, {utcDay}) => ({
  day: utcDay,
  marks: available.toSorted(compareRowKeys).map(row => ({$key: rowKey(row), project: row.project, score: row.score})),
  cast: cast({available}),
}));
"""


def digest(plan):
    return hashlib.sha256(json.dumps(
        plan, sort_keys=True, ensure_ascii=False, separators=(",", ":")
    ).encode()).hexdigest()


def compiler(*args):
    return subprocess.check_output([
        "deno", "run", "--frozen", "--allow-read", "--allow-env",
        "base/pattern-compiler/src/cli.ts", *args,
    ], cwd=ROOT)


def compile_versions(directory):
    previous, successor = (directory / f"{name}.ts" for name in ("old", "next"))
    previous.write_text(PRIOR)
    lock = previous.with_suffix(".lock.json")
    lock.write_bytes(compiler(previous, "--create-lock", "test/workshop-priorities"))
    before = json.loads(loader.compile_source(previous, lock, "Workshop priorities"))
    successor.write_text(PRIOR.replace(
        "interface State {", """interface Dated extends Choice { day: Integer; cycle: Integer; }
interface State {
  dated: PerSpace<LocalRelation<Dated, "issuer">>;"""
    ).replace(
        "interface Public {", """interface Public {
  datedCast: Verb<{project: string; score: Integer; day: Integer}>;"""
    ).replace(
        "export default", """const datedCast = handler<{project: string; score: Integer; day: Integer}, Pick<State, "dated">>((event, {dated}, {issuer}) => {
  dated.putKey(compositeKey(issuer, requestId()), {project: event.project, score: event.score, day: event.day, cycle: 0});
});
export default"""
    ).replace(
        "(({available}, {utcDay})", "(({available, dated}, {utcDay})"
    ).replace(
        "  cast: cast({available}),", """  cast: cast({available}),
  datedCast: datedCast({dated}),
"""
    ))
    next_lock = successor.with_suffix(".lock.json")
    next_lock.write_bytes(compiler("--add-relation", successor, lock, "dated"))
    next_lock.write_bytes(compiler("--lock-declarations", successor, next_lock))
    after = json.loads(loader.compile_source(successor, next_lock, "Workshop priorities"))
    before["civilCalendar"] = after["civilCalendar"] = True
    after["display"]["periodCarry"] = {
        "from": digest(before["plan"]), "to": digest(after["plan"]),
        "source": "available", "target": "dated", "identity": "project", "day": "day", "round": "cycle",
    }
    return before, after


def check(binary):
    with TemporaryDirectory(prefix="period-recipe-") as scratch, TemporaryDirectory(
        prefix="row-op-", dir="/tmp"
    ) as operator:
        folder = Path(scratch)
        database = folder / "local.sqlite"
        before, after = compile_versions(folder)
        with host(binary, database, Path(operator), 0):
            assert loader.install(Path(operator), "default", WORKLOAD, json.dumps(before))["installed"]
        run(binary, "--civil-timezone", database, WORKLOAD, "Pacific/Kiritimati")
        with running_server(binary, database) as port:
            voter, peer = Actor(port), Actor(port)
            choice = {"project": "Tool library", "score": 1}
            token = str(uuid4())
            receipt = voter.event(WORKLOAD, "cast", choice, event_id=token)
            peer.event(WORKLOAD, "cast", {**choice, "score": 2})
            view = voter.view(WORKLOAD)
            day = view["day"]
        successor = folder / "successor.json"
        broken = json.loads(json.dumps(after))
        broken["display"]["periodCarry"]["from"] = "0" * 64
        successor.write_text(json.dumps(broken))
        run(binary, "--upgrade-workload", database, WORKLOAD, successor,
            error="checked public issuer transition")
        with closing(sqlite3.connect(database)) as db:
            assert db.execute("SELECT count(*) FROM crr_period_carries").fetchone() == (0,)
        successor.write_text(json.dumps(after))
        report = json.loads(run(binary, "--upgrade-workload", database, WORKLOAD, successor))
        assert report["periodCarry"] == {"day": day, "marks": 2}
        assert report["rewrittenRows"] == 0
        with running_server(binary, database, port):
            assert voter.event(WORKLOAD, "cast", choice, event_id=token) == receipt
            after_view = peer.view(WORKLOAD)
            assert after_view["marks"] == view["marks"]
            with closing(sqlite3.connect(database)) as db:
                copied = {
                    tuple(json.loads(key)): json.loads(body)
                    for key, body in db.execute(
                        "SELECT row_key,body FROM row_values WHERE workload=? AND relation='dated'",
                        [WORKLOAD],
                    )
                }
                assert copied == {
                    (actor.id, choice["project"], day, 0): {
                        "issuer": actor.id, "project": choice["project"], "score": score,
                        "day": day, "cycle": 0,
                    }
                    for actor, score in [(voter, 1), (peer, 2)]
                }
            peer.event(WORKLOAD, "datedCast", {**choice, "day": day})
            with closing(sqlite3.connect(database)) as db:
                tracked = db.execute("""
                    SELECT workload,scope,relation,source_relation,carried_day,superseded
                    FROM crr_period_carries ORDER BY row_key
                """).fetchall()
                assert tracked == [(WORKLOAD, "", "dated", "available", day, 0)] * 2


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    check(parser.parse_args().binary.resolve())
    print("Verified independently authored carry, exact issuer identity, civil day and receipt")

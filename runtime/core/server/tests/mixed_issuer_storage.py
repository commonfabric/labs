"""Exercise a generic mixed layout and a physical copy of the prior Lunch release."""

import argparse
from contextlib import closing
import json
import os
from pathlib import Path
import sqlite3
import subprocess
from tempfile import TemporaryDirectory
from unittest.mock import patch
from uuid import uuid4

from http_acceptance import Actor, running_server
from installed_pattern import host, loader
from typed_votes import PERIODIC

WORKLOAD = "planning-council"


def check_priorities(binary, directory, operator):
    source = Path(__file__).with_name("fixtures") / "library-priorities.ts"
    artifact = json.loads(loader.compile_source(
        source, source.with_suffix(".lock.json"), "Library priorities"
    ))
    relation, = artifact["fieldLock"]["relations"]
    table = "r_" + relation["id"]
    database = directory / "priorities.sqlite"
    with host(binary, database, operator, 0) as (_, port):
        invalid = json.loads(json.dumps(artifact))
        invalid["plan"]["tables"]["priorities"]["read"] = "issuer"
        invalid["fieldLock"]["relations"][0]["read"] = "issuer"
        try:
            loader.install(operator, "default", "protected-priorities", json.dumps(invalid))
        except ValueError as error:
            assert "public issuer relation" in str(error)
        else:
            raise AssertionError("Installed an actor-private mixed layout")
        assert loader.install(operator, "default", WORKLOAD, json.dumps(artifact))["installed"]
        voter, peer = Actor(port), Actor(port)
        entry = {"key": "one", "project": "Community archives", "weight": 7}
        event_id = str(uuid4())
        receipt = voter.event(WORKLOAD, "rank", entry, event_id=event_id)
        peer.event(WORKLOAD, "rank", {**entry, "weight": 10}, status=422)
        assert peer.view(WORKLOAD)["priorities"] == [{
            "$key": "one", "project": "Community archives", "weight": 7,
        }]
        with closing(sqlite3.connect(database)) as db:
            assert db.execute(
                f"SELECT typeof(voter),typeof(project_name),typeof(points) FROM {table}"
            ).fetchall() == [("blob", "blob", "integer")]
            assert db.execute(
                "SELECT count(*) FROM row_values WHERE workload=? AND relation='priorities'",
                [WORKLOAD],
            ).fetchone() == (1,)
            assert db.execute("SELECT count(*) FROM rows WHERE workload=?", [WORKLOAD]).fetchone() == (0,)
            try:
                db.execute("INSERT INTO rows VALUES(?,'','priorities','one','{}')", [WORKLOAD])
            except sqlite3.IntegrityError as error:
                assert "already stored" in str(error)
            else:
                raise AssertionError("A row acquired two storage copies")
            db.execute("INSERT INTO rows VALUES(?,'','priorities','older',?)", [
                WORKLOAD, json.dumps({"issuer": voter.id, "project": "Legacy annex", "weight": 2}),
            ])
            db.execute(f"""
                CREATE TRIGGER rollback_probe BEFORE INSERT ON {table}
                WHEN NEW.row_key='older' BEGIN SELECT RAISE(ABORT,'Rollback probe'); END
            """)
            db.commit()
        older = {"key": "older", "project": "Legacy annex", "weight": 3}
        voter.event(WORKLOAD, "rank", older, status=500)
        with closing(sqlite3.connect(database)) as db:
            legacy, = db.execute(
                "SELECT body FROM rows WHERE workload=? AND row_key='older'", [WORKLOAD]
            ).fetchone()
            assert json.loads(legacy)["weight"] == 2
            db.execute("DROP TRIGGER rollback_probe")
        voter.event(WORKLOAD, "rank", older)
        assert {row["$key"]: row["weight"] for row in peer.view(WORKLOAD)["priorities"]} == {"one": 7, "older": 3}
        with closing(sqlite3.connect(database)) as db:
            assert db.execute("SELECT count(*) FROM rows WHERE workload=?", [WORKLOAD]).fetchone() == (0,)
            assert db.execute(f"SELECT count(*) FROM {table}").fetchone() == (2,)

    with running_server(binary, database, port):
        assert voter.event(WORKLOAD, "rank", entry, event_id=event_id) == receipt
        assert {row["$key"]: row["weight"] for row in peer.view(WORKLOAD)["priorities"]} == {"one": 7, "older": 3}


def catalog(binary):
    filename = subprocess.check_output([binary, "--catalog-path"], text=True).strip()
    return json.loads(Path(filename).read_bytes())


def physical(database):
    with closing(sqlite3.connect(database.resolve().as_uri() + "?mode=ro", uri=True)) as db:
        return (
            db.execute(f"SELECT * FROM {PERIODIC} ORDER BY scope,row_key").fetchall(),
            db.execute("SELECT sql FROM sqlite_schema WHERE name=?", (PERIODIC,)).fetchone(),
        )


def copy_sqlite(source, output):
    with closing(sqlite3.connect(source.resolve().as_uri() + "?mode=ro", uri=True)) as src, closing(
        sqlite3.connect(output)
    ) as dest:
        src.backup(dest)


def check_archive(binary, previous, directory):
    old_binary = previous / "commonfabric-row-server"
    origin, copied = (directory / name for name in ("original.sqlite", "copy.sqlite"))
    with patch.dict(os.environ, {"CF_ROW_RELEASE": str(previous)}):
        old_catalog = catalog(old_binary)
        with running_server(old_binary, origin) as port:
            voter, peer = Actor(port), Actor(port)
            voter.event("lunch_poll", "join", {"name": "First voter"})
            peer.event("lunch_poll", "join", {"name": "Second voter"})
            event_id = str(uuid4())
            ballot = {"optionId": "noodles", "color": "green"}
            receipt = voter.event("lunch_poll", "cast", ballot, event_id=event_id)
            peer.event("lunch_poll", "cast", {**ballot, "color": "red"})
            first, second = voter.view("lunch_poll"), peer.view("lunch_poll")
            assert first["ownVotes"] != second["ownVotes"]
    initial = physical(origin)
    assert len(initial[0]) == 2
    for extension in ("", ".restore.sqlite"):
        copy_sqlite(Path(str(origin) + extension), Path(str(copied) + extension))

    candidate_catalog = catalog(binary)
    current = next(entry for entry in candidate_catalog if entry["id"] == "lunch_poll")
    previous_artifact = next(entry["artifact"] for entry in old_catalog if entry["id"] == "lunch_poll")
    assert previous_artifact["plan"] == current["artifact"]["plan"]
    assert previous_artifact["fieldLock"]["revision"] < current["artifact"]["fieldLock"]["revision"]
    successor = directory / "successor.json"
    successor.write_text(json.dumps(current["artifact"]))
    # Use the current release's verified catalog policies with the archived
    # executable artifact, keeping the archive itself read-only.
    current["artifact"] = previous_artifact
    override = directory / "old-layout.json"
    override.write_text(json.dumps(candidate_catalog))
    with patch.dict(os.environ, {"CF_ROW_CATALOG": str(override)}):
        with running_server(binary, copied, port):
            assert voter.view("lunch_poll") == first and peer.view("lunch_poll") == second
        report = json.loads(subprocess.check_output(
            [binary, "--upgrade-workload", copied, "lunch_poll", successor], text=True,
        ))
    assert report["from"] == report["to"] and report["rewrittenRows"] == 0
    with running_server(binary, copied, port):
        assert physical(copied) == initial
        assert voter.event("lunch_poll", "cast", ballot, event_id=event_id) == receipt
        assert voter.view("lunch_poll") == first and peer.view("lunch_poll") == second
    assert physical(origin) == initial


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("--predecessor-release", type=Path)
    args = parser.parse_args()
    with TemporaryDirectory(prefix="mixed-issuer-layout-") as folder, TemporaryDirectory(
        prefix="row-op-", dir="/tmp"
    ) as socket:
        binary = args.binary.resolve()
        scratch = Path(folder)
        check_priorities(binary, scratch, Path(socket))
        if args.predecessor_release:
            check_archive(binary, args.predecessor_release.resolve(), scratch)
    print("Verified declared mixed storage, issuer isolation, single copy and exact replay")

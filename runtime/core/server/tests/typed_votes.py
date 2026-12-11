"""Reopen and restore mixed legacy and typed ballots through ordinary HTTP."""

import argparse
import json
import os
from pathlib import Path
import sqlite3
import sys
import tempfile
from unittest.mock import patch

from http_acceptance import Actor, running_server

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from backup import backup, restore

SOURCE = Path(__file__).resolve().parents[4] / "row-patterns/playable/lunch_poll.tsx"
TYPED = "r_d7a893232a360c6b2556614de8a066c2d8eeb618f288caa6fea51d7c64493757"
PERIODIC = "r_1bcc715b5bf902958804e28f2c3ad371db173cdf3e4901914f01cadb67c2ee75"


def representations(database):
    with sqlite3.connect(database) as db:
        legacy = db.execute("""
            SELECT row_key,json_extract(body,'$.color') FROM rows
            WHERE workload='lunch_poll' AND scope='' AND relation='votes'
        """).fetchall()
        typed = db.execute(f"SELECT row_key,CAST(color AS TEXT) FROM {TYPED}").fetchall()
        assert {key for key, _ in legacy}.isdisjoint(key for key, _ in typed)
        return dict(legacy), dict(typed)


def check(binary):
    with tempfile.TemporaryDirectory(prefix="row-typed-votes-") as scratch:
        root = Path(scratch)
        catalog = root / "catalog.json"
        historical = json.loads((SOURCE.parent / "history/lunch_poll-v3.json").read_bytes())
        catalog.write_text(json.dumps([{
            "id": "lunch_poll", "private": False, "predict": True,
            "file": str(SOURCE), "artifact": historical,
        }]))
        with patch.dict(os.environ, {"CF_ROW_CATALOG": str(catalog)}):
            check_store(binary, root)


def check_store(binary, root):
    database, mixed = root / "poll.sqlite", root / "mixed.sqlite"
    with running_server(binary, database) as port:
        host, member = Actor(port), Actor(port)
        host.event("lunch_poll", "join", {"name": "Ada"})
        member.event("lunch_poll", "join", {"name": "Bea"})
        green = {"optionId": "noodles", "color": "green"}
        yellow = {"optionId": "tacos", "color": "yellow"}
        host.event("lunch_poll", "cast", green)
        old_view = host.view("lunch_poll")
    # Make a populated file using the pre-typed schema and exact original
    # public behavior. Keep the revision, receipts, prior rows and IDs.
    with sqlite3.connect(database) as db:
        legacy = db.execute(
            "SELECT workload,scope,relation,row_key,body FROM row_values WHERE relation='votes'"
        ).fetchall()
        assert len(legacy) == 1
        db.executescript(f"""
            DROP VIEW row_values;
            DROP TRIGGER json_votes_insert;
            DROP TRIGGER json_votes_key_update;
            DROP TRIGGER IF EXISTS json_periodVotes_insert;
            DROP TRIGGER IF EXISTS json_periodVotes_key_update;
            DROP TABLE {TYPED};
            DROP TABLE IF EXISTS {PERIODIC};
        DROP TABLE crr_mixed_issuer_layout;

            PRAGMA user_version=1;
        """)
        db.executemany("INSERT INTO rows VALUES(?,?,?,?,?)", legacy)
    old_key = legacy[0][3]

    with running_server(binary, database, port):
        assert host.view("lunch_poll") == old_view
        assert representations(database) == ({old_key: "green"}, {})
        with sqlite3.connect(database) as db:
            assert db.execute("PRAGMA user_version").fetchone() == (1,)
        member.event("lunch_poll", "cast", yellow)
        before = representations(database)
        with sqlite3.connect(database) as db:
            assert db.execute("PRAGMA user_version").fetchone() == (2,)
        assert before[0] == {old_key: "green"}
        assert list(before[1].values()) == ["yellow"]
        assert host.view("lunch_poll")["ownVotes"] == [green]
        assert member.view("lunch_poll")["ownVotes"] == [yellow]
        backup(database, mixed, binary=binary)

        # Fail after the ordinary write has removed the legacy copy but
        # before it can insert the new typed row.
        red = {**green, "color": "red"}
        with sqlite3.connect(database) as db:
            db.execute(f"""
                CREATE TRIGGER test_abort_ballot BEFORE INSERT ON {TYPED}
                BEGIN SELECT RAISE(ABORT,'Test typed ballot write refusal'); END
            """)
        host.event("lunch_poll", "cast", red, status=500)
        assert representations(database) == before
        assert host.view("lunch_poll")["ownVotes"] == [green]
        with sqlite3.connect(database) as db:
            db.execute("DROP TRIGGER test_abort_ballot")
        host.event("lunch_poll", "cast", red)
        assert representations(database) == ({}, {**before[1], old_key: "red"})
        assert host.view("lunch_poll")["ownVotes"] == [red]
        with sqlite3.connect(database) as db:
            prior, = db.execute("SELECT prior_rows FROM event_batches ORDER BY sequence DESC LIMIT 1").fetchone()
            assert json.loads(prior)["votes"][old_key] == {**green, "issuer": host.id}
            try:
                db.execute("INSERT INTO rows VALUES(?,?,?,?,?)", legacy[0])
                raise AssertionError("Ballot stored in both layouts")
            except sqlite3.IntegrityError:
                pass

    # Restore swaps the entire canonical backing state, including mixed
    # ownership of the layouts, and a cold view rebuild sees that snapshot.
    restore(mixed, database, binary=binary)
    with running_server(binary, database, port):
        assert representations(database) == before
        assert host.view("lunch_poll")["ownVotes"] == [green]
        assert member.view("lunch_poll")["ownVotes"] == [yellow]
        host.event("lunch_poll", "cast", green)
        assert representations(database) == ({}, before[1])
        assert host.view("lunch_poll")["ownVotes"] == []
    print("Passed legacy reopen, mixed HTTP views, migration rollback, old-value logging, single-copy constraint, and backup restore")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    args = parser.parse_args()
    check(str(args.binary.resolve()))

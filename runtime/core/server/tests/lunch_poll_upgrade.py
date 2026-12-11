"""Rehearse an idempotent clear-my-vote verb against a populated fixture."""

import argparse
import json
import os
from pathlib import Path
import sqlite3
import subprocess
import tempfile
from uuid import uuid4
from unittest.mock import patch

from http_acceptance import Actor, running_server


ROOT = Path(__file__).resolve().parents[4]
SOURCE = ROOT / "row-patterns/playable/lunch_poll.tsx"

def compile_candidate(directory):
    artifact = directory / "candidate.json"
    artifact.write_bytes((SOURCE.parent / "history/lunch_poll-v3.json").read_bytes())
    return artifact


def check(binary):
    with tempfile.TemporaryDirectory(prefix="row-clear-my-vote-") as root:
        directory = Path(root)
        database = directory / "poll.sqlite"
        artifact = compile_candidate(directory)
        vote = {"optionId": "noodles", "color": "green"}
        other_option = {"optionId": "tacos", "color": "yellow"}
        vote_id = str(uuid4())
        predecessor = directory / "legacy-catalog.json"
        historical = json.loads((SOURCE.parent / "history/lunch_poll-v2.json").read_bytes())
        predecessor.write_text(json.dumps([{
            "id": "lunch_poll", "private": False, "predict": True,
            "file": str(SOURCE), "artifact": historical,
        }]))
        with patch.dict(os.environ, {"CF_ROW_CATALOG": str(predecessor)}):
            with running_server(binary, database) as port:
                first, second = Actor(port), Actor(port)
                for actor in (first, second):
                    actor.event("lunch_poll", "join", {"name": "Same name"})
                original = first.event("lunch_poll", "cast", vote, event_id=vote_id)
                first.event("lunch_poll", "cast", other_option)
                second.event("lunch_poll", "cast", vote)

        # A new binary opens the retained plan until the explicit cutover.
        with running_server(binary, database, port):
            assert first.view("lunch_poll")["ownVotes"] == [vote, other_option]
            first.event("lunch_poll", "clearMyVote", {"optionId": "noodles"}, status=422)

        # Seed a valid store with a plan absent from the packaged history.
        unknown = directory / "unknown.sqlite"
        unknown_catalog = directory / "unknown-catalog.json"
        unfamiliar = json.loads(predecessor.read_bytes())
        unfamiliar[0]["artifact"]["plan"]["view"]["joined"] = False
        unknown_catalog.write_text(json.dumps(unfamiliar))
        with patch.dict(os.environ, {"CF_ROW_CATALOG": str(unknown_catalog)}):
            with running_server(binary, unknown) as isolated:
                Actor(isolated).view("lunch_poll")
        failure = subprocess.run(
            [binary, unknown, "0"], capture_output=True, text=True, timeout=10,
        )
        assert failure.returncode != 0
        assert "unavailable predecessor plan" in failure.stderr, failure.stderr

        # A fresh store uses the packaged latest plan from its first read.
        with running_server(binary, directory / "fresh.sqlite") as fresh:
            actor = Actor(fresh)
            actor.event("lunch_poll", "clearMyVote", {"optionId": "noodles"})

        for change, message in [
            ("foreign", "An added event must only delete one actor-owned row"),
            ("replace", "The upgrade changes an exported event or allocation site"),
        ]:
            rejected = json.loads(artifact.read_bytes())
            events = rejected["plan"]["events"]
            if change == "foreign":
                events["clearMyVote"][0]["key"] = {"$": "arg", "name": "optionId"}
            else:
                events["cast"].insert(0, {"op": "require", "test": True})
            refused = directory / "refused.json"
            refused.write_text(json.dumps(rejected))
            result = subprocess.run(
                [binary, "--upgrade-workload", database, "lunch_poll", refused],
                capture_output=True, text=True, check=False,
            )
            assert result.returncode != 0 and message in result.stderr, result.stderr

        report = json.loads(subprocess.check_output(
            [binary, "--upgrade-workload", database, "lunch_poll"],
            text=True,
        ))
        assert report["addedEvents"] == ["clearMyVote"]
        assert report["rewrittenRows"] == 0 and report["from"] != report["to"]
        with running_server(binary, database, port):
            assert first.view("lunch_poll")["ownVotes"] == [vote, other_option]
            event_id = str(uuid4())
            args = {"optionId": "noodles"}
            first_clear = first.event("lunch_poll", "clearMyVote", args, event_id=event_id)
            # An independent repeat must leave absence, as must either exact replay.
            assert first.event("lunch_poll", "clearMyVote", args) == first_clear
            assert first.event("lunch_poll", "clearMyVote", args, event_id=event_id) == first_clear
            assert first.event("lunch_poll", "cast", vote, event_id=vote_id) == original
            assert first.view("lunch_poll")["ownVotes"] == [other_option]
            assert second.view("lunch_poll")["ownVotes"] == [vote]
            assert second.view("lunch_poll")["tallies"]["green"] == [
                {"key": "noodles", "count": 1}
            ]

        with running_server(binary, database, port):
            assert first.view("lunch_poll")["ownVotes"] == [other_option]
            assert first.event("lunch_poll", "clearMyVote", args, event_id=event_id) == first_clear

        next_report = json.loads(subprocess.check_output(
            [binary, "--upgrade-workload", database, "lunch_poll"],
            text=True,
        ))
        assert next_report["from"] == report["to"]
        assert next_report["addedEvents"] == ["addOption", "claimHost", "editOption"]
        with running_server(binary, database, port):
            assert first.view("lunch_poll")["ownVotes"] == [other_option]
            assert not first.view("lunch_poll")["canManage"]
    print("Compiled Lunch Poll additive upgrade kept both actors and old receipts, then cleared only one mark")


def check_host(binary):
    workload = "lunch_poll"
    with tempfile.TemporaryDirectory(prefix="row-lunch-host-") as root:
        directory = Path(root)
        database = directory / "poll.sqlite"
        catalog = directory / "catalog.json"
        historical = json.loads((SOURCE.parent / "history/lunch_poll-v3.json").read_bytes())
        catalog.write_text(json.dumps([{
            "id": workload, "private": False, "predict": True,
            "file": str(SOURCE), "artifact": historical,
        }]))
        old_vote = {"optionId": "noodles", "color": "green"}
        old_id = str(uuid4())
        with patch.dict(os.environ, {"CF_ROW_CATALOG": str(catalog)}):
            with running_server(binary, database) as port:
                first, second = Actor(port), Actor(port)
                for actor in (first, second):
                    actor.event(workload, "join", {"name": "Same name"})
                old_receipt = first.event(workload, "cast", old_vote, event_id=old_id)

        with running_server(binary, database, port):
            assert "canManage" not in first.view(workload)
            first.event(workload, "claimHost", {}, status=422)

        def database_state():
            with sqlite3.connect(database) as db:
                return [
                    db.execute(f"SELECT * FROM {table} ORDER BY 1,2,3").fetchall()
                    for table in ("spaces", "rows", "receipts", "crr_plan_cutovers", "crr_plan_versions")
                ]

        original = database_state()
        with sqlite3.connect(database) as db:
            db.execute("""
                CREATE TRIGGER fixture_cutover_stop BEFORE UPDATE OF plan_hash ON spaces
                WHEN OLD.workload='lunch_poll'
                BEGIN SELECT RAISE(ABORT,'fixture cutover rollback'); END
            """)
        upgrade = [binary, "--upgrade-workload", database, workload]
        failed = subprocess.run(upgrade, capture_output=True, text=True, timeout=10)
        assert failed.returncode != 0 and "fixture cutover rollback" in failed.stderr
        assert database_state() == original
        with sqlite3.connect(database) as db:
            db.execute("DROP TRIGGER fixture_cutover_stop")

        report = json.loads(subprocess.check_output(upgrade, text=True, timeout=10))
        assert report["rewrittenRows"] == 0
        assert report["addedEvents"] == ["addOption", "claimHost", "editOption"]
        assert database_state()[1:3] == original[1:3]
        with running_server(binary, database, port):
            outsider = Actor(port)
            assert not first.view(workload)["canManage"]
            assert not second.view(workload)["canManage"]
            outsider.event(workload, "claimHost", {}, status=422)
            outsider.event(workload, "join", {"name": "Same name"})
            assert not outsider.view(workload)["canManage"]
            outsider.event(workload, "addOption", {"title": "Denied"}, status=422)
            first.event(workload, "claimHost", {})
            assert first.view(workload)["canManage"]
            first.event(workload, "addOption", {"title": "   "}, status=422)
            first.event(workload, "addOption", {"title": "  Rice bowl  "})
            item = next(option for option in second.view(workload)["options"]
                        if option["title"] == "Rice bowl")
            key = item["$key"]
            amendment = {"optionId": key, "title": "Noodle bowl"}
            second.event(workload, "editOption", amendment, status=422)
            mark = {"optionId": key, "color": "yellow"}
            second.event(workload, "cast", mark)
            first.event(workload, "editOption", amendment)
            second.event(workload, "claimHost", {})
            assert second.view(workload)["canManage"]
            assert not first.view(workload)["canManage"]
            first.event(workload, "editOption", amendment, status=422)
            assert first.event(workload, "cast", old_vote, event_id=old_id) == old_receipt

        with running_server(binary, database, port):
            display = second.view(workload)
            assert display["canManage"] and not first.view(workload)["canManage"]
            assert next(option["title"] for option in display["options"]
                        if option["$key"] == key) == "Noodle bowl"
            assert display["ownVotes"] == [mark]
            assert display["tallies"]["yellow"] == [{"key": key, "count": 1}]
            assert first.view(workload)["ownVotes"] == [old_vote]

        with running_server(binary, directory / "fresh.sqlite") as fresh:
            first, second = Actor(fresh), Actor(fresh)
            for actor in (first, second):
                actor.event(workload, "join", {"name": "Same name"})
            assert first.view(workload)["canManage"]
            assert not second.view(workload)["canManage"]

    print("Lunch host migration rolled back on SQLite failure, preserved rows and receipts, and enforced actor-bound ownership after restart")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("server", type=Path)
    binary = parser.parse_args().server.resolve()
    check(binary)
    check_host(binary)

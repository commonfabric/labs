"""Rehearse the issuer-preserving host removal of a populated Lunch Poll option."""

import argparse
import json
import os
from pathlib import Path
import sqlite3
import subprocess
import tempfile
from unittest.mock import patch
from uuid import uuid4

from http_acceptance import Actor, call, running_server


def check(binary):
    root = Path(__file__).resolve().parents[4]
    source = root / "row-patterns/playable/lunch_poll.tsx"
    with tempfile.TemporaryDirectory(prefix="row-lunch-remove-") as folder:
        directory = Path(folder)
        database = directory / "poll.sqlite"
        predecessor = directory / "predecessor.json"
        artifact = json.loads((source.parent / "history/lunch_poll-v4.json").read_bytes())
        predecessor.write_text(json.dumps([{
            "id": "lunch_poll", "private": False, "predict": True,
            "file": str(source), "artifact": artifact,
        }]))
        removed = {"optionId": "noodles"}
        mark = {**removed, "color": "green"}
        kept = {"optionId": "tacos", "color": "yellow"}
        vote_id, remove_id, refused_id = [str(uuid4()) for _ in range(3)]
        with patch.dict(os.environ, {"CF_ROW_CATALOG": str(predecessor)}):
            with running_server(binary, database) as port:
                host, member = Actor(port), Actor(port)
                for actor in (host, member):
                    actor.event("lunch_poll", "join", {"name": "Same visible name"})
                receipt = member.event("lunch_poll", "cast", mark, event_id=vote_id)
                host.event("lunch_poll", "cast", mark)
                member.event("lunch_poll", "cast", kept)
                old_view = member.view("lunch_poll")
                assert old_view["ownVotes"] == [mark, kept]
        with running_server(binary, database, port):
            assert member.view("lunch_poll") == old_view
            assert host.view("lunch_poll")["canManage"] is True
        report = json.loads(subprocess.check_output(
            [binary, "--upgrade-workload", database, "lunch_poll"], text=True,
        ))
        assert report["addedEvents"] == ["removeOption"] and report["rewrittenRows"] == 0

        def assert_projection():
            for actor in (host, member):
                view = actor.view("lunch_poll")
                assert removed["optionId"] not in {row["$key"] for row in view["options"]}
                assert removed["optionId"] not in {row["$key"] for row in view["ranking"]}
                assert view["tallies"]["green"] == []
                assert view["tallies"]["yellow"] == [{"key": "tacos", "count": 1}]
            assert host.view("lunch_poll")["ownVotes"] == []
            assert member.view("lunch_poll")["ownVotes"] == [kept]

        with running_server(binary, database, port):
            assert member.view("lunch_poll") == old_view
            member.event("lunch_poll", "removeOption", removed, event_id=refused_id, status=422)
            assert member.view("lunch_poll") == old_view
            _, cookie = call(port, "/api/session?role=reader")
            call(port, "/api/event", cookie.split(";")[0], {
                "id": str(uuid4()), "workload": "lunch_poll", "action": "removeOption",
                "args": removed,
            }, status=403)
            remove_receipt = host.event("lunch_poll", "removeOption", removed, event_id=remove_id)
            assert_projection()
            member.event("lunch_poll", "cast", mark, status=422)
            assert member.event("lunch_poll", "cast", mark, event_id=vote_id) == receipt
            assert_projection()
            member.event("lunch_poll", "claimHost", {})
            host.event("lunch_poll", "removeOption", {"optionId": "tacos"}, status=422)
            member.event("lunch_poll", "removeOption", removed, event_id=refused_id, status=422)
            member.event("lunch_poll", "removeOption", removed, status=422)

        with running_server(binary, database, port):
            assert_projection()
            assert host.event("lunch_poll", "removeOption", removed, event_id=remove_id) == remove_receipt
            with sqlite3.connect(database) as conn:
                sql = "SELECT body FROM row_values WHERE workload='lunch_poll' AND relation='votes'"
                marks = [json.loads(body) for body, in conn.execute(sql)]
                hidden = [row for row in marks if row["optionId"] == "noodles"]
                assert {row["issuer"] for row in hidden} == {host.id, member.id}
                assert all(row["color"] == "green" for row in hidden)
    print("Verified host option removal, unchanged issuer votes, exact retained receipts, and restart")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("server", type=Path)
    check(parser.parse_args().server.resolve())

"""Exercise Lunch Poll rounds and recorded UTC-day replay across a real restore."""

import argparse
import json
import os
from pathlib import Path
from concurrent.futures import ThreadPoolExecutor
import sqlite3
import subprocess
import sys
import tempfile
from unittest.mock import patch
from uuid import uuid4

from http_acceptance import Actor, call, running_server

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from backup import backup, restore

DAY = 86_400_000
WORKLOAD = "lunch_poll"


def prediction(actor):
    return call(actor.port, "/api/view?workload=lunch_poll", actor.cookie)[0]["prediction"]


def check(binary):
    root = Path(__file__).resolve().parents[4]
    source = root / "row-patterns/playable/lunch_poll.tsx"
    with tempfile.TemporaryDirectory(prefix="row-lunch-period-") as folder:
        directory = Path(folder)
        database = directory / "poll.sqlite"
        snapshot = directory / "before-cast.sqlite"
        carry_snapshot = directory / "carried-first-day.sqlite"
        before_zone = directory / "before-zone.sqlite"
        tokyo_database = directory / "tokyo.sqlite"
        predecessor = directory / "v5.json"
        artifact = json.loads((source.parent / "history/lunch_poll-v5.json").read_bytes())
        predecessor.write_text(json.dumps([{
            "id": WORKLOAD, "private": False, "predict": True,
            "file": str(source), "artifact": artifact,
        }]))
        vote = {"optionId": "noodles", "color": "green"}
        other = {"optionId": "tacos", "color": "yellow"}
        old = str(uuid4())
        with patch.dict(os.environ, {"CF_ROW_CATALOG": str(predecessor)}):
            with running_server(binary, database) as port:
                host, participant = Actor(port), Actor(port)
                host.event(WORKLOAD, "join", {"name": "Ada"})
                participant.event(WORKLOAD, "join", {"name": "Bea"})
                legacy_receipt = participant.event(WORKLOAD, "cast", vote, event_id=old)
                host.event(WORKLOAD, "cast", vote)
                participant.event(WORKLOAD, "cast", {"optionId": "pizza", "color": "green"})
                host.event(WORKLOAD, "removeOption", {"optionId": "pizza"})
                assert participant.view(WORKLOAD)["ownVotes"] == [vote]
        backup(database, before_zone, binary=binary)
        subprocess.check_call([binary, "--lunch-timezone", database, "America/Los_Angeles"])
        subprocess.check_call([binary, "--lunch-timezone", tokyo_database, "Asia/Tokyo"])
        with running_server(binary, tokyo_database) as tokyo_port:
            tokyo = Actor(tokyo_port)
            assert tokyo.view(WORKLOAD)["period"]["timezone"] == "Asia/Tokyo"
        report = json.loads(subprocess.check_output(
            [binary, "--upgrade-workload", database, WORKLOAD], text=True,
        ))
        assert report["addedEvents"] == ["resetVotes"] and report["rewrittenRows"] == 0
        reset_id, cast_id = str(uuid4()), str(uuid4())
        with running_server(binary, database, port):
            assert participant.view(WORKLOAD)["ownVotes"] == [vote]
            assert host.view(WORKLOAD)["ownVotes"] == [vote]
            assert participant.view(WORKLOAD)["tallies"]["green"] == [{"key":"noodles","count":2}]
            assert participant.event(WORKLOAD, "cast", vote, event_id=old) == legacy_receipt
            day = prediction(host)["time"] // DAY
            assert day > 0 and prediction(participant)["time"] == day * DAY
            assert report["undatedVoteCarry"] == {"day":day,"marks":2}
            assert host.view(WORKLOAD)["period"]["timezone"] == "America/Los_Angeles"
            by_actor = {
                row["issuer"]: row for row in prediction(host)["snapshot"]["periodVotes"].values()
            }
            assert set(by_actor) == {host.id, participant.id}
            assert all(row["day"] == day and row["round"] == 0 and row["optionId"] == "noodles"
                       for row in by_actor.values())
            backup(database, carry_snapshot, binary=binary)
            participant.event(WORKLOAD, "cast", vote)
            assert participant.view(WORKLOAD)["ownVotes"] == []
            assert host.view(WORKLOAD)["ownVotes"] == [vote]
            with sqlite3.connect(database) as connection:
                rows = dict(connection.execute("SELECT legacy_key,superseded FROM row_lunch_carry"))
                generic = dict(connection.execute(
                    "SELECT source_key,superseded FROM crr_period_carries"
                    " WHERE workload='lunch_poll' AND scope='' AND relation='periodVotes'"
                ))
                assert generic == rows
                assert rows == {
                    json.dumps([host.id,"noodles"],separators=(",",":")):0,
                    json.dumps([participant.id,"noodles"],separators=(",",":")):1,
                }
                assert connection.execute(
                    "SELECT count(*) FROM row_values WHERE workload='lunch_poll' AND relation='votes'"
                ).fetchone() == (3,)
            participant.event(WORKLOAD, "cast", vote)
            assert participant.view(WORKLOAD)["ownVotes"] == [vote]
            assert participant.event(WORKLOAD, "cast", vote, event_id=old) == legacy_receipt
            assert participant.view(WORKLOAD)["ownVotes"] == [vote]
            host.event(WORKLOAD, "cast", other)
            participant.event(WORKLOAD, "cast", other)
            participant.event(WORKLOAD, "resetVotes", {}, status=422)
            reset_receipt = host.event(WORKLOAD, "resetVotes", {}, event_id=reset_id)
            assert host.view(WORKLOAD)["ownVotes"] == []
            assert participant.view(WORKLOAD)["ownVotes"] == []
            after = prediction(host)["snapshot"]
            assert after["periodRound"] == {"active": {"round": 1}}
            assert {mark["issuer"] for mark in after["periodVotes"].values()} == {
                host.id, participant.id,
            }
            backup(database, snapshot, binary=binary)
            participant.event(WORKLOAD, "cast", other, event_id=cast_id)
            assert participant.view(WORKLOAD)["ownVotes"] == [other]
            host.event(WORKLOAD, "cast", vote)
            assert host.event(WORKLOAD, "resetVotes", {}, event_id=reset_id) == reset_receipt
            assert host.view(WORKLOAD)["ownVotes"] == [vote]

        restore(snapshot, database, binary=binary)
        with sqlite3.connect(database) as connection:
            # Place this synthetic test store on tomorrow's already-published
            # day. The actual host clock is still yesterday.
            connection.execute("UPDATE row_view_days SET day=? WHERE workload='lunch_poll'", (day + 1,))
        with running_server(binary, database, port):
            assert prediction(participant)["time"] == (day + 1) * DAY
            participant.event(WORKLOAD, "cast", {**other, "color": "red"}, event_id=cast_id, status=409)
            participant.event(WORKLOAD, "cast", other, event_id=cast_id)
            assert participant.view(WORKLOAD)["ownVotes"] == []
            dated = prediction(participant)["snapshot"]["periodVotes"].values()
            assert any(row["issuer"] == participant.id and row["day"] == day and row["round"] == 1 for row in dated)
            participant.event(WORKLOAD, "cast", {**other, "utcDay": 1, "time": 1})
            assert participant.view(WORKLOAD)["ownVotes"] == [other]
            assert host.event(WORKLOAD, "resetVotes", {}, event_id=reset_id) == reset_receipt
            assert host.view(WORKLOAD)["ownVotes"] == []

        with running_server(binary, database, port):
            assert participant.view(WORKLOAD)["ownVotes"] == [other]
            assert prediction(participant)["time"] == (day + 1) * DAY
            racing = {"optionId": "salad", "color": "red"}
            with ThreadPoolExecutor(max_workers=2) as threads:
                cast = threads.submit(participant.event, WORKLOAD, "cast", racing)
                reset = threads.submit(host.event, WORKLOAD, "resetVotes", {})
                cast.result()
                reset.result()
            state = prediction(participant)["snapshot"]
            round_now = state["periodRound"]["active"]["round"]
            assert round_now == 2
            [racing_row] = [
                row for row in state["periodVotes"].values()
                if row["issuer"] == participant.id and row["optionId"] == "salad"
            ]
            expected = [racing] if racing_row["round"] == round_now else []
            assert participant.view(WORKLOAD)["ownVotes"] == expected
            with sqlite3.connect(database) as conn:
                types = conn.execute("""SELECT DISTINCT typeof(issuer),typeof(option_id),
                    typeof(color),typeof(day),typeof(round)
                    FROM r_1bcc715b5bf902958804e28f2c3ad371db173cdf3e4901914f01cadb67c2ee75""").fetchall()
                assert types == [("blob","blob","blob","integer","integer")]
                assert conn.execute(
                    "SELECT count(*) FROM rows WHERE workload='lunch_poll' AND relation='periodVotes'"
                ).fetchone() == (0,)
        # Expire the same carried rows by date alone, before any reset.
        restore(carry_snapshot, database, binary=binary)
        with sqlite3.connect(database) as connection:
            # The retained archive could have the legacy evidence table alone.
            connection.execute("DELETE FROM crr_period_carries WHERE workload='lunch_poll'")
            connection.execute("UPDATE row_view_days SET day=? WHERE workload='lunch_poll'", (day + 1,))
        with running_server(binary, database, port):
            assert participant.view(WORKLOAD)["ownVotes"] == []
            assert host.view(WORKLOAD)["ownVotes"] == []
            assert not prediction(host)["snapshot"].get("periodRound")
            assert participant.event(WORKLOAD, "cast", vote, event_id=old) == legacy_receipt
            assert participant.view(WORKLOAD)["ownVotes"] == []
            participant.event(WORKLOAD, "cast", vote)
            assert participant.view(WORKLOAD)["ownVotes"] == [vote]
        with sqlite3.connect(database) as connection:
            assert connection.execute(
                "SELECT count(*) FROM crr_period_carries WHERE workload='lunch_poll' AND carried_day=?",
                (day,),
            ).fetchone() == (2,)
        refused = subprocess.run([binary, "--lunch-timezone", database, "Asia/Tokyo"],
                                 capture_output=True, text=True)
        assert refused.returncode != 0 and "calendar is already in use" in refused.stderr
        restore(before_zone, database, binary=binary)
        restored = json.loads(subprocess.check_output(
            [binary, "--upgrade-workload", database, WORKLOAD], text=True,
        ))
        assert restored["undatedVoteCarry"]["marks"] == 2
        with running_server(binary, database, port):
            assert host.view(WORKLOAD)["period"]["timezone"] == "America/Los_Angeles"
            assert participant.view(WORKLOAD)["ownVotes"] == [vote]
    print("Verified first-day issuer carry, expiration by reset or UTC day, and admission-day replay after restore")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("server", type=Path)
    check(parser.parse_args().server.resolve())

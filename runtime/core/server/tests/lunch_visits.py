"""Check host visit authorization, snapshot counts, upgrade and exact replay."""

import argparse
import json
import os
from pathlib import Path
import subprocess
import tempfile
from unittest.mock import patch
from uuid import uuid4

from http_acceptance import Actor, running_server

ROOT = Path(__file__).resolve().parents[4]
WORKLOAD = "lunch_poll"


def check(binary, browser):
    with tempfile.TemporaryDirectory(prefix="row-lunch-visits-") as folder:
        directory = Path(folder)
        database = directory / "visits.sqlite"
        source = ROOT / "row-patterns/playable/lunch_poll.tsx"
        artifact = json.loads((source.parent / "history/lunch_poll-v6.json").read_bytes())
        predecessor = directory / "previous.json"
        artifact["civilCalendar"] = True
        predecessor.write_text(json.dumps([{
            "id": WORKLOAD, "private": False, "predict": True,
            "file": str(source), "artifact": artifact,
        }]))
        vote = {"optionId": "noodles", "color": "yellow"}
        cast_id, log_id = str(uuid4()), str(uuid4())
        with patch.dict(os.environ, {"CF_ROW_CATALOG": str(predecessor)}):
            with running_server(binary, database) as port:
                host, guest = Actor(port), Actor(port)
                for actor, name in [(host, "Ada"), (guest, "Bea")]:
                    actor.event(WORKLOAD, "join", {"name": name})
                prior = guest.event(WORKLOAD, "cast", vote, event_id=cast_id)
                host.event(WORKLOAD, "cast", {"optionId": "tacos", "color": "red"})
                host.event(WORKLOAD, "logVisit", {"optionId": "noodles"}, status=422)
        report = json.loads(subprocess.check_output(
            [binary, "--upgrade-workload", database, WORKLOAD], text=True,
        ))
        assert report["rewrittenRows"] == 0
        assert report["addedEvents"] == ["logVisit", "removeVisit"]
        args = {"optionId": "noodles"}
        with running_server(binary, database, port):
            assert guest.event(WORKLOAD, "cast", vote, event_id=cast_id) == prior
            guest.event(WORKLOAD, "logVisit", args, status=422)
            host.event(WORKLOAD, "logVisit", {"optionId": "missing"}, status=422)
            assert guest.view(WORKLOAD)["recentVisits"] == []
            assert guest.view(WORKLOAD)["ownVotes"] == [vote]
            receipt = host.event(WORKLOAD, "logVisit", args, event_id=log_id)
            visit, = guest.view(WORKLOAD)["recentVisits"]
            assert visit["title"] == "Noodles"
            assert visit["day"] > 0
            assert (visit["green"], visit["yellow"], visit["red"]) == (0, 1, 0)
            guest.event(WORKLOAD, "removeVisit", {"visitId": visit["$key"]}, status=422)
            host.event(WORKLOAD, "editOption", {"optionId": "noodles", "title": "New name"})
            host.event(WORKLOAD, "removeOption", {"optionId": "noodles"})
            host.event(WORKLOAD, "resetVotes", {})
            assert guest.view(WORKLOAD)["recentVisits"] == [visit]
            host.event(WORKLOAD, "logVisit", {"optionId": "tacos"})
            after_reset, earlier = guest.view(WORKLOAD)["recentVisits"]
            assert earlier == visit and after_reset["title"] == "Tacos"
            assert (after_reset["green"], after_reset["yellow"], after_reset["red"]) == (0, 0, 0)
            host.event(WORKLOAD, "removeVisit", {"visitId": after_reset["$key"]})
        with running_server(binary, database, port):
            assert host.event(WORKLOAD, "logVisit", args, event_id=log_id) == receipt
            assert guest.view(WORKLOAD)["recentVisits"] == [visit]
            host.event(WORKLOAD, "removeVisit", {"visitId": visit["$key"]})
            assert guest.view(WORKLOAD)["visitCount"] == 0
            assert host.event(WORKLOAD, "logVisit", args, event_id=log_id) == receipt
            assert guest.view(WORKLOAD)["recentVisits"] == []
        with running_server(binary, directory / "capacity.sqlite") as port:
            host = Actor(port)
            host.event(WORKLOAD, "join", {"name": "Capacity fixture"})
            for _ in range(200):
                host.event(WORKLOAD, "logVisit", args)
            host.event(WORKLOAD, "logVisit", args, status=422)
            full = host.view(WORKLOAD)
            assert full["visitCount"] == 200
            assert [visit["ordinal"] for visit in full["recentVisits"]] == list(range(200, 192, -1))
            host.event(WORKLOAD, "removeVisit", {"visitId": full["recentVisits"][0]["$key"]})
            host.event(WORKLOAD, "logVisit", args)
            assert host.view(WORKLOAD)["visitCount"] == 200
        if browser:
            with running_server(binary, directory / "browser.sqlite") as port:
                subprocess.run(
                    ["node", "runtime/row-client/test/lunch-visits.cjs", f"http://127.0.0.1:{port}/"],
                    check=True, timeout=60, cwd=ROOT,
                )
    print("Verified host visit snapshot, cross-actor denial, upgrade and exact replay")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("server", type=Path)
    parser.add_argument("--browser", action="store_true")
    args = parser.parse_args()
    check(args.server.resolve(), args.browser)

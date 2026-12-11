"""Rehearse cumulative Lunch history and host-dated visits on a copied V7 database."""

import argparse
from contextlib import nullcontext
from datetime import date
import json
import os
from pathlib import Path
from shutil import copyfile
import subprocess
import tempfile
from unittest.mock import patch
from uuid import uuid4

from http_acceptance import Actor, call, running_server
from lunch_card import ROOT, WORKLOAD, backup, durable

V7 = "8c5b57b720db87ea452c2f0d576be83f36fc65be3c27d30488f05637bd4cef58"
V8 = "f98f9246752684fbbe99a9fae820d98a55d8feeff486b82931a853f8fd0110ba"


def check(server_or_before, after, browser):
    with tempfile.TemporaryDirectory(prefix="lunch-history-v8-") as folder:
        directory = Path(folder)
        original = directory / "original.sqlite"
        copied = directory / "copy.sqlite"
        if after is None:
            previous = candidate = server_or_before
            retained = ROOT / "row-patterns/playable/history/lunch_poll-v7-ballot.json"
            catalog = directory / "retained-v7.json"
            artifact = json.loads(retained.read_bytes())
            artifact["civilCalendar"] = True
            catalog.write_text(json.dumps([{
                "id": WORKLOAD, "private": False, "predict": True,
                "file": str(retained), "artifact": artifact,
            }]))
            predecessor_env = patch.dict(os.environ, {"CF_ROW_CATALOG": str(catalog)})
            candidate_env = nullcontext()
        else:
            previous = server_or_before / "commonfabric-row-server"
            candidate = after / "commonfabric-row-server"
            predecessor_env = patch.dict(os.environ, {"CF_ROW_RELEASE": str(server_or_before)})
            candidate_env = patch.dict(os.environ, {"CF_ROW_RELEASE": str(after)})
        original_event = str(uuid4())
        with predecessor_env:
            subprocess.run([str(previous), "--lunch-timezone", str(original), "Asia/Tokyo"], check=True)
            with running_server(previous, original) as port:
                owner, peer = Actor(port), Actor(port)
                owner.event(WORKLOAD, "join", {"name": "Morgan"})
                peer.event(WORKLOAD, "join", {"name": "Riley"})
                owner.event(WORKLOAD, "cast", {"optionId": "noodles", "color": "green"})
                peer.event(WORKLOAD, "cast", {"optionId": "salad", "color": "red"})
                for option in ["noodles"] * 7 + ["salad"] * 2:
                    owner.event(WORKLOAD, "logVisit", {"optionId": option})
                old_receipt = owner.event(WORKLOAD, "logVisit", {"optionId": "pizza"}, event_id=original_event)
                day = date.fromisoformat(owner.view(WORKLOAD)["period"]["date"])
                assert len(owner.view(WORKLOAD)["recentVisits"]) == 8
            baseline = durable(original)
            backup(original, copied, binary=previous)
            copyfile(str(original) + ".restore.sqlite", str(copied) + ".restore.sqlite")

        with candidate_env:
            # Current releases can still open the predecessor data and replay
            # immutable receipts while requiring a verified screen upgrade.
            with running_server(candidate, copied, port):
                blocked, _ = call(port, "/api/descriptor?workload=lunch_poll", owner.cookie, status=409)
                assert "newer presentation" in blocked["error"]["message"]
                assert owner.event(WORKLOAD, "logVisit", {"optionId": "pizza"},
                                   event_id=original_event) == old_receipt
            report = json.loads(subprocess.check_output(
                [candidate, "--upgrade-workload", copied, WORKLOAD], text=True,
            ))
            assert report["from"] == V7 and report["to"] == V8
            assert report["rewrittenRows"] == 0 and report["addedEvents"] == ["logVisitOn"]
            assert durable(copied) == baseline == durable(original)
            with running_server(candidate, copied, port):
                assert owner.event(WORKLOAD, "logVisit", {"optionId": "pizza"}, event_id=original_event) == old_receipt
                view = peer.view(WORKLOAD)
                assert view["placeStats"] == [
                    {"$key": "Noodles", "count": 7, "green": 7, "yellow": 0, "red": 0},
                    {"$key": "Salad", "count": 2, "green": 0, "yellow": 0, "red": 2},
                    {"$key": "Pizza", "count": 1, "green": 0, "yellow": 0, "red": 0},
                ]
                day_number = (day - date(1970, 1, 1)).days
                choice = {"optionId": "salad", "day": day_number - 5}
                peer.event(WORKLOAD, "logVisitOn", choice, status=422)
                invalid_id = str(uuid4())
                future = {"optionId": "salad", "day": day_number + 1}
                refused = owner.event(WORKLOAD, "logVisitOn", future, event_id=invalid_id, status=422)
                assert owner.event(WORKLOAD, "logVisitOn", future, event_id=invalid_id, status=422) == refused
                for invalid in (0, -2, 0.5, "2020-12-12"):
                    owner.event(WORKLOAD, "logVisitOn", {**choice, "day": invalid}, status=422)
                # Keep room for the archived day to appear in the eight-item view.
                for visit in view["recentVisits"][-3:]:
                    owner.event(WORKLOAD, "removeVisit", {"visitId": visit["$key"]})
                peer.event(WORKLOAD, "cast", {"optionId": "salad", "color": "yellow"})
                event_id = str(uuid4())
                receipt = owner.event(WORKLOAD, "logVisitOn", choice, event_id=event_id)
                assert owner.event(WORKLOAD, "logVisitOn", choice, event_id=event_id) == receipt
                view = peer.view(WORKLOAD)
                last = view["recentVisits"][-1]
                assert (last["day"], last["title"], last["green"], last["yellow"], last["red"]) == (
                    choice["day"], "Salad", 0, 1, 0,
                )
                if browser:
                    owner.event(WORKLOAD, "removeVisit", {"visitId": view["recentVisits"][0]["$key"]})
                    owner.event(WORKLOAD, "resetVotes", {})
                    long_title = "Salad with Mediterranean roasted vegetables, heirloom tomatoes, lemon, crisp chickpeas and handmade dressing"
                    owner.event(WORKLOAD, "editOption", {"optionId": "salad", "title": long_title})
                    subprocess.run(["node", "runtime/row-client/test/lunch-history.cjs",
                                    f"http://127.0.0.1:{port}/"],
                        input=json.dumps({"owner": owner.cookie, "peer": peer.cookie, "today": day.isoformat(), "longTitle": long_title}),
                        text=True, cwd=ROOT, check=True, timeout=50)
            with running_server(candidate, copied, port):
                assert owner.event(WORKLOAD, "logVisitOn", choice, event_id=event_id) == receipt
                assert peer.view(WORKLOAD)["recentVisits"][-1]["day"] == choice["day"]
                for option in ("tacos", "sushi", "dumplings", "soup", "curry"):
                    owner.event(WORKLOAD, "logVisit", {"optionId": option})
                assert len(peer.view(WORKLOAD)["placeStats"]) == 5
        assert durable(original) == baseline
    print("Lunch V7→V8 kept receipts, published stored totals and accepted only host civil dates")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("server_or_before", type=Path, help="current server binary, or a previous release directory")
    parser.add_argument("after", nargs="?", type=Path, help="candidate release directory for a packaged rehearsal")
    parser.add_argument("--browser", action="store_true")
    args = parser.parse_args()
    check(args.server_or_before.resolve(), args.after.resolve() if args.after else None, args.browser)

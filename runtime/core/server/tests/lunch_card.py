"""Verify the previous playable Lunch Poll survives the card source cutover."""

import argparse
from contextlib import closing
from hashlib import sha256
import http.client
import json
import os
from pathlib import Path
import sqlite3
import subprocess
import sys
import tempfile
from unittest.mock import patch
from uuid import uuid4

from http_acceptance import Actor, call, running_server
sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from backup import backup
from shutil import copyfile

ROOT = Path(__file__).resolve().parents[4]
WORKLOAD = "lunch_poll"
MODULE = "lunch-poll-option-card.child.tsx"


def source_page(port):
    with closing(http.client.HTTPConnection("127.0.0.1", port, timeout=5)) as connection:
        connection.request("GET", "/source/lunch_poll")
        with connection.getresponse() as response:
            assert response.status == 200
            return response.read().decode()


def durable(database):
    with sqlite3.connect(database) as connection:
        return (
            connection.execute("SELECT * FROM row_values ORDER BY 1,2,3,4").fetchall(),
            connection.execute("SELECT * FROM receipts ORDER BY workload,scope,actor,action,event_id").fetchall(),
        )


def check(binary, browser):
    playable = ROOT / "row-patterns/playable"
    source = playable / "lunch_poll.tsx"
    prior = json.loads((playable / "history/lunch_poll-v7-inline.json").read_bytes())
    current = json.loads((playable / "history/lunch_poll-v7-ballot.json").read_bytes())
    prior_plan = json.dumps(prior["plan"], ensure_ascii=False, sort_keys=True, separators=(",", ":")).encode()
    assert sha256(prior_plan).hexdigest() == "8c5b57b720db87ea452c2f0d576be83f36fc65be3c27d30488f05637bd4cef58"
    assert prior["plan"] == current["plan"]
    card = json.loads((playable / "history/lunch_poll-v7-card.json").read_bytes())
    activated = json.loads((playable / "history/lunch_poll-v7-activation.json").read_bytes())
    assert card["plan"] == prior["plan"]
    assert prior["display"]["template"] == card["display"]["template"]
    assert activated["plan"] == card["plan"] and activated["fieldLock"]["revision"] == 12
    assert current["display"]["template"] != activated["display"]["template"]
    assert current["fieldLock"]["revision"] == 13 and card["fieldLock"]["revision"] == 11
    child_source = current["display"]["sourceModules"][MODULE]
    assert sha256(child_source.encode()).hexdigest() == "88b7a8f2f5cab5ec53f4b76919a4fdeb936c20e44471579475f78daec63ed7eb"
    assert current["fieldLock"] == {**prior["fieldLock"], "revision": prior["fieldLock"]["revision"] + 3}
    with tempfile.TemporaryDirectory(prefix="row-lunch-card-") as folder:
        directory = Path(folder)
        db = directory / "poll.sqlite"
        catalog = directory / "before.json"
        v6 = json.loads((playable / "history/lunch_poll-v6.json").read_bytes())
        v6["civilCalendar"] = True
        catalog.write_text(json.dumps([{
            "id": WORKLOAD, "private": False, "predict": True,
            "file": str(source), "artifact": v6,
        }]))
        previous_artifact = directory / "inline-v7.json"
        previous_artifact.write_text(json.dumps(prior))
        green = {"optionId": "noodles", "color": "green"}
        yellow = {"optionId": "noodles", "color": "yellow"}
        green_id, yellow_id = str(uuid4()), str(uuid4())
        with patch.dict(os.environ, {"CF_ROW_CATALOG": str(catalog)}):
            with running_server(binary, db) as port:
                host, guest = Actor(port), Actor(port)
                host.event(WORKLOAD, "join", {"name": "Host"})
                guest.event(WORKLOAD, "join", {"name": "Guest"})
        first = json.loads(subprocess.check_output(
            [binary, "--upgrade-workload", db, WORKLOAD, previous_artifact], text=True,
        ))
        assert first["to"] == sha256(prior_plan).hexdigest()
        with running_server(binary, db, port):
            cast_receipt = host.event(WORKLOAD, "cast", green, event_id=green_id)
            guest_receipt = guest.event(WORKLOAD, "cast", yellow, event_id=yellow_id)
            assert f"<h2>{MODULE}</h2>" not in source_page(port)
        old = durable(db)
        card_artifact = directory / "card-v7.json"
        card_artifact.write_text(json.dumps(card))
        subprocess.check_output([binary, "--upgrade-workload", db, WORKLOAD, card_artifact])
        assert durable(db) == old
        with running_server(binary, db, port):
            assert host.event(WORKLOAD, "cast", green, event_id=green_id) == cast_receipt
            assert guest.event(WORKLOAD, "cast", yellow, event_id=yellow_id) == guest_receipt
            assert f"<h2>{MODULE}</h2>" in source_page(port)
        deployed = directory / "activated-v7.json"
        deployed.write_text(json.dumps(activated))
        subprocess.check_output([binary, "--upgrade-workload", db, WORKLOAD, deployed])
        with running_server(binary, db, port):
            assert host.event(WORKLOAD, "cast", green, event_id=green_id) == cast_receipt
            host.event(WORKLOAD, "logVisit", {"optionId": "salad"})
        old = durable(db)
        original = db
        db = directory / "copied-poll.sqlite"
        backup(original, db, binary=binary)
        copyfile(str(original) + ".restore.sqlite", str(db) + ".restore.sqlite")
        ballot = directory / "ballot-v7.json"
        ballot.write_text(json.dumps(current))
        report = json.loads(subprocess.check_output(
            [binary, "--upgrade-workload", db, WORKLOAD, ballot], text=True,
        ))
        assert report["from"] == report["to"] == sha256(prior_plan).hexdigest()
        assert report["rewrittenRows"] == 0 and report["addedEvents"] == []
        assert durable(db) == old
        with running_server(binary, db, port):
            assert host.event(WORKLOAD, "cast", green, event_id=green_id) == cast_receipt
            assert guest.event(WORKLOAD, "cast", yellow, event_id=yellow_id) == guest_receipt
            assert f"<h2>{MODULE}</h2>" in source_page(port)
            assert host.view(WORKLOAD)["ownVotes"] == [green]
            assert guest.view(WORKLOAD)["ownVotes"] == [yellow]
            assert durable(db) == old and durable(original) == old
            assert host.view(WORKLOAD)["recentVisits"][0]["title"] == "Salad"
            call(port, "/api/descriptor?workload=lunch_poll", host.cookie, status=409)
        if browser:
            # The current browser supports the authored presentation. Rehearse
            # the stopped cutover before opening its controls on the copied data.
            report = json.loads(subprocess.check_output([binary, "--upgrade-workload", db, WORKLOAD]))
            assert report["rewrittenRows"] == 0 and durable(db) == old
            with running_server(binary, db, port):
                assert host.event(WORKLOAD, "cast", green, event_id=green_id) == cast_receipt
                subprocess.run(
                    ["node", "runtime/row-client/test/lunch-card.cjs", f"http://127.0.0.1:{port}/"],
                    input=json.dumps({"host": host.cookie, "guest": guest.cookie}),
                    text=True, check=True, timeout=65, cwd=ROOT,
                )
    print("Lunch Poll kept its compiled plan, display behavior, rows and exact receipts")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("server", type=Path)
    parser.add_argument("--browser", action="store_true")
    args = parser.parse_args()
    check(args.server.resolve(), args.browser)

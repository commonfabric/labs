"""Rehearse a Lunch display-only upgrade with the actual previous release."""

import argparse
from copy import deepcopy
import json
import os
from pathlib import Path
import subprocess
import tempfile
from unittest.mock import patch
from uuid import uuid4

from http_acceptance import Actor, call, running_server
from lunch_card import WORKLOAD, durable
from presentation_cutover import artifact_file, catalog, entry


def check(predecessor_release, candidate):
    previous = predecessor_release / "commonfabric-row-server"
    with patch.dict(os.environ, {"CF_ROW_RELEASE": str(predecessor_release)}):
        before = entry(catalog(previous), WORKLOAD)
    current_catalog = catalog(candidate)
    current = entry(current_catalog, WORKLOAD)
    old_artifact, new_artifact = before["artifact"], current["artifact"]
    assert old_artifact["plan"] == new_artifact["plan"]
    successor_revision = new_artifact["fieldLock"]["revision"]
    assert old_artifact["fieldLock"]["revision"] == 15 and successor_revision >= 16

    with tempfile.TemporaryDirectory(prefix="lunch-presentation-") as folder:
        directory = Path(folder)
        db = directory / "trial.sqlite"
        event_id = str(uuid4())
        vote = {"optionId": "noodles", "color": "green"}
        with patch.dict(os.environ, {"CF_ROW_RELEASE": str(predecessor_release)}):
            with running_server(previous, db) as port:
                owner, peer = Actor(port), Actor(port)
                owner.event(WORKLOAD, "join", {"name": "Riley"})
                receipt = owner.event(WORKLOAD, "cast", vote, event_id=event_id)
                owner.event(WORKLOAD, "logVisit", {"optionId": "noodles"})
                old_view = peer.view(WORKLOAD)
                old_descriptor, _ = call(port, "/api/descriptor?workload=lunch_poll")
                assert "data-poll-vote-count" in json.dumps(old_descriptor)
        baseline = durable(db)

        current["artifact"] = old_artifact
        overrides = artifact_file(directory, "floor-catalog", current_catalog)
        successor = artifact_file(directory, "successor", new_artifact)
        with patch.dict(os.environ, {"CF_ROW_CATALOG": str(overrides)}):
            with running_server(candidate, db, port):
                for route in ("descriptor", "first"):
                    refusal, _ = call(port, f"/api/{route}?workload=lunch_poll", peer.cookie, status=409)
                    assert "newer presentation" in refusal["error"]["message"]
                assert owner.event(WORKLOAD, "cast", vote, event_id=event_id) == receipt
                assert peer.view(WORKLOAD) == old_view
            report = json.loads(subprocess.check_output(
                [candidate, "--upgrade-workload", db, WORKLOAD, successor], text=True,
            ))
            assert report["from"] == report["to"] and report["rewrittenRows"] == 0
            assert durable(db) == baseline
            with running_server(candidate, db, port):
                assert peer.view(WORKLOAD) == old_view
                assert owner.event(WORKLOAD, "cast", vote, event_id=event_id) == receipt
                reply, _ = call(port, "/api/first?workload=lunch_poll", peer.cookie)
                template = json.dumps(reply["descriptor"]["template"])
                assert "sumRows" in template and "civilDate" in template
                assert "data-poll-vote-count" not in template

        if current.get("staleView"):
            with running_server(candidate, db, port):
                reply, _ = call(port, "/api/first?workload=lunch_poll", owner.cookie)
                assert reply.get("retainStale") is True
                assert owner.event(WORKLOAD, "cast", vote, event_id=event_id) == receipt

            alternate_db = directory / "alternate.sqlite"
            with patch.dict(os.environ, {"CF_ROW_RELEASE": str(predecessor_release)}):
                with running_server(previous, alternate_db) as other_port:
                    alternate_owner = Actor(other_port)
                    alternate_owner.event(WORKLOAD, "join", {"name": "Morgan"})
            different = deepcopy(new_artifact)
            different["display"]["title"] = "Different approved lunch display"
            changed = artifact_file(directory, "alternate-successor", different)
            with patch.dict(os.environ, {"CF_ROW_CATALOG": str(overrides)}):
                report = json.loads(subprocess.check_output(
                    [candidate, "--upgrade-workload", alternate_db, WORKLOAD, changed], text=True,
                ))
                assert report["from"] == report["to"] and report["lockRevision"] == successor_revision
            with running_server(candidate, alternate_db, other_port):
                reply, _ = call(other_port, "/api/first?workload=lunch_poll", alternate_owner.cookie)
                assert reply["descriptor"]["title"] == different["display"]["title"]
                assert "retainStale" not in reply
            print("Exact restored display admits stale rendering; same-digest and same-revision alternate display clears")

    print(f"Lunch revision 15→{successor_revision} kept the executable, populated rows, views and exact vote receipt")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("predecessor_release", type=Path)
    parser.add_argument("candidate_binary", type=Path)
    args = parser.parse_args()
    check(args.predecessor_release.resolve(), args.candidate_binary.resolve())

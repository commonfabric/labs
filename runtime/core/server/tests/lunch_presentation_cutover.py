"""Rehearse a Lunch display-only upgrade with the actual previous release."""

import argparse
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
    before = entry(catalog(previous), WORKLOAD)
    current_catalog = catalog(candidate)
    current = entry(current_catalog, WORKLOAD)
    old_artifact, new_artifact = before["artifact"], current["artifact"]
    assert old_artifact["plan"] == new_artifact["plan"]
    assert (old_artifact["fieldLock"]["revision"], new_artifact["fieldLock"]["revision"]) == (15, 16)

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

    print("Lunch revision 15→16 kept the executable, populated rows, views and exact vote receipt")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("predecessor_release", type=Path)
    parser.add_argument("candidate_binary", type=Path)
    args = parser.parse_args()
    check(args.predecessor_release.resolve(), args.candidate_binary.resolve())

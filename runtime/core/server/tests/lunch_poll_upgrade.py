"""Rehearse an idempotent clear-my-vote verb against a populated fixture."""

import argparse
import json
import os
from pathlib import Path
import subprocess
import tempfile
from uuid import uuid4
from unittest.mock import patch

from http_acceptance import Actor, running_server


ROOT = Path(__file__).resolve().parents[4]
SOURCE = ROOT / "row-patterns/playable/lunch_poll.tsx"
COMPILER = ROOT / "base/pattern-compiler/src/cli.ts"


def compiler(*args):
    return subprocess.check_output(
        ["deno", "run", "--frozen", "--no-prompt", "--allow-read", "--allow-env",
         COMPILER, *args], cwd=ROOT,
    )


def compile_candidate(directory):
    artifact = directory / "candidate.json"
    artifact.write_bytes(compiler(
        "--artifact", SOURCE, SOURCE.with_suffix(".lock.json"), "Lunch Poll"
    ))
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
    print("Compiled Lunch Poll additive upgrade kept both actors and old receipts, then cleared only one mark")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("server", type=Path)
    check(parser.parse_args().server.resolve())

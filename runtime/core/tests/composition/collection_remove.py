"""Retract one issuer-owned statement by its held identity on the installed host."""

import argparse
from pathlib import Path
import sys
import tempfile
from uuid import uuid4

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "server/tests"))
from http_acceptance import Actor
from installed_pattern import ROOT, host, loader


def check(binary):
    name = "availability-notes"
    source = ROOT / f"base/pattern-compiler/test/fixtures/{name}.ts"
    package = loader.compile_source(source, source.with_suffix(".lock.json"), "Availability notes")
    with tempfile.TemporaryDirectory(prefix="row-note-remove-", dir="/tmp") as folder:
        db, operator = Path(folder) / "notes.sqlite", Path(folder) / "operator"
        with host(binary, db, operator, 0) as (_, port):
            loader.install(operator, "default", name, package)
            owner, peer = Actor(port), Actor(port)
            owner.event(name, "post", {"text": "Morning"})
            [original] = peer.view(name)["notes"]
            owner.event(name, "post", {"text": "Morning"})
            both = owner.view(name)["notes"]
            [other] = [row for row in both if row["id"] != original["id"]]
            args = {"key": original["id"]}
            peer.event(name, "retract", args, status=422)
            assert peer.view(name)["notes"] == both
            request = str(uuid4())
            result = owner.event(name, "retract", args, event_id=request)
            assert owner.event(name, "retract", args, event_id=request) == result
            owner.event(name, "retract", args)
            assert peer.view(name)["notes"] == [other]
        with host(binary, db, operator, 0) as (_, port):
            assert Actor(port).view(name)["notes"] == [other]
    print("One of two equal statements was retracted by its issuer, survived retry and stayed absent after reopen")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    check(parser.parse_args().binary.resolve())

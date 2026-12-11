"""Install two authored pushes and check durable allocation and append order."""

import argparse
from hashlib import sha256
import json
from pathlib import Path
import subprocess
import sys
import tempfile
from uuid import uuid4

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "server/tests"))
from http_acceptance import Actor
from installed_pattern import ROOT, host, loader

NAME = "double-append"
SOURCE = ROOT / "runtime/core/tests/composition/fixtures/double-append.ts"


def legacy_artifact():
    source = ROOT / "base/pattern-compiler/test/fixtures/public-message-count.ts"
    with tempfile.TemporaryDirectory(prefix="row-single-append-", dir="/tmp") as scratch:
        lock = Path(scratch) / "legacy.lock.json"
        compiled = subprocess.run(
            ["deno", "run", "--frozen", "--allow-read", "--allow-env",
             "base/pattern-compiler/src/cli.ts", source, "--create-lock", "append-legacy-control"],
            cwd=ROOT, capture_output=True, text=True, check=True,
        )
        lock.write_text(compiled.stdout)
        artifact = loader.compile_source(source, lock, "Single append control", view_inputs=True)
        plan = json.dumps(json.loads(artifact)["plan"], sort_keys=True, separators=(",", ":"))
        assert sha256(plan.encode()).hexdigest() == (
            "b6fca1da748b780a00ddd0b66a560e8876b2598034e0e8b39271e4efdea7efd6"
        )
        return artifact


def install(binary, artifact, legacy):
    with tempfile.TemporaryDirectory(prefix="row-double-append-", dir="/tmp") as scratch:
        root = Path(scratch)
        operator = root / "operator"
        database = root / "messages.sqlite"
        pair = {"first": "First entry", "second": "Second entry"}
        replay = str(uuid4())
        single = "single-append-control"
        legacy_id = str(uuid4())
        legacy_args = {"text": "Legacy message"}
        with host(binary, database, operator, 0) as (_, port):
            tampered = json.loads(artifact)
            left, right = tampered["plan"]["events"]["sendPair"]
            left["allocationSite"] = right["allocationSite"]
            try:
                loader.install(operator, "default", NAME, json.dumps(tampered))
            except ValueError as error:
                assert "The locked exports and sites do not match the plan" in str(error)
            else:
                raise AssertionError("Installation accepted a write assigned to the wrong site")
            loader.install(operator, "default", NAME, artifact)
            loader.install(operator, "default", single, legacy)
            writer, peer = Actor(port), Actor(port)
            legacy_receipt = writer.event(single, "send", legacy_args, event_id=legacy_id)
            assert writer.view(single) == {"count": 1, "sentByViewer": 1}
            receipt = writer.event(NAME, "sendPair", pair, event_id=replay)
            initial = peer.view(NAME)["messages"]
            assert [row["text"] for row in initial] == list(pair.values())
            assert all(row["issuer"] == writer.id for row in initial)
            assert all(set(row) == {"$key", "text", "issuer"} for row in initial)
            assert len({row["$key"] for row in initial}) == 2
            assert writer.event(NAME, "sendPair", pair, event_id=replay) == receipt
            writer.event(NAME, "sendPair", {**pair, "second": "Different"}, event_id=replay, status=409)
            assert writer.view(NAME)["messages"] == initial
        with host(binary, database, operator, port):
            assert writer.event(single, "send", legacy_args, event_id=legacy_id) == legacy_receipt
            assert peer.view(single) == {"count": 1, "sentByViewer": 0}
            assert writer.event(NAME, "sendPair", pair, event_id=replay) == receipt
            assert peer.view(NAME)["messages"] == initial
            peer.event(NAME, "sendPair", {"first": "Same text", "second": "Same text"})
            rows = writer.view(NAME)["messages"]
            assert rows[:2] == initial
            assert [row["text"] for row in rows[2:]] == ["Same text", "Same text"]
            assert all(row["issuer"] == peer.id for row in rows[2:])
            assert len({row["$key"] for row in rows}) == 4


def stable_source_sites(artifact):
    with tempfile.TemporaryDirectory(prefix="row-append-sites-", dir="/tmp") as scratch:
        path = Path(scratch) / "swapped.ts"
        text = SOURCE.read_text()
        first = "messages.push({ text: event.first });"
        second = "messages.push({ text: event.second });"
        # Reverse the order without changing either role.
        path.write_text(text.replace(first + "\n  " + second, second + "\n  " + first))
        rewritten = json.loads(loader.compile_source(path, SOURCE.with_suffix(".lock.json"),
                                                      "Reverse send order", view_inputs=True))
        old, new = [item["plan"]["events"]["sendPair"] for item in
                    (json.loads(artifact), rewritten)]
        assert [step["allocationSite"] for step in old] == [
            step["allocationSite"] for step in reversed(new)
        ]

        path.write_text(text.replace(second, first))
        comparative = subprocess.run(
            ["deno", "run", "--frozen", "--allow-read", "--allow-env",
             "base/pattern-compiler/src/cli.ts", path, "--create-lock", "ambiguous-append"],
            cwd=ROOT, capture_output=True, text=True,
        )
        assert comparative.returncode != 0 and "Label indistinguishable" in comparative.stderr
        path.write_text(text.replace(first, f"firstCopy: {first}").replace(second, f"secondCopy: {first}"))
        labeled = subprocess.run(
            ["deno", "run", "--frozen", "--allow-read", "--allow-env",
             "base/pattern-compiler/src/cli.ts", path, "--create-lock", "named-append"],
            cwd=ROOT, capture_output=True, text=True, check=True,
        )
        assert sum(path["path"][0] == "write" for path in json.loads(labeled.stdout)["declarations"]) == 2


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=lambda path: Path(path).resolve())
    parser.add_argument("native", type=lambda path: Path(path).resolve())
    parser.add_argument("wasm", type=lambda path: Path(path).resolve())
    args = parser.parse_args()
    artifact = loader.compile_source(SOURCE, SOURCE.with_suffix(".lock.json"),
                                     "Send a pair", view_inputs=True)
    stable_source_sites(artifact)
    legacy = legacy_artifact()
    install(args.binary, artifact, legacy)
    subprocess.run(
        ["node", "runtime/core/tests/composition/double-append.mjs", args.native, args.wasm],
        input=json.dumps([json.loads(artifact), json.loads(legacy)]),
        text=True, cwd=ROOT, check=True,
    )

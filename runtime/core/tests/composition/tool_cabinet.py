"""Verify closed tagged records and arrays bound to authored button events."""

import argparse
from copy import deepcopy
import json
from pathlib import Path
import subprocess
import sys
import tempfile

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "server/tests"))
from http_acceptance import Actor
from installed_pattern import ROOT, host, loader

NAME = "tool-cabinet"


def action(template, name):
    if isinstance(template, list):
        for node in template:
            result = action(node, name)
            if result is not None:
                return result
    elif isinstance(template, dict):
        if template.get("action", {}).get("verb") == name:
            return template["action"]["args"]
        for key in ("children", "item", "yes", "no"):
            result = action(template.get(key), name)
            if result is not None:
                return result
    return None


def check(binary, browser):
    source = ROOT / "row-patterns/samples/tool-cabinet.tsx"
    artifact = json.loads(loader.compile_source(source, source.with_suffix(".lock.json"), "Tool cabinet"))
    with tempfile.TemporaryDirectory(prefix="row-cabinet-", dir="/tmp") as scratch:
        root = Path(scratch)
        database, operator = root / "rows.sqlite", root / "op"
        with host(binary, database, operator, 0) as (_, port):
            def reject(name, edit, *, omit_change=False):
                candidate = deepcopy(artifact)
                template = candidate["display"]["template"]
                move_args = action(template, "move")
                move = move_args["change"]["recordArg"]
                if omit_change:
                    move_args.pop("change")
                batch = action(template, "receive")["batch"]["recordArg"]
                edit(move, batch)
                try:
                    loader.install(operator, "default", name, json.dumps(candidate))
                except ValueError as error:
                    assert "unsupported or unbounded bindings" in str(error), error
                else:
                    raise AssertionError(f"Installed invalid action binding {name}")

            reject("unknown-tag", lambda move, _: move.update(kind="transfer"))
            reject("dynamic-tag", lambda move, _: move.update(kind={"slot": "$key"}))
            reject("bad-leaf", lambda move, _: move.update(units="1"))
            reject("wrong-slot", lambda move, _: move.update(tool={"slot": "label"}))
            reject("unknown-object", lambda move, _: move.update(tool={"extra": True}))
            reject("missing-member", lambda move, _: move.pop("units"))
            reject("missing-argument", lambda *_: None, omit_change=True)
            reject("unknown-member", lambda move, _: move.update(extra=True))
            reject("wrong-array", lambda _, batch: batch.update(tools={"recordArg": {}}))
            reject("oversized-array", lambda _, batch: batch["tools"].update(
                arrayArg=batch["tools"]["arrayArg"][:1] * 129,
            ))
            assert loader.install(operator, "default", NAME, json.dumps(artifact))["installed"]
            actor = Actor(port)

            def view():
                return {tool["$key"]: tool["available"] for tool in actor.view(NAME)["tools"]}

            assert view() == {"drill": 3, "saw": 2}
            bad = actor.event(NAME, "move", {
                "change": {"kind": "borrow", "tool": "drill", "units": "1"},
            }, status=422)
            assert bad["error"]["code"] == "invalid_args"
            refused = actor.event(NAME, "receive", {
                "batch": {"tools": [{"tool": "drill", "units": 2}, {"tool": "missing", "units": 1}]},
            }, status=422)
            assert refused["revision"] == bad["revision"]
            assert view() == {"drill": 3, "saw": 2}
            if browser:
                subprocess.run([
                    "node", ROOT / "runtime/row-client/test/tool-cabinet.cjs",
                    f"http://127.0.0.1:{port}/?plan={NAME}",
                ], check=True)
                assert view() == {"drill": 4, "saw": 3}
        if browser:
            with host(binary, database, operator, port):
                assert view() == {"drill": 4, "saw": 3}
    print("Tool Cabinet verified authored action shapes, atomic refusal, and shared state")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("server", type=Path)
    parser.add_argument("--browser", action="store_true")
    args = parser.parse_args()
    check(args.server.resolve(), args.browser)

"""Verify typed event array membership on the installed handler path."""

import argparse
from pathlib import Path
import sys
import tempfile

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "server/tests"))
from http_acceptance import Actor
from installed_pattern import ROOT, host, loader


def check(binary):
    name = "dispatch-membership"
    source = ROOT / f"base/pattern-compiler/test/fixtures/{name}.ts"
    artifact = loader.compile_source(source, source.with_suffix(".lock.json"), "Dispatch membership")
    with tempfile.TemporaryDirectory(prefix="row-dispatch-", dir="/tmp") as scratch:
        data = Path(scratch)
        db, operator = data / "dispatch.sqlite", data / "op"
        with host(binary, db, operator, 0) as (_, port):
            assert loader.install(operator, "default", name, artifact)["installed"]
            writer, viewer = Actor(port), Actor(port)

            def rows():
                return {row["key"]: (row["state"], row["selected"]) for row in viewer.view(name)["parcels"]}

            assert rows() == {"p1": ("ready", False)}
            writer.event(name, "queue", {
                "key": "p1", "filter": {"states": ["queued"]},
            }, status=422)
            for invalid in ({"states": [0]}, {"states": ["ready"] * 129}, {}):
                result = writer.event(name, "queue", {
                    "key": "p1", "filter": invalid,
                }, status=422)
                assert result["error"]["code"] == "invalid_args"
            assert rows() == {"p1": ("ready", False)}
            for offset in (1, -1, 99, None, "1"):
                writer.event(name, "queue", {
                    "key": "p1", "filter": {"states": ["ready", "queued"], "from": offset},
                }, status=422)
            assert rows() == {"p1": ("ready", False)}
            def dispatch(routes, embargoes, status=200):
                return writer.event(name, "dispatch", {
                    "key": "p1", "routes": routes, "embargoes": embargoes,
                }, status=status)

            ready = {"state": "ready", "cleared": True}
            match = {"open": True, "state": "ready", "loads": [ready]}
            mismatch = {**match, "loads": [{**ready, "state": "queued"}]}
            malformed = {**match, "loads": [{**ready, "cleared": "yes"}]}
            for routes, embargoes in (([], []), ([match], ["ready"]), ([mismatch], []),
                                      ([malformed], []), ([match] * 129, [])):
                dispatch(routes, embargoes, 422)
            assert rows() == {"p1": ("ready", False)}
            dispatch([mismatch] * 127 + [match], [])
            assert rows() == {"p1": ("ready", True)}
            writer.event(name, "queue", {
                "key": "p1", "filter": {"states": ["queued"] * 127 + ["ready"], "from": -1},
            })
            writer.event(name, "report", {"key": "missing", "filter": {"states": [None]}})
            writer.event(name, "report", {"key": "present", "filter": {"states": [None], "expected": None}})
            expected = {"p1": ("ready", True), "missing": ("report", False), "present": ("report", True)}
            assert rows() == expected
        with host(binary, db, operator, port):
            assert rows() == expected
    print("Installed dispatch matches shaped scalar arrays and keeps omitted values distinct from null")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("server", type=Path)
    args = parser.parse_args()
    check(args.server.resolve())

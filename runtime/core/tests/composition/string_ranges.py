"""Exercise authored UTF-16 ranges against the installed event and view paths."""

import argparse
from pathlib import Path
import sys
import tempfile

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "server/tests"))
from http_acceptance import Actor
from installed_pattern import ROOT, host, loader


def check(binary):
    name = "label-ranges"
    source = ROOT / f"base/pattern-compiler/test/fixtures/{name}.ts"
    artifact = loader.compile_source(source, source.with_suffix(".lock.json"), "Label ranges")
    glyph = ROOT / "base/pattern-compiler/test/fixtures/label-glyph.ts"
    glyph_artifact = loader.compile_source(glyph, glyph.with_suffix(".lock.json"), "Label glyph")
    with tempfile.TemporaryDirectory(prefix="row-labels-", dir="/tmp") as scratch:
        root = Path(scratch)
        database, operator = root / "labels.sqlite", root / "op"
        expected = {"$key": "a", "full": "A🙂B🙂C", "cut": "🙂", "prefix": "A🙂B", "last": 4, "before": -1}
        with host(binary, database, operator, 0) as (_, port):
            assert loader.install(operator, "default", name, artifact)["installed"]
            writer, viewer = Actor(port), Actor(port)
            args = {"key": "a", "text": "A🙂B🙂C", "marker": "🙂", "start": -3, "end": -1}
            writer.event(name, "update", args)
            assert viewer.view(name)["entries"] == [expected]
            for bounds in ({"start": 1, "end": 2}, {"start": 2, "end": 3}):
                reply = writer.event(name, "update", {**args, **bounds}, status=422)
                assert reply["error"]["code"] == "invalid_value"
                assert viewer.view(name)["entries"] == [expected]
            writer.event(name, "update", {**args, "start": None}, status=422)
            assert viewer.view(name)["entries"] == [expected]
            assert loader.install(operator, "default", "label-glyph", glyph_artifact)["installed"]
            marked = []
            for key, position, unit, point in [("high", 1, 55357, 128578), ("low", 2, 56898, 56898)]:
                writer.event("label-glyph", "mark", {"key": key, "label": "\ufeffA🙂Z\u00a0", "position": position})
                marked.append({"key": key, "unit": unit, "point": point, "first": "A",
                               "shortEnd": "A🙂Z", "after": "", "fallback": unit, "pastEnd": True})
            assert viewer.view("label-glyph")["entries"] == marked
            writer.event("label-glyph", "mark", {"key": "missing", "label": "", "position": 0}, status=422)
        with host(binary, database, operator, port):
            assert viewer.view("label-glyph")["entries"] == marked
            assert viewer.view(name)["entries"] == [expected]
    print("Installed string operations preserved UTF-16 offsets and refused split-surrogate writes")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("server", type=Path)
    args = parser.parse_args()
    check(args.server.resolve())

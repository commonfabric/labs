"""Carry an original memory-v2 commit through the ordinary compiled protocol twice."""
from pathlib import Path
import argparse
import hashlib
import json
import shutil
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parents[3]
sys.path.insert(0, str(ROOT / "runtime/core/server/tests"))
from http_acceptance import Actor, call, running_server


def deno(script, *args, socket_path=None):
    net = "127.0.0.1" + (",unix:" + str(socket_path.resolve()) if socket_path else "")
    command = ["deno", "run", "--frozen", "--allow-read", "--allow-write", "--allow-ffi",
               "--allow-env", "--allow-net=" + net, str(ROOT / "runtime/transition" / script)]
    return json.loads(subprocess.check_output([*command, *map(str, args)], cwd=ROOT))


def check(binary):
    with tempfile.TemporaryDirectory(prefix="row-transition-") as temp:
        folder = Path(temp)
        original, copy = (folder / name for name in ("original.sqlite", "copy.sqlite"))
        fixture = deno("test/fixture.ts", original)
        pristine = hashlib.sha256(original.read_bytes()).digest()
        shutil.copyfile(original, copy)
        manifest = folder / "map.json"
        manifest.write_text(json.dumps(fixture["map"]))
        report = deno("rehearse.ts", "inspect", copy, manifest)
        assert len(report["eligible"]) == 1
        assert not any("args" in entry for entry in report["eligible"])
        # The expected fields come straight from the original engine read
        # taken in the fixture. The transition report contains no field values.
        expected = fixture["original"]["value"]
        with running_server(binary, folder / "destination.sqlite") as port:
            target = f"http://127.0.0.1:{port}/api/"
            for run in range(2):
                result = deno("rehearse.ts","apply",copy,manifest,target,folder/"state")
                assert result["differences"] == [] and len(result["carried"]) == 1
                if run == 0:
                    first = result
                else:
                    assert result == first
                anonymous, _ = call(port, "/api/view?workload=topics", status=401)
                assert anonymous["ok"] is False
                observer = Actor(port)
                board = observer.view("topics")["topics"]
                assert len(board) == 1
                assert all(board[0][key] == expected[key] for key in ("title", "body"))
                assert board[0]["$key"] == result["carried"][0]["destination"]
                assert board[0]["$key"] != result["carried"][0]["source"]
            stranger = Actor(port)
            outsider = stranger.view("topics")
            assert outsider["topics"] == board
        assert hashlib.sha256(copy.read_bytes()).digest() == pristine
        assert hashlib.sha256(original.read_bytes()).digest() == pristine
    print("Passed public carry, omission, mint, two independent viewers, retry and original byte identity")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    check(parser.parse_args().binary.resolve())

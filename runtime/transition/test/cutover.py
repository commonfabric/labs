"""Exercise both operator decisions on disposable copies of an original space."""
from contextlib import contextmanager
import hashlib
import json
from pathlib import Path
import selectors
import shutil
import socket
import subprocess
import tempfile

from rehearsal import Actor, deno, running_server


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


@contextmanager
def private_host(binary, database, directory, port):
    with subprocess.Popen(
        [binary, database, str(port), "--private-http-dir", directory],
        stdout=subprocess.PIPE, text=True,
    ) as process:
        try:
            with selectors.DefaultSelector() as ready:
                ready.register(process.stdout, selectors.EVENT_READ)
                assert ready.select(timeout=15), "Private host did not become ready"
            assert "private HTTP socket" in process.stdout.readline()
            with socket.socket() as probe:
                assert probe.connect_ex(("127.0.0.1", port)) != 0
            yield directory / "api.sock"
        finally:
            process.terminate()
            process.wait(timeout=10)


def check(binary, decision):
    with tempfile.TemporaryDirectory(dir="/tmp", prefix="row-switch-") as directory:
        root = Path(directory)
        old = root / "source.sqlite"
        fixture = deno("test/fixture.ts", old)
        # The old writer has closed and synced before the copy is taken.
        archived = digest(old)
        copy = root / "copy.sqlite"
        shutil.copyfile(old, copy)
        config = root / "map.json"
        config.write_text(json.dumps(fixture["map"]))
        staging = root / "stage"
        staging.mkdir(mode=0o700)
        db = staging / "state.sqlite"
        with socket.socket() as address:
            address.bind(("127.0.0.1", 0))
            port = address.getsockname()[1]
        with private_host(binary, db, root / "private", port) as endpoint:
            report = deno("rehearse.ts", "apply", copy, config,
                          f"http://127.0.0.1:{port}/api/", staging/"client", endpoint, socket_path=endpoint)
            assert not report["differences"] and len(report["carried"]) == 1
        assert digest(old) == digest(copy) == archived
        if decision == "decline":
            shutil.rmtree(staging)
            assert deno("test/resume-source.ts", old)["value"] == "old writer resumed"
            assert not db.exists()
        else:
            with running_server(binary, db, port=port):
                board = Actor(port).view("topics")["topics"]
                assert [row["$key"] for row in board] == [report["carried"][0]["destination"]]
                for field in ("title", "body"):
                    assert board[0][field] == fixture["original"]["value"][field]
            assert digest(old) == archived


if __name__ == "__main__":
    import argparse
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    binary = parser.parse_args().binary.resolve()
    for decision in ("decline", "accept"):
        check(binary, decision)
    print("Passed isolated staging, report comparison, discard and resume, and promotion with unchanged source archive")

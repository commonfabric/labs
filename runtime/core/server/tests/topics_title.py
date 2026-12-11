"""Exercise the authored Topics title control through a disposable native host."""

import argparse
from pathlib import Path
import subprocess
import tempfile

from http_acceptance import running_server

ROOT = Path(__file__).resolve().parents[4]


def check(binary):
    with tempfile.TemporaryDirectory(prefix="row-topics-title-") as scratch:
        with running_server(binary, Path(scratch, "topics.sqlite")) as port:
            subprocess.run([
                "node", ROOT / "runtime/row-client/test/topics-title.cjs",
                f"http://127.0.0.1:{port}",
            ], check=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    check(parser.parse_args().binary.resolve())

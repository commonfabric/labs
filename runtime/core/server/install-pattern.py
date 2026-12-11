"""Compile a TypeScript pattern and install it in a running local row server."""
import argparse
from contextlib import closing
import http.client
import json
from pathlib import Path
import re
import socket
import subprocess


ROOT = Path(__file__).resolve().parents[3]


class OperatorConnection(http.client.HTTPConnection):
    def __init__(self, directory):
        super().__init__("localhost", timeout=30)
        self.socket_path = str(directory / "install.sock")

    def connect(self):
        self.sock = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        self.sock.settimeout(self.timeout)
        self.sock.connect(self.socket_path)


def compile_source(source, lock, title, *, view_inputs=False):
    result = subprocess.run([
        "deno", "run", "--frozen", "--no-prompt", "--allow-read", "--allow-env",
        "base/pattern-compiler/src/cli.ts",
        "--artifact-view-inputs" if view_inputs else "--artifact", str(source.resolve()),
        str(lock.resolve()), title,
    ], cwd=ROOT, check=True, stdout=subprocess.PIPE)
    return result.stdout


def install(operator_dir, space, name, artifact):
    if not all(re.fullmatch("[a-z0-9-]{1,64}", slug) for slug in (name, space)):
        raise ValueError("Use a lowercase space and pattern ID")
    with closing(OperatorConnection(operator_dir)) as connection:
        connection.request("POST", f"/spaces/{space}/install/{name}", body=artifact,
                           headers={"Content-Type": "application/json"})
        with connection.getresponse() as response:
            value = json.loads(response.read())
            if response.status != 200:
                raise ValueError(f"Installation returned HTTP {response.status}: {value}")
            return value


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--operator-dir", type=Path, required=True)
    parser.add_argument("--space", default="default")
    parser.add_argument("--id", required=True)
    parser.add_argument("--title", required=True)
    parser.add_argument("source", type=Path)
    parser.add_argument("lock", type=Path)
    args = parser.parse_args()
    print(json.dumps(install(args.operator_dir, args.space, args.id,
                             compile_source(args.source, args.lock, args.title))))

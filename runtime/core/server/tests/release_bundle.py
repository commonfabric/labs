"""Run a packaged compiled host with a different working directory."""

import argparse
import gzip
from contextlib import closing, contextmanager
import http.client
import json
import os
from pathlib import Path
import selectors
import shutil
import subprocess
import sys
from tempfile import TemporaryDirectory

from http_acceptance import Actor

ROOT = Path(__file__).resolve().parents[4]


@contextmanager
def host(binary, database, cwd, env, port=0):
    with subprocess.Popen(
        [binary, database, str(port)], cwd=cwd, env=env, stdout=subprocess.PIPE, text=True,
    ) as process:
        try:
            with selectors.DefaultSelector() as ready:
                ready.register(process.stdout, selectors.EVENT_READ)
                assert ready.select(10), "Release host failed to start"
            line = process.stdout.readline()
            prefix = "Compiled row server listening on http://127.0.0.1:"
            assert line.startswith(prefix), line
            yield int(line.removeprefix(prefix).strip().rstrip("/"))
        finally:
            if process.poll() is None:
                process.terminate()
                process.wait(timeout=10)


def get(port, path):
    client = http.client.HTTPConnection("127.0.0.1", port, timeout=5)
    try:
        client.request("GET", path)
        with client.getresponse() as response:
            assert response.status == 200, (path, response.status)
            return response.read()
    finally:
        client.close()


def check_encoding(port, release):
    original = (release / "core.wasm").read_bytes()
    compressed = (release / "core.wasm.gz").read_bytes()
    core = ROOT / "runtime/core"
    qualified = core / "target/wasm32-unknown-unknown/wasm-release/commonfabric_core_wasm.optimized.wasm"
    assert original == qualified.read_bytes()
    ceiling = int((core / "wasm-size-ceiling.txt").read_text())
    assert len(compressed) <= ceiling and len(compressed) < len(original)
    assert gzip.decompress(compressed) == original
    for accept, encoding, status in [
        ("gzip, br", "gzip", 200), ("*", "gzip", 200),
        ("gzip;q=0, *;q=1", None, 200), ("identity;q=0.9, gzip;q=0.1", None, 200),
        ("*;q=0, gzip;q=1", "gzip", 200), ("identity;q=0, br", None, 406),
    ]:
        with closing(http.client.HTTPConnection("127.0.0.1", port, timeout=5)) as client:
            client.request("GET", "/core.wasm", headers={"Accept-Encoding": accept})
            with client.getresponse() as reply:
                assert reply.status == status and reply.getheader("Content-Encoding") == encoding
                assert reply.getheader("Vary") == "Accept-Encoding"
                if status == 200:
                    assert reply.getheader("Content-Type") == "application/wasm"
                    assert reply.read() == (compressed if encoding else original)


def refused(binary, cwd, env, message):
    database = cwd / "refused.sqlite"
    attempted = subprocess.run([binary, database, "0"], cwd=cwd, env=env, capture_output=True, text=True)
    assert attempted.returncode and message in attempted.stderr, attempted.stderr
    assert not database.exists()


def check(binary, browser=False):
    with TemporaryDirectory(prefix="row-release-") as folder:
        base = Path(folder)
        start = base / "start elsewhere"
        start.mkdir()
        build = base / "packaging" / "2026-12-example"
        build.parent.mkdir()
        moved = base / "deployed release"
        package = subprocess.run([binary, "--package-release", build], cwd=start, check=True, capture_output=True)
        report = package.stdout.decode().strip().split()
        assert report[:3] == ["Compiled", "host", "release"] and len(report[3]) == 64, report
        repeated = subprocess.run([binary, "--package-release", build], cwd=start, capture_output=True)
        assert repeated.returncode
        shutil.move(build, moved)
        executable = moved / "commonfabric-row-server"
        env = {**os.environ, "CF_ROW_RELEASE": str(moved)}
        assert subprocess.check_output([executable, "--catalog-path"], cwd=start, env=env).decode().strip() == str((moved / "demo-catalog.json").resolve())

        database = base / "runtime.sqlite"
        with host(executable, database, start, env) as port:
            check_encoding(port, moved)
            client = Actor(port)
            client.event("topics", "file", {"title": "Release launch", "body": "Built away from the checkout"})
            source = get(port, "/source/topics")
            assert b"Topics pattern source" in source and b"export default" in source
            assert get(port, "/core.wasm").startswith(b"\x00asm")
            assert get(port, "/search.wasm").startswith(b"\x00asm")
            assert get(port, "/text.wasm").startswith(b"\x00asm")
            assert b"data-row-space" in get(port, "/default/top/1")
            assert b"implementation" in get(port, "/implementation").lower()
            replacement = base / "tracker.next"
            replacement.write_text("<!doctype html><title>Changed without restart</title>")
            replacement.replace(moved / "implementation.html")
            assert b"Changed without restart" in get(port, "/implementation")
            if browser:
                compiler = ROOT / "base/pattern-compiler"
                kernel = subprocess.check_output([
                    "deno", "run", "--frozen", "--allow-read", "--allow-env",
                    "src/cli.ts", "--array-kernel",
                    "test/fixtures/array-flat-map-conditional.ts",
                ], cwd=compiler, text=True).strip()
                subprocess.run([
                    "node", ROOT / "runtime/row-client/test/release-bundle.cjs",
                    f"http://127.0.0.1:{port}", kernel,
                ], cwd=start, check=True)
                subprocess.run(
                    ["node", ROOT / "runtime/row-client/test/presentation-style.cjs",
                     f"http://127.0.0.1:{port}"],
                    cwd=start, check=True,
                )
                subprocess.run(["node", ROOT / "runtime/row-client/test/first-screen-probe.cjs"],
                               cwd=start, env={**os.environ, "ROW_SMOKE_PORT": str(port), "ROW_REQUIRE_GZIP": "1"},
                               check=True)
        if browser:
            for suite in ("cold_room_preload.py", "chat_reply_focus.py", "reaction_disclosure.py"):
                subprocess.run([
                    sys.executable, "-B", Path(__file__).with_name(suite), moved,
                ], cwd=ROOT, check=True)
        external = base / "external-tracker.html"
        external.write_text("<!doctype html><title>External tracker</title>")
        with host(executable, database, start, {**env, "CF_ROW_IMPLEMENTATION": str(external)}, port):
            assert client.view("topics")["topics"][0]["title"] == "Release launch"
            assert b"External tracker" in get(port, "/implementation")
        zipped = moved / "core.wasm.gz"
        compressed = zipped.read_bytes()
        zipped.write_bytes(compressed + b"unexpected")
        refused(executable, start, env, "checksum mismatch: core.wasm.gz")
        zipped.write_bytes(compressed)
        asset = moved / "src" / "address.js"
        original = asset.read_bytes()
        asset.write_bytes(original + b"\n// unexpected")
        refused(executable, start, env, "checksum mismatch: src/address.js")
        asset.write_bytes(original)
        catalog = moved / "demo-catalog.json"
        original = catalog.read_bytes()
        catalog.write_bytes(b"[]")
        refused(executable, start, env, "checksum mismatch: demo-catalog.json")
        catalog.write_bytes(original)
        wasm = moved / "core.wasm"
        wasm.rename(moved / "unused.wasm")
        refused(executable, start, env, "Cannot read compiled host file")
        (moved / "unused.wasm").rename(wasm)
        search_wasm = moved / "search.wasm"
        search = search_wasm.read_bytes()
        search_wasm.write_bytes(search + b"unexpected")
        refused(executable, start, env, "checksum mismatch: search.wasm")
        search_wasm.write_bytes(search)
        manifest = moved / "release.json"
        contents = json.loads(manifest.read_text())
        contents["format"] += 1
        manifest.write_text(json.dumps(contents))
        refused(executable, start, env, "Incompatible compiled host release version")
        contents["format"] -= 1
        contents["files"]["commonfabric-row-server"] = "0" * 64
        manifest.write_text(json.dumps(contents))
        refused(executable, start, env, "checksum mismatch: commonfabric-row-server")
    print("Compiled release moved, launched from another directory, reopened, and rejected mixed inputs")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("--browser", action="store_true")
    args = parser.parse_args()
    check(args.binary.resolve(), args.browser)

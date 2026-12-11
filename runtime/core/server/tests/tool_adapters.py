"""Exercise compiled-row tools through the ordinary cf command entry points."""

import argparse
import errno
import hashlib
import json
import os
from pathlib import Path
import subprocess
import tempfile
import time
from uuid import uuid4

from http_acceptance import running_server

ROOT = Path(__file__).resolve().parents[4]
POLL = "//default/row-id-6c756e63685f706f6c6c"
HOME = "//default/home"


def run_cf(environment, *args, expected=0):
    result = subprocess.run(
        ["deno", "task", "-q", "cf", *map(str, args)],
        env=environment,
        text=True,
        capture_output=True,
        timeout=25,
    )
    assert (result.returncode == 0) == (expected == 0), result.stderr
    return json.loads(result.stdout) if result.stdout and expected == 0 else result.stderr


def check_mount(environment, directory, writer):
    mount = directory / ("row-tools-" + uuid4().hex[:8])
    def fuse(*args):
        subprocess.run(
            ["deno", "task", "-q", "cf", "fuse", *map(str, args)],
            env=environment,
            check=True,
            timeout=25,
        )

    fuse("mount", mount, "--identity", writer, "--background")
    try:
        profile = mount / "default/home/view.json"
        deadline = time.monotonic() + 10
        while not profile.is_file() and time.monotonic() < deadline:
            time.sleep(0.05)
        assert json.loads(profile.read_text())["profile"]["name"] == "Tool user"
        try:
            profile.write_text("refused")
        except OSError as error:
            assert error.errno in (errno.EPERM, errno.EACCES, errno.EROFS), error
        else:
            raise AssertionError("Compiled-row mount allowed a write")
    finally:
        fuse("unmount", mount)


def check(server, mount):
    with tempfile.TemporaryDirectory(prefix="row-tool-") as root:
        directory = Path(root)
        database = directory / "fixture.sqlite"
        writer = directory / "writer.json"
        reader = directory / "reader.json"
        env = dict(os.environ)
        for name in ("CF_IDENTITY", "CF_SPACE", "CF_INVOCATION_SESSION"):
            env.pop(name, None)
        with running_server(server, database) as port:
            env["CF_API_URL"] = f"http://127.0.0.1:{port}"

            def call(identity, target, verb, payload, *options, expected=0):
                return run_cf(
                    env, "piece", "call", "--identity", identity, *options,
                    target, verb, json.dumps(payload), expected=expected,
                )

            call(writer, POLL, "join", {"name": "Tool user"})
            invocation = str(uuid4())
            args = {"optionId": "noodles", "color": "green"}
            committed = call(writer, POLL, "cast", args, "--invocation", invocation)
            assert committed["id"] == invocation and committed["ok"]
            assert call(writer, POLL, "cast", args, "--invocation", invocation) == committed
            assert run_cf(env, "cell", "get", POLL + "/ranking/0/title") == "Noodles"
            profile = {"name": "Tool user", "bio": "Synthetic"}
            call(writer, HOME, "editProfile", profile)
            assert run_cf(env, "cell", "get", "--identity", writer, HOME + "/profile") == profile
            assert run_cf(env, "cell", "get", "--identity", reader, HOME + "/profile") is None
            assert "read-only" in call(reader, HOME, "editProfile", profile, expected=1)
            assert writer.stat().st_mode & 0o077 == 0
            if mount:
                check_mount(env, directory, writer)

        before = hashlib.sha256(database.read_bytes()).digest()
        summary = run_cf(env, "inspect", "--json", "summary", database)
        assert summary["kind"] == "commonfabric-compiled-row"
        assert summary["batches"]["count"] == 3
        assert summary["receipts"] == [{"count": 3, "status": 200}]
        poll = next(row for row in summary["instances"] if row["workload"] == "lunch_poll")
        # Ten options, one participant, their host claim, and their vote.
        assert poll["revision"] == committed["revision"] and poll["rows"] == 13
        standalone = subprocess.check_output(
            ["deno", "task", "--cwd", str(ROOT / "runtime/state-inspector"), "inspect",
             "summary", database, "--json"],
            text=True,
        )
        assert json.loads(standalone) == summary
        assert before == hashlib.sha256(database.read_bytes()).digest()
        spaces = directory / "spaces"
        spaces.mkdir()
        (spaces / "spaces.json").write_text(json.dumps({"spaces": ["team", "peer"]}))
        with running_server(server, spaces) as port:
            env["CF_API_URL"] = f"http://127.0.0.1:{port}"
            team = directory / "team.json"
            run_cf(
                env, "piece", "call", "--identity", team,
                "//team/home", "editProfile", json.dumps(profile),
            )
            assert run_cf(env, "cell", "get", "--identity", team, "//team/home/profile") == profile
            assert run_cf(env, "cell", "get", "//peer/home/profile") is None
            assert "different compiled-row endpoint" in run_cf(
                env, "cell", "get", "--identity", team, "//peer/home/profile", expected=1,
            )
    print("Compiled-row cf read, call, authorization, exact retry and native inspection passed")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("server", type=Path)
    parser.add_argument("--fuse", action="store_true", help="exercise a real read-only mount")
    options = parser.parse_args()
    check(options.server.resolve(), options.fuse)

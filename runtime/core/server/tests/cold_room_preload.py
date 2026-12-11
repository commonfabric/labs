"""Verify the named-room preload uses existing sessions and canonical paths."""

import argparse
import json
import os
from pathlib import Path
import subprocess
import tempfile
from urllib.request import urlopen

from http_acceptance import call, running_process
from installed_pattern import ROOT
from many_spaces import session


def check(release):
    os.environ["CF_ROW_RELEASE"] = str(release)
    with tempfile.TemporaryDirectory(dir="/tmp", prefix="row-preload-auth-") as folder:
        directory = Path(folder)
        (directory / "spaces.json").write_text(json.dumps({
            "spaces": ["red", "blue"], "idle_seconds": 1,
        }))
        with running_process(release / "commonfabric-row-server", directory) as (_, port):
            origin = f"http://127.0.0.1:{port}"
            suffix = "/first?workload=fabrichat&existing=true"
            blue = "/spaces/blue/api"
            result, header = call(port, blue + suffix, status=401)
            assert not result["ok"] and header is None
            assert not (directory / "blue.sqlite").exists()

            red, red_cookie, red_actor = session(port, "red")
            result, header = call(port, red + suffix, red_cookie)
            assert result["actor"]["id"] == red_actor and header is None

            _, blue_cookie, blue_actor = session(port, "blue")
            cookie_name, _ = blue_cookie.split("=")
            foreign = cookie_name + "=" + red_cookie.split("=")[1]
            result, header = call(port, blue + suffix, foreign, status=401)
            assert not result["ok"] and header is None
            result, header = call(port, blue + suffix, blue_cookie)
            assert result["actor"]["id"] == blue_actor and blue_actor != red_actor and header is None

            encoded = "row-id-" + "lunch_poll".encode().hex()
            paths = [
                ("/red/fabrichat", True),
                ("/red/fabrichat?role=reader", False),
                ("/red/fabrichat/missing-room", False),
                ("/red/lunch_poll", False),
                (f"/red/{encoded}", False),
                ("/blue/unknown", False),
            ]
            for url, hint in paths:
                with urlopen(origin + url) as response:
                    assert (b"data-row-first" in response.read()) == hint
                    assert response.headers["Cache-Control"] == "no-store"

            subprocess.run(
                ["node", "runtime/row-client/test/cold-room-preload.cjs"],
                cwd=ROOT,
                input=json.dumps({
                    "origin": origin, "redCookie": red_cookie, "redActor": red_actor, "encoded": encoded,
                }),
                text=True,
                check=True,
            )
    print("Existing-only bootstrap rejects missing and foreign cookies without issuing a session")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("release", type=Path)
    check(parser.parse_args().release.resolve())

"""Exercise reply visibility, keyboard focus, and durable sends in two named rooms."""

import argparse
import json
import os
from pathlib import Path
import subprocess
import tempfile
from urllib.parse import urlencode
from uuid import uuid4

from http_acceptance import call, running_process
from installed_pattern import ROOT
from many_spaces import session


def check(release):
    os.environ["CF_ROW_RELEASE"] = str(release)
    with tempfile.TemporaryDirectory(prefix="row-reply-focus-") as folder:
        directory = Path(folder)
        (directory / "spaces.json").write_text(json.dumps({"spaces": ["trial"]}))
        with running_process(release / "commonfabric-row-server", directory) as (_, port):
            api, owner, _ = session(port, "trial")
            _, member, peer = session(port, "trial")
            observer, observer_header = call(port, api + "/session?role=reader")
            reader_cookie = observer_header.split(";")[0]
            room = str(uuid4())
            instance = "shared:" + room
            call(port, api + "/chat-rooms", owner, {
                "action": "create", "room": room, "title": "Shared study",
            })
            call(port, api + "/chat-rooms", owner, {
                "action": "grant", "room": room, "member": peer,
            })
            call(port, api + "/chat-rooms", owner, {
                "action": "grant", "room": room, "member": observer["actor"]["id"],
            })
            cases = []
            for room_id, label in [(None, "General"), (instance, "Shared")]:
                query = {"workload": "fabrichat"}
                route = "/trial/fabrichat"
                if room_id:
                    query["instance"] = room_id
                    route += "/shared-" + room
                anchor = label + " root"
                for text in [anchor] + [f"{label} background {i}" for i in range(24)]:
                    call(port, api + "/event", owner, {
                        **query, "id": str(uuid4()), "action": "send", "args": {"text": text},
                    })
                view, _ = call(port, api + "/view?" + urlencode(query), owner)
                root, = [row for row in view["view"]["messages"] if row["text"] == anchor]
                cases.append({
                    "path": route, "instance": room_id, "root": anchor,
                    "rootId": root["$key"], "reply": label + " keyboard reply",
                })
            subprocess.run(
                ["node", "runtime/row-client/test/chat-reply-focus.cjs"],
                cwd=ROOT,
                input=json.dumps({
                    "origin": f"http://127.0.0.1:{port}",
                    "cookie": member,
                    "readerCookie": reader_cookie,
                    "cases": cases,
                }),
                text=True,
                check=True,
                timeout=70,
            )
            for case in cases:
                query = {"workload": "fabrichat"}
                if case["instance"]:
                    query["instance"] = case["instance"]
                view, _ = call(port, api + "/view?" + urlencode(query), owner)
                replies = [row for row in view["view"]["messages"] if row["replyTo"]]
                assert [(row["text"], row["replyTo"], row["issuer"]) for row in replies] == [
                    (case["reply"], case["rootId"], peer),
                ]
    print("Observed the scoped replies in the room owner's independent view")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("release", type=Path)
    check(parser.parse_args().release.resolve())

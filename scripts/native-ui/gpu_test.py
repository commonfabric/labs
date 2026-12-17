"""Check live edits across client sessions on a fresh loopback fixture."""

import json
import sys
import time
import uuid
from pathlib import Path
from urllib.error import HTTPError
from urllib.parse import urlsplit
from urllib.request import Request, urlopen

base = sys.argv[1]
origin = "http://" + urlsplit(base).netloc
directory = json.loads(Path("../directory.json").read_text())
first = directory[0][0]
session = str(uuid.uuid4())


def follow(item, key):
    return urlopen(f"{base}stream/{item}/{key}", timeout=45)


def frame(response):
    until = time.monotonic() + 45
    while time.monotonic() < until:
        line = response.readline()
        if not line:
            raise AssertionError("Subscription ended")
        if line.startswith(b"data: "):
            root = json.loads(line[6:])
            assert root["kind"] == "gpu-scene"
            return list(walk(root))
    raise TimeoutError("Missing GPU frame")


def walk(node):
    yield node
    for child in node["children"]:
        yield from walk(child)


def send(node, text, expected=204):
    msg = dict(action=node["action"], value=node["value"], text=text)
    req = Request(
        base + "event/" + session,
        data=json.dumps(msg).encode(),
        headers={"Origin": origin, "Content-Type": "application/json"},
    )
    try:
        with urlopen(req, timeout=10) as response:
            assert response.status == expected
    except HTTPError as error:
        assert error.code == expected


with follow(first, session) as a, follow(first, str(uuid.uuid4())) as b:
    initial = frame(a)
    points = [n for n in initial if n["kind"] == "gpu-point"]
    assert [n["value"] for n in points] == [row[0] for row in directory[:7]]
    title = next(n for n in initial if n["kind"] == "gpu-heading" and n["action"])
    assert title["value"] == first
    other = next(n for n in frame(b) if n["kind"] == "gpu-input")
    send(other, "Wrong session", 409)
    send(title, "Drafts in orbit · 月")
    for response in (a, b):
        updated = frame(response)
        assert any(
            n["kind"] == "gpu-point" and n["text"] == "Drafts in orbit · 月"
            for n in updated
        )
        if response is a:
            composer = next(n for n in updated if n["kind"] == "gpu-input")
    send(title, "Expired", 409)
    send(composer, "Reply from the GPU 🌙")
    for response in (a, b):
        updated = frame(response)
        assert any(
            n["kind"] == "gpu-point"
            and n["value"] == first
            and n["size"] == points[0]["size"] + 1
            for n in updated
        )

if len(directory) > 7:
    with follow(directory[7][0], str(uuid.uuid4())) as c:
        assert [n["value"] for n in frame(c) if n["kind"] == "gpu-point"] == [
            row[0] for row in directory[7:14]
        ]
print(
    "Verified GPU subscriptions, live title and reply changes, and rejection of stale and cross-session controls."
)

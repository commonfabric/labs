"""Check live edits across client sessions on a fresh loopback fixture."""

import json
import select
import subprocess
from contextlib import contextmanager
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


def follow(item, key, mode="split"):
    return urlopen(f"{base}stream/{mode}/{item}/{key}", timeout=45)


def packet(response):
    until = time.monotonic() + 45
    while time.monotonic() < until:
        line = response.readline()
        if not line:
            raise AssertionError("Subscription ended")
        if line.startswith(b"data: "):
            return json.loads(line[6:])
    raise TimeoutError("Missing GPU frame")


def frame(response):
    root = packet(response)
    assert root["kind"] in ("web-page", "gpu-surface")
    return list(walk(root))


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


@contextmanager
def native():
    if "--swift" not in sys.argv:
        yield None
        return
    with subprocess.Popen(
        ["../build/fabric-swift", "topics", "--watch", "../metal"],
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
        text=True,
    ) as proc:
        try:
            yield proc
        finally:
            proc.terminate()


def capture(proc, index):
    assert select.select([proc.stdout], [], [], 45)[0], "No SwiftUI frame"
    frame = json.loads(proc.stdout.readline())
    assert Path(f"../metal-{index}.png").stat().st_size > 1000
    return frame


with native() as swift, follow(first, session) as a, follow(
    first, str(uuid.uuid4())
) as b, follow(first, str(uuid.uuid4()), "card") as card, follow(
    first, str(uuid.uuid4()), "scene"
) as scene:
    initial = frame(a)
    points = [n for n in initial if n["kind"] == "gpu-point"]
    assert [n["value"] for n in points] == [row[0] for row in directory[:7]]
    surface = next(n for n in initial if n["kind"] == "gpu-surface")
    for stream in (card, scene):
        nodes = frame(stream)
        if stream is scene:
            assert nodes[0]["kind"] == "gpu-surface"
        else:
            assert nodes[0]["style"] == "digest" and all(
                not n["action"] or n["kind"] == "gpu-point" for n in nodes
            )
        assert (
            next(n for n in nodes if n["kind"] == "gpu-surface")["style"]
            == surface["style"]
        )
        assert [n["text"] for n in nodes if n["kind"] == "gpu-point"] == [
            n["text"] for n in points
        ]
    title = next(n for n in initial if n["kind"] == "web-heading" and n["action"])
    assert title["value"] == first
    other = next(n for n in frame(b) if n["kind"] == "web-input")
    if swift:
        labels = capture(swift, 1)
        assert all(point["text"] in labels for point in points)
        print(points[0]["text"], file=swift.stdin, flush=True)
        assert f"Topics   /   #{first}" in capture(swift, 2)
    send(other, "Wrong session", 409)
    send(title, "   ")
    assert packet(a) == {"actionError": "Action refused"}
    send(title, "Drafts in orbit · 月")
    for response in (a, b, card, scene):
        updated = frame(response)
        assert any(
            n["kind"] == "gpu-point" and n["text"] == "Drafts in orbit · 月"
            for n in updated
        )
        if response is a:
            composer = next(n for n in updated if n["kind"] == "web-input")
    if swift:
        assert "Drafts in orbit · 月" in capture(swift, 3)
    send(title, "Expired", 409)
    send(composer, "Reply from the GPU 🌙")
    for response in (a, b, card, scene):
        updated = frame(response)
        if response in (a, b) and points[0]["size"] < 128:
            assert any(
                n["style"] == "who" and n["text"] == "You (local)" for n in updated
            )
        assert any(
            n["kind"] == "gpu-point"
            and n["value"] == first
            and n["size"] == points[0]["size"] + 1
            for n in updated
        )

    if swift:
        assert "Reply from the GPU 🌙" in capture(swift, 4)
        print("Verified Metal selection and cross-client updates.")
if len(directory) > 7:
    with follow(directory[7][0], str(uuid.uuid4())) as c:
        assert [n["value"] for n in frame(c) if n["kind"] == "gpu-point"] == [
            row[0] for row in directory[7:14]
        ]
print(
    "Verified GPU subscriptions, live title and reply changes, and rejection of stale and cross-session controls."
)

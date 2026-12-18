"""Check both projected trees and drive the native hosts on the disposable copy."""

import argparse
import json
import select
import subprocess
import sys
from contextlib import ExitStack
from pathlib import Path

from lab import D
from snapshot import chunks, sample
from wire import read


def send(p, value):
    print(value, file=p.stdin, flush=True)


def receive(p):
    if not select.select([p.stdout], [], [], 60)[0]:
        raise TimeoutError("No native frame")
    line = p.stdout.readline()
    if not line:
        raise RuntimeError("Native stream ended")
    return json.loads(line)


def walk(node):
    yield node
    for child in node["children"]:
        yield from walk(child)


def start(stack, *args):
    proc = stack.enter_context(
        subprocess.Popen(args, stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
    )
    stack.callback(proc.terminate)
    return proc


def check_tree(target, rows):
    with ExitStack() as stack:
        proc = start(stack, sys.executable, "render.py", "topics", target)
        frame = receive(proc)
        choices = [
            n["value"]
            for n in walk(frame["root"])
            if n["action"] == "select" and n["kind"] != "gpu-point"
        ]
        assert sorted(choices) == [r["numericId"] for r in rows]
        longest = max(rows, key=lambda r: len(r["body"]))
        send(proc, json.dumps(dict(action="select", value=longest["numericId"])))
        nodes = list(walk(receive(proc)["root"]))
        if target == "swiftUI":
            stars = [n for n in nodes if n["kind"] == "gpu-point"]
            assert 1 <= len(stars) <= 7
            assert [n["value"] for n in stars if n["style"] == "active"] == [
                longest["numericId"]
            ]
        text = [n["text"] for n in nodes]
        head, rest = chunks(longest["body"])
        assert any(t.endswith(head) for t in text)
        assert all(part in text for part in rest)
        replies = [c for c in longest["comments"] if not c.get("removedAt")]
        assert all(
            any(t.endswith(c["body"].strip()) for t in text) for c in replies[:128]
        )
        print(
            target,
            len(choices),
            "choices, longest body and",
            len(replies[:128]),
            "replies verified",
            flush=True,
        )


def exercise(rows):
    board = json.loads((D / "target.json").read_text())["board"]
    activity = read(board + "/activity", count=len(rows))
    titles = [r["6"] for r in activity]
    # Use a unique button label that fits the watch protocol's single line.
    item = next(
        r
        for r in reversed(activity)
        if titles.count(r["6"]) == 1
        and not any(c in r["6"] for c in "\r\n\t")
        and r["3"] < 128
    )
    number = int(item["5"])
    with ExitStack() as stack:
        terminal = start(stack, D / "build/debug/fabric-tui", "topics", "--watch")
        swift = start(stack, D / "build/fabric-swift", "topics", "--watch", D / "frame")
        receive(terminal)
        receive(swift)
        send(terminal, str(number))
        send(swift, item["6"] + "  ›")
        assert f"› #{number}" in receive(terminal)
        assert f"Topics   /   #{number}" in receive(swift)
        assert (D / "frame-2.png").stat().st_size > 1000
        print(
            "Both native hosts opened topic",
            number,
            "at activity position",
            activity.index(item) + 1,
            flush=True,
        )
        # Only the fresh loopback instance receives this test reply.
        marker = "Native subscription check on the local snapshot"
        send(terminal, "c " + marker)
        assert "rev " in receive(terminal)
        assert marker in receive(swift)
        updated = read(board + "/activity", count=1)[0]
        assert updated["5"] == number and updated["3"] == item["3"] + 1
        for p in (terminal, swift):
            send(p, "quit")
            assert p.wait(timeout=15) == 0
    print("PASS — local reply reached SwiftUI and reordered activity", flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--snapshot", type=Path, required=True)
    parser.add_argument("--count", type=int, default=300)
    args = parser.parse_args()
    rows = sample(args.snapshot, args.count)
    for target in ("terminal", "swiftUI"):
        check_tree(target, rows)
    exercise(rows)

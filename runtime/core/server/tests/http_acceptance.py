"""Check four workload plans through the loopback HTTP server and reopened SQLite."""

import argparse
import concurrent.futures
from contextlib import closing, contextmanager
import hashlib
import html
import http.client
import json
from pathlib import Path
import re
import selectors
import subprocess
import tempfile
import threading
from urllib.parse import urlencode
import uuid


@contextmanager
def running_process(binary, database, port=0, *, stderr=None):
    with subprocess.Popen(
        [binary, database, str(port)], stdout=subprocess.PIPE, stderr=stderr, text=True
    ) as child:
        try:
            with selectors.DefaultSelector() as ready:
                ready.register(child.stdout, selectors.EVENT_READ)
                assert ready.select(timeout=10), "Server startup did not complete"
            line = child.stdout.readline().strip()
            prefix = "Compiled row server listening on http://127.0.0.1:"
            assert line.startswith(prefix), line
            yield child, int(line.removeprefix(prefix).rstrip("/"))
        finally:
            if child.poll() is None:
                child.terminate()
                try:
                    child.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    child.kill()
                    child.wait()


@contextmanager
def running_server(binary, database, port=0):
    with running_process(binary, database, port) as (_, bound):
        yield bound


def call(port, route, cookie=None, body=None, *, status=200, headers=None):
    connection = http.client.HTTPConnection("127.0.0.1", port, timeout=5)
    try:
        headers = dict(headers or {})
        if cookie:
            headers["Cookie"] = cookie
        if body is not None:
            headers["Content-Type"] = "application/json"
        connection.request(
            "GET" if body is None else "POST",
            route,
            json.dumps(body) if body is not None else None,
            headers,
        )
        response = connection.getresponse()
        result = json.loads(response.read())
        assert response.status == status, (route, response.status, result)
        return result, response.getheader("Set-Cookie")
    finally:
        connection.close()


class Actor:
    def __init__(self, port):
        self.port = port
        reply, cookie = call(port, "/api/session")
        self.id = reply["actor"]["id"]
        self.cookie = cookie.split(";")[0]

    def event(self, workload, action, args, *, instance=None, event_id=None, status=200):
        payload = {
            "id": event_id or str(uuid.uuid4()),
            "workload": workload,
            "action": action,
            "args": args,
        }
        if instance:
            payload["instance"] = instance
        reply, _ = call(self.port, "/api/event", self.cookie, payload, status=status)
        assert reply["ok"] == (status == 200), reply
        return reply

    def view(self, workload, *, instance=None, status=200):
        route = f"/api/view?workload={workload}"
        if instance:
            route += f"&instance={instance}"
        reply, _ = call(self.port, route, self.cookie, status=status)
        assert reply["ok"] == (status == 200), reply
        assert ("prediction" in reply) == (workload == "lunch_poll" and status == 200)
        return reply.get("view")


def check_source(port):
    root = Path(__file__).resolve().parents[4]
    with closing(http.client.HTTPConnection("127.0.0.1", port, timeout=5)) as client:
        for name in ("lunch_poll", "fabrichat", "topics", "home"):
            client.request("GET", "/source/" + name)
            with client.getresponse() as response:
                assert response.status == 200
                page = response.read().decode()
            code = re.search(r'<pre[^>]*><code>(.*?)</code></pre>', page, re.S)
            sources = root / "row-patterns/playable"
            path = sources / (name + ".tsx")
            if not path.exists():
                path = path.with_suffix(".ts")
            source = path.read_text()
            assert code and html.unescape(code[1]) == source
            client.request("GET", "/plans/" + name + ".json")
            with client.getresponse() as response:
                assert response.status == 200
                digest = hashlib.sha256(response.read()).hexdigest()
            assert digest in page


def check(binary):
    with tempfile.TemporaryDirectory(prefix="compiled-row-http-") as scratch:
        database = Path(scratch, "rows.sqlite")
        with running_server(binary, database) as port:
            check_source(port)
            call(port, "/api/view?workload=home", status=401)
            a, b = Actor(port), Actor(port)
            assert a.id != b.id
            with running_server(binary, Path(scratch, "other.sqlite")) as other_port:
                other = Actor(other_port)
                assert a.cookie.split("=", 1)[0] != other.cookie.split("=", 1)[0]
                identity, _ = call(port, "/api/session", f"{a.cookie}; {other.cookie}")
                assert identity["actor"]["id"] == a.id
            call(
                port,
                "/api/view?workload=home",
                a.cookie,
                status=403,
                headers={"Origin": "https://outside.invalid"},
            )

            for actor, name in [(a, "Ada"), (b, "Bea")]:
                actor.event("lunch_poll", "join", {"name": name})
            vote_id = str(uuid.uuid4())
            vote = {"optionId": "noodles", "color": "yellow"}
            receipt = a.event("lunch_poll", "cast", vote, event_id=vote_id)
            assert a.event("lunch_poll", "cast", vote, event_id=vote_id) == receipt
            a.event(
                "lunch_poll", "cast", {**vote, "color": "red"},
                event_id=vote_id, status=409,
            )
            assert len(a.view("lunch_poll")["ranking"]) == 10
            assert a.view("lunch_poll")["ownVotes"] == [vote]
            assert b.view("lunch_poll")["ownVotes"] == []
            assert b.view("lunch_poll")["tallies"]["yellow"] == [
                {"key": "noodles", "count": 1}
            ]

            profile = {"name": "Ada", "bio": "Synthetic profile"}
            a.event("home", "editProfile", profile)
            retry = str(uuid.uuid4())
            for title in ("Design", "Engineering"):
                a.event("home", "addRoom", {"title": title}, event_id=retry if title == "Design" else None)
            rooms = {room["title"]: room["$key"] for room in a.view("home")["privateRooms"]}
            r1, r2 = rooms["Design"], rooms["Engineering"]
            assert r1 != retry and r1.startswith("cfrow1:")
            a.event("home", "activateRoom", {"roomId": r1})
            home = a.view("home")
            assert home["profile"] == profile
            assert home["activeRoom"] == r1
            assert {room["$key"] for room in home["privateRooms"]} == {r1, r2}
            assert b.view("home")["privateRooms"] == []
            assert b.view("home")["profile"] is None
            b.event("home", "activateRoom", {"roomId": "general"})
            b.event("home", "activateRoom", {"roomId": r1}, status=422)
            assert b.view("home")["activeRoom"] == "general"
            assert a.view("home")["activeRoom"] == r1
            b.view("fabrichat", instance=r1, status=404)
            b.event("fabrichat", "send", {"text": "Refused"}, instance=r1, status=404)
            send_id = str(uuid.uuid4())
            a.event("fabrichat", "send", {"text": "Content"}, instance=r1, event_id=send_id)
            root, = a.view("fabrichat", instance=r1)["messages"]
            assert root["issuer"] == a.id
            issuer, minted = json.loads(root["$key"])
            assert issuer == a.id and minted.startswith("cfrow1:") and minted != send_id
            a.event(
                "fabrichat", "reply", {"text": "Thread", "rootId": root["$key"]},
                instance=r1, event_id=send_id,
            )
            messages = a.view("fabrichat", instance=r1)["messages"]
            assert [row["replyTo"] for row in messages] == ["", root["$key"]]
            thread_messages = messages
            a.event("fabrichat", "send", {"text": "Outside this thread"}, instance=r1)
            messages = a.view("fabrichat", instance=r1)["messages"]
            assert len(messages) == 3
            def thread_url(root_id, room_id):
                return "/api/collection-thread?" + urlencode({
                    "workload": "fabrichat", "relation": "messages", "root": root_id, "instance": room_id,
                })
            route = thread_url(root["$key"], r1)
            response, _ = call(port, route, a.cookie)
            assert response["view"]["messages"] == thread_messages
            call(port, route, b.cookie, status=404)
            call(port, thread_url(root["$key"], r2), a.cookie, status=404)
            call(port, thread_url(thread_messages[1]["$key"], r1), a.cookie, status=404)
            assert a.view("fabrichat", instance=r2)["messages"] == []
            assert a.view("fabrichat")["messages"] == []

            denied = a.event("topics", "file", {"title": "   ", "body": "Refused"}, status=422)
            assert denied["revision"] == 0
            assert b.view("topics")["topics"] == []

            # Both HTTP clients start before either waits for a reply.
            ready = threading.Barrier(2, timeout=5)

            def file(actor, title, body):
                ready.wait()
                return actor.event("topics", "file", {"title": title, "body": body})

            with concurrent.futures.ThreadPoolExecutor(max_workers=2) as pool:
                opening = pool.submit(file, a, "Opening", "  Text  ")
                another = pool.submit(file, b, "Another", "")
                assert opening.result()["ok"] and another.result()["ok"]
            board = a.view("topics")["topics"]
            assert [item["number"] for item in board] == [2, 1]
            assert board == b.view("topics")["topics"]
            by_title = {item["title"]: item for item in board}
            assert by_title["Opening"]["body"] == "  Text  "
            reference = {
                "sourceId": by_title["Opening"]["$key"],
                "targetId": by_title["Another"]["$key"],
            }
            a.event("topics", "addReference", {
                "sourceId": reference["sourceId"], "targetId": reference["sourceId"]
            }, status=422)
            a.event("topics", "addReference", {
                "sourceId": reference["sourceId"], "targetId": "missing"
            }, status=422)
            b.event("topics", "addReference", reference, status=422)
            first_reference = a.event("topics", "addReference", reference)
            assert a.event("topics", "addReference", reference) == first_reference
            assert b.view("topics")["references"] == [reference]

        with running_server(binary, database, port):
            assert a.event("lunch_poll", "cast", vote, event_id=vote_id) == receipt
            assert a.view("lunch_poll")["ownVotes"] == [vote]
            assert a.view("home") == home
            assert a.view("fabrichat", instance=r1)["messages"] == messages
            assert b.view("topics")["topics"] == board
            assert b.view("topics")["references"] == [reference]
            a.event("lunch_poll", "cast", vote)
            assert a.view("lunch_poll")["ownVotes"] == []
            assert b.view("lunch_poll")["tallies"]["yellow"] == []

    print("Passed HTTP and SQLite restart checks for Lunch Poll, FabriChat, Home, and Topics")


if __name__ == "__main__":
    core = Path(__file__).resolve().parents[2]
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "executable",
        type=Path,
        nargs="?",
        default=core / "target/release/commonfabric-row-server",
    )
    check(parser.parse_args().executable.resolve())

"""Check four workload plans through the loopback HTTP server and reopened SQLite."""

import argparse
import concurrent.futures
from contextlib import closing, contextmanager
import hashlib
import html
import http.client
import json
import os
from pathlib import Path
import re
import selectors
import sqlite3
import subprocess
import tempfile
import threading
from urllib.parse import urlencode
import uuid
from unittest.mock import patch


@contextmanager
def running_process(binary, database, port=0, *, stderr=None, startup_timeout=10):
    with subprocess.Popen(
        [binary, database, str(port)], stdout=subprocess.PIPE, stderr=stderr, text=True
    ) as child:
        try:
            with selectors.DefaultSelector() as ready:
                ready.register(child.stdout, selectors.EVENT_READ)
                assert ready.select(timeout=startup_timeout), "Server startup did not complete"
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
def running_server(binary, database, port=0, *, startup_timeout=10):
    with running_process(binary, database, port, startup_timeout=startup_timeout) as (_, bound):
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


def bootstrap_topics_v6(binary, database):
    """Seed the retained fixture format without starting an HTTP listener."""
    digest = "257d3cb7a93939416db55bb3af628a28009bf08cf9c6776050e963206ea45725"
    output = json.loads(subprocess.check_output(
        [binary, "--bootstrap-retained-workload", database, "topics", digest], text=True,
    ))
    assert output == {"workload": "topics", "digest": digest}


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
        offer = reply.get("prediction")
        if offer and "held" in offer:
            assert workload != "lunch_poll" and status == 200 and instance is None
            assert offer["actor"]["role"] == "writer" and "snapshot" not in offer
        else:
            assert (offer is not None) == (workload == "lunch_poll" and status == 200)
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
            assert code and html.unescape(code[1]) == source, name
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


def check_home_upgrade(binary):
    with tempfile.TemporaryDirectory(prefix="row-home-upgrade-") as root:
        directory = Path(root)
        database = directory / "home.sqlite"
        repository = Path(__file__).resolve().parents[4]
        sources = repository / "row-patterns/playable"
        previous = json.loads((sources / "history/home-v2.json").read_bytes())
        packaged_catalog = Path(
            subprocess.check_output([binary, "--catalog-path"], text=True).strip()
        )
        chat = next(
            row for row in json.loads(packaged_catalog.read_bytes())
            if row["id"] == "fabrichat"
        )
        catalog = directory / "catalog.json"
        catalog.write_text(json.dumps([
            {"id": "home", "private": True, "predict": False,
             "file": str(sources / "home.tsx"), "artifact": previous},
            chat,
        ]))
        with patch.dict(os.environ, {"CF_ROW_CATALOG": str(catalog)}):
            with running_server(binary, database) as port:
                owner, other = Actor(port), Actor(port)
                for actor, name in ((owner, "Owner profile"), (other, "Other profile")):
                    actor.event("home", "editProfile", {"name": name, "bio": name})
                    actor.event("home", "addRoom", {"title": "Team"})
                original_event_id = str(uuid.uuid4())
                original_receipt = owner.event(
                    "home", "addRoom", {"title": "Team"}, event_id=original_event_id,
                )
                target, sibling = [
                    row["$key"] for row in owner.view("home")["privateRooms"]
                ]
                other_room, = other.view("home")["privateRooms"]
                owner.event("home", "activateRoom", {"roomId": target})
                owner.event(
                    "fabrichat", "send", {"text": "Stored before upgrade"}, instance=target,
                )
                before = owner.view("home")
                messages = owner.view("fabrichat", instance=target)["messages"]

        rename = {"roomId": target, "title": "  Lunch  "}
        with running_server(binary, database, port):
            assert owner.view("home") == before
            owner.event("home", "renameRoom", rename, status=422)
            assert owner.view("fabrichat", instance=target)["messages"] == messages

        def durable():
            with closing(sqlite3.connect(database)) as db:
                return [
                    db.execute(f"SELECT * FROM {table} ORDER BY 1,2,3").fetchall()
                    for table in ("rows", "receipts", "spaces", "crr_plan_cutovers")
                ]

        old_state = durable()
        with closing(sqlite3.connect(database)) as db:
            db.execute("""
                CREATE TRIGGER fail_home_cutover BEFORE UPDATE OF plan_hash ON spaces
                WHEN OLD.workload='home'
                BEGIN SELECT RAISE(ABORT,'home fixture rollback'); END
            """)
        command = [binary, "--upgrade-workload", database, "home"]
        failed = subprocess.run(command, capture_output=True, text=True, timeout=10)
        assert failed.returncode and "home fixture rollback" in failed.stderr
        assert durable() == old_state
        with closing(sqlite3.connect(database)) as db:
            db.execute("DROP TRIGGER fail_home_cutover")

        report = json.loads(subprocess.check_output(command, text=True, timeout=10))
        assert report["rewrittenRows"] == 0 and report["addedEvents"] == ["renameRoom"]
        assert durable()[:2] == old_state[:2]

        with running_server(binary, database, port):
            assert owner.view("home") == before
            other.event("home", "renameRoom", rename, status=422)
            other.view("fabrichat", instance=target, status=404)
            owner.event(
                "home", "renameRoom", {"roomId": "general", "title": "Denied"}, status=422,
            )
            owner.event("home", "renameRoom", {**rename, "title": "  "}, status=422)
            owner.event("home", "renameRoom", rename)
            assert owner.event(
                "home", "addRoom", {"title": "Team"}, event_id=original_event_id,
            ) == original_receipt

        with running_server(binary, database, port):
            current = owner.view("home")
            assert current["activeRoom"] == target and current["profile"] == before["profile"]
            assert {row["$key"]: row["title"] for row in current["privateRooms"]} == {
                target: "Lunch", sibling: "Team",
            }
            assert other.view("home")["privateRooms"] == [other_room]
            assert other.view("home")["profile"]["name"] == "Other profile"
            chat = owner.view("fabrichat", instance=target)
            assert chat["roomTitle"] == "Lunch" and chat["messages"] == messages
            other.view("fabrichat", instance=target, status=404)

        v3 = durable()
        profiles_upgrade = json.loads(subprocess.check_output(command, text=True, timeout=10))
        assert profiles_upgrade["from"] == report["to"]
        assert profiles_upgrade["rewrittenRows"] == 0
        assert profiles_upgrade["addedEvents"] == [
            "createProfile", "editNamedProfile", "selectProfile",
        ]
        assert durable()[:2] == v3[:2]
        with running_server(binary, database, port):
            original = owner.view("home")
            assert original["profile"] == before["profile"]
            assert original["selectedProfile"] is None and original["namedProfiles"] == []
            profile = {"name": "Second profile", "bio": "Named profile bio"}
            create_id = str(uuid.uuid4())
            receipt = owner.event("home", "createProfile", profile, event_id=create_id)
            named, = owner.view("home")["namedProfiles"]
            profile_id = named["$key"]
            assert profile_id.startswith("cfrow1:") and profile_id != create_id
            arguments = {"profileId": profile_id}
            edited = {"name": "Second profile edited", "bio": "New named profile bio"}
            assert other.view("home")["namedProfiles"] == []
            other.event("home", "selectProfile", arguments, status=422)
            other.event("home", "editNamedProfile", {**arguments, **edited}, status=422)
            owner.event("home", "selectProfile", arguments)
            owner.event("home", "editNamedProfile", {**arguments, **edited})
            assert owner.event("home", "createProfile", profile, event_id=create_id) == receipt

        with running_server(binary, database, port):
            current = owner.view("home")
            assert current["profile"] == before["profile"]
            assert current["selectedProfile"] == profile_id
            assert current["namedProfiles"] == [{"$key": profile_id, **edited}]
            assert current["activeRoom"] == target
            assert owner.view("fabrichat", instance=target)["messages"] == messages
            assert other.view("home")["namedProfiles"] == []
            assert other.view("home")["selectedProfile"] is None
            assert other.view("home")["profile"]["name"] == "Other profile"
            owner.event("home", "selectProfile", {"profileId": ""})
            assert owner.view("home")["selectedProfile"] == ""
            assert owner.view("home")["profile"] == before["profile"]

    print("Home cutovers preserve rooms, profiles, and receipts; a second profile stays distinct and actor scoped after restart")


if __name__ == "__main__":
    core = Path(__file__).resolve().parents[2]
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "executable",
        type=Path,
        nargs="?",
        default=core / "target/release/commonfabric-row-server",
    )
    executable = parser.parse_args().executable.resolve()
    check(executable)
    check_home_upgrade(executable)

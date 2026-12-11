"""Check socket view deltas and actor scoping against fresh loopback reads."""

import argparse
from contextlib import ExitStack, contextmanager
from copy import deepcopy
import http.client
import json
from pathlib import Path
import tempfile
from urllib.parse import urlencode
import uuid

from http_acceptance import Actor, call, running_server


def route(endpoint, workload, instance=None):
    params = {"workload": workload}
    if instance:
        params["instance"] = instance
    return f"/api/{endpoint}?{urlencode(params)}"


def read_frame(response):
    data = []
    while True:
        line = response.readline()
        assert line, "Subscription ended before its next message"
        line = line.decode("utf-8").rstrip("\r\n")
        if not line:
            if data:
                return json.loads("\n".join(data))
            continue
        field, _, value = line.partition(":")
        value = value.removeprefix(" ")
        if field == "data":
            data.append(value)
        elif field == "event":
            assert value == "message", f"Expected default SSE message, got {value!r}"


def apply_patch(state, patch):
    assert set(patch) in ({"path", "value"}, {"path", "remove"}, {"path", "splice"}), patch
    path = patch["path"]
    assert isinstance(path, list), path
    assert all(type(part) in (str, int) for part in path), path
    if not path:
        assert "value" in patch and isinstance(patch["value"], dict), patch
        return deepcopy(patch["value"])
    assert path[0] in ("view", "prediction"), path
    target = state
    for part in path[:-1]:
        if isinstance(target, list):
            assert type(part) is int and 0 <= part < len(target), path
        else:
            assert isinstance(target, dict) and isinstance(part, str), path
        target = target[part]
    last = path[-1]
    if "splice" in patch:
        array = target[last]
        splice = patch["splice"]
        assert set(splice) == {"index", "deleteCount", "items"}, patch
        index, delete_count, items = splice["index"], splice["deleteCount"], splice["items"]
        assert isinstance(array, list) and isinstance(items, list), patch
        assert type(index) is int and 0 <= index <= len(array), patch
        assert type(delete_count) is int and 0 <= delete_count <= len(array) - index, patch
        array[index:index + delete_count] = deepcopy(items)
        return state
    if isinstance(target, list):
        assert type(last) is int and 0 <= last <= len(target), path
        if last == len(target):
            assert "value" in patch, patch
            target.append(deepcopy(patch["value"]))
            return state
    else:
        assert isinstance(target, dict) and isinstance(last, str), path
    if "remove" in patch:
        assert patch["remove"] is True, patch
        del target[last]
    else:
        target[last] = deepcopy(patch["value"])
    return state


class Subscription:
    def __init__(self, actor, workload, instance, response, role):
        self.actor = actor
        self.workload = workload
        self.instance = instance
        self.response = response
        frame = read_frame(response)
        assert frame["kind"] == "snapshot", frame
        assert type(frame["revision"]) is int and frame["revision"] >= 0, frame
        keys = {"view", "prediction"} if workload == "lunch_poll" and role == "writer" else {"view"}
        assert set(frame) == {"kind", "revision", "actor"} | keys, frame
        assert frame["actor"] == {"id": actor.id, "role": role}, frame
        self.revision = frame["revision"]
        self.state = {key: frame[key] for key in keys}
        self.assert_fresh()

    def assert_fresh(self):
        fresh, _ = call(
            self.actor.port, route("view", self.workload, self.instance), self.actor.cookie
        )
        assert fresh["ok"] is True, fresh
        if self.workload == "lunch_poll":
            assert set(fresh) == {"ok", "revision", "actor"} | self.state.keys(), fresh
        assert fresh["revision"] == self.revision, (fresh["revision"], self.revision)
        state = {"view": fresh["view"]}
        if "prediction" in fresh:
            state["prediction"] = fresh["prediction"]
        assert state == self.state, (self.workload, state, self.state)

    def delta(self, revision):
        frame = read_frame(self.response)
        assert set(frame) == {"kind", "base", "revision", "changes"}, frame
        assert frame["kind"] == "delta", frame
        assert type(frame["base"]) is int and frame["base"] == self.revision, frame
        assert type(frame["revision"]) is int and frame["revision"] == revision, frame
        assert self.revision < revision, frame
        assert isinstance(frame["changes"], list) and frame["changes"], frame
        old = deepcopy(self.state)
        for patch in frame["changes"]:
            self.state = apply_patch(self.state, patch)
        assert self.state != old, frame
        self.revision = revision
        self.assert_fresh()
        return frame["changes"]


@contextmanager
def subscribe(actor, workload, instance=None, *, status=200, role="writer"):
    connection = http.client.HTTPConnection("127.0.0.1", actor.port, timeout=5)
    try:
        headers = {"Accept": "text/event-stream"}
        if actor.cookie:
            headers["Cookie"] = actor.cookie
        connection.request("GET", route("subscribe", workload, instance), headers=headers)
        with connection.getresponse() as response:
            assert response.status == status, (workload, instance, response.status, status)
            if status != 200:
                assert response.headers["Content-Type"].startswith("application/json")
                body = json.loads(response.read())
                assert body["ok"] is False, body
                yield None
            else:
                assert response.headers["Content-Type"].startswith("text/event-stream")
                yield Subscription(actor, workload, instance, response, role)
    finally:
        connection.close()


def marks(subscriptions, expected, tallies):
    for viewer in subscriptions:
        view = viewer.state["view"]
        actor_id = viewer.actor.id
        assert view["joined"] is True, view
        own = [
            {"optionId": option, "color": color}
            for (voter, option), color in sorted(expected.items())
            if actor_id == voter
        ]
        assert view["ownVotes"] == own, (view["ownVotes"], own)
        prediction = viewer.state["prediction"]
        assert prediction["actor"]["id"] == actor_id, prediction["actor"]
        public_votes = {
            (row["issuer"], row["optionId"]): row["color"]
            for row in prediction["snapshot"].get("periodVotes", {}).values()
        }
        assert public_votes == expected, public_votes
        assert view["tallies"] == tallies, view["tallies"]


def poll(actors):
    a, b, c = actors
    for actor, name in zip(actors, ("Ada", "Bea", "Cy"), strict=True):
        actor.event("lunch_poll", "join", {"name": name})
    with ExitStack() as subscriptions, ExitStack() as reconnecting:
        a_view = subscriptions.enter_context(subscribe(a, "lunch_poll"))
        b_view = subscriptions.enter_context(subscribe(b, "lunch_poll"))
        c_view = reconnecting.enter_context(subscribe(c, "lunch_poll"))
        viewers = [a_view, b_view, c_view]
        empty = {"red": [], "green": [], "yellow": []}
        marks(viewers, {}, empty)

        def cast(actor, option, color, watching):
            receipt = actor.event("lunch_poll", "cast", {"optionId": option, "color": color})
            for viewer in watching:
                viewer.delta(receipt["revision"])
            return receipt["revision"]

        cast(a, "noodles", "red", viewers)
        a_mark = (a.id, "noodles")
        b_mark = (b.id, "noodles")
        one = [{"key": "noodles", "count": 1}]
        marks(viewers, {a_mark: "red"}, {**empty, "red": one})
        cast(b, "noodles", "yellow", viewers)
        marks(viewers, {a_mark: "red", b_mark: "yellow"}, {**empty, "red": one, "yellow": one})

        previous_revision = c_view.revision
        reconnecting.close()
        revision = cast(a, "noodles", "green", viewers[:2])
        c_view = reconnecting.enter_context(subscribe(c, "lunch_poll"))
        assert c_view.revision == revision > previous_revision
        viewers[2] = c_view
        marks(viewers, {a_mark: "green", b_mark: "yellow"}, {**empty, "green": one, "yellow": one})

        cast(a, "noodles", "green", viewers)
        marks(viewers, {b_mark: "yellow"}, {**empty, "yellow": one})
        cast(c, "salad", "green", viewers)
        marks(viewers, {b_mark: "yellow", (c.id, "salad"): "green"}, {
            **empty, "yellow": one, "green": [{"key": "salad", "count": 1}]
        })


def private_views(a, b):
    room = str(uuid.UUID(int=10481))
    a.event("home", "addRoom", {"title": "Synthetic room"}, event_id=room)
    room = a.view("home")["privateRooms"][0]["$key"]
    with subscribe(b, "fabrichat", room, status=404):
        pass
    with subscribe(a, "home") as a_home, subscribe(b, "home") as b_home:
        assert a_home.state["view"]["privateRooms"] == [{"$key": room, "title": "Synthetic room"}]
        assert b_home.state["view"]["privateRooms"] == []
        for actor, sub, name in [(a, a_home, "Ada"), (b, b_home, "Bea")]:
            profile = {"name": name, "bio": f"Synthetic {name}"}
            receipt = actor.event("home", "editProfile", profile)
            sub.delta(receipt["revision"])
            assert sub.state["view"]["profile"] == profile
        # Bea's own edit is the sentinel on her stream for Ada's prior private edit.
        a_home.assert_fresh()
        b_home.assert_fresh()

    with subscribe(a, "fabrichat", room) as private, subscribe(b, "fabrichat") as general:
        a.event("home", "renameRoom", {"roomId": room, "title": "Renamed while open"})
        label = read_frame(private.response)
        assert label["kind"] == "snapshot" and label["revision"] == private.revision, label
        assert label["actor"] == {"id": a.id, "role": "writer"}
        private.state = {"view": label["view"]}
        assert private.state["view"]["roomTitle"] == "Renamed while open"
        private.assert_fresh()
        secret = {"text": "Synthetic private room message"}
        receipt = a.event("fabrichat", "send", secret, instance=room)
        private.delta(receipt["revision"])
        assert [row["text"] for row in private.state["view"]["messages"]] == [secret["text"]]
        followup = {"text": "Synthetic second room message"}
        receipt = a.event("fabrichat", "send", followup, instance=room)
        changes = private.delta(receipt["revision"])
        assert any("splice" in patch for patch in changes), changes
        assert secret["text"] not in json.dumps(changes), changes
        assert [row["text"] for row in private.state["view"]["messages"]] == [
            secret["text"], followup["text"]
        ]
        public = {"text": "Synthetic General message"}
        receipt = b.event("fabrichat", "send", public)
        general.delta(receipt["revision"])
        assert [row["text"] for row in general.state["view"]["messages"]] == [public["text"]]
        private.assert_fresh()


def check(binary):
    with tempfile.TemporaryDirectory(prefix="compiled-row-sse-") as scratch:
        with running_server(binary, Path(scratch, "rows.sqlite")) as port:
            call(port, route("subscribe", "lunch_poll"), status=401)
            actors = [Actor(port) for _ in range(3)]
            assert len({actor.id for actor in actors}) == 3
            poll(actors)
            private_views(*actors[:2])


if __name__ == "__main__":
    core = Path(__file__).resolve().parents[2]
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "executable", type=Path, nargs="?",
        default=core / "target/release/commonfabric-row-server",
    )
    check(parser.parse_args().executable.resolve())
    print("Passed view subscription deltas, reconnect, and actor isolation")

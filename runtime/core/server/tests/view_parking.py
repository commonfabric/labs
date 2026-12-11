"""Observe subscription demand and cold-view release through the private operator socket."""
import argparse
from contextlib import closing
import http.client
import json
from pathlib import Path
import socket
import tempfile
import time

from http_acceptance import Actor
from installed_pattern import host, loader


def metrics(operator):
    with closing(loader.OperatorConnection(operator)) as connection:
        connection.request("GET", "/spaces/default/metrics")
        with connection.getresponse() as response:
            assert response.status == 200
            return json.load(response)["sharedViews"]


def observe(operator, condition, seconds):
    deadline = time.monotonic() + seconds
    while True:
        counts = metrics(operator)
        if condition(counts):
            return counts
        assert time.monotonic() < deadline, counts
        time.sleep(0.1)


def subscribe(port, actor):
    connection = http.client.HTTPConnection("127.0.0.1", port, timeout=5)
    connection.request("GET", "/api/subscribe?workload=lunch_poll", headers={"Cookie": actor.cookie})
    response = connection.getresponse()
    assert response.status == 200
    while line := response.readline():
        if line.startswith(b"data:"):
            assert json.loads(line[5:])["kind"] == "snapshot"
            return connection, response
    raise AssertionError("Subscription ended before its initial view")


def disconnect(subscription):
    connection, response = subscription
    connection.sock.shutdown(socket.SHUT_RDWR)
    response.close()
    connection.close()


def check(binary):
    with tempfile.TemporaryDirectory(dir="/tmp", prefix="crr-park-") as directory:
        root = Path(directory)
        operator = root / "operator"
        operator.mkdir(mode=0o700)
        with host(binary, root / "data.sqlite", operator, 0) as (_, port):
            a, b = Actor(port), Actor(port)
            a.event("lunch_poll", "join", {"name": "A"})
            first, second = subscribe(port, a), subscribe(port, b)
            both = metrics(operator)
            assert both["consumers"] == 2 and both["activeViews"] == 1, both
            disconnect(first)
            observe(operator, lambda c: c["consumers"] == 1 and c["activeViews"] == 1, 5)
            disconnect(second)
            parked = observe(operator, lambda c: c["consumers"] == 0 and c["parkedViews"] == 1, 5)
            assert 0 < parked["parkedBytes"] <= parked["byteBudget"]
            first = subscribe(port, a)
            assert metrics(operator)["parkedBytes"] == 0
            disconnect(first)
            parked = observe(operator, lambda c: c["parkedBytes"] > 0, 5)
            cold = observe(operator, lambda c: c["parkedViews"] == 0, parked["graceSeconds"] + 8)
            assert (cold["activeViews"], cold["consumers"], cold["parkedBytes"]) == (0, 0, 0), cold
            assert a.view("lunch_poll")["joined"] is True
            assert b.view("lunch_poll")["joined"] is False
    print("Two HTTP viewers shared one view; disconnect, grace reuse, idle release and actor-correct cold read passed")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    check(parser.parse_args().binary.resolve())

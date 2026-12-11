"""Installed views track independent writer and observer demand."""

import argparse
from contextlib import ExitStack
import http.client
import socket
from pathlib import Path
from tempfile import TemporaryDirectory
from uuid import uuid4

from http_acceptance import Actor, call
from installed_pattern import ROOT, host, loader
from view_parking import metrics, observe
from view_subscription import read_frame

WORKLOAD = "demand-board"


class Stream:
    def __init__(self, port, cookie, workload=WORKLOAD):
        self.connection = http.client.HTTPConnection("127.0.0.1", port, timeout=5)
        self.connection.request(
            "GET", f"/api/subscribe?workload={workload}", headers={"Cookie": cookie}
        )
        self.response = self.connection.getresponse()
        assert self.response.status == 200
        self.snapshot = read_frame(self.response)
        assert self.snapshot["kind"] == "snapshot"

    def disconnect(self):
        if self.connection.sock is not None:
            self.connection.sock.shutdown(socket.SHUT_RDWR)
        self.response.close()
        self.connection.close()


def check(binary):
    source = ROOT / "row-patterns/samples/demand-board.ts"
    artifact = loader.compile_source(
        source, source.with_suffix(".lock.json"), "Demand board", view_inputs=True
    )
    private_source = ROOT / "row-patterns/samples/private-totals.ts"
    private_artifact = loader.compile_source(
        private_source, private_source.with_suffix(".lock.json"), "Private totals"
    )
    with TemporaryDirectory(dir="/tmp", prefix="view-demand-") as directory:
        root = Path(directory)
        operator = root / "op"
        operator.mkdir(mode=0o700)
        database = root / "rows.sqlite"
        with host(binary, database, operator, 0) as (_, port):
            assert loader.install(operator, "default", WORKLOAD, artifact)["installed"]
            writer = Actor(port)
            _, a_cookie = call(port, "/api/session?role=reader")
            _, b_cookie = call(port, "/api/session?role=reader")
            a_cookie, b_cookie = a_cookie.split(";")[0], b_cookie.split(";")[0]
            assert loader.install(operator, "default", "private-demand", private_artifact)["installed"]
            writer.event("private-demand", "set", {"key": "private", "value": 7})
            protected = Stream(port, a_cookie, "private-demand")
            try:
                assert protected.snapshot["view"] == {"total": 0}
                assert metrics(operator)["consumers"] == 0
            finally:
                protected.disconnect()
            call(port, "/api/event", a_cookie, {
                "id": str(uuid4()), "workload": WORKLOAD, "action": "file",
                "args": {"id": "0", "title": "Refused"},
            }, status=403)
            writer.event(WORKLOAD, "file", {"id": "0", "title": "Initial"})
            initial = metrics(operator)
            assert initial["preparations"] == 0 and initial["parkedViews"] == 0
            with ExitStack() as cleanup:
                def subscribe(cookie):
                    stream = Stream(port, cookie)
                    cleanup.callback(stream.disconnect)
                    return stream
                a, b = subscribe(a_cookie), subscribe(b_cookie)
                public = {"cards": [{"title": "Initial"}], "count": 1}
                assert a.snapshot["view"] == b.snapshot["view"] == public
                assert a.snapshot["actor"]["id"] != b.snapshot["actor"]["id"]
                assert a.snapshot["actor"]["role"] == b.snapshot["actor"]["role"] == "reader"
                assert "prediction" not in a.snapshot and "prediction" not in b.snapshot
                both = metrics(operator)
                assert (both["consumers"], both["activeViews"], both["preparations"]) == (2, 1, 1)

                main = subscribe(writer.cookie)
                assert main.snapshot["view"] == public and main.snapshot["actor"]["role"] == "writer"
                all_roles = metrics(operator)
                assert (all_roles["consumers"], all_roles["activeViews"], all_roles["preparations"]) == (3, 2, 2)
                writer.event(WORKLOAD, "annotate", {"id": "0", "title": "Not an input"})
                assert writer.view(WORKLOAD) == public
                assert call(port, f"/api/view?workload={WORKLOAD}", a_cookie)[0]["view"] == public
                assert metrics(operator)["preparations"] == 2

                writer.event(WORKLOAD, "file", {"id": "1", "title": "Visible"})
                for stream in (a, b, main):
                    frame = read_frame(stream.response)
                    assert frame["kind"] == "delta"
                    assert {"path": ["view", "count"], "value": 2} in frame["changes"], frame
                assert metrics(operator)["preparations"] == 4

                a.disconnect()
                observe(operator, lambda counts: counts["consumers"] == 2 and counts["parkedViews"] == 0, 5)
                b.disconnect()
                parked = observe(operator, lambda counts: counts["parkedViews"] == 1, 5)
                assert parked["consumers"] == parked["activeViews"] == 1
                assert 0 < parked["parkedBytes"] <= parked["byteBudget"]

                a = subscribe(a_cookie)
                restored = metrics(operator)
                assert a.snapshot["view"]["count"] == 2
                assert restored["preparations"] == 4 and restored["parkedRestores"] == 1
                a.disconnect()
                main.disconnect()
                parked = observe(operator, lambda counts: counts["consumers"] == 0, 5)
                assert parked["activeViews"] == 0 and parked["parkedViews"] == 2
                writer.event(WORKLOAD, "file", {"id": "2", "title": "After disconnect"})
                assert metrics(operator)["preparations"] == 4
                a = subscribe(a_cookie)
                assert a.snapshot["view"]["count"] == 3
                changed = metrics(operator)
                assert changed["preparations"] == 5 and changed["parkedRestores"] == 1
                final = a.snapshot["view"]

        with host(binary, database, operator, port):
            assert metrics(operator)["preparations"] == 0
            reply, _ = call(port, f"/api/view?workload={WORKLOAD}", a_cookie)
            assert reply["view"] == final and reply["actor"]["role"] == "reader"
    print("Installed reader and writer demand share per class and revalidate parked input positions")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    check(parser.parse_args().binary.resolve())

"""Exercise persistent local observer roles across HTTP, SSE, and process reopen."""

import argparse
import http.client
from pathlib import Path
import tempfile
import uuid

from http_acceptance import Actor, call, running_server
from view_subscription import read_frame


def check(binary):
    with tempfile.TemporaryDirectory(prefix="compiled-row-observer-") as temporary:
        database = Path(temporary, "rows.sqlite")
        with running_server(binary, database) as port:
            writer = Actor(port)
            session, token = call(port, "/api/session?role=reader")
            observer = session["actor"]
            cookie = token.split(";")[0]
            assert observer["role"] == "reader" and observer["id"] != writer.id
            assert call(port, "/api/session?role=writer", cookie)[0]["actor"] == observer
            assert call(port, "/api/session?role=reader", writer.cookie)[0]["actor"] == {
                "id": writer.id, "role": "writer"
            }

            for workload, action, args in [
                ("lunch_poll", "join", {"name": "Observer"}),
                ("lunch_poll", "cast", {"optionId": "noodles", "color": "green", "issuer": writer.id}),
                ("fabrichat", "send", {"text": "Denied"}),
                ("home", "editProfile", {"name": "Denied", "bio": ""}),
                ("topics", "file", {"title": "Denied", "body": ""}),
            ]:
                reply, _ = call(
                    port, "/api/event", cookie,
                    dict(id=str(uuid.uuid4()), workload=workload, action=action, args=args),
                    status=403,
                )
                assert reply["error"]["message"] == "This local session is read-only"

            assert writer.view("fabrichat")["messages"] == []
            assert writer.view("topics")["topics"] == []
            owner_home = writer.view("home")
            assert owner_home["profile"] is None
            assert call(port, "/api/view?workload=home", cookie)[0]["view"]["profile"] is None

            connection = http.client.HTTPConnection("127.0.0.1", port, timeout=5)
            try:
                connection.request("GET", "/api/subscribe?workload=lunch_poll", headers={"Cookie": cookie})
                with connection.getresponse() as stream:
                    assert stream.status == 200
                    initial = read_frame(stream)
                    assert initial["kind"] == "snapshot" and initial["revision"] == 0
                    assert "prediction" not in initial and initial["view"]["ownVotes"] == []
                    writer.event("lunch_poll", "join", {"name": "Writer"})
                    joined = read_frame(stream)
                    assert joined["kind"] == "delta" and joined["base"] == 0 and joined["revision"] == 1
                    writer.event("lunch_poll", "cast", {"optionId": "noodles", "color": "green"})
                    change = read_frame(stream)
                    assert change["kind"] == "delta" and change["base"] == 1 and change["revision"] == 2
                    assert all(patch["path"][0] == "view" for patch in joined["changes"] + change["changes"])
                    poll = call(port, "/api/view?workload=lunch_poll", cookie)[0]
                    assert poll["actor"] == observer
                    assert "prediction" not in poll
                    assert poll["view"]["ownVotes"] == [] and poll["view"]["joined"] is False
                    assert poll["view"]["tallies"]["green"] == [{"key": "noodles", "count": 1}]
                    assert call(port, "/api/view?workload=lunch_poll", writer.cookie)[0]["prediction"]["actor"]["role"] == "writer"
            finally:
                connection.close()

        with running_server(binary, database, port):
            assert call(port, "/api/session", cookie)[0]["actor"] == observer
            assert call(port, "/api/view?workload=lunch_poll", cookie)[0] == poll
            assert call(port, "/api/session", writer.cookie)[0]["actor"]["role"] == "writer"

    print("Passed persistent read-only fixtures across HTTP, SSE, and restart")


if __name__ == "__main__":
    core = Path(__file__).resolve().parents[2]
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("executable", type=Path, nargs="?", default=core / "target/release/commonfabric-row-server")
    check(parser.parse_args().executable.resolve())

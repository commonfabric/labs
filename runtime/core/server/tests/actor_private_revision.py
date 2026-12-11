"""Verify that a private preference leaves no revision gap in peer SSE."""

import argparse
from contextlib import ExitStack
from pathlib import Path
import tempfile
from urllib.parse import urlencode
from uuid import uuid4

from http_acceptance import Actor, call, running_server
from view_subscription import route, subscribe

WORKLOAD = "fabrichat"


def check(binary):
    with tempfile.TemporaryDirectory(prefix="row-private-revision-") as folder:
        database = Path(folder) / "views.sqlite"
        with running_server(binary, database) as port:
            writer, peer = Actor(port), Actor(port)
            writer.event(WORKLOAD, "send", {"text": "Public root"})
            root, = peer.view(WORKLOAD)["messages"]
            thread = "/api/collection-thread?" + urlencode(
                {"workload": WORKLOAD, "relation": "messages", "root": root["$key"]}
            )

            def observe(actor, endpoint=route("view", WORKLOAD)):
                reply, _ = call(port, endpoint, actor.cookie)
                return reply["revision"], reply["view"]

            with ExitStack() as streams:
                own = streams.enter_context(subscribe(writer, WORKLOAD))
                other = streams.enter_context(subscribe(peer, WORKLOAD))
                baseline = observe(peer)
                thread_baseline = observe(peer, thread)
                preference = {"alsoToMain": True}
                preference_id = str(uuid4())
                receipt = writer.event(
                    WORKLOAD, "setReplyPlacement", preference, event_id=preference_id
                )
                own.delta(receipt["revision"])
                assert own.state["view"]["replyPlacement"] == [preference]
                observed = observe(peer)
                assert observed == baseline, (baseline, observed)
                assert observe(peer, thread) == thread_baseline
                with subscribe(peer, WORKLOAD) as reconnected:
                    assert reconnected.revision == other.revision

                denied = peer.event(WORKLOAD, "send", {"text": " "}, status=422)
                assert denied["revision"] == baseline[0]
                public = writer.event(WORKLOAD, "send", {"text": "Visible sentinel"})
                own.delta(public["revision"])
                changes = other.delta(baseline[0] + 1)
                assert all("replyPlacement" not in part["path"] for part in changes)
                assert other.state["view"]["replyPlacement"] == []
                assert other.state["view"]["messages"][-1]["text"] == "Visible sentinel"
                final = observe(peer)
        with running_server(binary, database, port):
            assert writer.event(
                WORKLOAD, "setReplyPlacement", preference, event_id=preference_id
            ) == receipt
            assert observe(peer) == final
            with subscribe(peer, WORKLOAD) as reconnected:
                assert reconnected.revision == final[0]
    print("Private preference reached its author, and the peer saw one contiguous public delta")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("server", type=Path)
    check(parser.parse_args().server.resolve())

"""Exercise archived Topics metadata on an actual isolated row host."""

import argparse
from contextlib import closing
import json
from pathlib import Path
import sqlite3
import subprocess
import tempfile

from http_acceptance import Actor, running_server


def check(binary):
    with tempfile.TemporaryDirectory(prefix="row-topics-archive-") as root:
        database = Path(root) / "topics.sqlite"
        with running_server(binary, database) as port:
            writer = Actor(port)
            writer.event("topics", "file", {
                "title": "Neighborhood plan", "body": "Gather workshop ideas",
            })
            writer.event("topics", "file", {"title": "Follow-up", "body": ""})
        summary = {
            "authorName": "Ada Example", "createdAt": 1764590400000,
            "lastActivityAt": 1764591400000, "commentCount": 1,
        }
        detail = {
            **summary,
            "comments": [{
                "id": "comment-one", "body": "Please include a ramp.",
                "authorName": "Quinn Example", "createdAt": 1764591400000,
            }],
            "links": [
                {
                    "id": "link-one", "kind": "agenda", "url": "https://example.test/agenda",
                    "label": "Agenda", "addedByName": "Quinn Example", "addedAt": 1764591400000,
                },
                {
                    "id": "link-two", "kind": "note", "url": "javascript:alert(1)",
                    "label": "Untrusted link",
                },
            ] + [
                {"id": f"link-{index}", "kind": "agenda", "url": "https://example.test/agenda",
                 "label": f"Archived source {index}"}
                for index in range(3, 52)
            ],
            "mentions": [],
            "backlinks": [{"key": "[2]", "number": 2, "title": "Follow-up"}],
        }
        with closing(sqlite3.connect(database)) as connection, connection:
            connection.execute(
                "INSERT INTO row_item_archive VALUES ('topics', ?, ?, ?)",
                ("[1]", json.dumps(summary), json.dumps(detail)),
            )
        with running_server(binary, database, port):
            subprocess.run(
                ["node", "runtime/row-client/test/topics-archive.cjs", f"http://127.0.0.1:{port}/"],
                check=True, timeout=40, cwd=Path(__file__).resolve().parents[4],
            )
    print("Verified authored Topics card, on-demand archive thread, safe links and mobile layout")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("server", type=Path)
    check(parser.parse_args().server.resolve())

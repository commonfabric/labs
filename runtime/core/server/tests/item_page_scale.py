"""Compare full selected-item reads with typed child pages in two disposable stores."""

import argparse
from contextlib import closing
from http.client import HTTPConnection
from pathlib import Path
from statistics import median
from tempfile import TemporaryDirectory
from time import perf_counter
from urllib.parse import urlencode
import json
import math
import sqlite3
from http_acceptance import Actor, bootstrap_topics_v6
from installed_pattern import host
from public_search import artifact, install, NAMES

PAYLOAD = "The measured selected item contains synthetic child rows. " * 4
SIZE = 50


def request(port, cookie, workload, key, page=None):
    query = {"workload": workload, "key": key}
    if page is not None:
        query["childPage"] = page
    start = perf_counter()
    with closing(HTTPConnection("127.0.0.1", port, timeout=5)) as conn:
        conn.request("GET", "/api/item?" + urlencode(query), headers={"Cookie": cookie})
        with conn.getresponse() as response:
            raw = response.read()
            assert response.status == 200, (response.status, raw[:800])
    body = json.loads(raw)
    return body, len(raw), (perf_counter() - start) * 1000


def identities(reply, workload):
    item = reply["item"]
    if workload == "topics":
        return [row["id"] for row in item["archive"]["comments"]] + [
            row["id"] for row in item["discussion"]["comments"]
        ]
    return [row["identifier"] for row in item["provenance"]["annotations"]]


def exercise(binary, path, count, compiled):
    database = path / "scale.sqlite"
    operator = path / "op"
    bootstrap_topics_v6(binary, database)
    with host(binary, database, operator, 0) as (_, port):
        install(operator, compiled)
        writer, viewer = Actor(port), Actor(port)
        writer.event("topics", "file", {"title": "Measured topic", "body": "Synthetic fixture"})
        writer.event(
            NAMES[0],
            "put",
            {
                "position": 9,
                "headline": "Workshop item",
                "notes": "Synthetic fixture",
                "key": "workshop",
            },
        )
    archived = [
        {
            "id": f"archive-{index}",
            "authorName": "Synthetic archive",
            "body": PAYLOAD,
            "createdAt": 10000 + index,
        }
        for index in range(20)
    ]
    annotations = [
        {"identifier": index, "content": PAYLOAD, "unused": "Other captured child data"}
        for index in range(count)
    ]
    living = [(f"local-{index:05}", 100000 + index) for index in range(count - len(archived))]
    with closing(sqlite3.connect(database)) as db, db:
        db.executemany(
            "INSERT INTO rows(workload,scope,relation,row_key,body) VALUES (?,?,?,?,?)",
            [
                (
                    "topics",
                    "",
                    "comments",
                    key,
                    json.dumps(
                        {"topicId": "[1]", "issuer": writer.id, "body": PAYLOAD, "postedAt": stamp}
                    ),
                )
                for key, stamp in living
            ],
        )
        db.executemany(
            "INSERT INTO row_topic_comment_order(topic_key,posted_at,comment_key) VALUES (?,?,?)",
            [("[1]", stamp, key) for key, stamp in living],
        )
        db.execute(
            "UPDATE row_topic_activity SET comment_count=?,local_activity_at=? WHERE row_key='[1]'",
            (len(living), living[-1][1]),
        )
        db.execute("UPDATE row_public_edited_bindings SET revision=-1 WHERE workload='topics'")
        db.execute(
            "INSERT INTO row_item_archive VALUES ('topics','[1]',?,?)",
            (
                json.dumps({"authorName": "Archive author", "commentCount": len(archived)}),
                json.dumps(
                    {
                        "authorName": "Archive author",
                        "commentCount": len(archived),
                        "comments": archived,
                        "links": [],
                    }
                ),
            ),
        )
        db.execute(
            "INSERT INTO row_item_archive VALUES (?,?,?,?)",
            (
                NAMES[0],
                "workshop",
                json.dumps({"edition": "Archived notes"}),
                json.dumps({"edition": "Archived notes", "annotations": annotations}),
            ),
        )
    with host(binary, database, operator, port) as (_, port):
        for workload, key in [("topics", "[1]"), (NAMES[0], "workshop")]:
            raw, _, _ = request(port, viewer.cookie, workload, key)
            expected = identities(raw, workload)
            assert len(expected) == count and len(set(expected)) == count
            assembled = []
            for page in range(math.ceil(count / SIZE)):
                body, _, _ = request(port, viewer.cookie, workload, key, page)
                assert body["childPage"] == {"index": page, "pageSize": SIZE, "total": count}, body[
                    "childPage"
                ]
                assembled.extend(identities(body, workload))
            assert assembled == expected
            results = {}
            for label, page in [("legacy", None), ("first", 0), ("last", (count - 1) // SIZE)]:
                for _ in range(3):
                    request(port, viewer.cookie, workload, key, page)
                sizes, times = [], []
                for _ in range(20):
                    reply, size, elapsed = request(port, viewer.cookie, workload, key, page)
                    assert identities(reply, workload) == (
                        expected if page is None else expected[page * SIZE : page * SIZE + SIZE]
                    )
                    sizes.append(size)
                    times.append(elapsed)
                assert len(set(sizes)) == 1
                results[label] = {
                    "bytes": sizes[0],
                    "count": len(times),
                    "median_ms": round(median(times), 3),
                    "p95_ms": round(sorted(times)[18], 3),
                }
            print(json.dumps({"rows": count, "workload": workload, "modes": results}), flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    args = parser.parse_args()
    with TemporaryDirectory(dir="/tmp", prefix="row-item-pages-") as temp:
        root = Path(temp)
        compiled = artifact(root, page_size=SIZE)
        for size in (100, 1000, 10000):
            directory = root / str(size)
            directory.mkdir()
            exercise(args.binary.resolve(), directory, size, compiled)

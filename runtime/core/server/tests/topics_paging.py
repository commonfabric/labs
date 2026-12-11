"""Check per-actor Topics page sizes with an indexed board and disposable SQLite."""

import argparse
from contextlib import closing
from http.client import HTTPConnection
import json
from pathlib import Path
import sqlite3
import subprocess
import tempfile

from http_acceptance import Actor, bootstrap_topics_v6, call, running_server
from view_subscription import read_frame


def check(binary, browser):
    root = Path(__file__).resolve().parents[4]
    with tempfile.TemporaryDirectory(prefix="row-topics-paging-") as directory:
        database = Path(directory) / "topics.sqlite"
        with running_server(binary, database) as port:
            writer, other = Actor(port), Actor(port)
            for number in range(1, 126):
                writer.event("topics", "file", {"title": f"Paging topic {number:03}", "body": ""})

            def check_page(actor, shown, count, more):
                view = actor.view("topics")
                assert view["windowPaging"] == {
                    "shown": shown, "pageSize": 50, "more": more, "fewer": shown > 50,
                }
                assert [row["number"] for row in view["topics"]] == list(
                    range(125, 125 - count, -1)
                )

            check_page(writer, 50, 50, True)
            check_page(other, 50, 50, True)
            revision = call(port, "/api/view?workload=topics", other.cookie)[0]["revision"]
            route = "/api/topics/page"
            call(port, route, body={"shown": 100}, status=401)
            with closing(HTTPConnection("127.0.0.1", port, timeout=5)) as connection:
                connection.request("POST", route, json.dumps({"shown": 100, "actor": other.id}), {
                    "Content-Type": "application/json", "Cookie": writer.cookie,
                })
                with connection.getresponse() as response:
                    assert response.status == 422
            call(port, route, writer.cookie, {"shown": 150}, status=422)
            with closing(HTTPConnection("127.0.0.1", port, timeout=5)) as stream:
                stream.request("GET", "/api/subscribe?workload=topics", headers={"Cookie": writer.cookie})
                with stream.getresponse() as response:
                    assert response.status == 200
                    first = read_frame(response)
                    assert first["kind"] == "snapshot" and first["revision"] == revision
                    for _ in range(2):
                        call(port, route, writer.cookie, {"shown": 100})
                    expanded = read_frame(response)
                    assert expanded["kind"] == "snapshot"
                    assert expanded["revision"] == revision
                    assert expanded["view"]["windowPaging"]["shown"] == 100
            check_page(writer, 100, 100, True)
            check_page(other, 50, 50, True)
            call(port, route, writer.cookie, {"shown": 150})
            call(port, route, writer.cookie, {"shown": 200}, status=422)
            check_page(writer, 150, 125, False)
            assert call(port, "/api/view?workload=topics", other.cookie)[0]["revision"] == revision

        with running_server(binary, database, port):
            check_page(writer, 150, 125, False)
            check_page(other, 50, 50, True)
            call(port, route, writer.cookie, {"shown": 50})
            check_page(writer, 50, 50, True)
            check_page(other, 50, 50, True)
            with sqlite3.connect(database) as connection:
                assert connection.execute("SELECT * FROM row_window_page").fetchall() == []

            if browser:
                subprocess.run([
                    "node", "runtime/row-client/test/topics-paging.cjs",
                    f"http://127.0.0.1:{port}/",
                ], cwd=root, check=True)

        retained = Path(directory) / "retained.sqlite"
        bootstrap_topics_v6(binary, retained)
        with running_server(binary, retained) as retained_port:
            reader = Actor(retained_port)
        with sqlite3.connect(retained) as connection:
            connection.execute("INSERT INTO row_topic_page VALUES (?,150)", (reader.id,))
            connection.execute("DROP TABLE row_window_page")
        with running_server(binary, retained, retained_port):
            assert reader.view("topics")["topicPaging"]["shown"] == 150
        subprocess.run(
            [binary, "--upgrade-workload", retained, "topics"], check=True, stdout=subprocess.DEVNULL,
        )
        with running_server(binary, retained, retained_port):
            assert reader.view("topics")["windowPaging"]["shown"] == 150

    print("Topics kept a per-actor limit across restart, paged 50/100/125, and reset independently")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("--browser", action="store_true")
    args = parser.parse_args()
    check(args.binary.resolve(), args.browser)

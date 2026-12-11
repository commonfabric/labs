"""Exercise source-declared public lookups with Topics and independent exhibits."""

import argparse
from contextlib import closing
import http.client
import json
from pathlib import Path
import re
import sqlite3
import subprocess
from tempfile import TemporaryDirectory
from urllib.parse import urlencode

from http_acceptance import Actor, call, running_server
from installed_pattern import ROOT, host, loader
from topics_edit import archive_state
from topics_mentions import IMPORTER
from view_subscription import read_frame


def topics(binary, capture, directory):
    database = directory / "topics.sqlite"
    with running_server(binary, database, startup_timeout=60) as port:
        call(port, "/api/first?workload=topics&role=reader")
    imported = IMPORTER.import_data(database, capture.read_bytes(), True)
    assert imported["topics"] == 4222
    prior_archive = archive_state(database)
    assert prior_archive[0] == 4222
    with running_server(binary, database, startup_timeout=60) as port:
        with closing(sqlite3.connect(database)) as db:
            key, number = db.execute(
                "SELECT row_key,number FROM row_topic_activity "
                "ORDER BY activity DESC,number DESC LIMIT 1 OFFSET 74"
            ).fetchone()
        writer, peer = Actor(port), Actor(port)
        writer.event("topics", "file", {"title": "Local cross-reference", "body": ""})
        source = writer.view("topics")["topics"][0]["$key"]
        writer.event("topics", "addReference", {"sourceId": source, "targetId": key})
        first = peer.view("topics")
        assert len(first["topics"]) == 50
        assert all("archive" in row for row in first["topics"] if row["$key"] != source)
        label, = first["referencedTopics"]
        assert label["key"] == key and label["number"] == number
        assert set(label) == {"key", "number", "title"}
        route = "/api/topic?" + urlencode({"key": key})
        assert call(port, route, peer.cookie)[0]["topic"]["archive"]
        with closing(http.client.HTTPConnection("127.0.0.1", port, timeout=5)) as stream:
            stream.request("GET", "/api/subscribe?workload=topics", headers={"Cookie": writer.cookie})
            with stream.getresponse() as response:
                before = read_frame(response)
                assert before["view"]["referencedTopics"] == [label]
                call(port, "/api/topics/page", writer.cookie, {"shown": 100})
                after = read_frame(response)
                assert after["kind"] == "snapshot" and after["revision"] == before["revision"]
                assert len(after["view"]["topics"]) == 100 and "referencedTopics" not in after["view"]
        assert peer.view("topics") == first
    with running_server(binary, database, port):
        assert "referencedTopics" not in writer.view("topics")
        assert peer.view("topics") == first
    assert archive_state(database) == prior_archive
    print("Verified all 4,222 captured archive summaries and details are byte-identical after writes and reopen")


def exhibits(binary, directory, operator):
    source = Path(__file__).with_name("fixtures") / "museum-exhibits.ts"
    artifact = json.loads(loader.compile_source(source, source.with_suffix(".lock.json"), "Museum exhibits"))
    assert artifact["display"]["publicReferenceLookup"]["output"] == "labels"
    with host(binary, directory / "exhibits.sqlite", operator, 0) as (_, port):
        for case in ("private-target", "private-links", "unprojected-field"):
            invalid = json.loads(json.dumps(artifact))
            if case == "unprojected-field":
                invalid["display"]["publicReferenceLookup"]["fields"] = ["missing"]
            else:
                relation = "exhibits" if case == "private-target" else "placements"
                invalid["plan"]["tables"][relation].update(read="self", write="self")
                proof = next(row for row in invalid["fieldLock"]["relations"] if row["name"] == relation)
                proof.update(read="self", write="self")
            try:
                loader.install(operator, "default", case, json.dumps(invalid))
            except ValueError as error:
                assert "Reference lookup requires public direct row projections" in str(error)
            else:
                raise AssertionError(f"Invalid lookup was installed: {case}")
        # Change authored names while keeping the original physical columns and IDs.
        aliases = {"label": "displayLabel", "currentExhibit": "fromExhibit", "relatedExhibit": "toExhibit"}
        renamed = directory / "renamed-exhibits.ts"
        renamed.write_text(re.sub(r"\b(?:label|currentExhibit|relatedExhibit)\b",
                                  lambda match: aliases[match[0]], source.read_text()))
        lock = json.loads(source.with_suffix(".lock.json").read_text())
        lock["revision"] += 1
        for relation in lock["relations"]:
            for field in relation["fields"]:
                field["name"] = aliases.get(field["name"], field["name"])
        renamed_lock = directory / "renamed-exhibits.lock.json"
        renamed_lock.write_text(json.dumps(lock))
        compiled = loader.compile_source(renamed, renamed_lock, "Renamed exhibits")
        assert loader.install(operator, "default", "renamed-museum", compiled)["installed"]
        assert Actor(port).view("renamed-museum")["labels"] == [
            {"key": "b", "displayLabel": "Bronze casting"}, {"key": "c", "displayLabel": "Painted vessel"}
        ]
        assert loader.install(operator, "default", "museum", json.dumps(artifact))["installed"]
        writer, observer = Actor(port), Actor(port)
        view = observer.view("museum")
        assert [row["$key"] for row in view["exhibits"]] == ["a"]
        assert view["labels"] == [
            {"key": "b", "label": "Bronze casting"}, {"key": "c", "label": "Painted vessel"}
        ]
        with closing(http.client.HTTPConnection("127.0.0.1", port, timeout=5)) as stream:
            stream.request("GET", "/api/subscribe?workload=museum", headers={"Cookie": observer.cookie})
            with stream.getresponse() as response:
                before = read_frame(response)
                writer.event("museum", "update", {"id": "b", "label": "Bronze bell", "caption": "Updated context"})
                after = read_frame(response)
                assert after["base"] == before["revision"] and after["revision"] > before["revision"]
        assert observer.view("museum")["labels"][0] == {"key": "b", "label": "Bronze bell"}
    with running_server(binary, directory / "exhibits.sqlite", port):
        assert observer.view("museum")["labels"][0] == {"key": "b", "label": "Bronze bell"}


def authored_reference_screen(binary, directory, operator):
    source = ROOT / "row-patterns/samples/museum-reference-view.tsx"
    artifact = json.loads(loader.compile_source(source, source.with_suffix(".lock.json"), "Museum display"))
    assert "presentation" not in artifact["display"]["template"][0]
    with host(binary, directory / "museum-display.sqlite", operator, 0) as (_, port):
        missing = json.loads(json.dumps(artifact))
        del missing["display"]["publicReferenceLookup"]
        try:
            loader.install(operator, "default", "unbound-museum", json.dumps(missing))
        except ValueError as error:
            assert "template" in str(error)
        else:
            raise AssertionError("Authored reference controls were accepted without a lookup")
        assert loader.install(operator, "default", "museum-display", json.dumps(artifact))["installed"]
        subprocess.run(
            ["node", "runtime/row-client/test/museum-reference.cjs", f"http://127.0.0.1:{port}/"],
            cwd=ROOT, check=True, timeout=40,
        )


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("--snapshot", type=Path)
    parser.add_argument("--browser", action="store_true")
    args = parser.parse_args()
    with TemporaryDirectory(prefix="reference-lookup-") as folder, TemporaryDirectory(
        prefix="row-op-", dir="/tmp"
    ) as operator:
        exhibits(args.binary.resolve(), Path(folder), Path(operator))
        if args.browser:
            authored_reference_screen(args.binary.resolve(), Path(folder), Path(operator))
        if args.snapshot:
            topics(args.binary.resolve(), args.snapshot.resolve(), Path(folder))
    print("Verified independent indexed labels and public reference lookup isolation")


if __name__ == "__main__":
    main()

"""Verify public snapshot import, historical ownership and the next live filing."""
import argparse
import importlib.util
import json
import os
from pathlib import Path
import sys
import tempfile
from unittest.mock import patch

TRANSITION = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(TRANSITION.parent / "core/server/tests"))
from http_acceptance import Actor, call, running_server

spec = importlib.util.spec_from_file_location("topics_snapshot", TRANSITION / "import-topics-snapshot.py")
loader = importlib.util.module_from_spec(spec)
spec.loader.exec_module(loader)


def topic(number):
    return {"id": f"top/{number}", "numericId": number, "confidentiality": "public",
            "title": f"Filing {number}", "body": f"Source paragraph {number}",
            "author": {"name": "Archived author"}, "createdAt": "2026-11-12T10:00:00Z",
            "lastActivityAt": "2026-11-14T14:03:27Z", "links": [], "comments": [], "mentions": []}


def check(binary):
    with tempfile.TemporaryDirectory() as temp:
        location = Path(temp)
        source = location / "source.json"
        output = location / "board"
        a, b = topic(7), topic(12)
        a["mentions"] = ["top/12"]
        a["links"] = [{"id": "snapshot-link", "kind": "pr", "url": "https://example.test/review",
                       "label": "Review", "addedAt": a["createdAt"], "addedBy": a["author"],
                       "confidentiality": "public"}]
        comment = {"id": "c", "body": "Please check this", "createdAt": a["createdAt"], "author": a["author"]}
        a["comments"] = [comment, {**comment, "id": "removed", "removedAt": a["lastActivityAt"]}]
        snapshot = {"topics": [a,b], "maxNumericId": 12, "topicCount": 2, "capturedAt": a["createdAt"]}
        source.write_text(json.dumps(snapshot))
        try:
            loader.build(source, output, binary)
        except ValueError:
            assert not output.exists()
        else:
            raise AssertionError("Unclassified comment admitted in explicit-label mode")
        report = loader.build(source, output, binary, inherit_topic_classification=True)
        assert report["nestedClassification"] == "topic"
        assert (report["comments"], report["mentions"], report["topics"]) == (1, 1, 2)
        try:
            loader.build(source, output, binary)
        except FileExistsError:
            pass
        else:
            raise AssertionError("Reimport into an existing board succeeded")
        with patch.dict(os.environ, {"CF_ROW_CATALOG": str(output/"catalog.json")}):
            with running_server(binary, output/"topics.sqlite") as port:
                actor = Actor(port)
                data = call(port,"/api/topic?key=%5B7%5D",actor.cookie)[0]["topic"]["archive"]
                assert [v["body"] for v in data["comments"]] == [comment["body"]]
                assert [link["id"] for link in data["links"]] == ["snapshot-link"]
                actor.event("topics", "retractLink", {"topicId": "[7]", "linkId": "snapshot-link"}, status=422)
                assert data["mentions"] == [{"key":"[12]", "number":12,"title":"Filing 12"}]
                assert call(port,"/api/topic?key=%5B12%5D",actor.cookie)[0]["topic"]["archive"]["backlinks"][0]["number"] == 7
                actor.event("topics","addReference",{"sourceId":"[7]", "targetId":"[12]"},status=422)
                actor.event("topics","file",{"title":"Next","body":"Filed under local authority"})
                first = actor.view("topics")["topics"][0]
                assert first["number"] == 13 and "archive" not in first
        for entry in (b, comment):
            entry["confidentiality"] = "private"
            source.write_text(json.dumps(snapshot))
            denied = location/"denied"
            try:
                loader.build(source,denied,binary,inherit_topic_classification=True)
            except ValueError:
                assert not denied.exists()
            else:
                raise AssertionError("Nonpublic snapshot entry admitted")
            entry["confidentiality"] = "public"
    print("Public snapshot, hidden tombstones, mentions and backlinks, unchanged owner and next topic number passed")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    check(parser.parse_args().binary.resolve())

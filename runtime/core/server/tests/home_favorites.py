"""Exercise Home's stable room favorites through a real stopped cutover."""

import argparse
from concurrent.futures import ThreadPoolExecutor
import json
import os
from pathlib import Path
import subprocess
import tempfile
from unittest.mock import patch
from uuid import uuid4

from http_acceptance import Actor, running_server

ROOT = Path(__file__).resolve().parents[4]
WORKLOAD = "home"


def check(binary, browser):
    with tempfile.TemporaryDirectory(prefix="row-home-favorites-") as folder:
        directory = Path(folder)
        database = directory / "home.sqlite"
        source = ROOT / "row-patterns/playable/home.tsx"
        artifact = json.loads((source.parent / "history/home-v4.json").read_bytes())
        predecessor = directory / "previous.json"
        current = (source.parent / "catalog.json").read_text()
        old = next(entry for entry in json.loads(current) if entry["id"] == WORKLOAD)
        old.pop("predecessors")
        old.update(file=str(source), artifact=artifact)
        old.pop("source")
        predecessor.write_text(json.dumps([old]))
        create_id, favorite_id = str(uuid4()), str(uuid4())
        with patch.dict(os.environ, {"CF_ROW_CATALOG": str(predecessor)}):
            with running_server(binary, database) as port:
                owner, outsider = Actor(port), Actor(port)
                created = owner.event(WORKLOAD, "addRoom", {"title": "Design"}, event_id=create_id)
                owner.event(WORKLOAD, "addRoom", {"title": "Design"})
                owner.event(WORKLOAD, "editProfile", {"name": "Ada", "bio": "Saved"})
                assert outsider.view(WORKLOAD)["privateRooms"] == []
                prior = owner.view(WORKLOAD)
                assert "favorites" not in prior
        assert len(prior["privateRooms"]) == 2
        target, sibling = prior["privateRooms"]
        room_id = target["$key"]
        args = {"roomId": room_id}
        with running_server(binary, database, port):
            assert owner.view(WORKLOAD) == prior
            owner.event(WORKLOAD, "addFavorite", args, status=422)
        report = json.loads(subprocess.check_output(
            [binary, "--upgrade-workload", database, WORKLOAD], text=True,
        ))
        assert report["rewrittenRows"] == 0
        assert report["addedEvents"] == ["addFavorite", "removeFavorite"]
        with running_server(binary, database, port):
            assert owner.event(WORKLOAD, "addRoom", {"title": "Design"}, event_id=create_id) == created
            assert owner.view(WORKLOAD) == {**prior, "favorites": []}
            outsider.event(WORKLOAD, "addFavorite", args, status=422)
            outsider.view("fabrichat", instance=room_id, status=404)
            with ThreadPoolExecutor() as pool:
                receipts = list(pool.map(
                    lambda event_id: owner.event(WORKLOAD, "addFavorite", args, event_id=event_id),
                    [favorite_id, str(uuid4())],
                ))
            assert receipts[0]["revision"] == receipts[1]["revision"]
            assert owner.view(WORKLOAD)["favorites"] == [{**target, "shared": False}]
            outsider.event(WORKLOAD, "removeFavorite", args)
            assert outsider.view(WORKLOAD)["favorites"] == []
            general = {"roomId": "general"}
            owner.event(WORKLOAD, "addFavorite", general)
            outsider.event(WORKLOAD, "addFavorite", general)
            assert [row["$key"] for row in outsider.view(WORKLOAD)["favorites"]] == ["general"]
            outsider.event(WORKLOAD, "removeFavorite", general)
            assert outsider.view(WORKLOAD)["favorites"] == []
            owner.event(WORKLOAD, "renameRoom", {**args, "title": "Workshop"})
            favorite_rows = owner.view(WORKLOAD)["favorites"]
            assert {row["$key"]: row["title"] for row in favorite_rows} == {
                "general": "General", room_id: "Workshop",
            }
            assert sibling in owner.view(WORKLOAD)["privateRooms"]
            owner.event("fabrichat", "send", {"text": "Room retained"}, instance=room_id)
        with running_server(binary, database, port):
            assert owner.event(WORKLOAD, "addFavorite", args, event_id=favorite_id) == receipts[0]
            assert owner.view(WORKLOAD)["favorites"] == favorite_rows
            assert owner.view("fabrichat", instance=room_id)["messages"][0]["text"] == "Room retained"
            removed = owner.event(WORKLOAD, "removeFavorite", args)
            assert owner.event(WORKLOAD, "removeFavorite", args)["revision"] == removed["revision"]
            assert [row["$key"] for row in owner.view(WORKLOAD)["favorites"]] == ["general"]
            assert owner.event(WORKLOAD, "addFavorite", args, event_id=favorite_id) == receipts[0]
            assert [row["$key"] for row in owner.view(WORKLOAD)["favorites"]] == ["general"]
            owner.event(WORKLOAD, "addFavorite", args)
            assert owner.view(WORKLOAD)["favorites"] == favorite_rows
        if browser:
            with running_server(binary, directory / "browser.sqlite") as port:
                subprocess.run(
                    ["node", "runtime/row-client/test/home-favorites.cjs", f"http://127.0.0.1:{port}/"],
                    check=True, timeout=60, cwd=ROOT,
                )
    print("Home favorites passed scope, deduplication, stable navigation and replay")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("server", type=Path)
    parser.add_argument("--browser", action="store_true")
    args = parser.parse_args()
    check(args.server.resolve(), args.browser)

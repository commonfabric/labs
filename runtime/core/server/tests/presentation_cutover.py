"""Rehearse a stopped display-only cutover against a pinned predecessor release."""

import argparse
from contextlib import closing
import http.client
import json
import os
from pathlib import Path
import subprocess
import tempfile
from unittest.mock import patch
from uuid import uuid4

from http_acceptance import Actor, call, running_server
from installed_pattern import ROOT, loader
from path_navigation import tabbed_checklist

FLOOR_MESSAGE = "This screen requires a newer presentation."


def catalog(binary):
    path = subprocess.check_output([binary, "--catalog-path"], text=True).strip()
    return json.loads(Path(path).read_bytes())


def entry(entries, name):
    return next(row for row in entries if row["id"] == name)


def artifact_file(directory, name, artifact):
    path = directory / (name + ".json")
    path.write_text(json.dumps(artifact))
    return path


def browser_check(port, actor, denied, tab):
    subprocess.run(
        ["node", "runtime/row-client/test/presentation-cutover.cjs", f"http://127.0.0.1:{port}"],
        input=json.dumps({"cookie": actor.cookie, "denied": denied, "tab": tab}),
        text=True,
        check=True,
        timeout=30,
        cwd=ROOT,
    )


def run(predecessor_release, candidate_binary, browser):
    predecessor_binary = predecessor_release / "commonfabric-row-server" if predecessor_release else candidate_binary
    candidate_catalog = catalog(candidate_binary)
    current_home = entry(candidate_catalog, "home")
    with tempfile.TemporaryDirectory(prefix="presentation-cutover-") as folder:
        directory = Path(folder)
        db = directory / "trial.sqlite"
        event_id = str(uuid4())
        profile = {"name": "Display cutover profile", "bio": "Preserved across release"}
        if predecessor_release:
            predecessor_env = {"CF_ROW_RELEASE": str(predecessor_release)}
        else:
            retained = ROOT / "row-patterns/playable/history/home-v5-private-directory.json"
            prior = {
                "id": "home", "private": True, "predict": False, "file": str(retained),
                "artifact": json.loads(retained.read_bytes()),
            }
            predecessor_env = {"CF_ROW_CATALOG": str(artifact_file(directory, "previous", [prior]))}
        with patch.dict(os.environ, predecessor_env):
            previous_home = entry(catalog(predecessor_binary), "home") if predecessor_release else prior
            with running_server(predecessor_binary, db) as port:
                actor, outsider = Actor(port), Actor(port)
                actor.event("home", "addRoom", {"title": "Display cutover room"})
                room, = actor.view("home")["privateRooms"]
                favorite = {"roomId": room["$key"]}
                actor.event("home", "addFavorite", favorite)
                outsider.event("home", "addFavorite", favorite, status=422)
                receipt = actor.event("home", "editProfile", profile, event_id=event_id)
                descriptor = call(port, "/api/descriptor?workload=home")[0]
                assert descriptor["template"] == previous_home["artifact"]["display"]["template"]
                assert "data-home-tab" in json.dumps(descriptor)
                if browser and predecessor_release:
                    browser_check(port, actor, False, "data-home-tab")

        assert previous_home["artifact"]["plan"] == current_home["artifact"]["plan"]
        # In developer mode retain the old executable/display, with the
        # candidate release's real floor. Stored cutovers inherit that floor.
        current_home["artifact"], home_successor = (
            previous_home["artifact"], current_home["artifact"]
        )
        checklist = ROOT / "row-patterns/samples/checklist.tsx"
        checklist_old = json.loads(loader.compile_source(
            checklist, checklist.with_suffix(".lock.json"), "Routed checklist"
        ))
        checklist_next = json.loads(tabbed_checklist(directory))
        assert checklist_old["plan"] == checklist_next["plan"]
        checklist_next["fieldLock"]["revision"] += 1
        checklist_floor = {
            "lineage": checklist_next["fieldLock"]["lineage"],
            "revision": checklist_next["fieldLock"]["revision"],
        }
        candidate_catalog.append({
            "id": "route-checklist", "file": str(checklist), "artifact": checklist_old,
            "private": False, "predict": False, "displayFloor": checklist_floor,
        })
        wrong_lineage = artifact_file(directory, "wrong-lineage", [{
            **candidate_catalog[-1],
            "displayFloor": {**checklist_floor, "lineage": "foreign/workload"},
        }])
        with patch.dict(os.environ, {"CF_ROW_CATALOG": str(wrong_lineage)}):
            rejected = subprocess.run(
                [candidate_binary, "--print-compiled-plan", "route-checklist"],
                text=True, capture_output=True,
            )
            assert rejected.returncode != 0 and "different field-lock lineage" in rejected.stderr
        overrides = artifact_file(directory, "operator-catalog", candidate_catalog)
        with patch.dict(os.environ, {"CF_ROW_CATALOG": str(overrides)}):
            with running_server(candidate_binary, db, port):
                saved_id = str(uuid4())
                task = {"title": "Kept checklist item"}
                saved = actor.event("route-checklist", "add", task, event_id=saved_id)
                for name in ("home", "route-checklist"):
                    refused, _ = call(port, f"/api/descriptor?workload={name}", status=409)
                    assert refused["error"]["message"].startswith(FLOOR_MESSAGE)
                    refused, _ = call(port, f"/api/first?workload={name}", actor.cookie, status=409)
                    assert refused["error"]["message"].startswith(FLOOR_MESSAGE)
                    with closing(http.client.HTTPConnection("127.0.0.1", port, timeout=5)) as client:
                        client.request("GET", f"/source/{name}")
                        with client.getresponse() as source:
                            assert source.status == 200
                assert actor.event("home", "editProfile", profile, event_id=event_id) == receipt
                if browser:
                    browser_check(port, actor, True, None)

            for name, next_artifact in (("home", home_successor), ("route-checklist", checklist_next)):
                successor = artifact_file(directory, name + "-successor", next_artifact)
                result = json.loads(subprocess.check_output(
                    [candidate_binary, "--upgrade-workload", db, name, successor], text=True
                ))
                assert result["from"] == result["to"] and result["rewrittenRows"] == 0

            with running_server(candidate_binary, db, port):
                assert actor.event("home", "editProfile", profile, event_id=event_id) == receipt
                assert actor.event("route-checklist", "add", task, event_id=saved_id) == saved
                assert actor.view("home")["profile"]["name"] == profile["name"]
                assert actor.view("home")["favorites"][0]["title"] == "Display cutover room"
                assert outsider.view("home")["favorites"] == []
                outsider.event("home", "addFavorite", favorite, status=422)
                for name in ("home", "route-checklist"):
                    reply, _ = call(port, f"/api/first?workload={name}", actor.cookie)
                    assert "data-shell-tab" in json.dumps(reply["descriptor"])
                if browser:
                    browser_check(port, actor, False, "data-shell-tab")
    print("Verified retired displays, stopped display upgrades, unchanged digests and exact retries")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("predecessor_release", nargs="?", type=Path, help="packaged predecessor to also exercise its original browser assets")
    parser.add_argument("candidate_binary", type=Path)
    parser.add_argument("--browser", action="store_true")
    args = parser.parse_args()
    run(args.predecessor_release.resolve() if args.predecessor_release else None, args.candidate_binary.resolve(), args.browser)

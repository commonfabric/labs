"""Check legacy child tokens and sparse state across explicit source-lock renames."""

import argparse
from copy import deepcopy
import json
from pathlib import Path
import sqlite3
import subprocess
import sys
import tempfile
import uuid

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "server/tests"))
from http_acceptance import Actor
from installed_pattern import ROOT, host, loader

NAME = "locked-child"


def authored():
    source = ROOT / "row-patterns/samples/occurrence-items.tsx"
    return source, json.loads(
        loader.compile_source(source, source.with_suffix(".lock.json"), "Locked child")
    )


def rows(database):
    with sqlite3.connect(database) as connection:
        return connection.execute(
            "SELECT scope,relation,row_key,body FROM row_values WHERE workload=? ORDER BY 1,2,3",
            (NAME,),
        ).fetchall()


def upgrade(binary, database, artifact, path, *, refused=None):
    path.write_text(json.dumps(artifact))
    run = subprocess.run(
        [binary, "--upgrade-workload", database, NAME, path],
        capture_output=True, text=True,
    )
    if refused:
        assert run.returncode != 0 and refused in run.stderr, run
    else:
        assert run.returncode == 0, run
        report = json.loads(run.stdout)
        assert report["from"] == report["to"] == loader.digest(artifact["plan"])
        assert report["rewrittenRows"] == 0 and report["addedEvents"] == []


def compile_rename(scratch, source, adopted):
    old_lock = source.with_suffix(".lock.json")
    renamed = scratch / source.name
    renamed.write_text(source.read_text().replace("Card", "Renamed")
                       .replace("occurrence-card.child.tsx", "renamed.child.tsx"))
    module = source.with_name("occurrence-card.child.tsx")
    (scratch / "renamed.child.tsx").write_text(
        module.read_text().replace("const Card", "const Renamed")
    )
    (site,) = adopted["fieldLock"]["childSites"]
    lock = scratch / "renamed.lock.json"
    lock.write_bytes(subprocess.check_output([
        "deno", "run", "--frozen", "--allow-read", "--allow-env",
        "base/pattern-compiler/src/cli.ts", "--rename-child-site", old_lock,
        json.dumps(site["path"]), json.dumps(["shown", "renamed.child.tsx", "Renamed"]),
    ], cwd=ROOT))
    return json.loads(loader.compile_source(renamed, lock, "Locked child renamed"))


def check(binary):
    source, adopted = authored()
    legacy = deepcopy(adopted)
    legacy["fieldLock"].pop("childSites")
    legacy["fieldLock"]["revision"] -= 1
    legacy_node = loader.child_node(legacy["display"]["template"], "Card")
    del legacy_node["child"]["siteId"]
    del legacy_node["child"]["path"]

    with tempfile.TemporaryDirectory(prefix="row-child-sites-") as folder,          tempfile.TemporaryDirectory(prefix="row-child-op-", dir="/tmp") as operator:
        scratch = Path(folder)
        database = scratch / "children.sqlite"
        artifact = scratch / "next.json"
        operator = Path(operator)
        renamed = compile_rename(scratch, source, adopted)
        assert renamed["plan"] == adopted["plan"]
        assert loader.child_node(renamed["display"]["template"], "Card")["child"]["siteId"] ==             adopted["fieldLock"]["childSites"][0]["id"]
        with host(binary, database, operator, 0) as (_, port):
            wrong = deepcopy(adopted)
            loader.child_node(wrong["display"]["template"], "Card")["child"]["siteId"] = "1" * 64
            try:
                loader.install(operator, "default", "wrong-child-id", json.dumps(wrong))
            except ValueError as error:
                assert "locked child applications" in str(error), error
            else:
                raise AssertionError("The host accepted a site ID absent from the lock")
            loader.install(operator, "default", NAME, json.dumps(legacy))
            owner, outsider = Actor(port), Actor(port)
            owner.event(NAME, "add", {"title": "My existing row"})
            (row,) = owner.view(NAME)["shown"]
            binding = {"site": "Card", "key": row["$key"], "token": row["$childBindings"]["Card"]}
            event_id = str(uuid.uuid4())
            args = {"$child": binding, "done": True}
            first = owner.event(NAME, "setDone", args, event_id=event_id)
            assert any(record[1] == "progress" for record in rows(database))

        retained = rows(database)
        upgrade(binary, database, adopted, artifact)
        assert rows(database) == retained
        forged = deepcopy(renamed)
        forged["fieldLock"]["childSites"][0].pop("previousPaths")
        upgrade(binary, database, forged, artifact, refused="identity or its history")
        assert rows(database) == retained
        upgrade(binary, database, renamed, artifact)
        assert rows(database) == retained

        with host(binary, database, operator, port):
            (after,) = owner.view(NAME)["shown"]
            assert after["done"] is True and after["$childBindings"] == row["$childBindings"]
            assert owner.event(NAME, "setDone", args, event_id=event_id) == first
            outsider.event(NAME, "setDone", args, status=403)
            owner.event(NAME, "setDone", {**args, "done": False})
            assert owner.view(NAME)["shown"][0]["done"] is False
    print("Child site legacy adoption, explicit rename, lock validation and sparse state passed")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    check(parser.parse_args().binary.resolve())

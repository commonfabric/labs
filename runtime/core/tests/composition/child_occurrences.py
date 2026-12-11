"""Check sparse row-owned child bindings through installed plans and a real browser."""

import argparse
import json
from pathlib import Path
import selectors
import shutil
import sqlite3
import subprocess
import sys
import tempfile

CORE = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(CORE / "server/tests"))
from installed_pattern import ROOT, host, loader


def physical(database):
    with sqlite3.connect(database) as db:
        return db.execute(
            """SELECT workload,relation,count(*) FROM row_values
               WHERE workload IN ('occurrence-items','other-occurrence')
               GROUP BY workload,relation ORDER BY workload,relation"""
        ).fetchall()


def check(binary):
    source = ROOT / "row-patterns/samples/occurrence-items.tsx"
    artifact = loader.compile_source(source, source.with_suffix(".lock.json"), "Occurrence items")
    with tempfile.TemporaryDirectory(prefix="row-child-") as folder, \
         tempfile.TemporaryDirectory(prefix="row-child-op-", dir="/tmp") as operator:
        scratch = Path(folder)
        database = scratch / "children.sqlite"
        operator = Path(operator)
        # The consumer has its own authored view and independently compiled
        # plan. Its installer receives only the pinned child reference.
        consumer = scratch / source.name
        consumer.write_text(
            source.read_text().replace("b.position - a.position", "a.position - b.position")
            .replace("{ $key: rowKey(item), title: item.title }", "{ title: item.title, $key: rowKey(item) }")
            .replace("occurrence-card.child.tsx", "consumer-card.child.tsx")
        )
        shutil.copy(source.with_name("occurrence-card.child.tsx"), scratch / "consumer-card.child.tsx")
        reordered = json.loads(source.with_suffix(".lock.json").read_bytes())
        for relation in reordered["relations"]:
            relation["fields"].reverse()
        reordered.pop("childSites")
        consumer_lock = scratch / "consumer.lock.json"
        consumer_lock.write_text(json.dumps(reordered))
        consumer_lock.write_bytes(subprocess.check_output([
            "deno", "run", "--frozen", "--allow-read", "--allow-env",
            "base/pattern-compiler/src/cli.ts", "--lock-child-sites", consumer, consumer_lock,
        ], cwd=ROOT))
        other = loader.compile_source(consumer, consumer_lock, "Other occurrence")
        assert json.loads(other)["fieldLock"]["childSites"][0]["id"] != \
            json.loads(artifact)["fieldLock"]["childSites"][0]["id"]
        assert loader.digest(json.loads(other)["plan"]) != loader.digest(json.loads(artifact)["plan"])
        linked = loader.link_child(other, artifact, "occurrence-items", "Card")
        assert "setDone" not in json.loads(linked)["plan"]["events"]
        process = None
        try:
            with host(binary, database, operator, 0) as (_, port):
                try:
                    loader.install(operator, "default", "other-occurrence", linked)
                    raise AssertionError("An uninstalled child provider was accepted")
                except ValueError as error:
                    assert "pinned binding" in str(error)
                loader.install(operator, "default", "occurrence-items", artifact)
                malformed = json.loads(linked)
                malformed["fieldLock"]["relations"][0]["fields"][0]["id"] = "f" * 64
                try:
                    loader.install(operator, "default", "other-occurrence", json.dumps(malformed))
                    raise AssertionError("A child binding accepted a different field identity")
                except ValueError as error:
                    assert "pinned binding" in str(error)
                installed = loader.install(operator, "default", "other-occurrence", linked)
                assert installed["digest"] == loader.digest(json.loads(other)["plan"])
                invalid = json.loads(artifact)
                invalid["plan"]["tables"]["progress"]["read"] = "all"
                try:
                    loader.install(operator, "default", "invalid-occurrence", json.dumps(invalid))
                    raise AssertionError("A broken state authority installed")
                except ValueError:
                    pass
                invalid = json.loads(artifact)
                bad_defaults = loader.child_node(invalid["display"]["template"], "Card")
                bad_defaults["child"]["state"]["defaults"]["done"] = "false"
                try:
                    loader.install(operator, "default", "incorrect-default", json.dumps(invalid))
                    raise AssertionError("A child accepted a non-boolean default")
                except ValueError:
                    pass
                process = subprocess.Popen(
                    ["node", ROOT / "runtime/row-client/test/child-occurrences.cjs",
                     f"http://127.0.0.1:{port}/"],
                    stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True,
                )
                for phase, expected in [
                    ("defaults", [("occurrence-items", "items", 2)]),
                    ("restart", [("occurrence-items", "items", 2),
                                 ("occurrence-items", "progress", 1),
                                 ("other-occurrence", "items", 1), ("other-occurrence", "progress", 1)]),
                ]:
                    with selectors.DefaultSelector() as ready:
                        ready.register(process.stdout, selectors.EVENT_READ)
                        assert ready.select(timeout=20), f"Missing browser phase {phase}"
                        assert process.stdout.readline().strip() == phase
                    assert physical(database) == expected
                    if phase == "defaults":
                        process.stdin.write("continue\n")
                        process.stdin.flush()
            with host(binary, database, operator, port):
                process.stdin.write("continue\n")
                process.stdin.flush()
                assert process.wait(timeout=20) == 0
                assert physical(database) == [
                    ("occurrence-items", "items", 1), ("other-occurrence", "items", 1),
                    ("other-occurrence", "progress", 1),
                ]
        finally:
            if process and process.poll() is None:
                process.kill()
                process.wait(timeout=5)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("server", type=Path)
    check(parser.parse_args().server.resolve())
    print("Sparse child defaults, authority, reorder, filter, restart, and retirement passed")
